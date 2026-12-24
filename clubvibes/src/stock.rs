use crate::clubs::ClubId;
use gta6_common::memory::{matches, read, read_all, write};
use gta6_common::{natives, vicehook};
use std::sync::Mutex;
use std::time::{Duration, Instant};

// Club audio metadata. Speaker groups (type 251), then rooms (type 42)
// linked to the clubs' hidden stations. Never touch the car station RADIO_THE_VAULT.
fn sources(id: ClubId) -> &'static [u32] {
    match id {
        ClubId::Nine1Nine => &[
            // Groups 19–22 and station 0x131E8287.
            0xFF92E79B, 0xFFEC31DD, 0xAA66C921, 0x1CFD49A1, 0xE281E9B9, 0x2ECD7DD4, 0x704B93FF,
            0x071F4C11, 0x33D383C2, 0x7A824209, 0x19F74933, 0x1D4E108F, 0xBBF62743, 0x86C5EA5D,
            0x568409DA, 0x9B4F9370, 0x78B54E3C, 0x4C3F092A, 0x5E7DADA7, 0x211332CF, 0x45DC13F4,
            0xE9043C6F, 0x7BBBBC15, 0x69AF30A1, 0xC5C867E4, 0x67625219, 0xA16D50A6, 0x8A89C893,
            0x170439E4, 0xBC59DE99, 0x6B432BC6, 0x55CC8D41, 0xBFDCE2A9, 0x4F38EB96, 0xCB6D02C5,
            0x52A336B7,
        ],
        ClubId::TheVault => &[
            // Groups 23–25 and stations 0xAE41BFEE / 0x6A423E90.
            0xFFB8483E, 0xD960128A, 0xE848F98F, 0x81294C40, 0x2BF1F6D0, 0xAF33FE9B, 0x664237B5,
            0x47CEA714, 0x0EAEBE70, 0x1D6E01D6, 0x8A2FD545, 0x4CF6829B, 0x031E6FF7, 0x7CCE0583,
            0xCCA93F02, 0xDC8F6FD3, 0x5F649AEE, 0xA1FCD537, 0xE897621F, 0x4B24EFFD, 0x94910650,
            0xE3A2FC46, 0x54BBD486, 0xD94C8C52, 0x4AEBEF97, 0xF37321FF, 0xFB86CEE9, 0xA5C9B2A9,
            0x841803E3, 0xA436DEAF, 0xADC7F1D1, 0x583BC41D, 0xC3DB7DE6, 0xD63206F8, 0x7ED9E6EB,
            0xBFF90D02, 0x90CC8F9F, 0xB1CC2304,
        ],
    }
}

// GTA can keep the club station playing at 0 dB after every emitter accepted OFF.
use gta6_common::audio::{
    COUNT, DECK_VOLUME, DECK_VTABLE, LIST, MANAGER, SILENT, STATION_DECK_COUNT, STATION_DECKS,
    STATION_SETTINGS,
};

fn station_ids(club: ClubId) -> &'static [u32] {
    match club {
        ClubId::Nine1Nine => &[0x131E8287],
        ClubId::TheVault => &[0xAE41BFEE, 0x6A423E90],
    }
}

struct Deck {
    station: u64,
    hash: u32,
    address: u64,
    vtable: u64,
    original: Option<f32>,
}

impl Deck {
    fn apply(&mut self, mute: bool) -> bool {
        let deck = self.address;
        if read::<u64>(deck) != Some(self.vtable)
            || read::<u64>(deck + 0x78).and_then(read) != Some(self.station)
            || read::<u64>(self.station + STATION_SETTINGS).and_then(|p| read(p + 8))
                != Some(self.hash)
        {
            return false;
        }
        let Some(level) = read::<f32>(deck + DECK_VOLUME).filter(|v| (-100.0..=24.).contains(v))
        else {
            return false;
        };
        if mute && level != SILENT {
            self.original = Some(level);
            return write(deck + DECK_VOLUME, SILENT);
        }
        if !mute
            && level == SILENT
            && let Some(saved) = self.original.take()
        {
            return write(deck + DECK_VOLUME, saved);
        }
        true
    }
}

