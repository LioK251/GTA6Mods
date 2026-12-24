use gta6_common::audio::{
    COUNT, LIST, MANAGER, STATION_DECK_COUNT, STATION_DECKS, STATION_SETTINGS,
};
use std::path::Path;

use super::memory::{game, image, read, read_all, write, write_all};
use super::{Signature, block, info, sound, text};
use crate::{logo, vicehook};

#[derive(Debug, Clone, PartialEq)]
pub struct Listing {
    pub hash: u32,
    pub name: String,
    pub logo: Option<u64>,
}

#[derive(Default)]
pub struct Radio {
    listings: Vec<Listing>,
    stations: Vec<u64>,
    volume: f32,
    settled: bool,
    tried: Vec<u64>,
}

type Settings = [u32; 16];
type Construct = extern "system" fn(u64, u64) -> u64;
type Single = extern "system" fn(u64);
type RequestInit = extern "system" fn(*mut DeckRequest) -> u64;
type DeckSetup = extern "system" fn(u64, u64, *mut DeckRequest) -> u8;
type Records = extern "system" fn(u32) -> u64;
type RecordFind = extern "system" fn(u64, u32, u32) -> u64;
type RecordHash = extern "system" fn(u32) -> u32;
type DeckStart = extern "system" fn(u64, f64);

#[repr(C, align(16))]
struct DeckRequest([u64; 40]);

pub const CHANGED: u64 = 0x978;

const WHEEL: u64 = 0x964;
const CURRENT: u64 = 0xF60;
const STATIONS_MAX: usize = 255;

const STATION_CONSTRUCT: u64 = 0x0198_4410;
const STATION_INIT: u64 = 0x0242_ECB0;
const STATION_TIMER: u64 = 0x8;
const STATION_HAS_NO_MUSIC: u64 = 0x651;
const NO_TIMER: u16 = u16::MAX;

const SETTINGS_NAME: usize = 2;
const SETTINGS_ORDER: usize = 3;
const SETTINGS_SPEECH: usize = 14;
const SETTINGS_TRACKS: usize = 15;
const NOT_LISTED: u32 = 0xc00;
const OFF_WHEEL: u32 = 0x400;
const NOT_FOUND: u32 = 0x3000;
const HIDDEN: u32 = 0x1000;
const ORDER_STEP: u32 = 1000;

const DECK_CONSTRUCT: u64 = 0x0117_43C0;
const DECK_SETUP: u64 = 0x011B_0A90;
const DECK_START_AT: u64 = 0x011B_0AE0;
const DECK_REQUEST_INIT: u64 = 0x009B_2EC0;
const DECK_TITLE_COUNT: u64 = 0xb8;
pub const DECK_TITLES: u64 = 0xc0;
const TITLE_ID: u64 = 0x4;
const DECK_START: u64 = 0x80;
const DECK_LENGTH: u64 = 0x350;
const ENDLESS: f64 = 1_000_000.0;
const REQUEST_CATEGORY: usize = 2;
const REQUEST_TRACK: usize = 3;

const RECORDS: u64 = 0x04DD_B100;
const RECORD_FIND: u64 = 0x04E7_E0F0;
const RECORD_HASH: u64 = 0x04E6_6270;
const SOUND_RECORDS: u32 = 1;
const RADIO_RECORDS: u32 = 2;
const CATEGORY_RECORD: u32 = 0x1c;
const SONG_CATEGORY: u32 = 0x2BE4_2A81;
const CHUNKS: u64 = 0x58;
const CHUNK_COUNT: u64 = 0x1c;
const CHUNK_NAMES: u64 = 0x28;
const CHUNK_NAMES_MAX: usize = 0x8_0000;
const SOUND_REFERENCE: u32 = 0x0018_0000;
const TRACK_HEADER: [u8; 8] = [0x0f, 0xaa, 0xaa, 0xaa, 0xaa, 0, 0, 0];

pub const KNOWN: [Signature; 9] = [
    (
        STATION_CONSTRUCT,
        [0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xec],
    ),
    (
        STATION_INIT,
        [0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57],
    ),
    (
        DECK_CONSTRUCT,
        [0x56, 0x57, 0x48, 0x83, 0xec, 0x28, 0x48, 0x89],
    ),
    (DECK_SETUP, [0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x20, 0x48]),
    (
        DECK_START_AT,
        [0x56, 0x48, 0x83, 0xec, 0x30, 0xc5, 0xf9, 0x29],
    ),
    (
        DECK_REQUEST_INIT,
        [0x56, 0x48, 0x83, 0xec, 0x20, 0x48, 0x89, 0xce],
    ),
    (RECORDS, [0x48, 0x63, 0xc1, 0x48, 0x8d, 0x15, 0x96, 0x32]),
    (
        RECORD_FIND,
        [0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x20, 0x45],
    ),
    (
        RECORD_HASH,
        [0x48, 0x83, 0xec, 0x38, 0x48, 0x8d, 0x54, 0x24],
    ),
];

