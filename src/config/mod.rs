//! Configuration, playlists, session persistence, and XDG directory helpers.

pub mod playlists;
pub mod session;
pub mod settings;

use std::env;
use std::path::PathBuf;

fn xdg_dir(env_var: &str, home_fallback: &str, tmp_fallback: &str) -> PathBuf {
    if let Some(dir) = env::var_os(env_var).filter(|v| !v.is_empty()) {
        return PathBuf::from(dir).join("reverie");
    }
    if let Some(home) = env::var_os("HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(home).join(home_fallback).join("reverie");
    }
    PathBuf::from(tmp_fallback)
}

pub fn cache_dir() -> PathBuf {
    xdg_dir("XDG_CACHE_HOME", ".cache", "/tmp/reverie-cache")
}

pub fn config_dir() -> PathBuf {
    xdg_dir("XDG_CONFIG_HOME", ".config", "/tmp/reverie-config")
}

pub fn theme_path() -> PathBuf {
    config_dir().join("theme.json")
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.json")
}

pub fn data_dir() -> PathBuf {
    xdg_dir("XDG_DATA_HOME", ".local/share", "/tmp/reverie-data")
}

pub fn library_cache_path() -> PathBuf {
    cache_dir().join("library_index.json")
}

pub fn cover_cache_dir() -> PathBuf {
    cache_dir().join("covers")
}

pub fn waveform_cache_dir() -> PathBuf {
    cache_dir().join("waveforms")
}

pub fn playlists_dir() -> PathBuf {
    data_dir().join("playlists")
}

pub fn session_path() -> PathBuf {
    data_dir().join("session.json")
}

pub fn favorites_path() -> PathBuf {
    data_dir().join("favorites.json")
}

pub fn history_path() -> PathBuf {
    data_dir().join("history.json")
}

/// Returns the user's Music directory if it exists.
pub fn default_music_dir() -> Option<PathBuf> {
    if let Some(dir) = env::var_os("XDG_MUSIC_DIR").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(dir);
        if p.is_dir() {
            return Some(p);
        }
    }
    if let Some(home) = env::var_os("HOME").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(home).join("Music");
        if p.is_dir() {
            return Some(p);
        }
    }
    None
}
