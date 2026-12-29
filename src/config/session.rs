//! Session persistence for resuming the last library, track, position, and settings.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::player::RepeatMode;

fn default_visualizer_fps() -> u32 {
    60
}

/// Persisted playback session saved on exit and track transitions.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionState {
    #[serde(default)]
    pub last_paths: Vec<PathBuf>,
    pub last_track: Option<PathBuf>,
    pub position_secs: f64,
    pub volume: f64,
    pub rate: f64,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    #[serde(default = "default_visualizer_fps")]
    pub visualizer_fps: u32,
}

impl SessionState {
    pub fn load(path: &Path) -> Option<Self> {
        let raw = fs::read_to_string(path).ok()?;
        serde_json::from_str(&raw).ok()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).with_context(|| {
                format!("failed to create session directory '{}'", parent.display())
            })?;
        }
        let json = serde_json::to_string_pretty(self).context("failed to serialize session")?;
        let tmp_path = path.with_extension("json.tmp");
        fs::write(&tmp_path, json)
            .with_context(|| format!("failed to write temp session '{}'", tmp_path.display()))?;
        fs::rename(&tmp_path, path)
            .with_context(|| format!("failed to finalize session '{}'", path.display()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_tmp_path(prefix: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("{prefix}_{nanos}/session.json"))
    }

    #[test]
    fn session_save_and_load_roundtrip() -> Result<()> {
        let path = unique_tmp_path("reverie_session_test");
        let state = SessionState {
            last_paths: vec![PathBuf::from("/music")],
            last_track: Some(PathBuf::from("/music/dawn.flac")),
            position_secs: 42.5,
            volume: 75.0,
            rate: 1.1,
            shuffle: true,
            repeat: RepeatMode::All,
            visualizer_fps: 60,
        };
        state.save(&path)?;
        assert_eq!(SessionState::load(&path), Some(state));

        if let Some(dir) = path.parent() {
            let _ = fs::remove_dir_all(dir);
        }
        Ok(())
    }
}
