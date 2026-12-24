mod block;
mod hash;
mod info;
mod memory;
mod radio;
mod sound;
mod text;

mod vise;

use std::sync::atomic::{AtomicU32, Ordering};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Threading::*;
use windows::core::PCWSTR;

use crate::vicehook;

type Signature = (u64, [u8; 8]);

static INFLIGHT: AtomicU32 = AtomicU32::new(0);

pub fn install(base: u64, source: Source) -> bool {
    memory::set_base(base);
    let known = radio::KNOWN.iter().chain(&sound::KNOWN);
    if let Some((at, _)) = known
        .clone()
        .find(|(at, code)| !memory::matches(memory::image(*at), code))
    {
        vicehook::log(&format!(
            "the game function at {at:#x} does not match this game build: no station"
        ));
        return false;
    }
    sound::set_source(source);
    true
}

pub fn uninstall() {
    for station in block::all() {
        sound::give_back(station);
    }
    vise::clear_texts();
    if INFLIGHT.load(Ordering::SeqCst) != 0 {
        // Never block ViceHook's unload handler while another deck callback returns.
        unsafe {
            let mut module = HMODULE::default();
            if GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
                PCWSTR(retire as *const () as _),
                &mut module,
            )
            .is_ok()
                && TrySubmitThreadpoolCallback(Some(retire), Some(module.0), None).is_err()
            {
                vicehook::log("cannot defer release; holding module for the active deck");
            }
        }
    }
}

unsafe extern "system" fn retire(instance: PTP_CALLBACK_INSTANCE, module: *mut std::ffi::c_void) {
    unsafe {
        FreeLibraryWhenCallbackReturns(instance, HMODULE(module));
    }
    while INFLIGHT.load(Ordering::SeqCst) != 0 {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

fn called_by_game<R>(run: impl FnOnce() -> R) -> R {
    INFLIGHT.fetch_add(1, Ordering::SeqCst);
    let result = run();
    INFLIGHT.fetch_sub(1, Ordering::SeqCst);
    result
}

pub use hash::name_hash;
pub use radio::{Listing, Radio};
pub use sound::{Source, enter_vehicle};
