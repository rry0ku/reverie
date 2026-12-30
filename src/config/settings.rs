//! Application settings, favorites, play history, and custom keybinding config.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// ReplayGain normalization mode passed to libmpv.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ReplayGainMode {
    #[default]
    Off,
    Track,
    Album,
}

impl ReplayGainMode {
    pub fn cycle(self) -> Self {
        match self {
            Self::Off => Self::Track,
            Self::Track => Self::Album,
            Self::Album => Self::Off,
        }
    }

    pub fn as_mpv_str(self) -> &'static str {
        match self {
            Self::Off => "no",
            Self::Track => "track",
            Self::Album => "album",
        }
    }
}

impl fmt::Display for ReplayGainMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Off => write!(f, "off"),
            Self::Track => write!(f, "track"),
            Self::Album => write!(f, "album"),
        }
    }
}

/// Online lyrics provider selection (Auto tries providers in order for the best synced match).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LyricsProvider {
    #[default]
    Auto,
    BetterLyrics,
    Unison,
    LyricsPlus,
    KuGou,
    Lrclib,
    YouTubeMusic,
}

impl LyricsProvider {
    pub fn cycle(self) -> Self {
        match self {
            Self::Auto => Self::BetterLyrics,
            Self::BetterLyrics => Self::Unison,
            Self::Unison => Self::LyricsPlus,
            Self::LyricsPlus => Self::KuGou,
            Self::KuGou => Self::Lrclib,
            Self::Lrclib => Self::YouTubeMusic,
            Self::YouTubeMusic => Self::Auto,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::BetterLyrics => "Better Lyrics",
            Self::Unison => "Unison",
            Self::LyricsPlus => "LyricsPlus",
            Self::KuGou => "KuGou",
            Self::Lrclib => "LRCLIB",
            Self::YouTubeMusic => "YouTube Music",
        }
    }

    pub fn cache_key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::BetterLyrics => "better_lyrics",
            Self::Unison => "unison",
            Self::LyricsPlus => "lyricsplus",
            Self::KuGou => "kugou",
            Self::Lrclib => "lrclib",
            Self::YouTubeMusic => "youtube_music",
        }
    }

    pub fn from_str_loose(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().as_str() {
            "auto" | "best" => Some(Self::Auto),
            "better" | "betterlyrics" | "better-lyrics" | "better_lyrics" | "bl" => {
                Some(Self::BetterLyrics)
            }
            "unison" => Some(Self::Unison),
            "lyricsplus" | "lyrics-plus" | "lyrics_plus" | "kpoe" | "lp" => Some(Self::LyricsPlus),
            "kugou" | "kg" => Some(Self::KuGou),
            "lrclib" | "lrc" => Some(Self::Lrclib),
            "ytm" | "ytmusic" | "youtube" | "youtube-music" | "youtube_music" | "yt" => {
                Some(Self::YouTubeMusic)
            }
            _ => None,
        }
    }
}

impl fmt::Display for LyricsProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.label())
    }
}

fn default_eq_preset() -> String {
    "Flat".to_string()
}

/// Persistent user configuration stored at `$XDG_CONFIG_HOME/reverie/config.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppConfig {
    #[serde(default)]
    pub library_paths: Vec<PathBuf>,
    #[serde(default)]
    pub replaygain: ReplayGainMode,
    #[serde(default)]
    pub crossfade_secs: u8,
    #[serde(default)]
    pub notifications: bool,
    #[serde(default = "default_eq_preset")]
    pub eq_preset: String,
    #[serde(default)]
    pub eq_bands: [i8; 5],
    #[serde(default)]
    pub chameleon_theme: bool,
    #[serde(default)]
    pub online_lyrics: bool,
    #[serde(default)]
    pub lyrics_provider: LyricsProvider,
    #[serde(default)]
    pub keybindings: HashMap<String, String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            library_paths: Vec::new(),
            replaygain: ReplayGainMode::Off,
            crossfade_secs: 0,
            notifications: false,
            eq_preset: default_eq_preset(),
            eq_bands: [0; 5],
            chameleon_theme: false,
            online_lyrics: false,
            lyrics_provider: LyricsProvider::Auto,
            keybindings: HashMap::new(),
        }
    }
}

fn write_json_atomic<T: Serialize>(path: &Path, value: &T, label: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create directory for {label}"))?;
    }
    let json = serde_json::to_string_pretty(value)
        .with_context(|| format!("failed to serialize {label}"))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json).with_context(|| format!("failed to write temp {label}"))?;
    fs::rename(&tmp, path).with_context(|| format!("failed to finalize {label}"))?;
    Ok(())
}

impl AppConfig {
    pub fn load(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        write_json_atomic(path, self, "config")
    }

