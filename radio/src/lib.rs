#![allow(non_snake_case)] // Preserve the ASI library name on Windows.

// The host compiles the producer side of this protocol.
#[allow(dead_code)]
mod bridge;
#[allow(dead_code)]
mod i18n;
mod larp;
mod logo;
mod logo_gen;
mod vicehook;

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gta6_common::ini::Ini;
use gta6_common::natives::{self, Handle};

use crate::i18n::Service;
use crate::larp::{Listing, Radio, Source};
use bridge::Mapping;
use std::os::windows::process::CommandExt;
use std::sync::Mutex;
use windows::Win32::System::Threading::{CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW};

struct Host {
    map: Mapping,
    child: std::process::Child,
    hash: u32,
    cmd: u32,
    cursor: u32,
    ramp: Ramp,
    refills: u32,
    has_signal: bool,
}
static HOST: Mutex<Option<Host>> = Mutex::new(None);

fn start_host(dir: &std::path::Path) -> Option<Host> {
    let name = format!("Local\\Radio-{:?}", windows_core::GUID::new().ok()?);
    let map = Mapping::open(&name, true).ok()?;
    let mut command = std::process::Command::new(dir.join("RadioHost.exe"));
    command.arg(name).arg(std::process::id().to_string());
    let child = command
        .creation_flags(CREATE_NO_WINDOW.0 | CREATE_BREAKAWAY_FROM_JOB.0)
        .spawn()
        .or_else(|_| command.creation_flags(CREATE_NO_WINDOW.0).spawn())
        .ok()?;
    Some(Host {
        map,
        child,
        hash: 0,
        cmd: 0,
        cursor: 0,
        ramp: Ramp::default(),
        refills: 0,
        has_signal: false,
    })
}

#[derive(Default)]
struct Ramp {
    stream: u32,
    frames: u32,
}

impl Ramp {
    fn apply(&mut self, stream: u32, out: &mut [i16]) {
        const FADE: u32 = 48_000 * 320 / 1000;
        if self.stream != stream {
            self.stream = stream;
            self.frames = 0;
        }
        for pair in out.chunks_exact_mut(2) {
            if self.frames == 0 && pair.iter().all(|s| s.unsigned_abs() <= 8) {
                pair.fill(0);
                continue;
            }
            // Reserve 6 dB of headroom even before the new GTA voice adopts its deck volume.
            let t = self.frames as f32 / FADE as f32;
            let gain = 0.5 * t * t * (3.0 - 2.0 * t);
            for s in pair {
                *s = (*s as f32 * gain) as i16;
            }
            self.frames = (self.frames + 1).min(FADE);
        }
    }
}

#[test]
fn car_entry_ramps_from_the_first_signal_and_resets_on_reattach() {
    let mut ramp = Ramp::default();
    ramp.apply(1, &mut [0; 16000]);
    let mut samples = [20000; 32000];
    ramp.apply(1, &mut samples);
    assert_eq!(&samples[..2], &[0, 0]);
    assert!(samples.windows(2).all(|s| s[0] <= s[1]));
    assert_eq!(samples[30720], 10000);
    assert!(samples.iter().all(|&s| s <= 10000));
    ramp.apply(2, &mut samples[30720..]);
    assert_eq!(samples[30720], 0);
}

fn fill(hash: u32, stream: u32, first: bool, out: &mut [i16]) -> usize {
    if let Ok(mut host) = HOST.try_lock()
        && let Some(Host {
            map,
            cmd,
            hash: active,
            cursor,
            ramp,
            refills,
            has_signal,
            ..
        }) = host.as_mut()
        && *active == hash
        && *cmd != 0
    {
        *refills = refills.saturating_add(u32::from(first));
        if !gta6_common::audio::live()
            || map.enabled.load(Ordering::Acquire) != *cmd
            || map.sync_mute.load(Ordering::Acquire) == *cmd
        {
            *cursor = map.produced(*cmd);
            *ramp = Ramp::default();
            out.fill(0);
            return out.len();
        }
        let used = map.read(*cmd, cursor, out);
        ramp.apply(stream, &mut out[..used]);
        if !*has_signal && out[..used].iter().any(|s| s.unsigned_abs() > 8) {
            *has_signal = true;
        }
        return used;
    }
    0
}

static STOP: AtomicBool = AtomicBool::new(false);
static MODULE: OnceLock<usize> = OnceLock::new();
static MODULE_DIR: OnceLock<PathBuf> = OnceLock::new();

