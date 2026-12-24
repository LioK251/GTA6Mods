use std::sync::OnceLock;

use super::memory::{allocate, read, read_all, write};
use crate::vicehook;

pub const MARK: u64 = 0x7f0;
pub const STREAM: u64 = 0x7f8;
pub const SETTINGS: u64 = 0x800;
pub const TRACK: u64 = 0x900;
pub const TITLES: u64 = 0x940;
pub const VTABLE: u64 = 0xa00;
pub const DECK: u64 = 0xb00;
pub const RING: u64 = 0xf00;
pub const SAMPLES: u64 = 0x1000;
pub const SETTINGS_NAME: u64 = 0x8;

pub const MARK_VALUE: u64 = 0x3031_4f49_4441_5256;
const LIST_VARIABLE: &str = "GTA6_MEDIA_RADIO_BLOCKS";
const LIST_MAX: usize = 1000;
const LIST_SIZE: usize = 0x2000;
const LIST_COUNT: u64 = 0x8;
const LIST_FIRST: u64 = 0x10;

static LIST: OnceLock<Option<u64>> = OnceLock::new();

pub fn all() -> Vec<u64> {
    let Some(list) = list() else {
        return Vec::new();
    };
    let count = read::<u64>(list + LIST_COUNT).unwrap_or(0) as usize;
    read_all(list + LIST_FIRST, count.min(LIST_MAX)).unwrap_or_default()
}

pub fn create(size: usize) -> Option<u64> {
    let (list, count) = (list()?, all().len());
    if count >= LIST_MAX {
        vicehook::log("too many stations were made since the game started: restart the game");
        return None;
    }
    let block = allocate(size)?;
    let made = write(block + MARK, MARK_VALUE)
        && write(list + LIST_FIRST + count as u64 * 8, block)
        && write(list + LIST_COUNT, count as u64 + 1);
    made.then_some(block)
}

pub fn number(block: u64) -> Option<u32> {
    all()
        .iter()
        .position(|known| *known == block)
        .map(|at| at as u32)
}

pub fn hash_of(block: u64) -> Option<u32> {
    read(block + SETTINGS + SETTINGS_NAME)
}

fn list() -> Option<u64> {
    *LIST.get_or_init(|| {
        let known = std::env::var(LIST_VARIABLE)
            .ok()
            .and_then(|address| address.parse::<u64>().ok());
        if let Some(list) = known.filter(|list| read(*list) == Some(MARK_VALUE)) {
            return Some(list);
        }
        let list = allocate(LIST_SIZE)?;
        write(list, MARK_VALUE);
        unsafe { std::env::set_var(LIST_VARIABLE, list.to_string()) };
        Some(list)
    })
}