impl Radio {
    pub fn show(&mut self, listings: Vec<Listing>, volume: f32) {
        if self.listings == listings && self.volume == volume {
            return;
        }
        self.stations.clear();
        (self.listings, self.volume, self.settled) = (listings, volume, false);
    }

    pub fn settled(&mut self) -> bool {
        self.settled &= !sound::take_dropped();
        self.settled
    }

    pub fn settle(&mut self) {
        let Some((manager, list)) =
            manager().and_then(|manager| Some((manager, stations(manager)?)))
        else {
            return;
        };
        let (ours, games): (Vec<u64>, Vec<u64>) = list
            .iter()
            .copied()
            .partition(|station| block::number(*station).is_some());
        let timer = block::all().into_iter().find_map(timer_of);
        let shown = |station: &u64| {
            block::hash_of(*station)
                .is_some_and(|hash| self.listings.iter().any(|listing| listing.hash == hash))
        };
        let heard: Vec<u64> = ours
            .into_iter()
            .filter(|station| !shown(station) && in_use(manager, *station))
            .collect();
        let room = STATIONS_MAX
            .saturating_sub(games.len() + heard.len())
            .min(if timer.is_some() { STATIONS_MAX } else { 1 });
        let last = games
            .iter()
            .filter_map(|station| settings_of(*station))
            .map(|settings| settings[SETTINGS_ORDER])
            .max()
            .unwrap_or(0);
        let stations: Vec<u64> = self
            .listings
            .iter()
            .take(room)
            .enumerate()
            .map_while(|(at, listing)| {
                self.station(listing, &games, timer, last + (at as u32 + 1) * ORDER_STEP)
            })
            .collect();
        let stays = |station: &u64| {
            games.contains(station) || heard.contains(station) || stations.contains(station)
        };
        let mut kept: Vec<u64> = list.iter().copied().filter(stays).collect();
        kept.extend(stations.iter().filter(|station| !list.contains(station)));
        let entries: Vec<_> = self
            .listings
            .iter()
            .zip(&stations)
            .filter_map(|(listing, station)| {
                Some((
                    listing.hash,
                    text::name_label(block::number(*station)?),
                    listing.logo,
                ))
            })
            .collect();
        let known: Vec<u32> = block::all()
            .iter()
            .filter(|block| !heard.contains(block))
            .filter_map(|block| block::hash_of(*block))
            .collect();
        let listed = info::set(manager, &known, &entries);
        if kept != list && !replace(manager, &list, &kept) {
            return;
        }
        write(manager + CHANGED, 1u8);
        let waiting = stations
            .iter()
            .filter(|station| !started(**station))
            .count();
        self.settled = heard.is_empty()
            && waiting == 0
            && stations.len()
                == self
                    .listings
                    .len()
                    .min(STATIONS_MAX.saturating_sub(games.len()));
        if self.settled {
            vicehook::log(&format!(
                "{} stations on the radio beside the game's {}, listed {listed}",
                stations.len(),
                games.len()
            ));
        }
        self.stations = stations;
    }

    pub fn tuned(&self) -> Option<u32> {
        // The manager can follow a different emitter. ViceHook reads the player's own radio.
        if let Some(hash) = gta6_common::vicehook::radio_station_now() {
            return self.listings.iter().any(|s| s.hash == hash).then_some(hash);
        }
        let current = read::<u64>(manager()? + CURRENT).filter(|station| *station != 0)?;
        block::number(current)?;
        block::hash_of(current)
    }

    fn address(&self, hash: u32) -> Option<u64> {
        // The two custom blocks survive deck reattachment. Revalidate before use.
        self.listings
            .iter()
            .zip(&self.stations)
            .find(|(item, _)| item.hash == hash)
            .map(|(_, &station)| station)
            .filter(|&station| block::hash_of(station) == Some(hash))
            .or_else(|| station_of(hash))
    }

    pub fn attached(&self, hash: u32) -> bool {
        self.address(hash).is_some_and(sound::attached)
    }

    pub fn show_song(&self, hash: u32, title: &str, artist: &str) -> bool {
        let Some(station) = self.address(hash) else {
            return false;
        };
        let (Some(number), Some(shown)) = (
            block::number(station),
            read(station + block::TITLES + TITLE_ID),
        ) else {
            return false;
        };
        let id = text::next_song_id(number, shown);
        text::show_song(id, title, artist) && write(station + block::TITLES + TITLE_ID, id)
    }

