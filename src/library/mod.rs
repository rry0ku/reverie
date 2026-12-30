//! Recursive library scanning, metadata extraction, and JSON index caching.

pub mod lyrics;
pub mod metadata;
pub mod search;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

pub use lyrics::{Lyrics, LyricsLoader, LyricsQuery, load_cached_lyrics, load_lyrics};
pub use metadata::{Track, extract_metadata, file_stat, path_to_file_url, write_track_tags};
pub use search::fuzzy_search_tracks;

const CACHE_VERSION: u32 = 4;

const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "flac", "ogg", "oga", "opus", "m4a", "m4b", "aac", "wav", "aiff", "aif", "wma", "wv",
    "ape", "mpc", "mp4", "mka", "webm", "alac", "ac3", "dts", "dsf", "dff", "spx", "tta", "amr",
    "caf", "au", "snd", "mod", "xm", "s3m", "it",
];

/// Returns `true` if `path` has a recognized audio file extension (case-insensitive).
pub fn is_audio_file(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    AUDIO_EXTENSIONS
        .iter()
        .any(|known| ext.eq_ignore_ascii_case(known))
}

#[derive(Debug, Serialize, Deserialize)]
struct LibraryCache {
    version: u32,
    entries: HashMap<PathBuf, Track>,
}

impl Default for LibraryCache {
    fn default() -> Self {
        Self {
            version: CACHE_VERSION,
            entries: HashMap::new(),
        }
    }
}

impl LibraryCache {
    fn load(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        let Ok(cache) = serde_json::from_str::<Self>(&raw) else {
            return Self::default();
        };
        if cache.version != CACHE_VERSION {
            return Self::default();
        }
        cache
    }

    fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).with_context(|| {
                format!("failed to create cache directory '{}'", parent.display())
            })?;
        }
        let json =
            serde_json::to_string(self).context("failed to serialize library index cache")?;
        let tmp_path = path.with_extension("json.tmp");
        fs::write(&tmp_path, json).with_context(|| {
            format!("failed to write temporary cache '{}'", tmp_path.display())
        })?;
        fs::rename(&tmp_path, path)
            .with_context(|| format!("failed to finalize cache '{}'", path.display()))?;
        Ok(())
    }
}

/// Indexed collection of local audio tracks.
#[derive(Debug, Clone, Default)]
pub struct Library {
    tracks: Vec<Track>,
    by_path: HashMap<PathBuf, usize>,
}

impl Library {
    /// Scans the provided files and directories recursively, using the JSON cache for unchanged files.
    #[cfg(test)]
    pub fn scan_paths(roots: &[PathBuf], cache_path: &Path, cover_dir: &Path) -> Result<Self> {
        let never = AtomicBool::new(false);
        Self::scan_paths_cancellable(roots, cache_path, cover_dir, &never)
    }

    /// Scans paths recursively while honoring a cancellation flag so aborted scans never persist cache writes.
    pub fn scan_paths_cancellable(
        roots: &[PathBuf],
        cache_path: &Path,
        cover_dir: &Path,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        for root in roots {
            if !root.exists() {
                bail!("path does not exist: {}", root.display());
            }
        }

        let mut cache = LibraryCache::load(cache_path);
        let mut cache_dirty = false;
        let mut seen = HashSet::new();
        let mut tracks = Vec::new();

        for root in roots {
            if cancel.load(Ordering::Relaxed) {
                return Ok(Self::default());
            }
            if root.is_file() {
                let canonical = fs::canonicalize(root).unwrap_or_else(|_| root.clone());
                if seen.insert(canonical.clone()) {
                    let (track, updated) =
                        load_or_extract(&canonical, &mut cache, cover_dir);
                    if updated {
                        cache_dirty = true;
                    }
                    tracks.push(track);
                }
            } else if root.is_dir() {
                for entry in WalkDir::new(root).follow_links(true).into_iter().flatten() {
                    if cancel.load(Ordering::Relaxed) {
                        return Ok(Self::default());
                    }
                    let path = entry.path();
                    if !path.is_file() || !is_audio_file(path) {
                        continue;
                    }
                    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
                    if seen.insert(canonical.clone()) {
                        let (track, updated) =
                            load_or_extract(&canonical, &mut cache, cover_dir);
                        if updated {
                            cache_dirty = true;
                        }
                        tracks.push(track);
                    }
                }
            }
        }

        if cancel.load(Ordering::Relaxed) {
            return Ok(Self::default());
        }

        sort_tracks(&mut tracks);

        let before_len = cache.entries.len();
        cache.entries.retain(|path, _| path.is_file());
        if cache.entries.len() != before_len {
            cache_dirty = true;
        }

        if cache_dirty && !cancel.load(Ordering::Relaxed) {
            let _ = cache.save(cache_path);
        }

        let mut by_path = HashMap::with_capacity(tracks.len());
        for (idx, track) in tracks.iter().enumerate() {
            by_path.insert(track.path.clone(), idx);
        }

        Ok(Self { tracks, by_path })
    }

