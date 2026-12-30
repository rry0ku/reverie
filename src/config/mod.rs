//! Configuration, playlists, session persistence, and XDG directory helpers.

pub mod playlists;
pub mod session;
pub mod settings;

use std::env;
use std::path::{Path, PathBuf};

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

/// Reboot-cleared runtime directory (`$XDG_RUNTIME_DIR/reverie`, falling back to `/tmp/reverie-runtime`).
pub fn runtime_cache_dir() -> PathBuf {
    if let Some(dir) = env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(dir).join("reverie");
    }
    env::temp_dir().join("reverie-runtime")
}

pub fn cover_cache_dir() -> PathBuf {
    runtime_cache_dir().join("covers")
}

pub fn lyrics_cache_dir() -> PathBuf {
    runtime_cache_dir().join("lyrics")
}

fn cleanup_legacy_dir(legacy: &Path, current: &Path) {
    if legacy != current && legacy.exists() {
        let _ = std::fs::remove_dir_all(legacy);
    }
}

/// Removes legacy persistent `covers/`, `waveforms/`, and `lyrics/` caches moved to `runtime_cache_dir()`.
pub fn cleanup_legacy_caches() {
    for sub in ["covers", "waveforms", "lyrics"] {
        cleanup_legacy_dir(&cache_dir().join(sub), &runtime_cache_dir().join(sub));
    }
}

fn reset_dirs(dirs: &[PathBuf]) {
    for dir in dirs {
        if dir.exists() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// Deletes all reverie cache, runtime, config, and data directories (never touches user music files).
pub fn reset_all_data() {
    reset_dirs(&[cache_dir(), runtime_cache_dir(), config_dir(), data_dir()]);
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn ephemeral_caches_live_in_runtime_cache_dir() {
        let rt = runtime_cache_dir();
        assert_eq!(cover_cache_dir(), rt.join("covers"));
        assert_eq!(lyrics_cache_dir(), rt.join("lyrics"));
    }

    #[test]
    fn cleanup_legacy_dir_removes_old_and_keeps_current() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let base = env::temp_dir().join(format!("reverie_legacy_cleanup_{nanos}"));
        let legacy = base.join("legacy_covers");
        let current = base.join("runtime_covers");
        let _ = std::fs::create_dir_all(&legacy);
        let _ = std::fs::create_dir_all(&current);
        let _ = std::fs::write(legacy.join("old.jpg"), b"x");
        let _ = std::fs::write(current.join("new.jpg"), b"y");

        cleanup_legacy_dir(&legacy, &current);
        assert!(!legacy.exists());
        assert!(current.exists());

        // Calling with identical paths must be a no-op.
        cleanup_legacy_dir(&current, &current);
        assert!(current.exists());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn reset_dirs_deletes_all_cache_and_data_dirs() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let base = env::temp_dir().join(format!("reverie_reset_dirs_{nanos}"));
        let d_cache = base.join("cache");
        let d_rt = base.join("runtime");
        let d_cfg = base.join("config");
        let d_data = base.join("data");
        let d_missing = base.join("does_not_exist");
        for d in [&d_cache, &d_rt, &d_cfg, &d_data] {
            let _ = std::fs::create_dir_all(d);
            let _ = std::fs::write(d.join("item"), b"x");
        }

        reset_dirs(&[
            d_cache.clone(),
            d_rt.clone(),
            d_cfg.clone(),
            d_data.clone(),
            d_missing,
        ]);
        for d in [&d_cache, &d_rt, &d_cfg, &d_data] {
            assert!(!d.exists());
        }

        let _ = std::fs::remove_dir_all(&base);
    }
}
