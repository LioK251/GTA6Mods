//! Real-time audio band & beat-drop analyzer running on stereo PCM.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

#[derive(Debug, Clone, Copy, Default)]
pub struct AudioEnergy {
    /// Sub-bass + kick energy (20-120 Hz), normalized 0.0..=1.0
    pub bass: f32,
    /// Midrange energy (120-2500 Hz), normalized 0.0..=1.0
    pub mid: f32,
    /// High-frequency snare/hi-hat energy (>2500 Hz), normalized 0.0..=1.0
    pub high: f32,
    /// Overall loudness, normalized 0.0..=1.0
    pub rms: f32,
    /// Monotonically increasing counter incremented on every detected heavy beat/drop
    pub drop_count: u64,
    /// Monotonically increasing counter incremented on every kick/strobe transient
    pub beat_count: u64,
}

pub struct SharedEnergy {
    bass: AtomicU32,
    mid: AtomicU32,
    high: AtomicU32,
    rms: AtomicU32,
    drop_count: AtomicU64,
    beat_count: AtomicU64,
}

impl SharedEnergy {
    pub fn new() -> Self {
        Self {
            bass: AtomicU32::new(0),
            mid: AtomicU32::new(0),
            high: AtomicU32::new(0),
            rms: AtomicU32::new(0),
            drop_count: AtomicU64::new(0),
            beat_count: AtomicU64::new(0),
        }
    }

