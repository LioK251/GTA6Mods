use gta6_common::audio::{DECK_VOLUME, DECK_VTABLE, MANAGER};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use super::memory::{allocate_code, function, game, image, peek, read, read_all, write, write_all};
use super::{Signature, block, radio};
use crate::vicehook;

#[derive(Clone, Copy)]
pub struct Source {
    pub fill: fn(u32, u32, bool, &mut [i16]) -> usize,
}

type DeckCall = extern "system" fn(u64) -> i32;
type Single = extern "system" fn(u64) -> u64;
type SetupTag = extern "system" fn(u64, u32);
type CategoryFind = extern "system" fn(u32) -> u64;
type SoundCreate = extern "system" fn(u64, u32, u64, u64);
type SoundAttach = extern "system" fn(u64, u64, u32, u32) -> u8;
type SourceFind = extern "system" fn(u16) -> u64;
type RingBuild = extern "system" fn(u64, u64, u32, u8, u32);

#[repr(C, align(32))]
struct Setup([u8; 0x400]);

pub const OUTSIDE_AUDIO: u32 = 0xE32D_8E20;
pub const BLOCK: usize = block::SAMPLES as usize + RING_SIZE as usize;

const OUTSIDE_AUDIO_GAIN: f32 = 10.0;
const CHANNELS: u32 = 2;
const RATE: u32 = 48_000;

const MANAGER_SOUNDS: u64 = 0xb88;
const STATION_ID: u64 = 0x8;
const STATION_BUS: u64 = 0x61c;
const NO_BUS: u32 = u32::MAX;

const DECK_METHODS: usize = 27;
const DECK_DESTROY: usize = 0;
const DECK_PREPARE: usize = 7;
const DECK_UPDATE: usize = 11;
const DECK_CLEAR: usize = 25;
const KEEP_CODE: [u8; 4] = [0x48, 0x89, 0xc8, 0xc3];
const DECK_PLAY_STATE: u64 = 0x94;
const DECK_PLAYING: u32 = 2;
const DECK_BUS: u64 = 0x9c;
const DECK_LOCK: u64 = 0x2d0;
const DECK_CATEGORY: u64 = 0x2f0;
const DECK_TRACK: u64 = 0x2f8;
const DECK_SOUND: u64 = 0x340;
const CATEGORY_NAME: u64 = 0x8;
const TRACK_SOUND: u64 = 0xc;

const SETUP_INIT: u64 = 0x052B_3070;
const SETUP_TAG: u64 = 0x052B_3020;
const SETUP_RELEASE: u64 = 0x04DE_1380;
const SETUP_VOLUME: u64 = 0x14c;
const SETUP_CATEGORY: u64 = 0x2e0;
const SETUP_KIND: u64 = 0x308;
const SETUP_TAGS: u64 = 0x37a;
const SETUP_STATION: u64 = 0x384;
const SETUP_CONTEXT: u64 = 0x391;
const SETUP_SUBMIXES: u64 = 0x394;
const SETUP_FLAGS: u64 = 0x396;
const CONTEXT: u64 = 0x06D8_2750;
const RADIO_KIND: u32 = 2;
const RADIO_FLAG: u8 = 0x20;
const STATION_SUBMIXES: u32 = 0x5b;
const NO_SUBMIX: u8 = u8::MAX;
const CATEGORY_FIND: u64 = 0x0520_AEF0;
const BASE_CATEGORY: u32 = 0x44E2_1C90;

const SOUND_CREATE: u64 = 0x0149_E6E0;
const SOUND_FIND: u64 = 0x04DA_31B0;
const SOUND_ATTACH: u64 = 0x01AD_06B0;
const SOUND_RECORD: u64 = 0x18;
const SOUND_BUCKET: u64 = 0x7e;
const SOUND_CHILDREN: u64 = 0xb4;
const SOUND_SOURCE: u64 = 0x108;
const SOUND_SIZE: u64 = 0x260;
const NO_SOUND: u16 = u16::MAX;
const BUCKETS: u64 = 0x0AB7_3AA0;
const BUCKET_SIZE: u64 = 0x8ad0;
const BUCKET_SOUNDS: u64 = 0x8ab8;
const VOICE_KIND: u8 = 0x11;
const VOICE_SIDE: u64 = 0x1f8;

