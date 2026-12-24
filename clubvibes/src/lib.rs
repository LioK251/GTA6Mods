#![allow(non_snake_case)] // Preserve the ASI library name on Windows.

mod analyzer;
mod clubs;
mod effects;
mod haptics;
mod player;
mod stock;
mod usb;

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use gta6_common::ini::Ini;
use gta6_common::{natives, vicehook};

use crate::analyzer::SharedEnergy;
use crate::clubs::ClubId;
use crate::effects::ClubEffectsState;
use crate::player::ClubPlayer;

use gta6_common::music::STOP;
static MODULE: OnceLock<usize> = OnceLock::new();
static MODULE_DIR: OnceLock<PathBuf> = OnceLock::new();

const DLL_PROCESS_ATTACH: u32 = 1;
const DLL_PROCESS_DETACH: u32 = 0;

#[unsafe(no_mangle)]
pub extern "system" fn DllMain(module: usize, reason: u32, _reserved: *mut c_void) -> i32 {
    match reason {
        DLL_PROCESS_ATTACH => {
            let _ = MODULE.set(module);
            if let Some(dir) = vicehook::module_dir(module) {
                let _ = MODULE_DIR.set(dir);
            }
            if vicehook::on_unload(module, on_unload) {
                vicehook::register(module, script_main);
            }
        }
        DLL_PROCESS_DETACH => {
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
    stock::update(None);
}

extern "C" fn script_main() {
    while player::RUNNING.load(Ordering::Acquire) {
        vicehook::wait(0);
    }
    STOP.store(false, Ordering::Release);
    let base_dir = MODULE_DIR
        .get()
        .cloned()
        .unwrap_or_else(|| PathBuf::from("."));
    let data_dir = base_dir.join("ClubVibes");
    let tracks_root = data_dir.join("tracks");
    let ini = Ini::load(&data_dir.join("ClubVibes.ini"));

    let volume = ini.get_f32("Clubs", "Volume", 0.78);
    // The original 0.78 setting is the reference level for TargetLufs.
    let master_volume = if volume.is_finite() {
        volume.clamp(0., 1.) / 0.78
    } else {
        1.
    };
    let target = ini.get_f32("Clubs", "TargetLufs", -21.0);
    let target = if target.is_finite() {
        target.clamp(-40., -12.)
    } else {
        -21.
    };
    let lights_enabled = ini.get_bool("Effects", "Lights", true);
    let bass_shake_enabled = ini.get_bool("Effects", "BassShake", true);
    let strength = ini.get_f32("Effects", "Haptics", 0.65);
    let strength = if strength.is_finite() {
        strength.clamp(0., 1.)
    } else {
        0.65
    };
    let pad = strength > 0. && vicehook::native_exists(natives::hash::SET_CONTROL_SHAKE);
    let replace = vicehook::native_exists(natives::hash::TURN_AMBIENT_EMITTER_RADIO_OFF)
        && vicehook::native_exists(natives::hash::TURN_AMBIENT_EMITTER_RADIO_ON);

    let energy = Arc::new(SharedEnergy::new());
    let sync = gta6_common::multiplayer::settings(&base_dir)
        .is_some_and(|ini| ini.get_bool("ReVIvedMP", "Clubs", true));
    let Some(player) = ClubPlayer::spawn(
        energy.clone(),
        target,
        strength,
        sync.then(|| tracks_root.clone()),
    ) else {
        vicehook::log("ClubVibes", "audio worker unavailable");
        return;
    };
    let mut effects = ClubEffectsState::new(lights_enabled, bass_shake_enabled);
    let mut active_club: Option<ClubId> = None;
    let mut last_tick = Instant::now();
    let mut clock = gta6_common::audio::GameClock::default();
    let mut last_usb = None;

    vicehook::log(
        "ClubVibes",
        &format!(
            "initialized (Haptics={strength}, game pulses={pad}, emitter control={replace}, shared playlist={sync})"
        ),
    );

    while !STOP.load(Ordering::SeqCst) {
        let now = Instant::now();
        if now.duration_since(last_tick).as_millis() > 180 {
            effects.reset();
        }
        let dt = now
            .duration_since(last_tick)
            .as_secs_f32()
            .clamp(0.001, 0.1);
        last_tick = now;

        let ped = natives::player_ped_id();
        let in_world = master_volume > 0.
            && natives::does_entity_exist(ped)
            && !natives::is_loading()
            && !natives::is_cutscene_playing();
        let running = clock.update(in_world && natives::is_screen_faded_in());
        if in_world && !running && active_club.is_some() {
            player.feedback.tick(false);
            effects.reset();
            vicehook::wait(16);
            continue;
        }
        if running {
            let pos = natives::get_entity_coords(ped);
            let interior = natives::get_interior_from_entity(ped);

            if let Some((club, inside, dist)) =
                clubs::detect_club(pos, interior, natives::interior_at)
            {
                if active_club != Some(club.id) {
                    active_club = Some(club.id);
                    effects.reset();
                    energy.reset();
                    let folder = tracks_root.join(club.folder);
                    player.set_target(Some((club.id, folder)));
                }

                let (vol, muffle) = if inside {
                    (master_volume, 0.0)
                } else {
                    let t = (1.0 - (dist / club.exterior_hear_radius)).clamp(0.0, 1.0);
                    (master_volume * t * t * 0.48, 0.82)
                };
                // Prime WASAPI in silence until the game accepts the replacement.
                let ready = replace && player.playing(club.id) && vol > 0.;
                let playing = stock::update(ready.then_some(club.id));
                player.set_mix(if playing { vol } else { 0. }, muffle);
                let live = inside && playing;
                player.feedback.tick(live);
                if live {
                    let usb = player.feedback.usb.load(Ordering::Acquire);
                    if strength > 0. && last_usb != Some(usb) {
                        let route = if usb {
                            "DualSense USB (3/4)"
                        } else if pad {
                            "SET_CONTROL_SHAKE"
                        } else {
                            "unavailable"
                        };
                        vicehook::log("ClubVibes", &format!("feedback: {route}"));
                        last_usb = Some(usb);
                    }
                    let snap = energy.snapshot();
                    let gain = if pad && !usb {
                        strength * master_volume.min(1.)
                    } else {
                        0.
                    };
                    effects.update_inside_club(club, pos.z, snap, dt, gain);
                } else {
                    effects.reset();
                    last_usb = None;
                }

                vicehook::wait(16);
                continue;
            }
        }

        if active_club.is_some() {
            active_club = None;
            player.feedback.tick(false);
            stock::update(None);
            last_usb = None;
            effects.reset();
            player.set_mix(0., 1.);
            player.set_target(None);
        }

        vicehook::wait(200);
    }
}
