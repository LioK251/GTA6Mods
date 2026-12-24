use gta6_common::joaat32;
use gta6_common::natives::{self, Vec3};

use crate::analyzer::AudioEnergy;
use crate::clubs::ClubDef;

fn pad_pulse(bass: f32, drop: bool, strength: f32) -> Option<(u8, u8)> {
    let power = (bass * 0.78 + if drop { 0.22 } else { 0. }).clamp(0., 1.);
    let level = ((30. + power * 155.) * strength) as u8;
    (level >= 10 && bass > 0.06).then_some(((32. + 58. * power) as u8, level))
}

pub struct ClubEffectsState {
    last_beat_count: u64,
    last_drop_count: u64,
    strobe_decay: f32,
    orbit_angle: f32,
    anchor: Option<Vec3>,
    pub lights_enabled: bool,
    pub bass_shake_enabled: bool,
}

impl ClubEffectsState {
    pub fn new(lights_enabled: bool, bass_shake_enabled: bool) -> Self {
        Self {
            last_beat_count: 0,
            last_drop_count: 0,
            strobe_decay: 0.0,
            orbit_angle: 0.0,
            anchor: None,
            lights_enabled,
            bass_shake_enabled,
        }
    }

    pub fn reset(&mut self) {
        self.strobe_decay = 0.0;
        self.anchor = None;
    }

    /// Runs every frame while the player is inside a club.
    pub fn update_inside_club(
        &mut self,
        club: &ClubDef,
        floor_z: f32,
        energy: AudioEnergy,
        dt: f32,
        pad_strength: f32,
    ) {
        if self.anchor.is_none() {
            self.last_beat_count = energy.beat_count;
            self.last_drop_count = energy.drop_count;
            self.anchor = Some(Vec3::new(club.center.x, club.center.y, floor_z));
        }
        let anchor = self.anchor.unwrap();
        let new_beat = energy.beat_count > self.last_beat_count;
        let new_drop = energy.drop_count > self.last_drop_count;
        self.last_beat_count = energy.beat_count;
        self.last_drop_count = energy.drop_count;

        if energy.rms == 0.0 {
            self.strobe_decay = 0.;
            return;
        }
        // A timed game effect leaves no held motor state or global stop on exit.
        if (new_beat || new_drop)
            && let Some((ms, level)) = pad_pulse(energy.bass, new_drop, pad_strength)
        {
            natives::pulse_pad(ms, level);
        }
        if new_beat {
            self.strobe_decay = 1.0;
        } else {
            self.strobe_decay = (self.strobe_decay - dt * 5.5).max(0.0);
        }

        // Orbit sweeping club lights faster as track energy rises
        self.orbit_angle =
            (self.orbit_angle + dt * (1.2 + energy.rms * 3.8)) % std::f32::consts::TAU;

        // 1. Beat-reactive dynamic club lights & strobes
        if self.lights_enabled {
            let p = club.palette;
            let bass_intensity = 2.0 + energy.bass * 12.0;
            let bass_range = 10.0 + energy.bass * 14.0;

            // Main overhead bass wash
            natives::draw_light_with_range(
                Vec3::new(anchor.x, anchor.y, anchor.z + 3.2),
                p.primary.0,
                p.primary.1,
                p.primary.2,
                bass_range,
                bass_intensity,
            );

            // Sweeping club light A (secondary color)
            let r = 4.2;
            let ax = anchor.x + self.orbit_angle.cos() * r;
            let ay = anchor.y + self.orbit_angle.sin() * r;
            natives::draw_light_with_range(
                Vec3::new(ax, ay, anchor.z + 2.4),
                p.secondary.0,
                p.secondary.1,
                p.secondary.2,
                9.5 + energy.mid * 8.0,
                2.5 + energy.mid * 9.0,
            );

            // Sweeping club light B (accent color, opposite phase)
            let opp = self.orbit_angle + std::f32::consts::PI;
            let bx = anchor.x + opp.cos() * r;
            let by = anchor.y + opp.sin() * r;
            natives::draw_light_with_range(
                Vec3::new(bx, by, anchor.z + 2.4),
                p.accent.0,
                p.accent.1,
                p.accent.2,
                9.5 + energy.high * 8.0,
                2.0 + energy.high * 10.0,
            );

            // Strobe cannon flash on kick/beat hits
            if self.strobe_decay > 0.15 {
                natives::draw_light_with_range(
                    Vec3::new(anchor.x, anchor.y, anchor.z + 4.0),
                    p.strobe.0,
                    p.strobe.1,
                    p.strobe.2,
                    18.0,
                    self.strobe_decay * 14.0,
                );
            }
        }

        // Subtle bass camera thump on heavy drops
        if self.bass_shake_enabled && new_drop && energy.bass > 0.62 {
            let shake_hash = joaat32("JOLT_SHAKE");
            natives::shake_gameplay_cam(shake_hash, 0.04 + energy.bass * 0.04);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pad_pulses_follow_kicks_and_stop_when_muted() {
        assert_eq!(pad_pulse(0., false, 0.7), None);
        assert_eq!(pad_pulse(1., true, 0.), None);
        let kick = pad_pulse(0.43, false, 0.7).unwrap();
        let drop = pad_pulse(0.86, true, 0.7).unwrap();
        assert!(drop.0 > kick.0 && drop.1 > kick.1 && drop.0 <= 90);
    }

    #[test]
    fn entry_ignores_old_beats_and_anchor_does_not_move() {
        let mut effects = ClubEffectsState::new(false, false);
        let club = &crate::clubs::CLUBS[1];
        let mut snap = AudioEnergy {
            beat_count: 9,
            drop_count: 2,
            rms: 0.5,
            ..Default::default()
        };
        effects.update_inside_club(club, 8., snap, 0.016, 0.);
        assert_eq!(effects.strobe_decay, 0.);
        snap.beat_count += 1;
        effects.update_inside_club(club, 9., snap, 0.016, 0.);
        assert_eq!(effects.anchor.unwrap().z, 8.);
        assert_eq!(effects.strobe_decay, 1.);
        effects.reset();
        snap.beat_count += 1;
        effects.update_inside_club(club, 8., snap, 0.016, 0.);
        assert_eq!(effects.strobe_decay, 0.);
    }
}