    /// Loads matching tracks straight from the JSON cache with zero filesystem walking.
    pub fn load_cached_for_paths(roots: &[PathBuf], cache_path: &Path) -> Self {
        let cache = LibraryCache::load(cache_path);
        if cache.entries.is_empty() {
            return Self::default();
        }
        let canon_roots: Vec<PathBuf> = roots
            .iter()
            .map(|r| fs::canonicalize(r).unwrap_or_else(|_| r.clone()))
            .collect();

        let mut tracks: Vec<Track> = cache
            .entries
            .into_values()
            .filter(|t| {
                canon_roots
                    .iter()
                    .any(|root| t.path == *root || t.path.starts_with(root))
                    && t.path.is_file()
            })
            .map(|mut t| {
                if t.cover_art_path.as_deref().is_some_and(|p| !p.is_file()) {
                    t.cover_art_path = None;
                }
                t
            })
            .collect();
        sort_tracks(&mut tracks);

        let mut by_path = HashMap::with_capacity(tracks.len());
        for (idx, track) in tracks.iter().enumerate() {
            by_path.insert(track.path.clone(), idx);
        }
        Self { tracks, by_path }
    }

    /// Spawns a cancellable recursive library scan on a background thread.
    pub fn spawn_background_scan(
        roots: Vec<PathBuf>,
        cache_path: PathBuf,
        cover_dir: PathBuf,
    ) -> (Arc<AtomicBool>, std::sync::mpsc::Receiver<Result<Self>>) {
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let result =
                Self::scan_paths_cancellable(&roots, &cache_path, &cover_dir, &worker_cancel);
            if !worker_cancel.load(Ordering::Relaxed) {
                let _ = tx.send(result);
            }
        });
        (cancel, rx)
    }

    /// Computes a fast order-independent metadata fingerprint of all audio files under `roots`.
    pub fn fingerprint_paths(roots: &[PathBuf]) -> u64 {
        fn fnv1a(mut h: u64, bytes: &[u8]) -> u64 {
            for &b in bytes {
                h ^= b as u64;
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
            h
        }

        let mut acc: u64 = 0;
        let mut count: u64 = 0;
        for root in roots {
            if root.is_file() {
                if is_audio_file(root) {
                    let (mtime, size) = file_stat(root);
                    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
                    h = fnv1a(h, root.to_string_lossy().as_bytes());
                    h = fnv1a(h, &mtime.to_le_bytes());
                    h = fnv1a(h, &size.to_le_bytes());
                    acc = acc.wrapping_add(h);
                    count = count.wrapping_add(1);
                }
            } else if root.is_dir() {
                for entry in WalkDir::new(root).follow_links(true).into_iter().flatten() {
                    let path = entry.path();
                    if !path.is_file() || !is_audio_file(path) {
                        continue;
                    }
                    let (mtime, size) = file_stat(path);
                    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
                    h = fnv1a(h, path.to_string_lossy().as_bytes());
                    h = fnv1a(h, &mtime.to_le_bytes());
                    h = fnv1a(h, &size.to_le_bytes());
                    acc = acc.wrapping_add(h);
                    count = count.wrapping_add(1);
                }
            }
        }
        fnv1a(acc ^ 0x9e37_79b9_7f4a_7c15, &count.to_le_bytes())
    }

    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    #[allow(dead_code)]
    pub fn len(&self) -> usize {
        self.tracks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }

    pub fn get_by_path(&self, path: &Path) -> Option<&Track> {
        self.by_path
            .get(path)
            .and_then(|&idx| self.tracks.get(idx))
    }

    pub fn paths(&self) -> Vec<PathBuf> {
        self.tracks.iter().map(|t| t.path.clone()).collect()
    }

    #[allow(dead_code)]
    pub fn add_track(&mut self, track: Track) {
        if let Some(&idx) = self.by_path.get(&track.path) {
            if let Some(slot) = self.tracks.get_mut(idx) {
                *slot = track;
            }
            return;
        }
        let idx = self.tracks.len();
        self.by_path.insert(track.path.clone(), idx);
        self.tracks.push(track);
    }
}