    pub fn show_next_logo(&mut self, folder: &Path) -> bool {
        let tried = &mut self.tried;
        let wanted = self
            .listings
            .iter()
            .filter_map(|listing| listing.logo)
            .find(|key| !tried.contains(key) && logo::has_pool(folder, *key));
        let Some(key) = wanted else {
            return false;
        };
        let loaded = match info::load_logo(key, &logo::pool_name(folder, key)) {
            info::LogoLoad::NotReady => return false,
            loaded => loaded == info::LogoLoad::Loaded,
        };
        tried.push(key);
        self.settled &= !loaded;
        loaded
    }

    pub fn leave(&self) {
        for station in block::all() {
            sound::give_back(station);
        }
        let Some((manager, list)) =
            manager().and_then(|manager| Some((manager, stations(manager)?)))
        else {
            return;
        };
        let stays = |station: &u64| block::number(*station).is_none() || in_use(manager, *station);
        let kept: Vec<u64> = list.iter().copied().filter(stays).collect();
        let gone: Vec<u32> = list
            .iter()
            .filter(|station| !stays(station))
            .filter_map(|station| block::hash_of(*station))
            .collect();
        info::set(manager, &gone, &[]);
        let left = replace(manager, &list, &kept) && write(manager + CHANGED, 1u8);
        vicehook::log(&format!(
            "{} stations taken off the radio {left}",
            gone.len()
        ));
    }

    fn station(
        &self,
        listing: &Listing,
        games: &[u64],
        timer: Option<u16>,
        order: u32,
    ) -> Option<u64> {
        let station = match station_of(listing.hash) {
            Some(station) => refresh(station, listing.hash)?,
            None => build(games, listing.hash, timer)?,
        };
        let placed = write(station + block::SETTINGS + SETTINGS_ORDER as u64 * 4, order);
        sound::set_volume(station, self.volume);
        text::show_name(block::number(station)?, &listing.name);
        placed.then_some(station)
    }
}

pub fn station_of(hash: u32) -> Option<u64> {
    block::all()
        .into_iter()
        .find(|block| block::hash_of(*block) == Some(hash))
}

fn refresh(station: u64, hash: u32) -> Option<u64> {
    let track = track_record(hash)?;
    let kept = read::<u32>(station + STATION_DECK_COUNT)? > 0
        && read(station + block::DECK + DECK_TITLES) == Some(station + block::TITLES);
    let has_deck = write_all(station + block::TRACK, &track) && (kept || add_deck(station));
    (has_deck && sound::take_over(station)).then_some(station)
}

fn build(games: &[u64], hash: u32, timer: Option<u16>) -> Option<u64> {
    let Some(mut settings) = plain_settings(games) else {
        vicehook::log("no plain wheel station to take the settings layout from: no station added");
        return None;
    };
    let Some(track) = track_record(hash) else {
        vicehook::log("the game has no sound for outside audio: no station added");
        return None;
    };
    settings[SETTINGS_NAME] = hash;
    settings[SETTINGS_TRACKS] = 0;
    let station = block::create(sound::BLOCK)?;
    if !write(station + block::SETTINGS, settings) || !write_all(station + block::TRACK, &track) {
        return None;
    }
    let construct: Construct = game(STATION_CONSTRUCT);
    let init: Single = game(STATION_INIT);
    construct(station, station + block::SETTINGS);
    init(station);
    write(station + STATION_HAS_NO_MUSIC, 0u8);
    if let Some(timer) = timer {
        write(station + STATION_TIMER, timer);
    }
    sound::build_ring(station);
    let first_song = text::next_song_id(block::number(station)?, 0);
    if !write_all(station + block::TITLES, &[0, first_song])
        || !add_deck(station)
        || !sound::take_over(station)
    {
        vicehook::log("the game refused the endless track: no station added");
        return None;
    }
    Some(station)
}

fn add_deck(station: u64) -> bool {
    let records: Records = game(RECORDS);
    let find: RecordFind = game(RECORD_FIND);
    let init: RequestInit = game(DECK_REQUEST_INIT);
    let construct: Single = game(DECK_CONSTRUCT);
    let setup: DeckSetup = game(DECK_SETUP);
    let deck = station + block::DECK;
    let mut request = DeckRequest([0; 40]);
    init(&mut request);
    request.0[REQUEST_CATEGORY] = find(records(RADIO_RECORDS), SONG_CATEGORY, CATEGORY_RECORD);
    request.0[REQUEST_TRACK] = station + block::TRACK;
    construct(deck);
    if setup(deck, station, &mut request) == 0 {
        return false;
    }
    write(deck + DECK_LENGTH, ENDLESS)
        && write(deck + DECK_TITLES, station + block::TITLES)
        && write_all(deck + DECK_TITLE_COUNT, &[1u32, 1])
        && write(station + STATION_DECKS, deck)
        && write(station + STATION_DECK_COUNT, 1u32)
}