const DLL_PROCESS_ATTACH: u32 = 1;
const DLL_PROCESS_DETACH: u32 = 0;

#[unsafe(no_mangle)]
pub extern "system" fn DllMain(module: usize, reason: u32, _reserved: *mut c_void) -> i32 {
    match reason {
        DLL_PROCESS_ATTACH => {
            let _ = MODULE.set(module);
            if let Some(dir) = gta6_common::vicehook::module_dir(module) {
                let _ = MODULE_DIR.set(dir);
            }
            if vicehook::on_unload(module, on_unload) {
                vicehook::register(module, script_main);
            }
        }
        DLL_PROCESS_DETACH => {
            // Keep DllMain strictly lock-free and fast (no sleep/join under Loader Lock)
            STOP.store(true, Ordering::SeqCst);
            vicehook::unregister(module);
        }
        _ => {}
    }
    1
}

// An outstanding callback can keep the DLL mapped across a reload, skipping DllMain.
#[unsafe(no_mangle)]
pub extern "C" fn ViceHookOnLoad() {
    if STOP.load(Ordering::Acquire)
        && let Some(&module) = MODULE.get()
        && vicehook::on_unload(module, on_unload)
    {
        vicehook::register(module, script_main);
    }
}

extern "C" fn on_unload() {
    STOP.store(true, Ordering::SeqCst);
    if let Some(host) = HOST.lock().unwrap().take() {
        host.map.request.store(bridge::STOP, Ordering::Release);
        drop(host);
        larp::uninstall();
    }
}

// GTA can briefly lose the engine, station hash or stream during a seat transition.
// Time the loss itself, not the last deck update before the player walked away.
#[derive(Default)]
struct StationHold {
    missing: Option<Instant>,
    transition: Option<Instant>,
}

impl StationHold {
    fn resolve(
        &mut self,
        active: Option<Service>,
        observed: Option<Service>,
        changing_seat: bool,
        now: Instant,
    ) -> Option<Service> {
        if active.is_none() || observed.is_some() && observed != active {
            *self = Self::default();
            return observed;
        }
        if changing_seat {
            self.transition = Some(now);
        }
        if observed.is_some() {
            self.missing = None;
            return observed;
        }
        let since = *self.missing.get_or_insert(now);
        if now.duration_since(since) < Duration::from_millis(600)
            || self
                .transition
                .is_some_and(|t| now.duration_since(t) < Duration::from_secs(2))
        {
            return active;
        }
        None
    }
}

#[test]
fn returning_to_a_running_car_preserves_the_capture_command() {
    let t = Instant::now();
    let yt = Some(Service::YouTubeMusic);
    let mut hold = StationHold::default();
    for (ms, observed, transition) in [
        (0, yt, false),
        (500, None, true),
        (1200, yt, false),
        (30000, yt, false),
        (31000, None, true),
        (32000, None, false),
        (32900, yt, false),
    ] {
        assert_eq!(
            hold.resolve(yt, observed, transition, t + Duration::from_millis(ms)),
            yt
        );
    }
}

#[test]
fn a_missing_station_expires_and_new_selections_take_priority() {
    let t = Instant::now();
    let yt = Some(Service::YouTubeMusic);
    let spotify = Some(Service::Spotify);
    let mut hold = StationHold::default();
    assert_eq!(hold.resolve(None, None, true, t), None);
    assert_eq!(hold.resolve(yt, None, false, t), yt);
    assert_eq!(
        hold.resolve(yt, None, false, t + Duration::from_millis(600)),
        None
    );
    assert_eq!(hold.resolve(yt, None, true, t + Duration::from_secs(1)), yt);
    assert_eq!(
        hold.resolve(yt, None, false, t + Duration::from_secs(3)),
        None
    );
    assert_eq!(
        hold.resolve(yt, spotify, true, t + Duration::from_secs(4)),
        spotify
    );
}

fn listings(ini: &Ini, local: bool) -> Vec<Listing> {
    [
        ("Spotify", "Spotify", logo_gen::SPOTIFY_LOGO_KEY),
        ("LocalFM", "Local FM", logo_gen::LOCAL_LOGO_KEY),
        ("YouTubeMusic", "YouTube Music", logo_gen::YTMUSIC_LOGO_KEY),
    ]
    .into_iter()
    .filter(|(key, _, _)| ini.get_bool("Stations", key, local || *key != "LocalFM"))
    .map(|(_, name, logo)| Listing {
        hash: larp::name_hash(name),
        name: name.into(),
        logo: Some(logo),
    })
    .collect()
}