const SOURCE_FIND: u64 = 0x04DA_95F0;
const SOURCE_RING: u64 = 0x50;
const SOURCE_BLOCK_OFFSET: u64 = 0x7d;

const LOCK: u64 = 0x0000_4B40;
const UNLOCK: u64 = 0x04D9_DAB0;

const RING_CONSTRUCT: u64 = 0x04EE_9870;
const RING_BUILD: u64 = 0x04EE_9AE0;
const RING_CLEAR: u64 = 0x04EE_9B80;
const RING_LOCK: u64 = 0x10;
const RING_WRITE: u64 = 0x44;
const RING_HELD: u64 = 0x48;
const RING_OWNERS: u64 = 0x58;
const RING_SIZE: u32 = 96_000;
const RING_STEP: u32 = 1024;
const FRAME: u32 = 4;
const SAMPLE: usize = 2;

pub const KNOWN: [Signature; 13] = [
    (SETUP_INIT, [0x56, 0x57, 0x48, 0x83, 0xec, 0x28, 0xc5, 0xfa]),
    (SETUP_TAG, [0x48, 0x63, 0x81, 0x6c, 0x03, 0x00, 0x00, 0x48]),
    (
        SETUP_RELEASE,
        [0xe9, 0x0b, 0x00, 0x00, 0x00, 0xcc, 0xcc, 0xcc],
    ),
    (
        CATEGORY_FIND,
        [0x56, 0x31, 0xc0, 0x85, 0xc9, 0x74, 0x4b, 0x8b],
    ),
    (
        SOUND_CREATE,
        [0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xec],
    ),
    (SOUND_FIND, [0x44, 0x0f, 0xb6, 0x41, 0x06, 0x44, 0x89, 0xc2]),
    (
        SOUND_ATTACH,
        [0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xec],
    ),
    (
        SOURCE_FIND,
        [0x66, 0x83, 0xf9, 0xff, 0x74, 0x08, 0x0f, 0xbf],
    ),
    (LOCK, [0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53]),
    (UNLOCK, [0x48, 0x8b, 0x01, 0xff, 0x49, 0x10, 0x75, 0x2a]),
    (
        RING_CONSTRUCT,
        [0x48, 0x89, 0xc8, 0x48, 0xc7, 0x01, 0x00, 0x00],
    ),
    (RING_BUILD, [0x56, 0x57, 0x48, 0x83, 0xec, 0x28, 0x8b, 0x7c]),
    (RING_CLEAR, [0x56, 0x48, 0x83, 0xec, 0x20, 0x80, 0x79, 0x51]),
];

static SOURCE: OnceLock<Source> = OnceLock::new();
static STREAMS: AtomicU32 = AtomicU32::new(0);
static DROPPED: AtomicBool = AtomicBool::new(false);
static KEEP: OnceLock<u64> = OnceLock::new();

pub fn take_dropped() -> bool {
    DROPPED.swap(false, Ordering::SeqCst)
}

pub fn set_source(source: Source) {
    SOURCE.get_or_init(|| source);
}

pub fn take_over(station: u64) -> bool {
    let (Some(mut methods), Some(keep)) = (
        read_all::<u64>(image(DECK_VTABLE), DECK_METHODS),
        do_nothing(),
    ) else {
        return false;
    };
    let deck = station + block::DECK;
    if ![image(DECK_VTABLE), station + block::VTABLE].contains(&read(deck).unwrap_or(0)) {
        return false;
    }
    methods[DECK_DESTROY] = keep;
    methods[DECK_PREPARE] = prepare as *const () as u64;
    methods[DECK_UPDATE] = update as *const () as u64;
    methods[DECK_CLEAR] = clear as *const () as u64;
    write_all(station + block::VTABLE, &methods) && write(deck, station + block::VTABLE)
}

pub fn give_back(station: u64) {
    for method in [DECK_PREPARE, DECK_UPDATE, DECK_CLEAR] {
        if let Some(original) = read::<u64>(image(DECK_VTABLE) + method as u64 * 8) {
            write(station + block::VTABLE + method as u64 * 8, original);
        }
    }
    write(station + block::DECK, image(DECK_VTABLE));
}

static LEVEL: AtomicU32 = AtomicU32::new((-OUTSIDE_AUDIO_GAIN).to_bits());

