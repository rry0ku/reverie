//! Audio playback backend powered by libmpv2.

pub mod queue;
pub mod visualizer;
pub mod waveform;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use libmpv2::Mpv;
use libmpv2::events::Event;
use libmpv2::mpv_end_file_reason;

pub use queue::{Queue, RepeatMode};
pub use visualizer::Visualizer;
pub use waveform::WaveformLoader;

use crate::config::settings::ReplayGainMode;

pub const EQ_FREQS: [&str; 5] = ["60Hz", "230Hz", "910Hz", "3.6kHz", "14kHz"];

pub const EQ_PRESETS: &[(&str, [i8; 5])] = &[
    ("Flat", [0, 0, 0, 0, 0]),
    ("Bass Boost", [6, 4, 0, 0, 1]),
    ("Treble", [0, 0, 1, 4, 6]),
    ("Vocal", [-2, 1, 4, 3, -1]),
    ("Warm", [3, 2, 0, -1, -2]),
    ("Electronic", [5, 3, 0, 3, 5]),
    ("Rock", [4, 2, -1, 2, 4]),
    ("Acoustic", [2, 1, 2, 3, 2]),
];

/// An audio output device reported by libmpv.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioDevice {
    pub name: String,
    pub description: String,
}

/// Active A–B loop markers in seconds.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum AbLoopState {
    #[default]
    Off,
    PointA(f64),
    Active(f64, f64),
}

/// Formats a 5-band equalizer into an mpv `lavfi` filter string.
pub fn format_eq_filter(bands: &[i8; 5]) -> String {
    if bands.iter().all(|&b| b == 0) {
        return String::new();
    }
    const FREQS_HZ: [u32; 5] = [60, 230, 910, 3600, 14000];
    let parts: Vec<String> = bands
        .iter()
        .zip(FREQS_HZ.iter())
        .map(|(&g, &f)| {
            let clamped = g.clamp(-12, 12);
            format!("equalizer=f={f}:width_type=o:width=1.5:g={clamped}")
        })
        .collect();
    format!("lavfi=[{}]", parts.join(","))
}

/// Current transport state of the player.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackStatus {
    Playing,
    Paused,
    Stopped,
}

/// High-level events emitted by [`Player::poll_event`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayerEvent {
    FileLoaded,
    TrackAdvanced(PathBuf),
    QueueEnded,
    PlaybackError(String),
    Shutdown,
}

const MIN_VOLUME: f64 = 0.0;
const MAX_VOLUME: f64 = 100.0;
const MIN_RATE: f64 = 0.25;
const MAX_RATE: f64 = 4.0;

/// Wrapper around a headless `libmpv2::Mpv` instance with queue and gapless playback.
///
/// Playback properties are cached locally so 60 FPS UI renders never block on libmpv IPC.
pub struct Player {
    mpv: Mpv,
    queue: Queue,
    status: PlaybackStatus,
    has_prefetched_next: bool,
    volume: f64,
    rate: f64,
    position: f64,
    duration: f64,
    muted: bool,
    volume_multiplier: f64,
    ab_loop: AbLoopState,
}

impl Player {
    /// Initializes libmpv for audio-only gapless playback (`vo=null`, `audio-display=no`).
    pub fn new() -> Result<Self> {
        let mpv = Mpv::with_initializer(|init| {
            init.set_option("vo", "null")?;
            init.set_option("audio-display", "no")?;
            init.set_option("terminal", "no")?;
            init.set_option("gapless-audio", "yes")?;
            init.set_option("prefetch-playlist", "yes")?;
            Ok(())
        })
        .map_err(|err| anyhow::anyhow!("failed to initialize libmpv: {err}"))?;

        Ok(Self {
            mpv,
            queue: Queue::new(),
            status: PlaybackStatus::Stopped,
            has_prefetched_next: false,
            volume: 100.0,
            rate: 1.0,
            position: 0.0,
            duration: 0.0,
            muted: false,
            volume_multiplier: 1.0,
            ab_loop: AbLoopState::Off,
        })
    }

    pub fn queue(&self) -> &Queue {
        &self.queue
    }

    pub fn queue_mut(&mut self) -> &mut Queue {
        &mut self.queue
    }

    pub fn status(&self) -> PlaybackStatus {
        self.status
    }

