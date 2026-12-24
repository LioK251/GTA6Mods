#![allow(non_snake_case)] // Preserve the ASI library name on Windows.

mod ipc;
mod regions;

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use gta6_common::{natives, vicehook};

use crate::ipc::DiscordIpc;
use crate::regions::RegionIndex;

static STOP: AtomicBool = AtomicBool::new(false);
// ViceHook can destroy the script fiber without dropping its stack.
static IPC: Mutex<Option<DiscordIpc>> = Mutex::new(None);

const DLL_PROCESS_ATTACH: u32 = 1;
const DLL_PROCESS_DETACH: u32 = 0;

#[unsafe(no_mangle)]
pub extern "system" fn DllMain(module: usize, reason: u32, _reserved: *mut c_void) -> i32 {
    match reason {
        DLL_PROCESS_ATTACH => {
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

extern "C" fn on_unload() {
    STOP.store(true, Ordering::SeqCst);
    if let Ok(mut ipc) = IPC.lock() {
        ipc.take();
    }
}

fn location(regions: &RegionIndex) -> Option<&str> {
    if natives::is_loading() || !natives::is_screen_faded_in() {
        return None;
    }
    let ped = natives::player_ped_id();
    if !natives::does_entity_exist(ped) {
        return None;
    }
    let pos = natives::get_entity_coords(ped);
    regions.location(pos.x, pos.y)
}

extern "C" fn script_main() {
    static REGIONS: OnceLock<RegionIndex> = OnceLock::new();
    STOP.store(false, Ordering::Release);
    vicehook::log("DiscordPresence", "DiscordPresence.asi initialized");
    let regions = REGIONS.get_or_init(RegionIndex::load);
    let mut status = "In Leonida";
    let mut retry = Instant::now();
    let mut offline = false;

    while !STOP.load(Ordering::Acquire) {
        if let Some(place) = location(regions) {
            status = place;
        }
        if let Ok(mut ipc) = IPC.lock() {
            if ipc.is_none() && Instant::now() >= retry {
                *ipc = DiscordIpc::connect();
                if ipc.is_none() && !offline {
                    vicehook::log(
                        "DiscordPresence",
                        "Discord desktop IPC unavailable, retrying",
                    );
                }
                offline = ipc.is_none();
                retry = Instant::now() + Duration::from_secs(5);
            }
            if let Some(client) = ipc.as_mut()
                && let Err(e) = client.update(status)
            {
                vicehook::log("DiscordPresence", &format!("IPC error, retrying ({e})"));
                ipc.take();
                retry = Instant::now() + Duration::from_secs(5);
            }
        }
        vicehook::wait(1000);
    }
}