const ENTRY_MS: u64 = 400;
static ENTRY_END: AtomicU64 = AtomicU64::new(0);

pub fn enter_vehicle() {
    ENTRY_END.store(gta6_common::audio::now_ms() + ENTRY_MS, Ordering::Release);
}

// The deck may already hold half a second of audio when the player returns.
fn entry_db(remaining_ms: u64) -> f32 {
    -30. * (remaining_ms.min(ENTRY_MS) as f32 / ENTRY_MS as f32).powi(2)
}

#[test]
fn buffered_audio_returns_to_configured_volume_without_overshoot() {
    assert_eq!(entry_db(ENTRY_MS), -30.);
    assert_eq!(entry_db(0), 0.);
    for ms in 1..=ENTRY_MS {
        assert!(entry_db(ms) <= entry_db(ms - 1));
    }
}

fn current_db() -> f32 {
    let remaining = ENTRY_END
        .load(Ordering::Acquire)
        .saturating_sub(gta6_common::audio::now_ms());
    (level(gta6_common::audio::live()) + entry_db(remaining)).max(gta6_common::audio::SILENT)
}

fn level(live: bool) -> f32 {
    if live {
        f32::from_bits(LEVEL.load(Ordering::Relaxed))
    } else {
        gta6_common::audio::SILENT
    }
}

pub fn set_volume(station: u64, volume: f32) {
    LEVEL.store((volume - OUTSIDE_AUDIO_GAIN).to_bits(), Ordering::Relaxed);
    write(station + block::DECK + DECK_VOLUME, current_db());
}

pub fn attached(station: u64) -> bool {
    read::<u32>(station + block::STREAM).is_some_and(|id| id != 0)
}

pub fn is_heard(station: u64) -> bool {
    read::<u32>(station + STATION_BUS).is_some_and(|bus| bus != NO_BUS)
        || sound_of(station + block::DECK).is_some()
}

pub fn build_ring(station: u64) {
    let construct: Single = game(RING_CONSTRUCT);
    let build: RingBuild = game(RING_BUILD);
    let ring = station + block::RING;
    construct(ring);
    write(ring + RING_OWNERS, 1u32);
    build(ring, station + block::SAMPLES, RING_SIZE, 1, 1);
}

extern "system" fn prepare(deck: u64) -> i32 {
    call(deck, DECK_PREPARE)
}

extern "system" fn update(deck: u64) -> i32 {
    call(deck, DECK_UPDATE)
}

extern "system" fn clear(deck: u64) -> i32 {
    super::called_by_game(|| {
        vicehook::log("the game dropped the track of a station: it gets a new one");
        DROPPED.store(true, Ordering::SeqCst);
        write(deck - block::DECK + block::STREAM, 0u32);
        write(deck + radio::DECK_TITLES, 0u64);
        let original: DeckCall = function(peek(image(DECK_VTABLE) + DECK_CLEAR as u64 * 8));
        original(deck)
    })
}

fn call(deck: u64, method: usize) -> i32 {
    super::called_by_game(|| {
        let original: DeckCall = function(peek(image(DECK_VTABLE) + method as u64 * 8));
        let station = deck - block::DECK;
        if peek::<u64>(station + block::MARK) != block::MARK_VALUE {
            return original(deck);
        }
        let bus: u32 = peek(station + STATION_BUS);
        if bus == NO_BUS && peek::<u32>(station + block::STREAM) == 0 {
            return original(deck);
        }
        // Mute the already queued half-second too, even if the script fiber stopped ticking.
        let db = current_db();
        if peek::<f32>(deck + DECK_VOLUME) != db {
            write(deck + DECK_VOLUME, db);
        }
        start(deck, station, bus);
        let result = original(deck);
        let Some(sound) = sound_of(deck) else {
            write(station + block::STREAM, 0u32);
            return result;
        };
        if !attached(station) || !set_sides(sound) {
            return result;
        }
        play_whole_blocks(sound, station + block::RING);
        feed(station);
        result
    })
}

