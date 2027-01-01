//! Silence detection, loudness (ITU-R BS.1770 / EBU R128) and leveling gain,
//! working on 44.1 kHz stereo signed 16-bit little-endian audio.

use std::collections::VecDeque;
use std::f64::consts::PI;
use std::ops::Range;

use crate::disc::{BYTES_PER_SAMPLE, SAMPLE_RATE};

fn frames(pcm: &[u8]) -> impl Iterator<Item = [f64; 2]> + '_ {
    pcm.as_chunks::<BYTES_PER_SAMPLE>().0.iter().map(|f| {
        [
            f64::from(i16::from_le_bytes([f[0], f[1]])) / 32768.0,
            f64::from(i16::from_le_bytes([f[2], f[3]])) / 32768.0,
        ]
    })
}

const WINDOW: u64 = SAMPLE_RATE as u64 / 20;

/// Finds stretches quieter than a threshold.
pub struct SilenceDetector {
    threshold: f64,
    min_samples: u64,
    position: u64,
    energy: f64,
    filled: u64,
    quiet_from: Option<u64>,
    found: Vec<Range<u64>>,
}

impl SilenceDetector {
    pub fn new(threshold_db: f64, min_seconds: f64) -> Self {
        SilenceDetector {
            threshold: 10f64.powf(threshold_db / 10.0),
            min_samples: (min_seconds.max(0.1) * f64::from(SAMPLE_RATE)) as u64,
            position: 0,
            energy: 0.0,
            filled: 0,
            quiet_from: None,
            found: Vec::new(),
        }
    }

    pub fn push(&mut self, pcm: &[u8]) {
        for [l, r] in frames(pcm) {
            self.energy += (l * l + r * r) / 2.0;
            self.filled += 1;
            self.position += 1;
            if self.filled == WINDOW {
                self.close_window();
            }
        }
    }

    fn close_window(&mut self) {
        if self.filled == 0 {
            return;
        }
        let quiet = self.energy / self.filled as f64 <= self.threshold;
        let start = self.position - self.filled;
        match (quiet, self.quiet_from) {
            (true, None) => self.quiet_from = Some(start),
            (false, Some(from)) => {
                self.end_run(from, start);
                self.quiet_from = None;
            }
            _ => {}
        }
        self.energy = 0.0;
        self.filled = 0;
    }

    fn end_run(&mut self, from: u64, to: u64) {
        if to - from >= self.min_samples {
            self.found.push(from..to);
        }
    }

    /// Silent ranges in samples.
    pub fn finish(mut self) -> Vec<Range<u64>> {
        self.close_window();
        if let Some(from) = self.quiet_from.take() {
            self.end_run(from, self.position);
        }
        self.found
    }
}

#[derive(Clone, Copy)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    z: [f64; 2],
}

impl Biquad {
    /// The BS.1770 head-effect shelf and low-cut filters.
    fn k_weighting(rate: f64) -> [Biquad; 2] {
        let (f0, gain, q) = (1681.974450955533, 3.999843853973347, 0.7071752369554196);
        let k = (PI * f0 / rate).tan();
        let vh = 10f64.powf(gain / 20.0);
        let vb = vh.powf(0.4996667741545416);
        let a0 = 1.0 + k / q + k * k;
        let shelf = Biquad {
            b: [
                (vh + vb * k / q + k * k) / a0,
                2.0 * (k * k - vh) / a0,
                (vh - vb * k / q + k * k) / a0,
            ],
            a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
            z: [0.0; 2],
        };
        let (f0, q) = (38.13547087602444, 0.5003270373238773);
        let k = (PI * f0 / rate).tan();
        let a0 = 1.0 + k / q + k * k;
        let low_cut = Biquad {
            b: [1.0, -2.0, 1.0],
            a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
            z: [0.0; 2],
        };
        [shelf, low_cut]
    }