    /// Loads and starts playing the current track in the queue.
    pub fn load_and_play_current(&mut self) -> Result<bool> {
        let Some(path) = self.queue.current_path().map(Path::to_path_buf) else {
            self.stop()?;
            return Ok(false);
        };
        let path_str = path.to_str().context("file path is not valid UTF-8")?;

        self.mpv
            .command("loadfile", &[path_str, "replace"])
            .map_err(|err| anyhow::anyhow!("failed to load '{}': {err}", path.display()))?;
        self.mpv
            .set_property("pause", false)
            .map_err(|err| anyhow::anyhow!("failed to unpause: {err}"))?;

        self.status = PlaybackStatus::Playing;
        self.has_prefetched_next = false;
        self.position = 0.0;
        self.duration = 0.0;
        self.clear_ab_loop();
        Ok(true)
    }

    /// Keeps mpv's playlist tail synced to the queue's next track for gapless transitions.
    pub fn sync_gapless_next(&mut self) -> Result<()> {
        self.mpv
            .command("playlist-clear", &[])
            .map_err(|err| anyhow::anyhow!("failed to clear mpv playlist tail: {err}"))?;

        if let Some(next_path) = self.queue.peek_next().map(Path::to_path_buf) {
            if let Some(next_str) = next_path.to_str() {
                self.mpv
                    .command("loadfile", &[next_str, "append"])
                    .map_err(|err| {
                        anyhow::anyhow!(
                            "failed to prefetch next track '{}': {err}",
                            next_path.display()
                        )
                    })?;
                self.has_prefetched_next = true;
                return Ok(());
            }
        }
        self.has_prefetched_next = false;
        Ok(())
    }

    /// Queries mpv for fresh `time-pos` and `duration` values and updates the local cache.
    pub fn refresh_timing(&mut self) {
        if self.status == PlaybackStatus::Stopped {
            return;
        }
        if let Ok(pos) = self.mpv.get_property::<f64>("time-pos") {
            if pos.is_finite() {
                self.position = pos.max(0.0);
            }
        }
        if let Ok(dur) = self.mpv.get_property::<f64>("duration") {
            if dur.is_finite() && dur > 0.0 {
                self.duration = dur;
            }
        }
    }

    pub fn play(&mut self) -> Result<()> {
        if self.status == PlaybackStatus::Stopped {
            self.load_and_play_current()?;
            return Ok(());
        }
        self.mpv
            .set_property("pause", false)
            .map_err(|err| anyhow::anyhow!("failed to resume playback: {err}"))?;
        self.status = PlaybackStatus::Playing;
        Ok(())
    }

    pub fn pause(&mut self) -> Result<()> {
        if self.status == PlaybackStatus::Stopped {
            return Ok(());
        }
        self.mpv
            .set_property("pause", true)
            .map_err(|err| anyhow::anyhow!("failed to pause playback: {err}"))?;
        self.status = PlaybackStatus::Paused;
        Ok(())
    }

    pub fn toggle_pause(&mut self) -> Result<PlaybackStatus> {
        match self.status {
            PlaybackStatus::Playing => self.pause()?,
            PlaybackStatus::Paused | PlaybackStatus::Stopped => self.play()?,
        }
        Ok(self.status)
    }

    pub fn stop(&mut self) -> Result<()> {
        self.mpv
            .command("stop", &[])
            .map_err(|err| anyhow::anyhow!("failed to stop playback: {err}"))?;
        self.status = PlaybackStatus::Stopped;
        self.has_prefetched_next = false;
        self.position = 0.0;
        Ok(())
    }

    /// Manually advances to the next track in the queue.
    pub fn next_track(&mut self) -> Result<Option<PathBuf>> {
        let next = self.queue.next_track(false).map(Path::to_path_buf);
        if next.is_some() {
            self.load_and_play_current()?;
        } else {
            self.stop()?;
        }
        Ok(next)
    }

    /// Restarts the current track if past 3s, otherwise moves to the previous track.
    pub fn prev_track(&mut self) -> Result<Option<PathBuf>> {
        if self.status != PlaybackStatus::Stopped {
            self.refresh_timing();
            if self.position > 3.0 {
                self.seek_absolute(0.0)?;
                return Ok(self.queue.current_path().map(Path::to_path_buf));
            }
        }
        let prev = self.queue.prev_track().map(Path::to_path_buf);
        if prev.is_some() {
            self.load_and_play_current()?;
        }
        Ok(prev)
    }

    pub fn play_index(&mut self, index: usize) -> Result<Option<PathBuf>> {
        let selected = self.queue.select(index).map(Path::to_path_buf);
        if selected.is_some() {
            self.load_and_play_current()?;
        }
        Ok(selected)
    }

    pub fn seek_relative(&mut self, seconds: f64) -> Result<()> {
        if !seconds.is_finite() || self.status == PlaybackStatus::Stopped {
            return Ok(());
        }
        let arg = seconds.to_string();
        self.mpv
            .command("seek", &[&arg, "relative"])
            .map_err(|err| anyhow::anyhow!("failed to seek by {seconds}s: {err}"))?;
        let mut target = (self.position + seconds).max(0.0);
        if self.duration > 0.0 {
            target = target.min(self.duration);
        }
        self.position = target;
        Ok(())
    }

