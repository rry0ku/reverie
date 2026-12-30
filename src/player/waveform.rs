//! Lightweight cached 120-bar audio waveform envelope loader backed by `ffmpeg`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

pub const WAVEFORM_BARS: usize = 120;

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn cache_file_path(cache_dir: &Path, path: &Path, mtime_secs: u64, file_size: u64) -> PathBuf {
    let key = format!("{}|{mtime_secs}|{file_size}", path.to_string_lossy());
    let hash = fnv1a_64(key.as_bytes());
    cache_dir.join(format!("{hash:016x}.bin"))
}

/// Computes a peak-normalized RMS amplitude envelope (`0..=255`) from mono `i16le` PCM bytes.
pub fn compute_waveform_from_pcm(pcm_le_i16: &[u8], bars: usize) -> Vec<u8> {
    if bars == 0 {
        return Vec::new();
    }
    let total_samples = pcm_le_i16.len() / 2;
    if total_samples == 0 {
        return vec![0; bars];
    }

    let mut rms = Vec::with_capacity(bars);
    let mut peak = 0.0f32;
    for b in 0..bars {
        let start = (b * total_samples) / bars;
        let end = (((b + 1) * total_samples) / bars).max(start + 1).min(total_samples);
        let mut sum_sq = 0.0f32;
        let count = (end - start) as f32;
        for s in start..end {
            let off = s * 2;
            let sample = i16::from_le_bytes([pcm_le_i16[off], pcm_le_i16[off + 1]]) as f32 / 32768.0;
            sum_sq += sample * sample;
        }
        let val = (sum_sq / count).sqrt();
        if val > peak {
            peak = val;
        }
        rms.push(val);
    }

    if peak <= 1e-6 {
        return vec![0; bars];
    }
    rms.into_iter()
        .map(|v| ((v / peak).clamp(0.0, 1.0) * 255.0).round() as u8)
        .collect()
}

fn load_or_compute(cache_dir: &Path, path: &Path, mtime_secs: u64, file_size: u64) -> Option<Vec<u8>> {
    let cache_path = cache_file_path(cache_dir, path, mtime_secs, file_size);
    if let Ok(bytes) = fs::read(&cache_path) {
        if bytes.len() == WAVEFORM_BARS {
            return Some(bytes);
        }
    }
    if !path.is_file() {
        return None;
    }

    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-ac", "1", "-ar", "4000", "-f", "s16le", "-"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() || out.stdout.len() < 4 {
        return None;
    }

    let bars = compute_waveform_from_pcm(&out.stdout, WAVEFORM_BARS);
    let _ = fs::create_dir_all(cache_dir);
    let _ = fs::write(&cache_path, &bars);
    Some(bars)
}

/// Non-blocking single-worker waveform generator with disk caching.
pub struct WaveformLoader {
    req_tx: Sender<(PathBuf, u64, u64)>,
    res_rx: Receiver<(PathBuf, Vec<u8>)>,
    last_requested: Option<PathBuf>,
}

impl WaveformLoader {
    pub fn new(cache_dir: PathBuf) -> Self {
        let (req_tx, req_rx) = mpsc::channel::<(PathBuf, u64, u64)>();
        let (res_tx, res_rx) = mpsc::channel::<(PathBuf, Vec<u8>)>();

        thread::spawn(move || {
            while let Ok(mut req) = req_rx.recv() {
                // Skip superseded requests when rapidly skipping tracks.
                while let Ok(newer) = req_rx.try_recv() {
                    req = newer;
                }
                let (path, mtime, size) = req;
                if let Some(bars) = load_or_compute(&cache_dir, &path, mtime, size) {
                    if res_tx.send((path, bars)).is_err() {
                        break;
                    }
                }
            }
        });

        Self {
            req_tx,
            res_rx,
            last_requested: None,
        }
    }

    pub fn request(&mut self, path: &Path, mtime_secs: u64, file_size: u64) {
        if self.last_requested.as_deref() == Some(path) {
            return;
        }
        self.last_requested = Some(path.to_path_buf());
        let _ = self.req_tx.send((path.to_path_buf(), mtime_secs, file_size));
    }

    pub fn try_recv(&self) -> Option<(PathBuf, Vec<u8>)> {
        self.res_rx.try_recv().ok()
    }

    /// Clears deduplication state and drains any stale in-flight waveform results.
    pub fn reset(&mut self) {
        self.last_requested = None;
        while self.res_rx.try_recv().is_ok() {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_waveform_normalizes_rms_envelope() {
        let mut pcm = Vec::new();
        // First half quiet, second half loud.
        for _ in 0..100 {
            pcm.extend_from_slice(&1000i16.to_le_bytes());
        }
        for _ in 0..100 {
            pcm.extend_from_slice(&20000i16.to_le_bytes());
        }
        let env = compute_waveform_from_pcm(&pcm, 10);
        assert_eq!(env.len(), 10);
        assert!(env[0] < env[9]);
        assert_eq!(env[9], 255);
    }

    #[test]
    fn reset_clears_last_requested() {
        let mut loader = WaveformLoader::new(std::env::temp_dir().join("reverie_wf_reset_test"));
        loader.last_requested = Some(PathBuf::from("a.mp3"));
        loader.reset();
        assert!(loader.last_requested.is_none());
    }
}