fn load_or_extract(path: &Path, cache: &mut LibraryCache, cover_dir: &Path) -> (Track, bool) {
    let (mtime_secs, file_size) = file_stat(path);
    if let Some(cached) = cache.entries.get(path) {
        let cover_ok = cached
            .cover_art_path
            .as_deref()
            .map(Path::is_file)
            .unwrap_or(true);
        if cached.mtime_secs == mtime_secs && cached.file_size == file_size && cover_ok {
            return (cached.clone(), false);
        }
    }

    let track = extract_metadata(path, cover_dir);
    cache.entries.insert(path.to_path_buf(), track.clone());
    (track, true)
}

fn sort_tracks(tracks: &mut [Track]) {
    tracks.sort_by(|a, b| {
        let artist_a = a
            .artist
            .as_deref()
            .or(a.album_artist.as_deref())
            .unwrap_or("")
            .to_lowercase();
        let artist_b = b
            .artist
            .as_deref()
            .or(b.album_artist.as_deref())
            .unwrap_or("")
            .to_lowercase();
        let album_a = a.album.as_deref().unwrap_or("").to_lowercase();
        let album_b = b.album.as_deref().unwrap_or("").to_lowercase();
        let title_a = a.title.to_lowercase();
        let title_b = b.title.to_lowercase();

        artist_a
            .is_empty()
            .cmp(&artist_b.is_empty())
            .then_with(|| artist_a.cmp(&artist_b))
            .then_with(|| album_a.cmp(&album_b))
            .then_with(|| a.track_number.cmp(&b.track_number))
            .then_with(|| title_a.cmp(&title_b))
            .then_with(|| a.path.cmp(&b.path))
    });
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
    fn recognizes_audio_extensions_case_insensitively() {
        assert!(is_audio_file(Path::new("song.mp3")));
        assert!(is_audio_file(Path::new("song.FLAC")));
        assert!(is_audio_file(Path::new("track.Opus")));
        assert!(is_audio_file(Path::new("audio.m4a")));
        assert!(!is_audio_file(Path::new("notes.txt")));
        assert!(!is_audio_file(Path::new("cover.jpg")));
        assert!(!is_audio_file(Path::new("README")));
    }

    #[test]
    fn scan_paths_discovers_recursively_and_writes_cache() -> Result<()> {
        let dir = unique_tmp_dir("reverie_lib_test");
        let nested = dir.join("album");
        fs::create_dir_all(&nested)?;

        let audio1 = dir.join("alpha.wav");
        let audio2 = nested.join("beta.flac");
        let ignored = nested.join("cover.png");
        fs::write(&audio1, b"not-really-wav")?;
        fs::write(&audio2, b"not-really-flac")?;
        fs::write(&ignored, b"png")?;

        let cache_path = dir.join("cache").join("library_index.json");
        let cover_dir = dir.join("cache").join("covers");

        let lib = Library::scan_paths(&[dir.clone()], &cache_path, &cover_dir)?;
        assert_eq!(lib.len(), 2);
        assert!(cache_path.is_file());

        // Second scan should succeed and reuse the cache cleanly.
        let lib2 = Library::scan_paths(&[dir.clone()], &cache_path, &cover_dir)?;
        assert_eq!(lib2.len(), 2);
        assert_eq!(lib.paths(), lib2.paths());

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn load_cached_for_paths_filters_matching_roots() -> Result<()> {
        let dir = unique_tmp_dir("reverie_cached_lib_test");
        let sub_a = dir.join("a");
        let sub_b = dir.join("b");
        fs::create_dir_all(&sub_a)?;
        fs::create_dir_all(&sub_b)?;
        let f_a = sub_a.join("one.wav");
        let f_b = sub_b.join("two.wav");
        fs::write(&f_a, b"x")?;
        fs::write(&f_b, b"y")?;

        let cache_path = dir.join("library_index.json");
        let cover_dir = dir.join("covers");
        let _ = Library::scan_paths(&[dir.clone()], &cache_path, &cover_dir)?;

        let only_a = Library::load_cached_for_paths(&[sub_a], &cache_path);
        assert_eq!(only_a.len(), 1);
        assert!(only_a.tracks()[0].path.ends_with("one.wav"));

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn scan_prunes_deleted_files_and_load_cached_clears_missing_cover() -> Result<()> {
        let dir = unique_tmp_dir("reverie_prune_test");
        fs::create_dir_all(&dir)?;
        let f1 = dir.join("keep.wav");
        let f2 = dir.join("gone.wav");
        fs::write(&f1, b"a")?;
        fs::write(&f2, b"b")?;

        let cache_path = dir.join("library_index.json");
        let cover_dir = dir.join("covers");
        let lib = Library::scan_paths(&[dir.clone()], &cache_path, &cover_dir)?;
        assert_eq!(lib.len(), 2);

        // Inject a missing cover path into the cache for keep.wav, then remove gone.wav.
        let mut cache = LibraryCache::load(&cache_path);
        let missing_cover = cover_dir.join("missing.jpg");
        if let Some(entry) = cache.entries.get_mut(&f1) {
            entry.cover_art_path = Some(missing_cover);
        }
        cache.save(&cache_path)?;
        fs::remove_file(&f2)?;

        let cached_only = Library::load_cached_for_paths(&[dir.clone()], &cache_path);
        assert_eq!(cached_only.len(), 1);
        assert!(cached_only.tracks()[0].cover_art_path.is_none());

        let rescanned = Library::scan_paths(&[dir.clone()], &cache_path, &cover_dir)?;
        assert_eq!(rescanned.len(), 1);
        let pruned_cache = LibraryCache::load(&cache_path);
        assert_eq!(pruned_cache.entries.len(), 1);
        assert!(pruned_cache.entries.contains_key(&f1));
        assert!(!pruned_cache.entries.contains_key(&f2));

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn cancelled_scan_does_not_write_cache() -> Result<()> {
        let dir = unique_tmp_dir("reverie_cancel_scan_test");
        fs::create_dir_all(&dir)?;
        let f1 = dir.join("song.wav");
        fs::write(&f1, b"x")?;

        let cache_path = dir.join("library_index.json");
        let cover_dir = dir.join("covers");
        let cancel = AtomicBool::new(true);

        let lib = Library::scan_paths_cancellable(&[dir.clone()], &cache_path, &cover_dir, &cancel)?;
        assert!(lib.is_empty());
        assert!(!cache_path.exists());

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn fingerprint_changes_when_audio_file_added_or_removed() -> Result<()> {
        let dir = unique_tmp_dir("reverie_fp_test");
        fs::create_dir_all(&dir)?;
        let f1 = dir.join("one.wav");
        fs::write(&f1, b"abc")?;

        let fp1 = Library::fingerprint_paths(&[dir.clone()]);
        // Non-audio file must not change the fingerprint.
        fs::write(dir.join("notes.txt"), b"hello")?;
        assert_eq!(Library::fingerprint_paths(&[dir.clone()]), fp1);

        let f2 = dir.join("two.wav");
        fs::write(&f2, b"xyz")?;
        let fp2 = Library::fingerprint_paths(&[dir.clone()]);
        assert_ne!(fp2, fp1);

        fs::remove_file(&f2)?;
        assert_eq!(Library::fingerprint_paths(&[dir.clone()]), fp1);

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }
}