fn start(deck: u64, station: u64, bus: u32) {
    if bus >= u32::from(NO_SUBMIX) - STATION_SUBMIXES
        || peek::<u32>(deck + DECK_PLAY_STATE) == DECK_PLAYING
        || sound_of(deck).is_some()
    {
        return;
    }
    let Some(hash) = block::hash_of(station) else {
        return;
    };
    let Some(sound) = create(deck, station, bus) else {
        return;
    };
    let clear: Single = game(RING_CLEAR);
    let attach: SoundAttach = game(SOUND_ATTACH);
    let stream = STREAMS.fetch_add(1, Ordering::Relaxed) + 1;
    clear(station + block::RING);
    // Child voices may only materialise after attachment. call() checks them again before feeding.
    let attached = attach(sound, station + block::RING, CHANNELS, RATE) != 0;
    let sides = attached && set_sides(sound);
    write(
        station + block::STREAM,
        if attached { stream } else { 0u32 },
    );
    if sides {
        feed(station);
    }
    vicehook::log(&format!(
        "sound {stream} for station {hash:08x} attached {attached}, sides set {sides}"
    ));
}

fn create(deck: u64, station: u64, bus: u32) -> Option<u64> {
    let sounds = read::<u64>(image(MANAGER)).filter(|manager| *manager != 0)? + MANAGER_SOUNDS;
    let name: u32 = read(read::<u64>(deck + DECK_TRACK)? + TRACK_SOUND)?;
    let tag: u32 = read(read::<u64>(deck + DECK_CATEGORY)? + CATEGORY_NAME)?;
    let id: u16 = read(station + STATION_ID)?;
    let context: u8 = read(image(CONTEXT))?;
    let level = level(true);
    let init: Single = game(SETUP_INIT);
    let add_tag: SetupTag = game(SETUP_TAG);
    let release: Single = game(SETUP_RELEASE);
    let category: CategoryFind = game(CATEGORY_FIND);
    let create: SoundCreate = game(SOUND_CREATE);
    let mut setup = Setup([0; 0x400]);
    let setup = &raw mut setup as u64;
    locked(deck + DECK_LOCK, || {
        init(setup);
        write(setup + SETUP_VOLUME, level.clamp(-100., 2.));
        write(setup + SETUP_CATEGORY, category(BASE_CATEGORY));
        write(setup + SETUP_KIND, RADIO_KIND);
        write(setup + SETUP_STATION, id);
        write(setup + SETUP_CONTEXT, context);
        write_all(
            setup + SETUP_SUBMIXES,
            &[(bus + STATION_SUBMIXES) as u8, NO_SUBMIX],
        );
        write(
            setup + SETUP_FLAGS,
            read::<u8>(setup + SETUP_FLAGS).unwrap_or(0) | RADIO_FLAG,
        );
        add_tag(setup, tag);
        create(sounds, name, deck + DECK_SOUND, setup);
        release(setup + SETUP_TAGS);
        let sound = sound_of(deck)?;
        write(deck + DECK_BUS, bus);
        Some(sound)
    })
}

fn set_sides(sound: u64) -> bool {
    let Some(sounds) = sounds_beside(sound) else {
        return false;
    };
    let Some(children) = read::<[u16; CHANNELS as usize]>(sound + SOUND_CHILDREN) else {
        return false;
    };
    children.iter().enumerate().all(|(side, child)| {
        let voice = sounds + u64::from(*child) * SOUND_SIZE;
        *child != NO_SOUND
            && read::<u64>(voice + SOUND_RECORD).and_then(read) == Some(VOICE_KIND)
            && (read::<u8>(voice + VOICE_SIDE) == Some(1u8 << side)
                || write(voice + VOICE_SIDE, 1u8 << side))
    })
}

fn sounds_beside(sound: u64) -> Option<u64> {
    let bucket: u8 = read(sound + SOUND_BUCKET)?;
    read(read::<u64>(image(BUCKETS))? + u64::from(bucket) * BUCKET_SIZE + BUCKET_SOUNDS)
}

fn play_whole_blocks(sound: u64, ring: u64) {
    let find: SourceFind = game(SOURCE_FIND);
    let Some(id) = read(sound + SOUND_SOURCE) else {
        return;
    };
    let source = find(id);
    if source == 0 || read(source + SOURCE_RING) != Some(ring) {
        return;
    }
    if read(source + SOURCE_BLOCK_OFFSET).is_some_and(|offset: u8| offset != 0) {
        write(source + SOURCE_BLOCK_OFFSET, 0u8);
    }
}

