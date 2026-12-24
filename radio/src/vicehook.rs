//! Thin shim so `larp` modules can call `crate::vicehook::*`.
pub use gta6_common::vicehook::{
    game_base, has_text_labels, notify, on_unload, register, text_label_clear, text_label_set,
    unregister, wait,
};

pub fn log(text: &str) {
    gta6_common::vicehook::log("Radio", text);
}