    pub fn cycle_crossfade(&mut self) -> u8 {
        self.crossfade_secs = match self.crossfade_secs {
            0 => 2,
            1..=2 => 4,
            3..=4 => 6,
            _ => 0,
        };
        self.crossfade_secs
    }
}

/// Set of favorited/liked local track paths.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct FavoritesStore {
    paths: HashSet<PathBuf>,
}

impl FavoritesStore {
    pub fn load(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        write_json_atomic(path, self, "favorites")
    }

    #[allow(dead_code)]
    pub fn contains(&self, path: &Path) -> bool {
        self.paths.contains(path)
    }

    pub fn toggle(&mut self, path: &Path) -> bool {
        if self.paths.contains(path) {
            self.paths.remove(path);
            false
        } else {
            self.paths.insert(path.to_path_buf());
            true
        }
    }

    pub fn as_set(&self) -> &HashSet<PathBuf> {
        &self.paths
    }
}

/// Play count and recency metadata for a single track.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HistoryEntry {
    pub path: PathBuf,
    pub play_count: u32,
    pub last_played_secs: u64,
}

/// Play history store persisted to `$XDG_DATA_HOME/reverie/history.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct HistoryStore {
    entries: HashMap<PathBuf, HistoryEntry>,
}

impl HistoryStore {
    pub fn load(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        write_json_atomic(path, self, "history")
    }

    pub fn record_play(&mut self, path: &Path) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let entry = self
            .entries
            .entry(path.to_path_buf())
            .or_insert_with(|| HistoryEntry {
                path: path.to_path_buf(),
                play_count: 0,
                last_played_secs: 0,
            });
        entry.play_count = entry.play_count.saturating_add(1);
        entry.last_played_secs = now;
    }

    pub fn play_count(&self, path: &Path) -> u32 {
        self.entries.get(path).map(|e| e.play_count).unwrap_or(0)
    }

    pub fn last_played_secs(&self, path: &Path) -> u64 {
        self.entries
            .get(path)
            .map(|e| e.last_played_secs)
            .unwrap_or(0)
    }

    #[allow(dead_code)]
    pub fn recent_paths(&self, limit: usize) -> Vec<PathBuf> {
        let mut items: Vec<&HistoryEntry> = self.entries.values().collect();
        items.sort_by(|a, b| b.last_played_secs.cmp(&a.last_played_secs));
        items
            .into_iter()
            .take(limit)
            .map(|e| e.path.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_tmp_dir(prefix: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("{prefix}_{nanos}"))
    }

    #[test]
    fn config_roundtrip_and_cycles() -> Result<()> {
        let dir = unique_tmp_dir("reverie_cfg_test");
        let path = dir.join("config.json");
        let mut cfg = AppConfig::default();
        assert_eq!(cfg.replaygain.cycle(), ReplayGainMode::Track);
        assert_eq!(cfg.cycle_crossfade(), 2);
        assert_eq!(cfg.cycle_crossfade(), 4);
        cfg.replaygain = ReplayGainMode::Album;
        cfg.notifications = true;
        cfg.eq_bands = [3, 1, 0, 2, 4];
        cfg.keybindings
            .insert("z".to_string(), "toggle_mute".to_string());
        cfg.save(&path)?;

        let loaded = AppConfig::load(&path);
        assert_eq!(loaded, cfg);
        assert_eq!(LyricsProvider::Auto.cycle(), LyricsProvider::BetterLyrics);
        assert_eq!(LyricsProvider::YouTubeMusic.cycle(), LyricsProvider::Auto);
        assert_eq!(
            LyricsProvider::from_str_loose("better-lyrics"),
            Some(LyricsProvider::BetterLyrics)
        );
        assert_eq!(
            LyricsProvider::from_str_loose("kpoe"),
            Some(LyricsProvider::LyricsPlus)
        );
        assert_eq!(
            LyricsProvider::from_str_loose("ytm"),
            Some(LyricsProvider::YouTubeMusic)
        );
        assert_eq!(LyricsProvider::from_str_loose("unknown"), None);
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn favorites_and_history_roundtrip() -> Result<()> {
        let dir = unique_tmp_dir("reverie_fav_hist_test");
        let fav_path = dir.join("favorites.json");
        let hist_path = dir.join("history.json");
        let track = PathBuf::from("/music/dawn.flac");

        let mut fav = FavoritesStore::default();
        assert!(fav.toggle(&track));
        assert!(fav.contains(&track));
        fav.save(&fav_path)?;
        assert!(FavoritesStore::load(&fav_path).contains(&track));
        assert!(!fav.toggle(&track));

        let mut hist = HistoryStore::default();
        hist.record_play(&track);
        hist.record_play(&track);
        hist.save(&hist_path)?;
        let loaded = HistoryStore::load(&hist_path);
        assert_eq!(loaded.play_count(&track), 2);
        assert_eq!(loaded.recent_paths(5), vec![track]);

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }
}
