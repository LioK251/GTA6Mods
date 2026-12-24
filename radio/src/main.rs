#![windows_subsystem = "windows"]

// The ASI compiles the consumer side of this protocol.
#[allow(dead_code)]
mod bridge;
mod capture;
mod i18n;
mod launcher;
mod session;
mod smtc;
mod worker;

use std::sync::atomic::Ordering::*;

use bridge::{Mapping, STOP};
use gta6_common::ini::Ini;
use windows::Win32::Foundation::{CloseHandle, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let name = args.next().ok_or("missing mapping")?;
    let pid = args.next().ok_or("missing game")?.parse::<u32>()?;
    let map = Mapping::open(&name, false)?;
    let game = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid)? };
    let ini = Ini::load(&std::env::current_exe()?.with_file_name("Radio.ini"));
    // A rapid ViceHook reload can start a second host before restoration finishes.
    let owner = unsafe {
        CreateMutexW(
            None,
            false,
            windows_core::w!("Local\\GTA6ModsRadioSessions"),
        )?
    };
    if !matches!(
        unsafe { WaitForSingleObject(owner, 6000) },
        WAIT_OBJECT_0 | WAIT_ABANDONED
    ) {
        return Err("radio already managed".into());
    }
    if unsafe { WaitForSingleObject(game, 0) } != WAIT_TIMEOUT {
        map.request.store(STOP, Release);
    }
    std::thread::scope(|scope| {
        let t = scope.spawn(|| unsafe {
            if CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() {
                worker::run(&map, &ini);
                CoUninitialize();
            }
        });
        while !t.is_finished()
            && map.request.load(Acquire) != STOP
            && unsafe { WaitForSingleObject(game, 50) } == WAIT_TIMEOUT
        {}
        map.request.store(STOP, Release);
        let _ = t.join();
    });
    unsafe {
        ReleaseMutex(owner)?;
        CloseHandle(owner)?;
        CloseHandle(game)?;
    }
    Ok(())
}