    pub fn store(&self, bass: f32, mid: f32, high: f32, rms: f32, beat: bool, drop: bool) {
        self.bass
            .store(bass.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        self.mid
            .store(mid.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        self.high
            .store(high.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        self.rms
            .store(rms.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        if beat {
            self.beat_count.fetch_add(1, Ordering::Relaxed);
        }
        if drop {
            self.drop_count.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn snapshot(&self) -> AudioEnergy {
        AudioEnergy {
            bass: f32::from_bits(self.bass.load(Ordering::Relaxed)),
            mid: f32::from_bits(self.mid.load(Ordering::Relaxed)),
            high: f32::from_bits(self.high.load(Ordering::Relaxed)),
            rms: f32::from_bits(self.rms.load(Ordering::Relaxed)),
            drop_count: self.drop_count.load(Ordering::Relaxed),
            beat_count: self.beat_count.load(Ordering::Relaxed),
        }
    }

    pub fn reset(&self) {
        self.bass.store(0, Ordering::Relaxed);
        self.mid.store(0, Ordering::Relaxed);
        self.high.store(0, Ordering::Relaxed);
        self.rms.store(0, Ordering::Relaxed);
    }
}

pub struct BeatAnalyzer {
    lp_bass: f32,
    lp_mid: f32,
    avg_bass: f32,
    window: Vec<f32>,
    samples_since_beat: u32,
    samples_since_drop: u32,
    sample_rate: u32,
}

impl BeatAnalyzer {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            lp_bass: 0.0,
            lp_mid: 0.0,
            avg_bass: 0.05,
            window: Vec::new(),
            samples_since_beat: 0,
            samples_since_drop: 0,
            sample_rate: sample_rate.max(8000),
        }
    }

    /// Processes a chunk of interleaved stereo f32 samples and updates `shared`.
    pub fn analyze_stereo(&mut self, stereo: &[f32], shared: &SharedEnergy) {
        // WASAPI packet sizes vary. Keep the detector's time constants at 20 ms per block.
        let size = (self.sample_rate / 50) as usize * 2;
        let mut input = stereo;
        let mut window = std::mem::take(&mut self.window);
        while !input.is_empty() {
            let n = input.len().min(size - window.len());
            window.extend_from_slice(&input[..n]);
            input = &input[n..];
            if window.len() == size {
                self.analyze_window(&window, shared);
                window.clear();
            }
        }
        self.window = window;
    }

    fn analyze_window(&mut self, stereo: &[f32], shared: &SharedEnergy) {
        // Single-pole IIR filter coefficients for ~130 Hz and ~2400 Hz
        let dt = 1.0 / (self.sample_rate as f32);
        let alpha_bass = dt / (1.0 / (2.0 * std::f32::consts::PI * 130.0) + dt);
        let alpha_mid = dt / (1.0 / (2.0 * std::f32::consts::PI * 2400.0) + dt);

        let frames = stereo.len() / 2;
        let mut bass_sq = 0.0f32;
        let mut mid_sq = 0.0f32;
        let mut high_sq = 0.0f32;
        let mut total_sq = 0.0f32;

        for i in 0..frames {
            let mono = 0.5 * (stereo[i * 2] + stereo[i * 2 + 1]);
            self.lp_bass += alpha_bass * (mono - self.lp_bass);
            self.lp_mid += alpha_mid * (mono - self.lp_mid);
            let bass = self.lp_bass;
            let mid = self.lp_mid - self.lp_bass;
            let high = mono - self.lp_mid;

            bass_sq += bass * bass;
            mid_sq += mid * mid;
            high_sq += high * high;
            total_sq += mono * mono;
        }

        let inv = 1.0 / (frames as f32);
        let bass_rms = (bass_sq * inv).sqrt();
        let mid_rms = (mid_sq * inv).sqrt();
        let high_rms = (high_sq * inv).sqrt();
        let total_rms = (total_sq * inv).sqrt();

        // Adaptive rolling averages
        self.avg_bass = self.avg_bass * 0.96 + bass_rms * 0.04;

        self.samples_since_beat = self.samples_since_beat.saturating_add(frames as u32);
        self.samples_since_drop = self.samples_since_drop.saturating_add(frames as u32);

        let min_beat_gap = self.sample_rate / 5; // max ~5 beats/sec (300 BPM cap)
        let min_drop_gap = self.sample_rate * 2;

        let beat = self.samples_since_beat >= min_beat_gap
            && bass_rms > 0.085
            && bass_rms > self.avg_bass * 1.22;
        if beat {
            self.samples_since_beat = 0;
        }

        let drop = self.samples_since_drop >= min_drop_gap
            && bass_rms > 0.24
            && bass_rms > self.avg_bass * 1.48;
        if drop {
            self.samples_since_drop = 0;
        }

        // Normalize for visual scaling (rage/trap tracks hit hard!)
        let bass_norm = (bass_rms * 2.6).clamp(0.0, 1.0);
        let mid_norm = (mid_rms * 2.8).clamp(0.0, 1.0);
        let high_norm = (high_rms * 4.5).clamp(0.0, 1.0);
        let rms_norm = (total_rms * 2.2).clamp(0.0, 1.0);

        shared.store(bass_norm, mid_norm, high_norm, rms_norm, beat, drop);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_bass_drop_on_low_frequency_pulse() {
        let mut analyzer = BeatAnalyzer::new(48_000);
        let shared = SharedEnergy::new();

        // Feed quiet intro
        let silence = vec![0.01f32; 4800 * 2];
        for _ in 0..30 {
            analyzer.analyze_stereo(&silence, &shared);
        }

        // Feed massive 60Hz sub-bass drop
        let mut drop_buf = Vec::with_capacity(4800 * 2);
        for i in 0..4800 {
            let s = (2.0 * std::f32::consts::PI * 60.0 * (i as f32) / 48_000.0).sin() * 0.9;
            drop_buf.push(s);
            drop_buf.push(s);
        }
        analyzer.analyze_stereo(&drop_buf, &shared);
        let snap = shared.snapshot();
        assert!(snap.bass > 0.5);
        assert!(snap.beat_count >= 1);
        assert!(snap.drop_count >= 1);
        let split = SharedEnergy::new();
        let mut other = BeatAnalyzer::new(48_000);
        for _ in 0..30 {
            for part in silence.chunks(370) {
                other.analyze_stereo(part, &split);
            }
        }
        for part in drop_buf.chunks(370) {
            other.analyze_stereo(part, &split);
        }
        assert_eq!(split.snapshot().beat_count, snap.beat_count);
        assert_eq!(split.snapshot().drop_count, snap.drop_count);
    }
}