    pub fn seek_absolute(&mut self, seconds: f64) -> Result<()> {
        if !seconds.is_finite() || self.status == PlaybackStatus::Stopped {
            return Ok(());
        }
        let target = seconds.max(0.0);
        let arg = target.to_string();
        self.mpv
            .command("seek", &[&arg, "absolute"])
            .map_err(|err| anyhow::anyhow!("failed to seek to {target}s: {err}"))?;
        self.position = if self.duration > 0.0 {
            target.min(self.duration)
        } else {
            target
        };
        Ok(())
    }

    pub fn set_volume(&mut self, volume: f64) -> Result<f64> {
        if !volume.is_finite() {
            bail!("volume must be finite");
        }
        let clamped = volume.clamp(MIN_VOLUME, MAX_VOLUME);
        let effective = (clamped * self.volume_multiplier).clamp(MIN_VOLUME, MAX_VOLUME);
        self.mpv
            .set_property("volume", effective)
            .map_err(|err| anyhow::anyhow!("failed to set volume to {clamped}: {err}"))?;
        self.volume = clamped;
        Ok(clamped)
    }

    pub fn set_volume_multiplier(&mut self, mult: f64) {
        let clamped = if mult.is_finite() {
            mult.clamp(0.0, 1.0)
        } else {
            1.0
        };
        if (self.volume_multiplier - clamped).abs() < 0.005 {
            return;
        }
        self.volume_multiplier = clamped;
        let effective = (self.volume * clamped).clamp(MIN_VOLUME, MAX_VOLUME);
        let _ = self.mpv.set_property("volume", effective);
    }

    #[allow(dead_code)]
    pub fn is_muted(&self) -> bool {
        self.muted
    }

    pub fn toggle_mute(&mut self) -> Result<bool> {
        let next = !self.muted;
        self.mpv
            .set_property("mute", next)
            .map_err(|err| anyhow::anyhow!("failed to toggle mute: {err}"))?;
        self.muted = next;
        Ok(next)
    }

    pub fn set_replaygain(&mut self, mode: ReplayGainMode) -> Result<()> {
        self.mpv
            .set_property("replaygain", mode.as_mpv_str())
            .map_err(|err| anyhow::anyhow!("failed to set replaygain: {err}"))?;
        Ok(())
    }

    pub fn apply_equalizer(&mut self, bands: &[i8; 5]) -> Result<()> {
        let filter = format_eq_filter(bands);
        self.mpv
            .set_property("af", filter.as_str())
            .map_err(|err| anyhow::anyhow!("failed to apply equalizer: {err}"))?;
        Ok(())
    }

