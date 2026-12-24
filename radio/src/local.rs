//! Local FM follows a shared UTC schedule. Only timing and a station ID leave the PC.
use crate::{
    bridge::{DRIVER, Shared, coords},
    peers::{Peers, RANGE, Song},
    sync,
};
use gta6_common::{
    multiplayer::utc_ms,
    music::{Audio, AudioResult, duration_ms, open_wasapi_render, scan_tracks, scheduled},
};
use std::{
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        atomic::Ordering::{Acquire, Release},
    },
    thread::sleep,
    time::Duration,
};

struct Library {
    tracks: Vec<PathBuf>,
    lengths: Vec<u64>,
}
static LIBRARY: OnceLock<Library> = OnceLock::new();

fn playlist(mods: &Path) -> Vec<PathBuf> {
    let tracks = scan_tracks(&mods.join("Radio/tracks"));
    if !tracks.is_empty() {
        return tracks;
    }
    ["NINE1NINE", "THE_VAULT"]
        .into_iter()
        .flat_map(|club| scan_tracks(&mods.join("ClubVibes/tracks").join(club)))
        .collect()
}

#[test]
fn dedicated_files_take_priority_over_club_fallback() {
    let root =
        std::env::temp_dir().join(format!("LocalFM-{:?}", windows_core::GUID::new().unwrap()));
    let club = root.join("ClubVibes/tracks/NINE1NINE");
    let radio = root.join("Radio/tracks");
    std::fs::create_dir_all(&club).unwrap();
    std::fs::create_dir_all(&radio).unwrap();
    std::fs::write(club.join("example.wav"), []).unwrap();
    assert_eq!(playlist(&root), [club.join("example.wav")]);
    std::fs::write(radio.join("radio.mp3"), []).unwrap();
    assert_eq!(playlist(&root), [radio.join("radio.mp3")]);
    std::fs::remove_dir_all(root).unwrap();
}

pub fn play(
    map: &Shared,
    cmd: u32,
    peers: Option<&mut Peers>,
    nearby: bool,
    mut tick: impl FnMut(),
) {
    let list = LIBRARY.get_or_init(|| {
        let tracks = std::env::current_exe()
            .ok()
            .and_then(|p| Some(playlist(p.parent()?.parent()?)))
            .unwrap_or_default();
        let lengths = tracks.iter().map(|p| duration_ms(p).unwrap_or(0)).collect();
        Library { tracks, lengths }
    });
    let Some((i, epoch)) = scheduled(&list.lengths, utc_ms()) else {
        if !nearby {
            map.send(cmd, "Local FM: add music to mods/Radio/tracks and restart.");
        }
        while !nearby && map.request.load(Acquire) == cmd {
            tick();
            sleep(Duration::from_millis(50));
        }
        if nearby {
            sleep(Duration::from_millis(200));
        }
        return;
    };
    let result = stream(map, cmd, peers, nearby, &list.tracks[i], epoch, tick);
    if !nearby {
        map.enabled.store(0, Release);
        map.ready.store(0, Release);
    }
    if result.is_err() {
        sleep(Duration::from_millis(250));
    } else {
        sleep(Duration::from_millis(4));
    }
}

// Signal a station, never a remote filename. Every listener resolves the time locally.
fn strength(peers: &mut Peers, map: &Shared, nearby: bool, epoch: u64) -> Option<f32> {
    let now = utc_ms();
    if nearby {
        let p = map.listener.load(Acquire);
        if p == 0 || !sync::fresh(map) {
            return None;
        }
        let pos = coords(p);
        let song = peers.closest(pos, RANGE)?;
        return (song.service == 3 && song.playing).then(|| sync::nearby_gain(song.distance(pos)));
    }
    let vehicle = map.vehicle.load(Acquire);
    if vehicle & DRIVER != 0 && sync::fresh(map) {
        peers.publish(&Song {
            vehicle,
            service: 3,
            title: "Local FM".into(),
            artist: String::new(),
            sent: now,
            position: now.saturating_sub(epoch),
            playing: true,
        });
    }
    Some(1.)
}

