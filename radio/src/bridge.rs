//! Single producer (RadioHost) and single consumer (GTA). No pointers cross processes.
use crate::i18n::Service;
use std::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, Ordering::*};
use windows::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows::Win32::System::Memory::*;
use windows_core::{HSTRING, Result};

use gta6_common::natives::Vec3;
pub const DRIVER: u64 = 1 << 49;
pub const SEATED: u64 = 1 << 48;

pub fn pose(pos: Vec3, driver: bool) -> u64 {
    let pack = |v: f32| (v.round() as i16) as u16 as u64;
    pack(pos.x) | pack(pos.y) << 16 | pack(pos.z) << 32 | SEATED | if driver { DRIVER } else { 0 }
}

pub fn coords(value: u64) -> Vec3 {
    let unpack = |v: u64| v as i16 as f32;
    Vec3::new(unpack(value), unpack(value >> 16), unpack(value >> 32))
}

pub const STOP: u32 = u32::MAX;
const FRAMES: usize = 8192;
pub const DESKTOP: f32 = 0.00001;

pub fn service(cmd: u32) -> Option<Service> {
    match cmd & 3 {
        1 => Some(Service::Spotify),
        2 => Some(Service::YouTubeMusic),
        3 if cmd != STOP => Some(Service::Local),
        _ => None,
    }
}

#[repr(C)]
pub struct Shared {
    pub request: AtomicU32,
    pub ready: AtomicU32,
    pub enabled: AtomicU32,
    head: AtomicU64,
    frames: [AtomicU64; FRAMES],
    message: AtomicU32,
    text: [AtomicU8; 2048],
    pub vehicle: AtomicU64,
    pub listener: AtomicU64,
    pub updated: AtomicU64,
    pub sync_mute: AtomicU32,
}

impl Shared {
    pub fn produced(&self, cmd: u32) -> u32 {
        let head = self.head.load(Acquire);
        if head >> 32 == u64::from(cmd) {
            head as u32
        } else {
            0
        }
    }

    pub fn send(&self, cmd: u32, value: &str) -> bool {
        if self.message.load(Acquire) != 0 {
            return false;
        }
        let mut end = value.len().min(self.text.len() - 1);
        while !value.is_char_boundary(end) {
            end -= 1;
        }
        for (dst, b) in self.text.iter().zip(value[..end].bytes().chain([0])) {
            dst.store(b, Relaxed);
        }
        self.message
            .store(if cmd == 0 { STOP } else { cmd }, Release);
        true
    }

    pub fn receive(&self, cmd: u32) -> Option<String> {
        let id = self.message.load(Acquire);
        if id == 0 {
            return None;
        }
        let bytes: Vec<_> = self
            .text
            .iter()
            .map(|b| b.load(Relaxed))
            .take_while(|b| *b != 0)
            .collect();
        self.message.store(0, Release);
        (cmd == id || cmd == 0 && id == STOP).then(|| String::from_utf8_lossy(&bytes).into_owned())
    }

    pub fn push(&self, cmd: u32, pcm: &[f32]) {
        self.push_scaled(cmd, pcm, DESKTOP);
    }
    pub fn push_scaled(&self, cmd: u32, pcm: &[f32], reference: f32) {
        let head = self.head.load(Relaxed);
        let mut at = if head >> 32 == u64::from(cmd) {
            head as u32
        } else {
            0
        };
        for pair in pcm.chunks_exact(2) {
            let convert = |s: f32| (s * (32767.0 / reference)) as i16 as u16 as u64;
            let word = convert(pair[0]) | (convert(pair[1]) << 16);
            self.frames[at as usize % FRAMES].store((u64::from(at) << 32) | word, Relaxed);
            at = at.wrapping_add(1);
        }
        self.head
            .store((u64::from(cmd) << 32) | u64::from(at), Release);
    }

    // Return only complete stereo samples. Unwritten capacity stays free in GTA's ring.
    pub fn read(&self, cmd: u32, cursor: &mut u32, out: &mut [i16]) -> usize {
        let head = self.head.load(Acquire);
        if head >> 32 != u64::from(cmd) {
            *cursor = 0;
            out.fill(0);
            return 0;
        }
        let end = head as u32;
        if self.enabled.load(Acquire) != cmd {
            *cursor = end;
            out.fill(0);
            return 0;
        }
        if end.wrapping_sub(*cursor) > FRAMES as u32 {
            *cursor = end.wrapping_sub(FRAMES as u32 / 2);
        }
        let mut used = 0;
        for pair in out.chunks_exact_mut(2) {
            if *cursor == end {
                break;
            }
            let frame = self.frames[*cursor as usize % FRAMES].load(Relaxed);
            if frame >> 32 != u64::from(*cursor) {
                break;
            }
            pair[0] = frame as i16;
            pair[1] = (frame >> 16) as i16;
            *cursor = cursor.wrapping_add(1);
            used += 2;
        }
        out[used..].fill(0);
        used
    }
}

pub struct Mapping(usize, usize);

