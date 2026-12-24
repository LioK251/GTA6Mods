use std::ffi::{CString, c_char, c_void};
use std::path::PathBuf;
use std::sync::OnceLock;

struct Api {
    script_register: unsafe extern "C" fn(usize, extern "C" fn()),
    script_unregister: unsafe extern "C" fn(usize),
    unload_register: Option<unsafe extern "C" fn(usize, extern "C" fn())>,
    script_wait: unsafe extern "C" fn(u32),
    get_game_base: Option<unsafe extern "C" fn() -> *mut c_void>,
    log_line: unsafe extern "C" fn(*const c_char),
    show_notification: Option<unsafe extern "C" fn(*const c_char)>,
    text_label_set: Option<unsafe extern "C" fn(u32, *const c_char) -> i32>,
    text_label_clear: Option<unsafe extern "C" fn(u32)>,
    native_init: Option<unsafe extern "C" fn(u64)>,
    native_push: Option<unsafe extern "C" fn(u64)>,
    native_call: Option<unsafe extern "C" fn() -> *const u64>,
    native_exists: Option<unsafe extern "C" fn(u64) -> i32>,
    input_owner_top: Option<unsafe extern "C" fn(*mut c_char, i32) -> i32>,
    radio_station_now: Option<unsafe extern "C" fn() -> u32>,
}

static API: OnceLock<Option<Api>> = OnceLock::new();

pub fn register(module: usize, main: extern "C" fn()) -> bool {
    let Some(api) = api() else {
        return false;
    };
    unsafe { (api.script_register)(module, main) };
    true
}

pub fn unregister(module: usize) {
    let Some(api) = api() else {
        return;
    };
    unsafe { (api.script_unregister)(module) };
}

pub fn on_unload(module: usize, handler: extern "C" fn()) -> bool {
    let Some(reg) = api().and_then(|a| a.unload_register) else {
        return false;
    };
    unsafe { reg(module, handler) };
    true
}

pub fn wait(ms: u32) {
    let Some(api) = api() else {
        std::thread::sleep(std::time::Duration::from_millis(u64::from(ms)));
        return;
    };
    unsafe { (api.script_wait)(ms) };
}

pub fn game_base() -> Option<u64> {
    let base = unsafe { api()?.get_game_base?() } as u64;
    (base != 0).then_some(base)
}

pub fn notify(text: &str) {
    let (Some(show), Some(text)) = (api().and_then(|a| a.show_notification), c_text(text)) else {
        return;
    };
    unsafe { show(text.as_ptr()) };
}

pub fn text_label_set(hash: u32, text: &str) -> bool {
    let (Some(set), Some(text)) = (api().and_then(|a| a.text_label_set), c_text(text)) else {
        return false;
    };
    unsafe { set(hash, text.as_ptr()) != 0 }
}

pub fn text_label_clear(hash: u32) {
    if let Some(clear) = api().and_then(|a| a.text_label_clear) {
        unsafe { clear(hash) };
    }
}

pub fn has_text_labels() -> bool {
    api().is_some_and(|a| a.text_label_set.is_some())
}

pub fn native_exists(id: u64) -> bool {
    api()
        .and_then(|a| a.native_exists)
        .is_some_and(|check| unsafe { check(id) != 0 })
}

pub fn menu_has_input() -> bool {
    let mut name = [0; 101];
    api()
        .and_then(|a| a.input_owner_top)
        .is_some_and(|top| unsafe { top(name.as_mut_ptr(), name.len() as i32) > 0 })
}

pub fn radio_station_now() -> Option<u32> {
    Some(unsafe { api()?.radio_station_now?() })
}

pub fn native(id: u64, cells: &[u64]) -> [u64; 2] {
    let Some((init, push, call)) =
        api().and_then(|a| Some((a.native_init?, a.native_push?, a.native_call?)))
    else {
        return [0; 2];
    };
    unsafe {
        init(id);
        for &cell in cells {
            push(cell);
        }
        let result = call();
        if result.is_null() {
            [0; 2]
        } else {
            [*result, *result.add(1)]
        }
    }
}

pub fn log(prefix: &str, text: &str) {
    let Some(api) = api() else {
        return;
    };
    if let Some(msg) = c_text(&format!("{prefix}: {text}")) {
        unsafe { (api.log_line)(msg.as_ptr()) };
    }
}

pub fn module_dir(module: usize) -> Option<PathBuf> {
    let mut buf = vec![0u16; 32768];
    let len = unsafe { GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if len == 0 || len >= buf.len() {
        return None;
    }
    let path = PathBuf::from(String::from_utf16_lossy(&buf[..len]));
    path.parent().map(PathBuf::from)
}

fn api() -> Option<&'static Api> {
    API.get_or_init(resolve).as_ref()
}

fn resolve() -> Option<Api> {
    let name: Vec<u16> = "ViceHook.dll\0".encode_utf16().collect();
    let module = unsafe { GetModuleHandleW(name.as_ptr()) };
    if module.is_null() {
        return None;
    }
    let find = |symbol: &str| -> Option<*mut c_void> {
        let symbol = CString::new(symbol).ok()?;
        let address = unsafe { GetProcAddress(module, symbol.as_ptr()) };
        (!address.is_null()).then_some(address)
    };
    unsafe {
        Some(Api {
            script_register: cast(find("scriptRegister")?),
            script_unregister: cast(find("scriptUnregister")?),
            unload_register: find("unloadHandlerRegister").map(|a| cast(a)),
            script_wait: cast(find("scriptWait")?),
            get_game_base: find("getGameBase").map(|a| cast(a)),
            log_line: cast(find("logLine")?),
            show_notification: find("showNotification").map(|a| cast(a)),
            text_label_set: find("textLabelSet").map(|a| cast(a)),
            text_label_clear: find("textLabelClear").map(|a| cast(a)),
            native_init: find("nativeInit").map(|a| cast(a)),
            native_push: find("nativePush64").map(|a| cast(a)),
            native_call: find("nativeCall").map(|a| cast(a)),
            native_exists: find("nativeExists").map(|a| cast(a)),
            input_owner_top: find("inputOwnerTop").map(|a| cast(a)),
            radio_station_now: find("radioStationNow").map(|a| cast(a)),
        })
    }
}

unsafe fn cast<F: Copy>(address: *mut c_void) -> F {
    unsafe { std::mem::transmute_copy(&address) }
}

fn c_text(text: &str) -> Option<CString> {
    CString::new(text.replace('\0', " ")).ok()
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
    fn GetModuleFileNameW(module: usize, buf: *mut u16, size: u32) -> u32;
}
