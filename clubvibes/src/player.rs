//! Persistent non-blocking WASAPI club audio playback worker with Symphonia decoding,
//! smooth exterior wall muffling, and real-time BeatAnalyzer updates.
//!

use crate::STOP;
use crate::clubs::ClubId;
use crate::haptics::{Feedback, Packet};
use ebur128::{EbuR128, Mode};
use gta6_common::multiplayer::utc_ms;
use gta6_common::music::{
    Audio, AudioResult, duration_ms, open_wasapi_render, scan_tracks, scheduled,
};
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
pub static RUNNING: AtomicBool = AtomicBool::new(false);
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::thread;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Threading::*;
use windows::core::PCWSTR;

use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

use crate::analyzer::{BeatAnalyzer, SharedEnergy};

type Folder = Option<(ClubId, PathBuf)>;

#[derive(Default)]
struct Mix {
    volume: AtomicU32,
    muffle: AtomicU32,
    playing: AtomicU8,
}
pub struct ClubPlayer {
    tx: Sender<Folder>,
    mix: Arc<Mix>,
    pub feedback: Arc<Feedback>,
}

struct Job {
    module: HMODULE,
    rx: Receiver<Folder>,
    mix: Arc<Mix>,
    energy: Arc<SharedEnergy>,
    feedback: Arc<Feedback>,
    target: f32,
    sync: Option<PathBuf>,
}

unsafe extern "system" fn run(instance: PTP_CALLBACK_INSTANCE, data: *mut c_void) {
    unsafe {
        let job = Box::from_raw(data as *mut Job);
        // ViceHook destroys the script fiber on reload and cannot wait for a worker.
        FreeLibraryWhenCallbackReturns(instance, job.module);
        let _ = CallbackMayRunLong(instance);
        if CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() {
            thread::scope(|scope| {
                let (tx, rx) = mpsc::sync_channel(8);
                let feedback = &job.feedback;
                if feedback.strength > 0. {
                    let _ = thread::Builder::new().spawn_scoped(scope, move || feedback.run(rx));
                }
                worker_loop(&job, tx);
            });
            CoUninitialize();
        }
        RUNNING.store(false, Ordering::Release);
    }
}

impl ClubPlayer {
    pub fn spawn(
        energy: Arc<SharedEnergy>,
        target: f32,
        strength: f32,
        sync: Option<PathBuf>,
    ) -> Option<Self> {
        let (tx, rx) = mpsc::channel();
        let mix = Arc::<Mix>::default();
        let feedback = Arc::new(Feedback::new(strength));
        unsafe {
            let mut module = HMODULE::default();
            GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
                PCWSTR(run as *const () as _),
                &mut module,
            )
            .ok()?;
            let data = Box::into_raw(Box::new(Job {
                module,
                rx,
                mix: mix.clone(),
                energy,
                feedback: feedback.clone(),
                target,
                sync,
            }));
            RUNNING.store(true, Ordering::Release);
            if TrySubmitThreadpoolCallback(Some(run), Some(data.cast()), None).is_err() {
                RUNNING.store(false, Ordering::Release);
                drop(Box::from_raw(data));
                let _ = FreeLibrary(module);
                return None;
            }
        }
        Some(Self { tx, mix, feedback })
    }
    pub fn playing(&self, club: ClubId) -> bool {
        self.mix.playing.load(Ordering::Acquire) == club as u8
    }
    pub fn set_target(&self, folder: Folder) {
        let _ = self.tx.send(folder);
    }
    pub fn set_mix(&self, volume: f32, muffle: f32) {
        self.mix.volume.store(volume.to_bits(), Ordering::Relaxed);
        self.mix.muffle.store(muffle.to_bits(), Ordering::Relaxed);
    }
}

