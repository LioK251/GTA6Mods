use std::sync::{
    LazyLock,
    atomic::{AtomicU64, Ordering},
};
use std::time::Instant;

// Radio layout shared by the custom and club stations.
pub const MANAGER: u64 = 0x0AB5_CDF8;
pub const LIST: u64 = 0x40;
pub const COUNT: u64 = 0x840;
pub const STATION_DECK_COUNT: u64 = 0x14;
pub const STATION_DECKS: u64 = 0x20;
pub const STATION_SETTINGS: u64 = 0x360;
pub const DECK_VTABLE: u64 = 0x061D_A120;
pub const DECK_VOLUME: u64 = 0x210;

pub const SILENT: f32 = -100.;

// Each ASI has its own script clock. Audio callbacks can outlive script updates in menus.
static ORIGIN: LazyLock<Instant> = LazyLock::new(Instant::now);
static LIVE_UNTIL: AtomicU64 = AtomicU64::new(0);

#[derive(Default)]
pub struct GameClock {
    last: Option<(i32, u64)>,
}

impl GameClock {
    fn running(&mut self, tick: i32, now: u64) -> bool {
        let Some((prev, at)) = self.last.replace((tick, now)) else {
            return false;
        };
        // The station wheel advances game time at about 1/10 speed.
        let delta = tick.wrapping_sub(prev);
        delta > 0 && (delta as u64) * 4 >= now.saturating_sub(at)
    }

    // Browsing stations slows the game clock without pausing it.
    fn radio_tick(&mut self, tick: i32, now: u64, in_world: bool) -> bool {
        let moved = self
            .last
            .replace((tick, now))
            .is_some_and(|(prev, _)| tick.wrapping_sub(prev) > 0);
        if !in_world || moved {
            LIVE_UNTIL.store(if in_world { now + 180 } else { 0 }, Ordering::Release);
        }
        in_world && now < LIVE_UNTIL.load(Ordering::Acquire)
    }

    pub fn radio(&mut self, in_world: bool) -> bool {
        self.radio_tick(crate::natives::game_timer(), now_ms(), in_world)
    }

    pub fn update(&mut self, visible: bool) -> bool {
        let now = now_ms();
        let live = self.running(crate::natives::game_timer(), now)
            && visible
            && !crate::vicehook::menu_has_input();
        LIVE_UNTIL.store(if live { now + 180 } else { 0 }, Ordering::Release);
        live
    }
}

pub fn now_ms() -> u64 {
    ORIGIN.elapsed().as_millis() as u64
}

pub fn live() -> bool {
    now_ms() < LIVE_UNTIL.load(Ordering::Acquire)
}

#[test]
fn clock_handles_pause_wheel_resume_and_wrap() {
    let mut clock = GameClock::default();
    assert!(!clock.running(500, 0));
    assert!(clock.running(550, 50));
    assert!(!clock.running(550, 100));
    assert!(!clock.running(555, 150));
    assert!(clock.running(605, 200));
    clock.running(i32::MAX, 250);
    assert!(clock.running(i32::MIN + 49, 300));
    let mut radio = GameClock::default();
    assert!(!radio.radio_tick(500, 0, true));
    assert!(radio.radio_tick(505, 50, true));
    assert!(radio.radio_tick(505, 100, true));
    assert!(!radio.radio_tick(505, 240, true));
    assert!(radio.radio_tick(515, 290, true));
    assert!(!radio.radio_tick(520, 340, false));
    assert!(!live());
}