fn decks(id: ClubId) -> Vec<Deck> {
    let mut found = Vec::new();
    let Some(base) = vicehook::game_base() else {
        return found;
    };
    // The deck update adds the track gain at +0x210.
    if !matches(base + 0xB18440, &[0xc5, 0xca, 0x58, 0x8e, 0x10, 0x02, 0, 0]) {
        return found;
    }
    let Some(manager) = read::<u64>(base + MANAGER).filter(|&p| p != 0) else {
        return found;
    };
    let Some(count) = read::<u32>(manager + COUNT).filter(|n| (2..=256).contains(n)) else {
        return found;
    };
    let vtable = base + DECK_VTABLE;
    for station in read_all::<u64>(manager + LIST, count as usize).unwrap_or_default() {
        let Some(hash) = read::<u64>(station + STATION_SETTINGS).and_then(|p| read::<u32>(p + 8))
        else {
            continue;
        };
        if !station_ids(id).contains(&hash) {
            continue;
        }
        let Some(n) = read::<u32>(station + STATION_DECK_COUNT).filter(|&n| n <= 8) else {
            continue;
        };
        for address in read_all::<u64>(station + STATION_DECKS, n as usize).unwrap_or_default() {
            if address != 0 && read::<u64>(address) == Some(vtable) {
                found.push(Deck {
                    station,
                    hash,
                    address,
                    vtable,
                    original: None,
                });
            }
        }
    }
    found
}

// ViceHook ends the script fiber without running its destructors on reload.
static STOCK: Mutex<Stock> = Mutex::new(Stock {
    club: None,
    decks: Vec::new(),
    muted: Vec::new(),
    checked: None,
});

#[derive(Default)]
struct Stock {
    club: Option<ClubId>,
    decks: Vec<Deck>,
    muted: Vec<u32>,
    checked: Option<Instant>,
}

impl Stock {
    fn reconcile(&mut self, mut found: Vec<Deck>) {
        for mut old in self.decks.drain(..) {
            if let Some(same) = found.iter_mut().find(|d| {
                d.station == old.station
                    && d.hash == old.hash
                    && d.address == old.address
                    && d.vtable == old.vtable
            }) {
                same.original = old.original;
            } else {
                old.apply(false);
            }
        }
        self.decks = found;
    }

    fn scan(&mut self, id: ClubId) -> bool {
        let found = decks(id);
        if self.checked.is_none() || found.len() != self.decks.len() {
            vicehook::log("ClubVibes", &format!("{id:?}: {} music decks", found.len()));
        }
        self.reconcile(found);
        !self.decks.is_empty()
    }

    fn restore(&mut self, mut switch: impl FnMut(u32, bool) -> bool) {
        self.reconcile(Vec::new());
        for source in self.muted.drain(..) {
            switch(source, true);
        }
        self.checked = None;
    }

    fn update(
        &mut self,
        playing: Option<ClubId>,
        mut switch: impl FnMut(u32, bool) -> bool,
        scan: impl FnOnce(&mut Self, ClubId) -> bool,
    ) -> bool {
        if playing != self.club {
            self.restore(&mut switch);
            self.club = playing;
        }
        let Some(id) = playing else { return false };
        let retry = if self.muted.is_empty() {
            Duration::from_millis(500)
        } else {
            Duration::from_secs(1)
        };
        if self.checked.is_some_and(|t| t.elapsed() < retry) {
            return !self.muted.is_empty();
        }
        // Even a partial set can change when the other floor streams in.
        if !scan(self, id) {
            self.restore(switch);
            self.checked = Some(Instant::now());
            return false;
        }
        let before = self.muted.len();
        for &source in sources(id) {
            if !self.muted.contains(&source) && switch(source, false) {
                self.muted.push(source);
            }
        }
        if before != self.muted.len() {
            vicehook::log(
                "ClubVibes",
                &format!("{id:?}: muted {} native emitters", self.muted.len()),
            );
        }
        self.checked = Some(Instant::now());
        !self.muted.is_empty()
    }
}