fn stream(
    map: &Shared,
    cmd: u32,
    mut peers: Option<&mut Peers>,
    nearby: bool,
    path: &Path,
    epoch: u64,
    mut tick: impl FnMut(),
) -> AudioResult<()> {
    let mut audio = Audio::open(path)?;
    let rate = u64::from(audio.rate);
    let mut input = audio.join(path, epoch)?;
    let render = if nearby {
        Some(open_wasapi_render(48000)?)
    } else {
        None
    };
    let mut gain = 0.0;
    let name = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .replace(['\r', '\n'], " ");
    let mut announced = false;
    let mut last = 0;
    let mut target = if nearby { 0. } else { 1. };
    let mut samples = Vec::new();
    let mut convert = Resampler::default();
    let mut due = None;
    while map.request.load(Acquire) == cmd {
        let Some(pcm) = audio.next_pcm()? else { break };
        let count = (pcm.len() / 2) as u64;
        let skip = if due.is_none() {
            let pos = utc_ms().saturating_sub(epoch) * rate / 1000;
            pos.saturating_sub(input).min(count)
        } else {
            0
        };
        input += count;
        if skip == count {
            continue;
        }
        if due.is_none() {
            if let Some((client, _, _)) = &render {
                unsafe {
                    client.Start()?;
                }
            } else {
                map.ready.store(cmd, Release);
                map.enabled.store(cmd, Release);
            }
        }
        let cursor = due.get_or_insert_with(|| utc_ms() * 48);
        convert.push(&pcm[(skip * 2) as usize..], rate, &mut samples);
        let mut src = &samples[..];
        while !src.is_empty() {
            if map.request.load(Acquire) != cmd {
                return Ok(());
            }
            let now = utc_ms();
            if now.abs_diff(last) >= if nearby { 45 } else { 150 } {
                tick();
                if let Some(p) = peers.as_deref_mut() {
                    let Some(value) = strength(p, map, nearby, epoch) else {
                        return Ok(());
                    };
                    target = value;
                }
                if !nearby && !announced {
                    announced = map.send(cmd, &format!("{name}\nLocal FM"));
                }
                last = now;
            }
            let mut n = (src.len() / 2).min(480);
            if let Some((client, out, capacity)) = &render {
                unsafe {
                    n = n.min(capacity.saturating_sub(client.GetCurrentPadding()?) as usize);
                    if n == 0 {
                        sleep(Duration::from_millis(3));
                        continue;
                    }
                    let dest = std::slice::from_raw_parts_mut(
                        out.GetBuffer(n as u32)?.cast::<i16>(),
                        2 * n,
                    );
                    for (a, b) in src.chunks_exact(2).zip(dest.chunks_exact_mut(2)) {
                        gain += (target - gain) * 0.00045;
                        for ch in 0..2 {
                            b[ch] = (a[ch] * gain * 32767.) as i16;
                        }
                    }
                    out.ReleaseBuffer(n as u32, 0)?;
                }
            } else {
                if *cursor > now * 48 + 1440 {
                    sleep(Duration::from_millis(3));
                    continue;
                }
                if cursor.abs_diff(now * 48) > 12000 {
                    return Ok(());
                }
                map.push_scaled(cmd, &src[..2 * n], 1.);
            }
            *cursor += n as u64;
            src = &src[2 * n..];
        }
    }
    if let Some((client, _, _)) = render {
        unsafe {
            client.Stop()?;
        }
    }
    Ok(())
}

#[derive(Default)]
struct Resampler {
    prev: Option<[f32; 2]>,
    phase: u64,
}
impl Resampler {
    fn push(&mut self, pcm: &[f32], rate: u64, out: &mut Vec<f32>) {
        out.clear();
        for pair in pcm.chunks_exact(2) {
            let next = [pair[0], pair[1]];
            let Some(prev) = self.prev.replace(next) else {
                continue;
            };
            while self.phase < 48000 {
                let t = self.phase as f32 / 48000.;
                for ch in 0..2 {
                    out.push(prev[ch] + (next[ch] - prev[ch]) * t);
                }
                self.phase += rate;
            }
            self.phase -= 48000;
        }
    }
}

#[test]
fn arbitrary_packet_boundaries_preserve_timing_and_channels() {
    for rate in [8000, 44100, 48000, 96000] {
        let mut r = Resampler::default();
        let mut n = 0;
        let mut out = vec![];
        for part in [0.12, -0.25].repeat(rate + 1).chunks(514) {
            r.push(part, rate as u64, &mut out);
            assert!(out.chunks_exact(2).all(|p| p == [0.12, -0.25]));
            n += out.len() / 2;
        }
        assert_eq!(n, 48000);
    }
}

#[test]
#[ignore = "requires installed music"]
fn local_fm_reaches_the_deck_and_stops_when_tuned_away() -> AudioResult<()> {
    use crate::bridge::Mapping;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/ClubVibes/tracks/NINE1NINE");
    let paths = scan_tracks(&root);
    let path = paths.first().ok_or("test music missing")?;
    let length = duration_ms(path)?;
    let map = Mapping::open(&format!("Test-{:?}", windows_core::GUID::new()?), true)?;
    let cmd = 11;
    map.request.store(cmd, Release);
    let mut calls = 0;
    stream(&map, cmd, None, false, path, utc_ms() - length / 2, || {
        calls += 1;
        if calls >= 3 {
            map.request.store(16, Release);
        }
    })?;
    assert!(map.produced(cmd) > 9000);
    assert!(map.receive(cmd).unwrap().ends_with("Local FM"));
    assert!(calls == 3);
    Ok(())
}