fn started(station: u64) -> bool {
    let deck = station + block::DECK;
    let is_set = || read::<f64>(deck + DECK_START).is_some_and(|at| at >= 0.0);
    if is_set() || timer_of(station).is_none() {
        return is_set();
    }
    let start: DeckStart = game(DECK_START_AT);
    start(deck, 0.0);
    is_set()
}

fn track_record(hash: u32) -> Option<Vec<u8>> {
    let records: Records = game(RECORDS);
    let hash_of: RecordHash = game(RECORD_HASH);
    let chunk: u64 = read(records(SOUND_RECORDS) + CHUNKS)?;
    let names = read(chunk + CHUNK_NAMES)?;
    let sound = SOUND_REFERENCE
        | sound_index(
            names,
            (read::<u32>(chunk + CHUNK_COUNT)? as usize).min(CHUNK_NAMES_MAX),
        )?;
    if hash_of(sound) != sound::OUTSIDE_AUDIO {
        return None;
    }
    let fields = [hash, sound, u32::MAX];
    Some(
        TRACK_HEADER
            .into_iter()
            .chain(fields.into_iter().flat_map(u32::to_le_bytes))
            .collect(),
    )
}

fn sound_index(names: u64, count: usize) -> Option<u32> {
    static FOUND: std::sync::Mutex<Option<(u64, u32)>> = std::sync::Mutex::new(None);
    let mut found = FOUND.lock().ok()?;
    let known = found.filter(|(table, at)| {
        *table == names
            && read::<u64>(names + u64::from(*at) * 8).map(|name| name as u32)
                == Some(sound::OUTSIDE_AUDIO)
    });
    if known.is_none() {
        let at = read_all::<u64>(names, count)?
            .iter()
            .position(|name| *name as u32 == sound::OUTSIDE_AUDIO)?;
        *found = Some((names, at as u32));
    }
    found.map(|(_, at)| at)
}

fn plain_settings(stations: &[u64]) -> Option<Settings> {
    let current = read::<u64>(manager()? + CURRENT);
    stations
        .iter()
        .skip(1)
        .filter(|station| Some(**station) != current)
        .filter_map(|station| settings_of(*station))
        .filter(|settings| {
            settings[0] & NOT_LISTED != OFF_WHEEL
                && settings[0] & NOT_FOUND != HIDDEN
                && settings[SETTINGS_SPEECH] == 0
        })
        .min_by_key(|settings| settings[SETTINGS_TRACKS])
}

fn replace(manager: u64, old: &[u64], new: &[u64]) -> bool {
    let same = old
        .iter()
        .zip(new)
        .take_while(|(old, new)| old == new)
        .count();
    let shorter = same.min(new.len()) as u32;
    let wheel = read::<u32>(manager + WHEEL).unwrap_or(0);
    let mut tail = new[same..].to_vec();
    tail.resize(tail.len().max(old.len() - same), 0);
    write(manager + WHEEL, wheel.min(shorter))
        && write(manager + COUNT, shorter)
        && write_all(manager + LIST + same as u64 * 8, &tail)
        && write(manager + COUNT, new.len() as u32)
}

fn stations(manager: u64) -> Option<Vec<u64>> {
    let count = read::<u32>(manager + COUNT)? as usize;
    let wheel = read::<u32>(manager + WHEEL)? as usize;
    if !(2..=STATIONS_MAX + 1).contains(&count) || wheel < 2 || wheel > count {
        vicehook::log(&format!(
            "unexpected radio list: {count} stations, {wheel} on the wheel"
        ));
        return None;
    }
    read_all(manager + LIST, count)
}

fn in_use(manager: u64, station: u64) -> bool {
    read(manager + CURRENT) == Some(station) || sound::is_heard(station)
}

fn timer_of(station: u64) -> Option<u16> {
    read(station + STATION_TIMER).filter(|timer| *timer != NO_TIMER)
}

fn settings_of(station: u64) -> Option<Settings> {
    read(read::<u64>(station + STATION_SETTINGS)?)
}

fn manager() -> Option<u64> {
    read(image(MANAGER)).filter(|manager| *manager != 0)
}
