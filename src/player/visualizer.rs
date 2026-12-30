//! Self-contained PipeWire/PulseAudio monitor capture + radix-2 FFT spectrum visualizer.
//!
//! Zero external crates required. Runs only when toggled on; drops to zero redraws once
//! bars settle when paused.

use std::f32::consts::PI;
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

pub const FFT_SIZE: usize = 1024;
pub const NUM_BANDS: usize = 48;
const SAMPLE_RATE: f32 = 44_100.0;
const MIN_FREQ: f32 = 50.0;
const MAX_FREQ: f32 = 7_500.0;

/// Computes single-sided FFT magnitudes (bins `1..FFT_SIZE/2`) using a Hann window
/// and iterative Cooley-Tukey radix-2 FFT.
pub fn fft_magnitudes(samples: &[f32; FFT_SIZE]) -> Vec<f32> {
    let mut re = [0.0f32; FFT_SIZE];
    let mut im = [0.0f32; FFT_SIZE];

    let denom = (FFT_SIZE - 1) as f32;
    for i in 0..FFT_SIZE {
        let w = 0.5 * (1.0 - (2.0 * PI * i as f32 / denom).cos());
        re[i] = samples[i] * w;
    }

    // Bit-reversal permutation.
    let mut j = 0usize;
    for i in 1..FFT_SIZE {
        let mut bit = FFT_SIZE >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }

    // Iterative radix-2 butterfly stages.
    let mut len = 2usize;
    while len <= FFT_SIZE {
        let half = len / 2;
        let angle = -2.0 * PI / len as f32;
        let wlen_re = angle.cos();
        let wlen_im = angle.sin();
        let mut start = 0usize;
        while start < FFT_SIZE {
            let mut w_re = 1.0f32;
            let mut w_im = 0.0f32;
            for k in 0..half {
                let even = start + k;
                let odd = even + half;
                let u_re = re[even];
                let u_im = im[even];
                let v_re = re[odd] * w_re - im[odd] * w_im;
                let v_im = re[odd] * w_im + im[odd] * w_re;
                re[even] = u_re + v_re;
                im[even] = u_im + v_im;
                re[odd] = u_re - v_re;
                im[odd] = u_im - v_im;
                let next_w_re = w_re * wlen_re - w_im * wlen_im;
                w_im = w_re * wlen_im + w_im * wlen_re;
                w_re = next_w_re;
            }
            start += len;
        }
        len <<= 1;
    }

    let half_n = FFT_SIZE / 2;
    let norm = 2.0 / FFT_SIZE as f32;
    let mut mags = Vec::with_capacity(half_n);
    for i in 0..half_n {
        mags.push((re[i] * re[i] + im[i] * im[i]).sqrt() * norm);
    }
    mags
}

/// Groups linear FFT magnitude bins into `num_bands` logarithmically spaced frequency bands
/// with gentle perceptual treble weighting and log compression.
pub fn spectrum_to_bands(magnitudes: &[f32], num_bands: usize) -> Vec<f32> {
    if magnitudes.is_empty() || num_bands == 0 {
        return vec![0.0; num_bands];
    }

    let max_bin = magnitudes.len().saturating_sub(1).max(1);
    let log_min = MIN_FREQ.ln();
    let log_max = MAX_FREQ.ln();
    let bin_hz = SAMPLE_RATE / FFT_SIZE as f32;

    let mut bands = Vec::with_capacity(num_bands);
    for b in 0..num_bands {
        let t0 = b as f32 / num_bands as f32;
        let t1 = (b + 1) as f32 / num_bands as f32;
        let f0 = (log_min + (log_max - log_min) * t0).exp();
        let f1 = (log_min + (log_max - log_min) * t1).exp();

        let mut bin0 = (f0 / bin_hz).floor() as usize;
        let mut bin1 = (f1 / bin_hz).ceil() as usize;
        bin0 = bin0.clamp(1, max_bin);
        bin1 = bin1.clamp(bin0, max_bin);

        let mut peak = 0.0f32;
        let mut sum = 0.0f32;
        let count = (bin1 - bin0 + 1) as f32;
        for &m in &magnitudes[bin0..=bin1] {
            if m > peak {
                peak = m;
            }
            sum += m;
        }
        let avg = sum / count;
        let raw = avg * 0.65 + peak * 0.35;

        // Perceptual treble tilt so low, mid, and high bands all stay lively.
        let tilt = 1.0 + t0.powf(1.4) * 3.5;
        let compressed = (1.0 + raw * tilt * 10.0).ln();
        bands.push(compressed);
    }

    bands
}

fn default_monitor_device() -> String {
    if let Ok(out) = Command::new("pactl")
        .arg("get-default-sink")
        .stderr(Stdio::null())
        .output()
    {
        if out.status.success() {
            let sink = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !sink.is_empty() {
                return format!("{sink}.monitor");
            }
        }
    }
    "@DEFAULT_MONITOR@".to_string()
}