pub fn update(playing: Option<ClubId>) -> bool {
    let Ok(mut stock) = STOCK.try_lock() else {
        return false;
    };
    if !stock.update(playing, natives::set_emitter_radio, Stock::scan) {
        return false;
    }
    stock.decks.retain_mut(|deck| deck.apply(true));
    if stock.decks.is_empty() {
        stock.restore(natives::set_emitter_radio);
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_playing_deck_is_silenced_again_after_a_song_change_and_restored() {
        let mut station = [0u64; 110];
        let hash = station_ids(ClubId::Nine1Nine)[0];
        let settings = [0u32, 0, hash];
        station[0x360 / 8] = settings.as_ptr() as u64;
        let owner = station.as_ptr() as u64;
        let mut data = [0u64; 70];
        data[0] = 123;
        data[0x78 / 8] = &owner as *const u64 as u64;
        let address = data.as_mut_ptr() as u64;
        let mut d = Deck {
            station: owner,
            hash,
            address,
            vtable: 123,
            original: None,
        };
        assert!(d.apply(true));
        assert_eq!(read::<f32>(address + DECK_VOLUME), Some(SILENT));
        assert!(write(address + DECK_VOLUME, -3f32));
        assert!(d.apply(true));
        let mut second = data;
        let second_address = second.as_mut_ptr() as u64;
        assert!(write(second_address + DECK_VOLUME, -6f32));
        let mut stock = Stock::default();
        stock.decks.push(Deck {
            original: d.original,
            ..d
        });
        stock.reconcile(vec![
            Deck {
                original: None,
                ..d
            },
            Deck {
                address: second_address,
                original: None,
                ..d
            },
        ]);
        assert!(stock.decks.iter_mut().all(|deck| deck.apply(true)));
        assert_eq!(read::<f32>(second_address + DECK_VOLUME), Some(SILENT));
        stock.reconcile(vec![Deck {
            original: None,
            ..d
        }]);
        assert_eq!(read::<f32>(second_address + DECK_VOLUME), Some(-6.));
        stock.reconcile(Vec::new());
        assert_eq!(read::<f32>(address + DECK_VOLUME), Some(-3.));
        d.hash = gta6_common::joaat32("radio_the_vault");
        assert!(!d.apply(true));
        assert_eq!(read::<f32>(address + DECK_VOLUME), Some(-3.));
    }

    #[test]
    fn waits_for_a_loaded_emitter_before_enabling_custom_music() {
        let club = Some(ClubId::TheVault);
        let mut stock = Stock::default();
        assert!(!stock.update(club, |_, _| false, |_, _| true));
        assert!(!stock.update(club, |_, _| panic!("retry throttled"), |_, _| panic!()));
        stock.checked = Some(Instant::now() - Duration::from_secs(1));
        assert!(stock.update(club, |_, _| true, |_, _| true));
        assert!(stock.update(club, |_, _| panic!("already muted"), |_, _| panic!()));
        assert!(!stock.update(None, |_, on| on, |_, _| panic!()));
    }

    #[test]
    fn restores_only_accepted_sources_across_clubs_and_exit() {
        let a = ClubId::Nine1Nine;
        let b = ClubId::TheVault;
        let radio = gta6_common::joaat32("radio_the_vault");
        let mut stock = Stock::default();
        let mut changes = vec![];
        for club in [None, Some(a), Some(a), Some(b), None, None] {
            stock.update(
                club,
                |id, on| {
                    assert_ne!(id, radio);
                    if on || id == sources(a)[0] || id == sources(b)[0] {
                        changes.push((id, on));
                        return true;
                    }
                    false
                },
                |_, _| true,
            );
        }
        assert_eq!(
            changes,
            [a, b]
                .map(|id| sources(id)[0])
                .into_iter()
                .flat_map(|id| [(id, false), (id, true)])
                .collect::<Vec<_>>()
        );
    }
}
