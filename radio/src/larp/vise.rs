use std::ffi::{CString, c_char, c_void};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use super::memory::function;
use crate::vicehook;

type GetGameUi = extern "system" fn(*mut c_void, u32) -> i32;
type TextSet = extern "system" fn(u64, u32, *const c_char) -> i32;
type TextClear = extern "system" fn(u64, u32) -> i32;

struct GameUi {
    ctx: u64,
    set: u64,
    clear: u64,
}

const MODULE: &str = "vise_core.dll";
const GET_GAME_UI: &[u8] = b"vise_core_get_gameui_api\0";
const TABLE_SIZE: usize = 632;
const AVAILABLE: usize = 8;
const CTX: usize = 16;
const TEXT_SET: usize = 616;
const TEXT_CLEAR: usize = 624;
const TEXT_MAX: usize = 255;
const OK: i32 = 0;

static SET: Mutex<Vec<u32>> = Mutex::new(Vec::new());
static SAID: AtomicBool = AtomicBool::new(false);
static MISSED: AtomicBool = AtomicBool::new(false);

pub fn set_text(hash: u32, text: &str) -> bool {
    let cleaned = clean(text);

    // Primary path: native ViceHook textLabelSet (works without VISE!)
    if vicehook::has_text_labels() && vicehook::text_label_set(hash, &cleaned) {
        let mut hashes = SET.lock().unwrap_or_else(|p| p.into_inner());
        if !hashes.contains(&hash) {
            hashes.push(hash);
        }
        if !SAID.swap(true, Ordering::SeqCst) {
            vicehook::log("station names and songs go through ViceHook textLabelSet");
        }
        return true;
    }

    // Fallback path: VISE GameUI API if loaded
    let Some(game_ui) = game_ui() else {
        if !MISSED.swap(true, Ordering::SeqCst) {
            vicehook::log("neither ViceHook textLabelSet nor VISE is available for wheel labels");
        }
        return false;
    };
    let Ok(words) = CString::new(cleaned) else {
        return false;
    };
    let set: TextSet = function(game_ui.set);
    if set(game_ui.ctx, hash, words.as_ptr()) != OK {
        return false;
    }
    let mut hashes = SET.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !hashes.contains(&hash) {
        hashes.push(hash);
    }
    if !SAID.swap(true, Ordering::SeqCst) {
        vicehook::log("station names and songs go through VISE");
    }
    true
}

pub fn clear_texts() {
    let hashes = std::mem::take(&mut *SET.lock().unwrap_or_else(|poisoned| poisoned.into_inner()));
    if vicehook::has_text_labels() {
        for hash in &hashes {
            vicehook::text_label_clear(*hash);
        }
    }
    if let Some(game_ui) = game_ui() {
        let clear: TextClear = function(game_ui.clear);
        for hash in hashes {
            clear(game_ui.ctx, hash);
        }
    }
}

fn game_ui() -> Option<GameUi> {
    let name: Vec<u16> = MODULE.encode_utf16().chain([0]).collect();
    let module = unsafe { GetModuleHandleW(name.as_ptr()) };
    if module.is_null() {
        return None;
    }
    let get = unsafe { GetProcAddress(module, GET_GAME_UI.as_ptr().cast()) };
    if get.is_null() {
        return None;
    }
    let get: GetGameUi = unsafe { std::mem::transmute(get) };
    let mut table = [0u8; TABLE_SIZE];
    if get(table.as_mut_ptr().cast(), TABLE_SIZE as u32) == 0 {
        return None;
    }
    let word = |at: usize| u32::from_le_bytes(table[at..at + 4].try_into().unwrap_or_default());
    let pointer = |at: usize| u64::from_le_bytes(table[at..at + 8].try_into().unwrap_or_default());
    if (word(0) as usize) < TABLE_SIZE || word(AVAILABLE) == 0 {
        return None;
    }
    let game_ui = GameUi {
        ctx: pointer(CTX),
        set: pointer(TEXT_SET),
        clear: pointer(TEXT_CLEAR),
    };
    (game_ui.ctx != 0 && game_ui.set != 0 && game_ui.clear != 0).then_some(game_ui)
}

fn clean(text: &str) -> String {
    let words: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let words = &words[..words.floor_char_boundary(TEXT_MAX)];
    if words.is_empty() {
        " ".to_string()
    } else {
        words.to_string()
    }
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_for_vise_are_never_empty_nor_too_long_nor_hold_control_characters() {
        assert_eq!(clean(""), " ");
        assert_eq!(clean("A\tB"), "A B");
        assert_eq!(clean(&"\u{e9}".repeat(200)).len(), 254);
    }
}