fn worker_loop(job: &Job, pad: SyncSender<Packet>) {
    let mut cache = HashMap::new();
    let mut playlist = Vec::new();
    let mut lengths = Vec::new();
    let mut idx = 0;
    let mut next = None;
    let mut club = 0;
    // Warm the loudness cache on this worker while nobody is near a club.
    let mut warmup = job
        .sync
        .as_ref()
        .map(|root| {
            crate::clubs::CLUBS
                .iter()
                .flat_map(|club| scan_tracks(&root.join(club.folder)))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    while !STOP.load(Ordering::Acquire) {
        if let Some(folder) = job.rx.try_iter().last().or(next.take()) {
            job.energy.reset();
            job.mix.playing.store(0, Ordering::Release);
            playlist.clear();
            if let Some((id, dir)) = folder {
                club = id as u8;
                playlist = scan_tracks(&dir);
                if job.sync.is_some() {
                    lengths = playlist
                        .iter()
                        .map(|p| duration_ms(p).unwrap_or(0))
                        .collect();
                }
            }
            idx = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs() as usize
                % playlist.len().max(1);
        }
        if playlist.is_empty() {
            job.mix.playing.store(0, Ordering::Release);
            if let Some(path) = warmup.pop() {
                if !cache.contains_key(&path)
                    && let Ok(meta) = path.metadata()
                    && let Ok(t) = meta.modified()
                    && let Ok(level) = measure(&path, job.target, || {
                        next = job.rx.try_recv().ok();
                        next.is_some()
                    })
                {
                    cache.insert(path, (t, meta.len(), level));
                }
                continue;
            }
            next = job.rx.recv_timeout(Duration::from_millis(50)).ok();
            continue;
        }
        let start = scheduled(&lengths, utc_ms()).map(|(index, start)| {
            idx = index;
            start
        });
        let path = &playlist[idx];
        match play(path, job, &mut cache, club, &pad, start) {
            Ok(cmd) => next = cmd,
            Err(_) => {
                job.energy.reset();
                job.mix.playing.store(0, Ordering::Release);
                next = job.rx.recv_timeout(Duration::from_millis(400)).ok();
            }
        }
        job.energy.reset();
        if start.is_some() {
            continue;
        }
        idx = (idx + 1) % playlist.len();
        if idx == 0
            && let Some(dir) = path.parent()
        {
            playlist = scan_tracks(dir);
        }
    }
}

#[derive(Clone, Copy)]
struct Level {
    frames: u64,
    gain: f32,
}

fn measure(path: &Path, target: f32, mut cancel: impl FnMut() -> bool) -> AudioResult<Level> {
    let mut audio = Audio::open(path)?;
    let mut meter = EbuR128::new(2, audio.rate, Mode::I | Mode::SAMPLE_PEAK)?;
    let mut frames = 0;
    while let Some(pcm) = audio.next_pcm()? {
        if cancel() {
            return Err("interrupted".into());
        }
        meter.add_frames_f32(pcm)?;
        frames += (pcm.len() / 2) as u64;
    }
    if frames == 0 || STOP.load(Ordering::Acquire) {
        return Err("empty track".into());
    }
    let lufs = meter.loudness_global()? as f32;
    let peak = meter.sample_peak(0)?.max(meter.sample_peak(1)?) as f32;
    let gain = if lufs.is_finite() {
        10f32.powf((target - lufs) / 20.)
    } else {
        1.
    };
    Ok(Level {
        frames,
        gain: gain.min(0.95 / peak.max(0.001)),
    })
}

#[derive(Default)]
struct Envelope {
    volume: f32,
    muffle: f32,
    low: [f32; 2],
}
impl Envelope {
    fn frame(&mut self, input: &[f32], target: [f32; 2], step: f32, gain: f32, out: &mut [i16]) {
        self.volume += (target[0] - self.volume) * step;
        self.muffle += (target[1] - self.muffle) * step;
        let alpha = 1. - self.muffle * 0.94;
        for ch in 0..2 {
            self.low[ch] += alpha * (input[ch] - self.low[ch]);
            out[ch] = (self.low[ch] * gain * self.volume * 32767.) as i16;
        }
    }
}

type Cache = HashMap<PathBuf, (std::time::SystemTime, u64, Level)>;
fn play(
    path: &Path,
    job: &Job,
    cache: &mut Cache,
    club: u8,
    pad: &SyncSender<Packet>,
    start: Option<u64>,
) -> AudioResult<Option<Folder>> {
    let meta = path.metadata()?;
    let key = (meta.modified()?, meta.len());
    let mut interrupt = None;
    let level = if let Some(&(_, _, level)) = cache.get(path).filter(|(t, l, _)| (*t, *l) == key) {
        level
    } else {
        let result = measure(path, job.target, || {
            interrupt = job.rx.try_recv().ok();
            interrupt.is_some()
        });
        if interrupt.is_some() {
            return Ok(interrupt);
        }
        let level = result?;
        cache.insert(path.to_owned(), (key.0, key.1, level));
        level
    };
    let mut audio = Audio::open(path)?;
    let rate = audio.rate;
    let (client, render, capacity) = open_wasapi_render(rate)?;
    let mut analyzer = BeatAnalyzer::new(rate);
    let mut env = Envelope {
        muffle: f32::from_bits(job.mix.muffle.load(Ordering::Relaxed)),
        ..Default::default()
    };
    let step = 1. / (rate as f32 * 0.085);
    let fade = (rate / 10).max(1);
    let mut remain = level.frames;
    if let Some(epoch) = start {
        remain = remain.saturating_sub(audio.join(path, epoch)?);
    }
    let mut joining = start.is_some();
    unsafe {
        client.Start()?;
    }
    'song: while let Some(pcm) = audio.next_pcm()? {
        if interrupt.is_none() {
            interrupt = job.rx.try_recv().ok();
        }
        if interrupt.is_some() {
            remain = remain.min(fade as u64);
        }
        let mut src = pcm;
        if let Some(epoch) = start.filter(|_| joining) {
            if interrupt.is_some() {
                break;
            }
            // Include indexing, loudness analysis and decoder warmup in the join offset.
            let position = utc_ms()
                .saturating_sub(epoch)
                .saturating_mul(u64::from(rate))
                / 1000;
            if position >= level.frames {
                thread::sleep(Duration::from_millis(20));
                break;
            }
            let skip = position
                .saturating_sub(level.frames - remain)
                .min((src.len() / 2) as u64);
            remain -= skip;
            src = &src[2 * skip as usize..];
            joining = src.is_empty();
        }
        while !src.is_empty() && !STOP.load(Ordering::Acquire) {
            if remain == 0 {
                break 'song;
            }
            let padding = unsafe { client.GetCurrentPadding()? };
            let avail = capacity.saturating_sub(padding);
            if avail == 0 {
                thread::sleep(Duration::from_millis(4));
                continue;
            }
            let n = (avail as usize).min(src.len() / 2).min(remain as usize);
            let target = [
                if gta6_common::audio::live() {
                    f32::from_bits(job.mix.volume.load(Ordering::Relaxed))
                } else {
                    0.
                },
                f32::from_bits(job.mix.muffle.load(Ordering::Relaxed)),
            ];
            let input = &src[..2 * n];
            let mut packet = None;
            unsafe {
                let out = std::slice::from_raw_parts_mut(
                    render.GetBuffer(n as u32)?.cast::<i16>(),
                    n * 2,
                );
                for frame in out.chunks_exact_mut(2) {
                    let tail = ((remain - 1) as f32 / fade as f32).min(1.);
                    env.frame(src, target, step, level.gain * tail, frame);
                    remain -= 1;
                    src = &src[2..];
                }
                if interrupt.is_none()
                    && job.feedback.usb.load(Ordering::Acquire)
                    && job.feedback.active()
                {
                    packet = Some(Packet {
                        rate,
                        due: Instant::now() + Duration::from_secs_f32(padding as f32 / rate as f32),
                        pcm: out.to_vec(),
                    });
                }
                render.ReleaseBuffer(n as u32, 0)?;
            }
            if interrupt.is_none() {
                analyzer.analyze_stereo(input, &job.energy);
                job.mix.playing.store(club, Ordering::Release);
                if let Some(packet) = packet {
                    let _ = pad.try_send(packet);
                }
            }
        }
    }
    let end = std::time::Instant::now();
    unsafe {
        while !STOP.load(Ordering::Acquire)
            && end.elapsed() < Duration::from_millis(200)
            && client.GetCurrentPadding()? > 0
        {
            thread::sleep(Duration::from_millis(4));
        }
        client.Stop()?;
    }
    Ok(interrupt)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_playlist_handles_late_arrivals_wrap_and_bad_files() {
        let list = [2000, 0, 3000];
        assert_eq!(scheduled(&list, 5500), Some((0, 5000)));
        assert_eq!(scheduled(&list, 6999), Some((0, 5000)));
        assert_eq!(scheduled(&list, 7000), Some((2, 7000)));
        assert_eq!(scheduled(&list, 9999), Some((2, 7000)));
        assert_eq!(scheduled(&list, 10000), Some((0, 10000)));
        assert_eq!(scheduled(&[], 100), None);
        assert_eq!(scheduled(&[0], 100), None);
    }

    #[test]
    fn entering_and_leaving_are_smooth() {
        let mut env = Envelope::default();
        let mut out = [0; 2];
        let step = 1. / (48000. * 0.085);
        env.frame(&[1.; 2], [1., 0.], step, 0.5, &mut out);
        assert!(out[0] > 0 && out[0] < 10);
        for _ in 0..48000 {
            env.frame(&[1.; 2], [1., 0.], step, 0.5, &mut out);
        }
        assert!((16380..=16384).contains(&out[0]));
        env.frame(&[1.; 2], [0., 1.], step, 0.5, &mut out);
        assert!(out[0] > 16000 && env.muffle < 0.01);
        for _ in 0..48000 {
            env.frame(&[1.; 2], [0., 1.], step, 0.5, &mut out);
        }
        assert_eq!(out, [0, 0]);
    }

    #[test]
    #[ignore = "requires installed music"]
    fn installed_tracks() -> AudioResult<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/ClubVibes/tracks");
        let mut count = 0;
        for club in crate::clubs::CLUBS {
            for path in scan_tracks(&root.join(club.folder)) {
                let level = measure(&path, -21., || false)?;
                let mut audio = Audio::open(&path)?;
                let actual = level.frames * 1000 / u64::from(audio.rate);
                assert!(duration_ms(&path)?.abs_diff(actual) < 100, "{path:?}");
                let mut joined = Audio::open(&path)?;
                let offset = joined.join(&path, utc_ms().saturating_sub(actual / 2))?;
                assert!(offset <= level.frames && joined.next_pcm()?.is_some());
                let mut meter = EbuR128::new(2, audio.rate, Mode::I)?;
                let mut analyzer = BeatAnalyzer::new(audio.rate);
                let mut bass = crate::haptics::Bass::default();
                let mut peak = 0f32;
                let rate = audio.rate;
                let shared = SharedEnergy::new();
                let mut env = Envelope::default();
                let step = 1. / (audio.rate as f32 * 0.085);
                let mut buf = Vec::new();
                let mut left = level.frames;
                let fade = (audio.rate / 10) as f32;
                while let Some(pcm) = audio.next_pcm()? {
                    analyzer.analyze_stereo(pcm, &shared);
                    buf.resize(pcm.len(), 0i16);
                    for (input, out) in pcm.chunks_exact(2).zip(buf.chunks_exact_mut(2)) {
                        left -= 1;
                        env.frame(
                            input,
                            [1., 0.],
                            step,
                            level.gain * (left as f32 / fade).min(1.),
                            out,
                        );
                    }
                    meter.add_frames_i16(&buf)?;
                    peak = peak.max(bass.peak(&buf, rate));
                }
                let snap = shared.snapshot();
                let lufs = meter.loudness_global()?;
                println!(
                    "{:?} gain={:.2} dB output={:.3} LUFS beats={} drops={} pad_peak={peak:.3}",
                    path.file_name().unwrap(),
                    20. * level.gain.log10(),
                    lufs,
                    snap.beat_count,
                    snap.drop_count
                );
                assert!((lufs + 21.).abs() < 0.2 && snap.beat_count > 0);
                assert!(peak > 0.01 && peak <= 0.42);
                count += 1;
            }
        }
        assert!(count > 0);
        Ok(())
    }
}