// GTA can leave a partially primed ring untouched. Always prime the entire ring.
fn refill(at: u32, held: u32) -> Option<u32> {
    let free = RING_SIZE.checked_sub(held)?;
    (free >= RING_STEP && at < RING_SIZE && at.is_multiple_of(FRAME) && held.is_multiple_of(FRAME))
        .then_some(free)
}

#[test]
fn fills_the_stalled_game_ring_and_handles_wraparound() {
    assert_eq!(level(false), -100.);
    assert_eq!(level(true), -10.);
    assert_eq!(refill(0, 0), Some(96_000));
    assert_eq!(refill(15_360, 15_360), Some(80_640));
    assert_eq!(refill(95_232, 94_976), Some(1_024));
    assert_eq!(refill(0, 96_000), None);
    assert_eq!(refill(0, 96_001), None);
    assert_eq!(refill(1, 0), None);
}

fn feed(station: u64) {
    let ring = station + block::RING;
    let (Some(source), Some(hash), Some([at, held])) = (
        SOURCE.get(),
        block::hash_of(station),
        read::<[u32; 2]>(ring + RING_WRITE),
    ) else {
        return;
    };
    let Some(room) = refill(at, held) else { return };
    let stream = peek::<u32>(station + block::STREAM);
    let written = fill_free(
        station + block::SAMPLES,
        at,
        held,
        room,
        |first, samples| (source.fill)(hash, stream, first, samples),
    );
    if written == 0 {
        return;
    }
    locked(ring + RING_LOCK, || {
        let Some(held) = read::<u32>(ring + RING_HELD).filter(|v| *v <= RING_SIZE - written) else {
            return false;
        };
        let held = held + written;
        write_all(ring + RING_WRITE, &[(at + written) % RING_SIZE, held])
    });
}

fn fill_free(
    samples: u64,
    at: u32,
    held: u32,
    room: u32,
    mut fill: impl FnMut(bool, &mut [i16]) -> usize,
) -> u32 {
    let to_end = room.min(RING_SIZE - at);
    let mut written = 0;
    for (from, size) in [(at, to_end), (0, room - to_end)] {
        if size == 0 {
            continue;
        }
        let samples = (samples + u64::from(from)) as *mut i16;
        let out = unsafe { std::slice::from_raw_parts_mut(samples, size as usize / SAMPLE) };
        if held < RING_SIZE / 5 {
            // Recover an empty/stalled deck, then refill only with real packets.
            out.fill(0);
            written += size;
            continue;
        }
        let used = fill(from == at, out);
        if used > out.len() || !used.is_multiple_of(2) {
            return 0;
        }
        written += (used * SAMPLE) as u32;
        if used < out.len() {
            break;
        }
    }
    written
}

#[test]
fn wrapped_partial_refill_publishes_only_stereo_data() {
    let mut ring = vec![99i16; RING_SIZE as usize / SAMPLE];
    let samples = ring.as_mut_ptr() as u64;
    let filled = fill_free(
        samples,
        RING_SIZE - 1024,
        RING_SIZE - 2048,
        2048,
        |first, out| {
            if first {
                out.fill(1);
                out.len()
            } else {
                out[..448].fill(2);
                448
            }
        },
    );
    assert_eq!(filled, 1920);
    assert_eq!(&ring[..448], &[2; 448]);
    assert_eq!(ring[448], 99);
    assert_eq!(ring.last(), Some(&1));
    assert_eq!(fill_free(samples, 0, RING_SIZE - 2048, 2048, |_, _| 0), 0);
    assert_eq!(
        fill_free(samples, 0, 0, RING_SIZE, |_, _| panic!()),
        RING_SIZE
    );
    assert!(ring.iter().all(|&v| v == 0));
}

fn sound_of(deck: u64) -> Option<u64> {
    let find: Single = game(SOUND_FIND);
    Some(find(deck + DECK_SOUND)).filter(|sound| *sound != 0)
}

fn do_nothing() -> Option<u64> {
    let keep = *KEEP.get_or_init(|| {
        allocate_code(KEEP_CODE.len())
            .filter(|at| write_all(*at, &KEEP_CODE))
            .unwrap_or(0)
    });
    (keep != 0).then_some(keep)
}

fn locked<R>(at: u64, run: impl FnOnce() -> R) -> R {
    let lock: Single = game(LOCK);
    let unlock: Single = game(UNLOCK);
    lock(at);
    let result = run();
    unlock(at);
    result
}