    fn process(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

const STEP: u32 = SAMPLE_RATE / 10;

/// Integrated loudness with EBU R128 gating.
pub struct LoudnessMeter {
    filters: [[Biquad; 2]; 2],
    energy: f64,
    filled: u32,
    /// The last four 100 ms steps, which form one 400 ms block.
    steps: VecDeque<f64>,
    blocks: Vec<f64>,
}

impl Default for LoudnessMeter {
    fn default() -> Self {
        let channel = Biquad::k_weighting(f64::from(SAMPLE_RATE));
        LoudnessMeter {
            filters: [channel, channel],
            energy: 0.0,
            filled: 0,
            steps: VecDeque::with_capacity(4),
            blocks: Vec::new(),
        }
    }
}

fn lufs(energy: f64) -> f64 {
    -0.691 + 10.0 * energy.log10()
}

impl LoudnessMeter {
    pub fn push(&mut self, pcm: &[u8]) {
        for frame in frames(pcm) {
            for (channel, sample) in self.filters.iter_mut().zip(frame) {
                let [shelf, low_cut] = channel;
                let y = low_cut.process(shelf.process(sample));
                self.energy += y * y;
            }
            self.filled += 1;
            if self.filled == STEP {
                if self.steps.len() == 4 {
                    self.steps.pop_front();
                }
                self.steps.push_back(self.energy);
                if self.steps.len() == 4 {
                    let block = self.steps.iter().sum::<f64>() / f64::from(4 * STEP);
                    self.blocks.push(block);
                }
                self.energy = 0.0;
                self.filled = 0;
            }
        }
    }

    /// `None` for silence or less than 400 ms of audio.
    pub fn integrated(&self) -> Option<f64> {
        let mean = |blocks: &[f64]| blocks.iter().sum::<f64>() / blocks.len() as f64;
        let audible: Vec<f64> = self
            .blocks
            .iter()
            .copied()
            .filter(|&e| lufs(e) > -70.0)
            .collect();
        if audible.is_empty() {
            return None;
        }
        let gate = lufs(mean(&audible)) - 10.0;
        let gated: Vec<f64> = audible.into_iter().filter(|&e| lufs(e) > gate).collect();
        (!gated.is_empty()).then(|| lufs(mean(&gated)))
    }
}

/// Linear gain that brings `loudness` to `target`, limited to ±20 dB.
pub fn gain_for(loudness: Option<f64>, target: f64) -> f64 {
    loudness.map_or(1.0, |l| 10f64.powf((target - l).clamp(-20.0, 20.0) / 20.0))
}

/// Applies gain, soft limiting peaks above -1 dBFS to stay below full scale.
pub fn apply_gain(pcm: &mut [u8], gain: f64) {
    const KNEE: f64 = 0.89;
    const CEILING: f64 = 0.98;
    if (gain - 1.0).abs() < 1e-6 {
        return;
    }
    for sample in pcm.as_chunks_mut::<2>().0 {
        let mut x = f64::from(i16::from_le_bytes(*sample)) / 32768.0 * gain;
        if x.abs() > KNEE {
            let room = CEILING - KNEE;
            x = x.signum() * (KNEE + room * ((x.abs() - KNEE) / room).tanh());
        }
        let y = (x * 32768.0).round().clamp(-32768.0, 32767.0) as i16;
        *sample = y.to_le_bytes();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(hz: f64, db: f64, seconds: f64) -> Vec<u8> {
        let amplitude = 10f64.powf(db / 20.0) * 32767.0;
        (0..(seconds * f64::from(SAMPLE_RATE)) as usize)
            .flat_map(|i| {
                let t = i as f64 / f64::from(SAMPLE_RATE);
                let s = ((amplitude * (2.0 * PI * hz * t).sin()).round() as i16).to_le_bytes();
                [s[0], s[1], s[0], s[1]]
            })
            .collect()
    }

    #[test]
    fn reference_tone_measures_minus_23_lufs() {
        let mut meter = LoudnessMeter::default();
        meter.push(&sine(997.0, -23.0, 5.0));
        let measured = meter.integrated().unwrap();
        assert!((measured + 23.0).abs() < 0.1, "{measured}");
    }

    #[test]
    fn silence_is_gated_out_and_has_no_loudness() {
        let mut meter = LoudnessMeter::default();
        meter.push(&sine(997.0, -20.0, 3.0));
        meter.push(&vec![0; SAMPLE_RATE as usize * 4 * 3]);
        let measured = meter.integrated().unwrap();
        assert!((measured + 20.0).abs() < 0.3, "{measured}");
        let mut quiet = LoudnessMeter::default();
        quiet.push(&vec![0; SAMPLE_RATE as usize * 4]);
        assert_eq!(quiet.integrated(), None);
    }

    #[test]
    fn finds_silences_long_enough() {
        let mut detector = SilenceDetector::new(-35.0, 2.0);
        detector.push(&sine(440.0, -10.0, 3.0));
        detector.push(&vec![0; SAMPLE_RATE as usize * 4 * 5 / 2]);
        detector.push(&sine(440.0, -10.0, 3.0));
        detector.push(&vec![0; SAMPLE_RATE as usize * 4]);
        detector.push(&sine(440.0, -10.0, 1.0));
        let found = detector.finish();
        assert_eq!(found.len(), 1, "{found:?}");
        let seconds = |s: u64| s as f64 / f64::from(SAMPLE_RATE);
        assert!((seconds(found[0].start) - 3.0).abs() < 0.06);
        assert!((seconds(found[0].end) - 5.5).abs() < 0.06);
    }

    #[test]
    fn gain_levels_and_never_wraps() {
        let mut audio = sine(440.0, -30.0, 1.0);
        apply_gain(&mut audio, gain_for(Some(-30.0), -18.0));
        let mut meter = LoudnessMeter::default();
        meter.push(&sine(440.0, -30.0, 2.0));
        let before = meter.integrated().unwrap();
        let mut meter = LoudnessMeter::default();
        meter.push(&audio);
        meter.push(&audio);
        assert!((meter.integrated().unwrap() - before - 12.0).abs() < 0.2);

        let mut loud = sine(440.0, -1.0, 0.1);
        apply_gain(&mut loud, 4.0);
        let peak = loud
            .as_chunks::<2>()
            .0
            .iter()
            .map(|s| i16::from_le_bytes(*s).unsigned_abs())
            .max()
            .unwrap();
        assert!(peak > 29_000 && peak <= 32_767);
    }
}
