use crate::usb;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

pub struct Feedback {
    pub strength: f32,
    pub usb: AtomicBool,
    clock: Instant,
    until: AtomicU64,
}

pub struct Packet {
    pub rate: u32,
    pub due: Instant,
    pub pcm: Vec<i16>,
}

impl Feedback {
    pub fn new(strength: f32) -> Self {
        Self {
            strength,
            usb: AtomicBool::new(false),
            clock: Instant::now(),
            until: AtomicU64::new(0),
        }
    }

    // The game can suspend its script fiber in a menu while WASAPI is still running.
    pub fn tick(&self, inside: bool) {
        let until = if inside && self.strength > 0. {
            self.clock.elapsed().as_millis() as u64 + 180
        } else {
            0
        };
        self.until.store(until, Ordering::Release);
    }

    pub fn active(&self) -> bool {
        self.until.load(Ordering::Acquire) > self.clock.elapsed().as_millis() as u64
    }

    pub fn run(&self, rx: Receiver<Packet>) {
        if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
            return;
        }
        self.render(rx);
        self.usb.store(false, Ordering::Release);
        unsafe { CoUninitialize() }
    }

    fn render(&self, rx: Receiver<Packet>) {
        let mut next_probe = Instant::now();
        let mut output = None;
        let mut bass = Bass::default();
        loop {
            let packet = match rx.recv_timeout(Duration::from_millis(60)) {
                Ok(p) => Some(p),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            if !self.active() {
                if output.take().is_some() {
                    self.usb.store(false, Ordering::Release);
                    next_probe = Instant::now();
                }
                continue;
            }
            if output.is_none() && Instant::now() >= next_probe {
                next_probe = Instant::now() + Duration::from_secs(3);
                output = usb::open();
                self.usb.store(output.is_some(), Ordering::Release);
                bass = Bass::default();
            }
            let (Some(dev), Some(p)) = (&output, packet) else {
                continue;
            };
            if p.due.elapsed() > Duration::from_millis(45) {
                continue;
            }
            // Keep a short queue on the pad while following the main output's actual padding.
            let lead = p.due.saturating_duration_since(Instant::now());
            std::thread::sleep(lead.saturating_sub(Duration::from_millis(20)));
            if !self.active() || crate::STOP.load(Ordering::Acquire) {
                continue;
            }
            bass.convert(&p.pcm, p.rate, self.strength);
            if bass
                .frames
                .chunks(480)
                .any(|chunk| dev.write(chunk).is_err())
            {
                output = None;
                self.usb.store(false, Ordering::Release);
                next_probe = Instant::now() + Duration::from_secs(3);
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct Bass {
    low: [[f32; 3]; 2],
    phase: u32,
    rate: u32,
    frames: Vec<[f32; 2]>,
}

impl Bass {
    #[cfg(test)]
    pub fn peak(&mut self, pcm: &[i16], rate: u32) -> f32 {
        self.convert(pcm, rate, 0.65);
        self.frames
            .iter()
            .flatten()
            .map(|x| x.abs())
            .fold(0., f32::max)
    }

    fn convert(&mut self, pcm: &[i16], rate: u32, strength: f32) {
        if self.rate != rate {
            self.rate = rate;
            self.phase = 0;
            self.low = [[0.; 3]; 2];
        }
        let pole = |hz: f32| 1. - (-std::f32::consts::TAU * hz / rate as f32).exp();
        let (high_pass, low_pass) = (pole(26.), pole(150.));
        self.frames.clear();
        for pair in pcm.chunks_exact(2) {
            let mut frame = [0.; 2];
            for ch in 0..2 {
                let s = f32::from(pair[ch]) / 32768.;
                let [dc, a, b] = &mut self.low[ch];
                *dc += high_pass * (s - *dc);
                *a += low_pass * (s - *dc - *a);
                *b += low_pass * (*a - *b);
                frame[ch] = (*b * 2.2 * strength).clamp(-0.42, 0.42);
            }
            // The signal is already band-limited well below the lowest input Nyquist.
            self.phase += 48_000;
            while self.phase >= rate {
                self.phase -= rate;
                self.frames.push(frame);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn follows_bass_and_rejects_treble_at_track_rates() {
        for rate in [44_100, 48_000, 96_000] {
            for (hz, strength) in [(60., 0.7), (3200., 0.7), (60., 0.)] {
                let mut bass = Bass::default();
                let pcm: Vec<_> = (0..rate)
                    .flat_map(|i| {
                        let phase = std::f32::consts::TAU * hz * i as f32 / rate as f32;
                        [(phase.sin() * 5500.) as i16, 0]
                    })
                    .collect();
                let mut peak = 0f32;
                let mut size = 0;
                for part in pcm.chunks(586) {
                    bass.convert(part, rate, strength);
                    for &[l, r] in &bass.frames {
                        if size > 4800 {
                            peak = peak.max(l.abs());
                        }
                        assert_eq!(r, 0.);
                        size += 1;
                    }
                }
                assert_eq!(size, 48_000);
                if strength == 0. || hz > 150. {
                    assert!(peak < 0.002);
                } else {
                    assert!((0.16..0.3).contains(&peak));
                }
            }
        }
    }

    #[test]
    fn feedback_requires_fresh_game_ticks() {
        let mut f = Feedback::new(0.7);
        assert!(!f.active());
        f.tick(true);
        assert!(f.active());
        f.clock -= Duration::from_millis(250);
        assert!(!f.active());
        f.tick(true);
        f.tick(false);
        assert!(!f.active());
    }
}
