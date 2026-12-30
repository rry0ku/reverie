//! Playlist persistence stored as JSON files under the XDG data directory.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

/// Serialized playlist containing a display name and ordered local track paths.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlaylistFile {
    pub name: String,
    pub tracks: Vec<PathBuf>,
}

/// Sanitizes a playlist name into a safe single-segment filename stem.
pub fn sanitize_name(name: &str) -> String {
    let trimmed = name.trim();
    let mut out = String::with_capacity(trimmed.len());
    for ch in trimmed.chars() {
        if ch.is_alphanumeric() || matches!(ch, ' ' | '-' | '_' | '.') {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    out.trim_matches('.').trim().to_string()
}

fn playlist_file_path(dir: &Path, name: &str) -> Result<PathBuf> {
    let safe = sanitize_name(name);
    if safe.is_empty() {
        bail!("playlist name cannot be empty");
    }
    Ok(dir.join(format!("{safe}.json")))
}

/// Lists all valid `*.json` playlists inside `dir`, sorted alphabetically by name.
pub fn list_playlists(dir: &Path) -> Vec<PlaylistFile> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut playlists = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        if let Ok(pl) = serde_json::from_str::<PlaylistFile>(&raw) {
            playlists.push(pl);
        }
    }
    playlists.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    playlists
}

/// Saves (or overwrites) a playlist atomically.
pub fn save_playlist(dir: &Path, name: &str, tracks: &[PathBuf]) -> Result<PlaylistFile> {
    let clean_name = name.trim().to_string();
    if clean_name.is_empty() {
        bail!("playlist name cannot be empty");
    }
    let path = playlist_file_path(dir, &clean_name)?;
    fs::create_dir_all(dir)
        .with_context(|| format!("failed to create playlists dir '{}'", dir.display()))?;

    let pl = PlaylistFile {
        name: clean_name,
        tracks: tracks.to_vec(),
    };
    let json = serde_json::to_string_pretty(&pl).context("failed to serialize playlist")?;
    let tmp_path = path.with_extension("json.tmp");
    fs::write(&tmp_path, json)
        .with_context(|| format!("failed to write temp playlist '{}'", tmp_path.display()))?;
    fs::rename(&tmp_path, &path)
        .with_context(|| format!("failed to finalize playlist '{}'", path.display()))?;
    Ok(pl)
}

#[allow(dead_code)]
pub fn load_playlist(dir: &Path, name: &str) -> Result<PlaylistFile> {
    let path = playlist_file_path(dir, name)?;
    let raw = fs::read_to_string(&path)
        .with_context(|| format!("failed to read playlist '{}'", path.display()))?;
    let pl: PlaylistFile = serde_json::from_str(&raw)
        .with_context(|| format!("failed to parse playlist '{}'", path.display()))?;
    Ok(pl)
}

/// Deletes a playlist file by name. Returns `true` if a file was removed.
pub fn delete_playlist(dir: &Path, name: &str) -> Result<bool> {
    let path = playlist_file_path(dir, name)?;
    if !path.exists() {
        return Ok(false);
    }
    fs::remove_file(&path)
        .with_context(|| format!("failed to delete playlist '{}'", path.display()))?;
    Ok(true)
}

/// Exports a playlist as an extended `.m3u8` file inside `dir`.
pub fn export_m3u8(dir: &Path, pl: &PlaylistFile) -> Result<PathBuf> {
    let safe = sanitize_name(&pl.name);
    if safe.is_empty() {
        bail!("playlist name cannot be empty");
    }
    fs::create_dir_all(dir)
        .with_context(|| format!("failed to create playlists dir '{}'", dir.display()))?;
    let path = dir.join(format!("{safe}.m3u8"));
    let mut out = String::from("#EXTM3U\n");
    for track in &pl.tracks {
        out.push_str(&track.to_string_lossy());
        out.push('\n');
    }
    fs::write(&path, out).with_context(|| format!("failed to write '{}'", path.display()))?;
    Ok(path)
}

/// Imports an `.m3u` or `.m3u8` file into `playlists_dir` as a JSON playlist.
pub fn import_m3u(m3u_path: &Path, playlists_dir: &Path) -> Result<PlaylistFile> {
    let raw = fs::read_to_string(m3u_path)
        .with_context(|| format!("failed to read '{}'", m3u_path.display()))?;
    let base_dir = m3u_path.parent().unwrap_or_else(|| Path::new("."));
    let mut tracks = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let candidate = PathBuf::from(trimmed);
        let resolved = if candidate.is_absolute() {
            candidate
        } else {
            base_dir.join(candidate)
        };
        if resolved.is_file() {
            tracks.push(fs::canonicalize(&resolved).unwrap_or(resolved));
        }
    }
    let name = m3u_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Imported".to_string());
    save_playlist(playlists_dir, &name, &tracks)
}

/// Scans `search_dir` for top-level `.m3u`/`.m3u8` files and imports them into `playlists_dir`.
pub fn import_m3u_from_dir(search_dir: &Path, playlists_dir: &Path) -> usize {
    let Ok(entries) = fs::read_dir(search_dir) else {
        return 0;
    };
    let mut count = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let is_m3u = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("m3u") || e.eq_ignore_ascii_case("m3u8"))
            .unwrap_or(false);
        if is_m3u && import_m3u(&path, playlists_dir).is_ok() {
            count += 1;
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_tmp_dir(prefix: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("{prefix}_{nanos}"))
    }

    #[test]
    fn sanitize_name_strips_path_separators() {
        assert_eq!(sanitize_name("  Late Night/Mix  "), "Late Night_Mix");
        assert_eq!(sanitize_name(".."), "");
    }

    #[test]
    fn save_list_load_delete_roundtrip() -> Result<()> {
        let dir = unique_tmp_dir("reverie_playlist_test");
        let tracks = vec![PathBuf::from("/music/a.flac"), PathBuf::from("/music/b.mp3")];

        let saved = save_playlist(&dir, "Chill", &tracks)?;
        assert_eq!(saved.name, "Chill");
        assert_eq!(list_playlists(&dir).len(), 1);

        let loaded = load_playlist(&dir, "Chill")?;
        assert_eq!(loaded, saved);

        assert!(delete_playlist(&dir, "Chill")?);
        assert!(!delete_playlist(&dir, "Chill")?);
        assert!(list_playlists(&dir).is_empty());

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn export_and_import_m3u8_roundtrip() -> Result<()> {
        let dir = unique_tmp_dir("reverie_m3u_test");
        fs::create_dir_all(&dir)?;
        let f1 = dir.join("one.mp3");
        let f2 = dir.join("two.flac");
        fs::write(&f1, b"")?;
        fs::write(&f2, b"")?;

        let pl = PlaylistFile {
            name: "Road Trip".to_string(),
            tracks: vec![f1.clone(), f2.clone()],
        };
        let exported = export_m3u8(&dir, &pl)?;
        assert!(exported.is_file());

        let imported = import_m3u(&exported, &dir)?;
        assert_eq!(imported.name, "Road Trip");
        assert_eq!(imported.tracks.len(), 2);

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }
}