impl Mapping {
    pub fn open(name: &str, create: bool) -> Result<Self> {
        let name = HSTRING::from(name);
        let size = size_of::<Shared>();
        unsafe {
            let handle = if create {
                CreateFileMappingW(
                    INVALID_HANDLE_VALUE,
                    None,
                    PAGE_READWRITE,
                    0,
                    size as u32,
                    &name,
                )?
            } else {
                OpenFileMappingW(FILE_MAP_ALL_ACCESS.0, false, &name)?
            };
            let view = MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, size);
            if view.Value.is_null() {
                let err = windows_core::Error::from_win32();
                let _ = CloseHandle(handle);
                return Err(err);
            }
            Ok(Self(view.Value as usize, handle.0 as usize))
        }
    }
}
impl std::ops::Deref for Mapping {
    type Target = Shared;
    fn deref(&self) -> &Shared {
        unsafe { &*(self.0 as *const Shared) }
    }
}
impl Drop for Mapping {
    fn drop(&mut self) {
        unsafe {
            let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.0 as _ });
            let _ = CloseHandle(windows::Win32::Foundation::HANDLE(self.1 as _));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_full_deck_request_never_reads_before_the_first_packet() {
        let name = format!("RadioPrime-{:?}", windows_core::GUID::new().unwrap());
        let ring = Mapping::open(&name, true).unwrap();
        ring.enabled.store(9, Release);
        ring.push(9, &vec![DESKTOP; 6720 * 2]);
        let mut out = vec![0; 24000 * 2];
        ring.read(9, &mut 0, &mut out);
        assert_eq!(out[0], 32767);
        assert_eq!(out[6720 * 2], 0);
    }

    #[test]
    fn a_short_packet_does_not_silence_an_entire_deck_update() {
        let name = format!("RadioShort-{:?}", windows_core::GUID::new().unwrap());
        let ring = Mapping::open(&name, true).unwrap();
        ring.enabled.store(9, Release);
        let mut cursor = 0;
        let mut out = [0; 1024];
        ring.push(9, &[DESKTOP * 0.25; 1024]);
        ring.read(9, &mut cursor, &mut out);
        assert_eq!(cursor, 512);
        ring.push(9, &[DESKTOP * 0.5; 960]);
        assert_eq!(ring.read(9, &mut cursor, &mut out), 960);
        assert!(out[..960].iter().all(|&s| s == 16383));
        assert_eq!(out[960..], [0; 64]);
        assert_eq!(cursor, 992);
    }

    #[test]
    fn uneven_packet_sizes_leave_no_holes_or_skips() {
        let name = format!("RadioJitter-{:?}", windows_core::GUID::new().unwrap());
        let ring = Mapping::open(&name, true).unwrap();
        ring.enabled.store(9, Release);
        let mut cursor = 0;
        let mut wanted = Vec::new();
        let mut received = Vec::new();
        let mut buf = [0; 4096];
        for packet in 0..600 {
            let count = [480, 960, 0, 480, 480][packet % 5];
            let value = (packet % 255 + 1) as f32 * DESKTOP / 300.;
            let samples = [value, -value].repeat(count);
            ring.push(9, &samples);
            wanted.extend(samples.iter().map(|s| (s * (32767. / DESKTOP)) as i16));
            let room = [256, 1024, 512, 256, 512][packet % 5];
            let used = ring.read(9, &mut cursor, &mut buf[..room * 2]);
            received.extend_from_slice(&buf[..used]);
        }
        let used = ring.read(9, &mut cursor, &mut buf);
        received.extend_from_slice(&buf[..used]);
        assert_eq!(received.len(), wanted.len());
        assert!(received == wanted);
    }

    #[test]
    fn stereo_is_bounded_and_station_specific() {
        let name = format!("RadioTest-{:?}", windows_core::GUID::new().unwrap());
        let tx = Mapping::open(&name, true).unwrap();
        let rx = Mapping::open(&name, false).unwrap();
        tx.enabled.store(9, Release);
        tx.push(9, &[0.5 * DESKTOP, -0.5 * DESKTOP, 0., 0.]);
        let mut out = [1; 4];
        let mut cursor = 0;
        rx.read(9, &mut cursor, &mut out);
        assert_eq!(out, [16383, -16383, 0, 0]);
        rx.read(10, &mut cursor, &mut out);
        assert_eq!(out, [0; 4]);
        tx.enabled.store(10, Release);
        tx.push(10, &[DESKTOP, 0.]);
        assert_eq!(rx.read(10, &mut cursor, &mut out), 2);
        assert_eq!(out, [32767, 0, 0, 0]);
        tx.push(10, &[0., -DESKTOP]);
        assert_eq!(rx.read(10, &mut cursor, &mut out), 2);
        assert_eq!(out, [0, -32767, 0, 0]);
        assert!(tx.send(0, "Nearby"));
        assert_eq!(rx.receive(0).as_deref(), Some("Nearby"));
        assert!(tx.send(9, &"я".repeat(1100)));
        assert_eq!(rx.receive(9), Some("я".repeat(1023)));
        tx.send(9, "stale");
        assert_eq!(rx.receive(10), None);
        tx.enabled.store(9, Release);
        tx.push(9, &vec![0.; FRAMES * 4]);
        rx.read(9, &mut cursor, &mut out);
        assert_eq!(out, [0; 4]);
    }
}