fn spawn_capture_process() -> Option<Child> {
    let monitor = default_monitor_device();
    let parec = Command::new("parec")
        .args([
            "--format=float32le",
            "--rate=44100",
            "--channels=1",
            "--latency-msec=15",
            &format!("--device={monitor}"),
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    if let Ok(child) = parec {
        return Some(child);
    }

    Command::new("pw-record")
        .args([
            "--format=f32",
            "--rate=44100",
            "--channels=1",
            "-P",
            "stream.capture.sink=true",
            "-",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()
}

/// Decodes little-endian `f32` samples across arbitrary read boundaries using `carry`.
fn decode_f32le_stream(carry: &mut [u8; 4], carry_len: &mut usize, incoming: &[u8]) -> Vec<f32> {
    let mut out = Vec::with_capacity((*carry_len + incoming.len()) / 4);
    let mut buf = Vec::with_capacity(*carry_len + incoming.len());
    buf.extend_from_slice(&carry[..*carry_len]);
    buf.extend_from_slice(incoming);

    let full = (buf.len() / 4) * 4;
    for chunk in buf[..full].chunks_exact(4) {
        let sample = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        out.push(if sample.is_finite() { sample } else { 0.0 });
    }

    let rem = buf.len() - full;
    carry[..rem].copy_from_slice(&buf[full..]);
    *carry_len = rem;
    out
}

/// Toggleable real-time audio spectrum visualizer backed by PipeWire/PulseAudio monitor capture.
pub struct Visualizer {
    enabled: bool,
    session_stop: Option<Arc<AtomicBool>>,
    child: Option<Arc<Mutex<Option<Child>>>>,
    raw_bands: Arc<Mutex<[f32; NUM_BANDS]>>,
    smoothed: [f32; NUM_BANDS],
}

impl Default for Visualizer {
    fn default() -> Self {
        Self::new()
    }
}

impl Visualizer {
    pub fn new() -> Self {
        Self {
            enabled: false,
            session_stop: None,
            child: None,
            raw_bands: Arc::new(Mutex::new([0.0; NUM_BANDS])),
            smoothed: [0.0; NUM_BANDS],
        }
    }

    #[allow(dead_code)]
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        if self.enabled == enabled {
            return;
        }
        self.enabled = enabled;
        if enabled {
            self.start_capture();
        } else {
            self.stop_capture();
        }
    }

    fn start_capture(&mut self) {
        self.stop_capture();

        // Give each capture session its own stop flag and child handle so rapid toggles
        // never race or block the main TUI thread on pactl/child.wait().
        let stop_flag = Arc::new(AtomicBool::new(false));
        let child_slot: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));
        self.session_stop = Some(Arc::clone(&stop_flag));
        self.child = Some(Arc::clone(&child_slot));

        let raw_bands = Arc::clone(&self.raw_bands);

        thread::spawn(move || {
            if stop_flag.load(Ordering::SeqCst) {
                return;
            }
            let Some(mut child) = spawn_capture_process() else {
                return;
            };
            let Some(mut stdout) = child.stdout.take() else {
                let _ = child.kill();
                let _ = child.wait();
                return;
            };

            // If stop_capture() already ran while spawning, reap immediately.
            if stop_flag.load(Ordering::SeqCst) {
                let _ = child.kill();
                let _ = child.wait();
                return;
            }
            if let Ok(mut guard) = child_slot.lock() {
                *guard = Some(child);
            }

            let mut ring = [0.0f32; FFT_SIZE];
            let mut ring_pos = 0usize;
            let mut ordered = [0.0f32; FFT_SIZE];
            let mut byte_buf = [0u8; 256 * 4]; // 256 mono f32 samples per read (~5.8ms @ 44.1kHz)
            let mut carry = [0u8; 4];
            let mut carry_len = 0usize;
            let mut auto_gain = 1.0f32;
            let mut band_peaks = [0.4f32; NUM_BANDS];

            while !stop_flag.load(Ordering::Relaxed) {
                let n = match stdout.read(&mut byte_buf) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                };
                let samples = decode_f32le_stream(&mut carry, &mut carry_len, &byte_buf[..n]);
                if samples.is_empty() {
                    continue;
                }
                for sample in samples {
                    ring[ring_pos] = sample;
                    ring_pos = (ring_pos + 1) % FFT_SIZE;
                }

                // Linearize ring buffer oldest -> newest.
                let tail = FFT_SIZE - ring_pos;
                ordered[..tail].copy_from_slice(&ring[ring_pos..]);
                ordered[tail..].copy_from_slice(&ring[..ring_pos]);

                let mags = fft_magnitudes(&ordered);
                let bands = spectrum_to_bands(&mags, NUM_BANDS);

                let frame_peak = bands.iter().copied().fold(0.0f32, f32::max);
                if frame_peak > auto_gain {
                    auto_gain = auto_gain * 0.4 + frame_peak * 0.6;
                } else {
                    auto_gain = (auto_gain * 0.985).max(0.25);
                }

                if let Ok(mut guard) = raw_bands.lock() {
                    for (i, (slot, &val)) in guard.iter_mut().zip(bands.iter()).enumerate() {
                        if val > band_peaks[i] {
                            band_peaks[i] = band_peaks[i] * 0.5 + val * 0.5;
                        } else {
                            band_peaks[i] = (band_peaks[i] * 0.992).max(0.18);
                        }
                        let norm = auto_gain * 0.45 + band_peaks[i] * 0.55;
                        *slot = (val / norm).clamp(0.0, 1.0);
                    }
                }
            }

            if let Ok(mut guard) = child_slot.lock() {
                if let Some(mut c) = guard.take() {
                    let _ = c.kill();
                    let _ = c.wait();
                }
            }
        });
    }

    fn stop_capture(&mut self) {
        if let Some(flag) = self.session_stop.take() {
            flag.store(true, Ordering::SeqCst);
        }
        if let Some(child_slot) = self.child.take() {
            if let Ok(mut guard) = child_slot.lock() {
                // Send SIGKILL directly without spawning a subprocess; worker thread reaps via wait().
                if let Some(c) = guard.as_mut() {
                    let _ = c.kill();
                }
            }
        }
        if let Ok(mut guard) = self.raw_bands.lock() {
            guard.fill(0.0);
        }
        self.smoothed.fill(0.0);
    }

    /// Applies frame-rate-independent fast-attack / smooth-decay smoothing and returns normalized bars (`0..=1`).
    pub fn update_and_get(&mut self, playing: bool, dt_secs: f32) -> &[f32] {
        let targets = if playing {
            self.raw_bands.lock().map(|g| *g).unwrap_or([0.0; NUM_BANDS])
        } else {
            [0.0; NUM_BANDS]
        };

        let dt = dt_secs.clamp(0.001, 0.2);
        let attack = 1.0 - (-dt * 24.0).exp();
        let decay = 1.0 - (-dt * 9.0).exp();

        for (slot, &target) in self.smoothed.iter_mut().zip(targets.iter()) {
            let alpha = if target > *slot { attack } else { decay };
            *slot += (target - *slot) * alpha;
            if *slot < 0.002 {
                *slot = 0.0;
            }
        }
        &self.smoothed
    }

    /// Returns `true` while bars are still visibly moving/decaying.
    pub fn has_motion(&self) -> bool {
        self.smoothed.iter().any(|&v| v > 0.005)
    }
}