#[test]
fn station_config_preserves_defaults_and_can_disable_either_or_both() {
    let names = |cfg: &str| {
        listings(&Ini::parse(cfg), false)
            .into_iter()
            .map(|s| s.name)
            .collect::<Vec<_>>()
    };
    assert_eq!(names(""), ["Spotify", "YouTube Music"]);
    assert_eq!(listings(&Ini::default(), true).len(), 3);
    assert_eq!(
        listings(&Ini::parse("[Stations]\nLocalFM=false"), true).len(),
        2
    );
    assert_eq!(
        names("[Stations]\nLocalFM=true\nSpotify=false\nYouTubeMusic=false"),
        ["Local FM"]
    );
    assert_eq!(names("[Stations]\nLocalFM=true").len(), 3);
    assert_eq!(names("[Stations]\nSpotify = false"), ["YouTube Music"]);
    assert_eq!(names("[Stations]\nYouTubeMusic = off"), ["Spotify"]);
    assert!(names("[Stations]\nSpotify=0\nYouTubeMusic=false").is_empty());
}

extern "C" fn script_main() {
    STOP.store(false, Ordering::Release);
    let Some(base) = vicehook::game_base() else {
        vicehook::log("game base not available; aborting Radio.asi");
        return;
    };
    if !larp::install(base, Source { fill }) {
        vicehook::log("larp install failed on this game build");
        return;
    }

    let base_dir = MODULE_DIR
        .get()
        .cloned()
        .unwrap_or_else(|| PathBuf::from("."));
    let data_dir = base_dir.join("Radio");
    let logos_dir = data_dir.join("logos");
    let ini = Ini::load(&data_dir.join("Radio.ini"));
    let sync_settings = gta6_common::multiplayer::settings(&base_dir);
    let stations = listings(
        &ini,
        sync_settings.is_some()
            || !gta6_common::music::scan_tracks(&data_dir.join("tracks")).is_empty(),
    );
    if stations.is_empty() {
        vicehook::log("All custom stations disabled in Radio.ini");
        return;
    }
    for station in &stations {
        if let Some(key) = station.logo {
            logo_gen::ensure_logo(&logos_dir, key);
        }
    }

    let spotify_hash = larp::name_hash("Spotify");
    let ytmusic_hash = larp::name_hash("YouTube Music");
    let local_hash = larp::name_hash("Local FM");
    let volume_db = ini.get_f32("Radio", "VolumeDb", 0.0);
    let volume_db = if volume_db.is_finite() {
        volume_db.clamp(-80., 12.)
    } else {
        0.
    };
    let Some(host) = start_host(&data_dir) else {
        vicehook::log("cannot start RadioHost.exe");
        vicehook::notify(i18n::msg_capture_failed(natives::is_russian_language()));
        return;
    };
    *HOST.lock().unwrap() = Some(host);

    let multiplayer = sync_settings
        .is_some_and(|cfg| cfg.get("ReVIvedMP", "Peers").is_some_and(|v| !v.is_empty()));
    let seats =
        multiplayer && gta6_common::vicehook::native_exists(natives::hash::GET_PED_IN_VEHICLE_SEAT);
    let mut radio = Radio::default();
    vicehook::log(&format!(
        "Radio.asi initialized ({} custom stations, music sync requested={multiplayer}, seat lookup={seats})",
        stations.len()
    ));
    radio.show(stations, volume_db);

    let mut active_service: Option<Service> = None;
    let mut clock = gta6_common::audio::GameClock::default();
    let mut hold = StationHold::default();
    let mut seated = false;
    let mut last_vehicle: Handle = Handle::default();
    let mut last_track = String::new();
    let mut last_check = std::time::Instant::now();
    let mut selected_at = None;
    let mut reported = false;

    let hash_to_service = |h: u32| -> Option<Service> {
        if h == spotify_hash {
            Some(Service::Spotify)
        } else if h == local_hash {
            Some(Service::Local)
        } else if h == ytmusic_hash {
            Some(Service::YouTubeMusic)
        } else {
            None
        }
    };
    let service_to_hash = |s: Service| -> u32 {
        match s {
            Service::Local => local_hash,
            Service::Spotify => spotify_hash,
            Service::YouTubeMusic => ytmusic_hash,
        }
    };

    while !STOP.load(Ordering::SeqCst) {
        if !radio.settled() {
            radio.settle();
        }
        if radio.show_next_logo(&logos_dir) {
            vicehook::log("custom station logo loaded into game texture pool");
        }

        // Keep the station through temporary loss of the ped or audio bus. GTA mixes the deck.
        let ped = natives::player_ped_id();
        let in_world = !natives::is_loading() && natives::does_entity_exist(ped);
        let playing = clock.radio(in_world) && !natives::is_cutscene_playing();
        let in_vehicle = playing && natives::is_ped_in_any_vehicle(ped);
        let changing_seat = playing && in_vehicle != seated;
        let observed = if !playing {
            active_service
        } else if in_vehicle {
            let veh = natives::get_vehicle_ped_is_using(ped);
            if veh.valid() {
                if !seated || last_vehicle != veh {
                    larp::enter_vehicle();
                }
                seated = true;
                last_vehicle = veh;
                if natives::get_is_vehicle_engine_running(veh) {
                    radio
                        .tuned()
                        .filter(|&hash| radio.attached(hash))
                        .and_then(hash_to_service)
                } else {
                    None
                }
            } else {
                active_service
            }
        } else if natives::does_entity_exist(last_vehicle)
            && natives::get_is_vehicle_engine_running(last_vehicle)
        {
            active_service
        } else {
            None
        };

        if playing && !in_vehicle {
            seated = false;
        }
        let desired = hold.resolve(active_service, observed, changing_seat, Instant::now());
        let listener = if multiplayer && playing && desired.is_none() {
            bridge::pose(natives::get_entity_coords(ped), false)
        } else {
            0
        };
        let vehicle = if seats
            && playing
            && desired.is_some()
            && natives::does_entity_exist(last_vehicle)
            && natives::get_is_vehicle_engine_running(last_vehicle)
        {
            let driver = natives::get_ped_in_vehicle_seat(last_vehicle, -1);
            if driver.valid() && in_vehicle {
                bridge::pose(natives::get_entity_coords(last_vehicle), driver == ped)
            } else {
                0
            }
        } else {
            0
        };
        let changed = active_service != desired;
        let ru = changed && natives::is_russian_language();
        let (message, dead) = {
            let mut guard = HOST.lock().unwrap();
            let Some(host) = guard.as_mut() else { break };
            host.map.vehicle.store(vehicle, Ordering::Release);
            host.map.listener.store(listener, Ordering::Release);
            if multiplayer {
                host.map
                    .updated
                    .store(gta6_common::multiplayer::utc_ms(), Ordering::Release);
            }
            if changed {
                vicehook::log(&format!(
                    "station selection {:?} -> {:?} (in vehicle={in_vehicle})",
                    active_service, desired
                ));
                active_service = desired;
                last_track.clear();
                host.hash = desired.map(service_to_hash).unwrap_or(0);
                host.cursor = 0;
                host.ramp = Ramp::default();
                host.refills = 0;
                host.has_signal = false;
                selected_at = desired.map(|_| std::time::Instant::now());
                reported = false;
                host.cmd = (host.cmd & !7).wrapping_add(8)
                    | desired.map_or(0, |s| s as u32 + 1)
                    | ((ru as u32) << 2);
                host.map.request.store(host.cmd, Ordering::Release);
            }
            if let Some(start) = selected_at {
                if host.has_signal && host.refills > 2 {
                    vicehook::log(&format!(
                        "station {:08x}: PCM reached the game deck",
                        host.hash
                    ));
                    selected_at = None;
                } else if !reported && start.elapsed().as_secs() >= 5 {
                    vicehook::log(&format!(
                        "station {:08x}: waiting for PCM (capture={}, session={}, produced={}, read={}, refills={})",
                        host.hash,
                        host.map.ready.load(Ordering::Acquire) == host.cmd,
                        host.map.enabled.load(Ordering::Acquire) == host.cmd,
                        host.map.produced(host.cmd),
                        host.cursor,
                        host.refills
                    ));
                    reported = true;
                }
            }
            let dead = last_check.elapsed().as_secs() >= 1 && {
                last_check = std::time::Instant::now();
                host.child.try_wait().ok().flatten().is_some()
            };
            (host.map.receive(host.cmd), dead)
        };
        if dead {
            vicehook::notify(i18n::msg_capture_failed(natives::is_russian_language()));
            break;
        }
        if let Some(msg) = message {
            if let Some((title, artist)) = msg.split_once('\n') {
                if last_track != msg
                    && let Some(svc) = active_service
                {
                    radio.show_song(service_to_hash(svc), title, artist);
                    last_track = msg;
                }
            } else {
                vicehook::notify(&msg);
            }
        }
        vicehook::wait(50);
    }
    radio.leave();
}
