//! Audio playback backend powered by libmpv2.

pub mod queue;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use libmpv2::Mpv;
use libmpv2::events::Event;
use libmpv2::mpv_end_file_reason;

pub use queue::{Queue, RepeatMode};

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
pub struct Player {
    mpv: Mpv,
    queue: Queue,
    status: PlaybackStatus,
    has_prefetched_next: bool,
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
        self.sync_gapless_next()?;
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
        if self.status != PlaybackStatus::Stopped && self.position() > 3.0 {
            self.seek_absolute(0.0)?;
            return Ok(self.queue.current_path().map(Path::to_path_buf));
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

    pub fn seek_relative(&self, seconds: f64) -> Result<()> {
        let arg = seconds.to_string();
        self.mpv
            .command("seek", &[&arg, "relative"])
            .map_err(|err| anyhow::anyhow!("failed to seek by {seconds}s: {err}"))?;
        Ok(())
    }

    pub fn seek_absolute(&self, seconds: f64) -> Result<()> {
        let target = seconds.max(0.0);
        let arg = target.to_string();
        self.mpv
            .command("seek", &[&arg, "absolute"])
            .map_err(|err| anyhow::anyhow!("failed to seek to {target}s: {err}"))?;
        Ok(())
    }

    pub fn set_volume(&self, volume: f64) -> Result<f64> {
        let clamped = volume.clamp(MIN_VOLUME, MAX_VOLUME);
        self.mpv
            .set_property("volume", clamped)
            .map_err(|err| anyhow::anyhow!("failed to set volume to {clamped}: {err}"))?;
        Ok(clamped)
    }

    pub fn adjust_volume(&self, delta: f64) -> Result<f64> {
        self.set_volume(self.volume() + delta)
    }

    pub fn volume(&self) -> f64 {
        self.mpv.get_property::<f64>("volume").unwrap_or(100.0)
    }

    pub fn set_rate(&self, rate: f64) -> Result<f64> {
        let clamped = rate.clamp(MIN_RATE, MAX_RATE);
        self.mpv
            .set_property("speed", clamped)
            .map_err(|err| anyhow::anyhow!("failed to set playback rate to {clamped}: {err}"))?;
        Ok(clamped)
    }

    pub fn rate(&self) -> f64 {
        self.mpv.get_property::<f64>("speed").unwrap_or(1.0)
    }

    pub fn position(&self) -> f64 {
        self.mpv.get_property::<f64>("time-pos").unwrap_or(0.0)
    }

    pub fn duration(&self) -> f64 {
        self.mpv.get_property::<f64>("duration").unwrap_or(0.0)
    }

    pub fn add_to_queue(&mut self, path: PathBuf) -> Result<()> {
        self.queue.add(path);
        if self.status != PlaybackStatus::Stopped {
            self.sync_gapless_next()?;
        }
        Ok(())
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

    /// Polls libmpv for up to `timeout_secs` and translates lifecycle events.
    pub fn poll_event(&mut self, timeout_secs: f64) -> Result<Option<PlayerEvent>> {
        match self.mpv.wait_event(timeout_secs) {
            Some(Ok(Event::FileLoaded)) => {
                if self.status == PlaybackStatus::Playing {
                    self.sync_gapless_next()?;
                }
                Ok(Some(PlayerEvent::FileLoaded))
            }
            Some(Ok(Event::EndFile(reason))) => match reason {
                mpv_end_file_reason::Error => {
                    Ok(Some(PlayerEvent::PlaybackError("playback error".to_string())))
                }
                mpv_end_file_reason::Eof => {
                    if self.has_prefetched_next {
                        if let Some(next) = self.queue.next_track(true).map(Path::to_path_buf) {
                            return Ok(Some(PlayerEvent::TrackAdvanced(next)));
                        }
                    }
                    self.status = PlaybackStatus::Stopped;
                    self.has_prefetched_next = false;
                    Ok(Some(PlayerEvent::QueueEnded))
                }
                mpv_end_file_reason::Stop
                | mpv_end_file_reason::Quit
                | mpv_end_file_reason::Redirect
                | _ => Ok(None),
            },
            Some(Ok(Event::Shutdown)) => {
                self.status = PlaybackStatus::Stopped;
                self.has_prefetched_next = false;
                Ok(Some(PlayerEvent::Shutdown))
            }
            Some(Ok(_)) | None => Ok(None),
            Some(Err(err)) => bail!("mpv event error: {err}"),
        }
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
        let player = Player::new()?;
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
        let player = Player::new()?;
        assert_eq!(player.set_rate(10.0)?, 4.0);
        assert_eq!(player.rate(), 4.0);
        assert_eq!(player.set_rate(0.1)?, 0.25);
        assert_eq!(player.rate(), 0.25);
        assert_eq!(player.set_rate(1.5)?, 1.5);
        assert_eq!(player.rate(), 1.5);
        Ok(())
    }
}