impl Drop for Visualizer {
    fn drop(&mut self) {
        self.stop_capture();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fft_detects_440hz_sine_peak() {
        let mut samples = [0.0f32; FFT_SIZE];
        for (i, slot) in samples.iter_mut().enumerate() {
            *slot = (2.0 * PI * 440.0 * i as f32 / SAMPLE_RATE).sin();
        }
        let mags = fft_magnitudes(&samples);
        let bands = spectrum_to_bands(&mags, NUM_BANDS);
        assert_eq!(bands.len(), NUM_BANDS);

        // Find peak band and confirm it's sharply above quiet extreme treble bands.
        let (peak_idx, &peak_val) = bands
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .unwrap_or((0, &0.0));
        assert!(peak_val > 0.5);
        assert!(peak_idx > 10 && peak_idx < 30);
        assert!(bands[NUM_BANDS - 1] < peak_val * 0.2);
    }

    #[test]
    fn silence_produces_zero_bands() {
        let samples = [0.0f32; FFT_SIZE];
        let mags = fft_magnitudes(&samples);
        let bands = spectrum_to_bands(&mags, NUM_BANDS);
        assert!(bands.iter().all(|&v| v == 0.0));
    }

    #[test]
    fn visualizer_starts_disabled_and_resets_cleanly() {
        let mut viz = Visualizer::new();
        assert!(!viz.is_enabled());
        assert!(!viz.has_motion());
        viz.set_enabled(false);
        assert!(!viz.has_motion());
    }

    #[test]
    fn decode_f32le_stream_preserves_unaligned_carry_bytes() {
        let a = 0.25f32.to_le_bytes();
        let b = (-0.5f32).to_le_bytes();
        let combined = [a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3]];
        let mut carry = [0u8; 4];
        let mut carry_len = 0usize;

        let s1 = decode_f32le_stream(&mut carry, &mut carry_len, &combined[..3]);
        assert!(s1.is_empty());
        assert_eq!(carry_len, 3);

        let s2 = decode_f32le_stream(&mut carry, &mut carry_len, &combined[3..6]);
        assert_eq!(s2, vec![0.25]);
        assert_eq!(carry_len, 2);

        let s3 = decode_f32le_stream(&mut carry, &mut carry_len, &combined[6..]);
        assert_eq!(s3, vec![-0.5]);
        assert_eq!(carry_len, 0);
    }
}