    pub fn list_audio_devices(&self) -> Vec<AudioDevice> {
        let Ok(raw) = self.mpv.get_property::<String>("audio-device-list") else {
            return vec![AudioDevice {
                name: "auto".to_string(),
                description: "Autoselect device".to_string(),
            }];
        };
        let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
            return vec![AudioDevice {
                name: "auto".to_string(),
                description: "Autoselect device".to_string(),
            }];
        };
        let Some(arr) = val.as_array() else {
            return Vec::new();
        };
        arr.iter()
            .filter_map(|item| {
                let name = item.get("name")?.as_str()?.to_string();
                let desc = item
                    .get("description")
                    .and_then(|d| d.as_str())
                    .unwrap_or(&name)
                    .to_string();
                Some(AudioDevice {
                    name,
                    description: desc,
                })
            })
            .collect()
    }

    pub fn current_audio_device(&self) -> String {
        self.mpv
            .get_property::<String>("audio-device")
            .unwrap_or_else(|_| "auto".to_string())
    }

    pub fn set_audio_device(&mut self, name: &str) -> Result<()> {
        self.mpv
            .set_property("audio-device", name)
            .map_err(|err| anyhow::anyhow!("failed to set audio device '{name}': {err}"))?;
        Ok(())
    }

    pub fn ab_loop(&self) -> AbLoopState {
        self.ab_loop
    }

    pub fn clear_ab_loop(&mut self) {
        let _ = self.mpv.set_property("ab-loop-a", "no");
        let _ = self.mpv.set_property("ab-loop-b", "no");
        self.ab_loop = AbLoopState::Off;
    }

    pub fn cycle_ab_loop(&mut self) -> Result<AbLoopState> {
        if self.status == PlaybackStatus::Stopped {
            self.clear_ab_loop();
            return Ok(AbLoopState::Off);
        }
        self.refresh_timing();
        let next = match self.ab_loop {
            AbLoopState::Off => {
                let a = self.position.max(0.0);
                self.mpv
                    .set_property("ab-loop-a", a)
                    .map_err(|err| anyhow::anyhow!("failed to set loop A: {err}"))?;
                AbLoopState::PointA(a)
            }
            AbLoopState::PointA(a) => {
                let b = self.position.max(a + 0.5);
                self.mpv
                    .set_property("ab-loop-b", b)
                    .map_err(|err| anyhow::anyhow!("failed to set loop B: {err}"))?;
                AbLoopState::Active(a, b)
            }
            AbLoopState::Active(_, _) => {
                self.clear_ab_loop();
                AbLoopState::Off
            }
        };
        self.ab_loop = next;
        Ok(next)
    }

    pub fn adjust_volume(&mut self, delta: f64) -> Result<f64> {
        self.set_volume(self.volume + delta)
    }

    pub fn volume(&self) -> f64 {
        self.volume
    }

    pub fn set_rate(&mut self, rate: f64) -> Result<f64> {
        if !rate.is_finite() {
            bail!("playback rate must be finite");
        }
        let clamped = rate.clamp(MIN_RATE, MAX_RATE);
        self.mpv
            .set_property("speed", clamped)
            .map_err(|err| anyhow::anyhow!("failed to set playback rate to {clamped}: {err}"))?;
        self.rate = clamped;
        Ok(clamped)
    }

    pub fn rate(&self) -> f64 {
        self.rate
    }

    pub fn position(&self) -> f64 {
        self.position
    }

    pub fn duration(&self) -> f64 {
        self.duration
    }

    pub fn add_to_queue(&mut self, path: PathBuf) -> Result<()> {
        self.queue.add(path);
        if self.status != PlaybackStatus::Stopped {
            self.sync_gapless_next()?;
        }
        Ok(())
    }

    pub fn insert_in_queue(&mut self, index: usize, path: PathBuf) -> Result<usize> {
        let actual = self.queue.insert(index, path);
        if self.status != PlaybackStatus::Stopped {
            self.sync_gapless_next()?;
        }
        Ok(actual)
    }

    pub fn remove_from_queue(&mut self, index: usize) -> Result<Option<PathBuf>> {
        let was_current = self.queue.current_index() == Some(index);
        let removed = self.queue.remove(index);
        if removed.is_some() && self.status != PlaybackStatus::Stopped {
            if was_current {
                if self.queue.is_empty() {
                    self.stop()?;
                } else {
                    self.load_and_play_current()?;
                }
            } else {
                self.sync_gapless_next()?;
            }
        }
        Ok(removed)
    }

    pub fn reorder_queue(&mut self, from: usize, to: usize) -> Result<bool> {
        let ok = self.queue.reorder(from, to);
        if ok && self.status != PlaybackStatus::Stopped {
            self.sync_gapless_next()?;
        }
        Ok(ok)
    }

    pub fn toggle_shuffle(&mut self) -> Result<bool> {
        let enabled = self.queue.toggle_shuffle();
        if self.status != PlaybackStatus::Stopped {
            self.sync_gapless_next()?;
        }
        Ok(enabled)
    }

    pub fn cycle_repeat(&mut self) -> Result<RepeatMode> {
        let mode = self.queue.cycle_repeat();
        if self.status != PlaybackStatus::Stopped {
            self.sync_gapless_next()?;
        }
        Ok(mode)
    }

    #[allow(dead_code)]
    pub fn set_repeat(&mut self, mode: RepeatMode) -> Result<()> {
        self.queue.set_repeat(mode);
        if self.status != PlaybackStatus::Stopped {
            self.sync_gapless_next()?;
        }
        Ok(())
    }

    /// Drains ignored internal mpv events so the event queue never backs up,
    /// returning the next high-level [`PlayerEvent`].
    pub fn poll_event(&mut self, timeout_secs: f64) -> Result<Option<PlayerEvent>> {
        for attempt in 0..64 {
            let wait = if attempt == 0 { timeout_secs } else { 0.0 };
            match self.mpv.wait_event(wait) {
                Some(Ok(Event::FileLoaded)) => {
                    self.refresh_timing();
                    if self.status != PlaybackStatus::Stopped {
                        let _ = self.sync_gapless_next();
                    }
                    return Ok(Some(PlayerEvent::FileLoaded));
                }
                Some(Ok(Event::EndFile(reason))) => match reason {
                    mpv_end_file_reason::Error => {
                        self.has_prefetched_next = false;
                        self.status = PlaybackStatus::Stopped;
                        return Ok(Some(PlayerEvent::PlaybackError(
                            "playback error".to_string(),
                        )));
                    }
                    mpv_end_file_reason::Eof => {
                        let was_prefetched = std::mem::replace(&mut self.has_prefetched_next, false);
                        if was_prefetched {
                            if let Some(next) = self.queue.next_track(true).map(Path::to_path_buf) {
                                self.position = 0.0;
                                self.duration = 0.0;
                                self.clear_ab_loop();
                                return Ok(Some(PlayerEvent::TrackAdvanced(next)));
                            }
                        } else if let Some(next) = self.queue.next_track(true).map(Path::to_path_buf) {
                            self.load_and_play_current()?;
                            return Ok(Some(PlayerEvent::TrackAdvanced(next)));
                        }
                        self.status = PlaybackStatus::Stopped;
                        return Ok(Some(PlayerEvent::QueueEnded));
                    }
                    mpv_end_file_reason::Stop
                    | mpv_end_file_reason::Quit
                    | mpv_end_file_reason::Redirect
                    | _ => continue,
                },
                Some(Ok(Event::Shutdown)) => {
                    self.status = PlaybackStatus::Stopped;
                    self.has_prefetched_next = false;
                    return Ok(Some(PlayerEvent::Shutdown));
                }
                Some(Ok(_)) => continue,
                None => return Ok(None),
                Some(Err(err)) => bail!("mpv event error: {err}"),
            }
        }
        Ok(None)
    }

    #[cfg(test)]
    fn get_property_string(&self, name: &str) -> Result<String> {
        self.mpv
            .get_property::<String>(name)
            .map_err(|err| anyhow::anyhow!("failed to read property '{name}': {err}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initializes_audio_only_gapless_options() -> Result<()> {
        let player = Player::new()?;
        assert_eq!(player.get_property_string("vo")?, "null");
        assert_eq!(player.get_property_string("audio-display")?, "no");
        assert_eq!(player.get_property_string("gapless-audio")?, "yes");
        assert_eq!(player.get_property_string("prefetch-playlist")?, "yes");
        Ok(())
    }

    #[test]
    fn clamps_volume_bounds() -> Result<()> {
        let mut player = Player::new()?;
        assert_eq!(player.set_volume(150.0)?, 100.0);
        assert_eq!(player.volume(), 100.0);
        assert_eq!(player.set_volume(-20.0)?, 0.0);
        assert_eq!(player.volume(), 0.0);
        assert_eq!(player.adjust_volume(45.0)?, 45.0);
        assert_eq!(player.volume(), 45.0);
        Ok(())
    }

    #[test]
    fn clamps_rate_bounds() -> Result<()> {
        let mut player = Player::new()?;
        assert_eq!(player.set_rate(10.0)?, 4.0);
        assert_eq!(player.rate(), 4.0);
        assert_eq!(player.set_rate(0.1)?, 0.25);
        assert_eq!(player.rate(), 0.25);
        assert_eq!(player.set_rate(1.5)?, 1.5);
        assert_eq!(player.rate(), 1.5);
        Ok(())
    }

    #[test]
    fn rejects_non_finite_volume_and_rate_and_ignores_stopped_seek() -> Result<()> {
        let mut player = Player::new()?;
        assert!(player.set_volume(f64::NAN).is_err());
        assert!(player.set_volume(f64::INFINITY).is_err());
        assert!(player.set_rate(f64::NAN).is_err());
        assert!(player.set_rate(f64::NEG_INFINITY).is_err());

        player.seek_absolute(30.0)?;
        player.seek_relative(10.0)?;
        assert_eq!(player.position(), 0.0);
        Ok(())
    }

    #[test]
    fn mute_replaygain_and_eq_filter_work() -> Result<()> {
        let mut player = Player::new()?;
        assert!(!player.is_muted());
        assert!(player.toggle_mute()?);
        assert!(player.is_muted());
        assert!(!player.toggle_mute()?);
        assert!(!player.is_muted());

        player.set_replaygain(ReplayGainMode::Track)?;
        player.set_replaygain(ReplayGainMode::Off)?;

        assert_eq!(format_eq_filter(&[0, 0, 0, 0, 0]), "");
        let eq = format_eq_filter(&[6, 0, -2, 0, 4]);
        assert!(eq.starts_with("lavfi=["));
        assert!(eq.contains("equalizer=f=60:width_type=o:width=1.5:g=6"));
        player.apply_equalizer(&[0, 0, 0, 0, 0])?;
        assert_eq!(player.ab_loop(), AbLoopState::Off);
        Ok(())
    }
}
