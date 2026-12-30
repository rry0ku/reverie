//! Audio metadata and embedded cover art extraction powered by lofty.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use lofty::picture::{MimeType, PictureType};
use lofty::prelude::{Accessor, AudioFile, TaggedFileExt};
use lofty::tag::ItemKey;
use serde::{Deserialize, Serialize};

/// Metadata for a single local audio track.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Track {
    pub path: PathBuf,
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub genre: Option<String>,
    pub track_number: Option<u32>,
    pub duration_ms: u64,
    pub mtime_secs: u64,
    pub file_size: u64,
    pub cover_art_path: Option<PathBuf>,
    #[serde(default)]
    pub bitrate_kbps: Option<u32>,
    #[serde(default)]
    pub sample_rate_hz: Option<u32>,
    #[serde(default)]
    pub channels: Option<u8>,
}

impl Track {
    pub fn display_title(&self) -> &str {
        &self.title
    }

    #[allow(dead_code)]
    pub fn display_artist(&self) -> &str {
        self.artist.as_deref().unwrap_or("Unknown Artist")
    }

    pub fn duration_secs(&self) -> f64 {
        self.duration_ms as f64 / 1000.0
    }

    #[allow(dead_code)]
    pub fn file_url(&self) -> String {
        path_to_file_url(&self.path)
    }

    #[allow(dead_code)]
    pub fn cover_art_url(&self) -> Option<String> {
        self.cover_art_path.as_deref().map(path_to_file_url)
    }

    #[allow(dead_code)]
    pub fn format_label(&self) -> String {
        match &self.artist {
            Some(artist) if !artist.is_empty() => format!("{artist} - {}", self.title),
            _ => self.title.clone(),
        }
    }
}

/// Converts a local filesystem path into a percent-encoded `file://` URL.
#[allow(dead_code)]
pub fn path_to_file_url(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let mut url = String::with_capacity("file://".len() + raw.len());
    url.push_str("file://");
    for byte in raw.as_bytes() {
        let is_unreserved = byte.is_ascii_alphanumeric()
            || matches!(*byte, b'/' | b'-' | b'_' | b'.' | b'~');
        if is_unreserved {
            url.push(*byte as char);
        } else {
            url.push('%');
            let hex = b"0123456789ABCDEF";
            url.push(hex[(byte >> 4) as usize] as char);
            url.push(hex[(byte & 0x0f) as usize] as char);
        }
    }
    url
}

/// Reads file stat `(mtime_secs, file_size)` safely, defaulting to `(0, 0)` on failure.
pub fn file_stat(path: &Path) -> (u64, u64) {
    match fs::metadata(path) {
        Ok(meta) => {
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            (mtime, meta.len())
        }
        Err(_) => (0, 0),
    }
}

fn filename_fallback(path: &Path) -> String {
    path.file_stem()
        .or_else(|| path.file_name())
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Unknown".to_string())
}

fn non_empty(value: Option<std::borrow::Cow<'_, str>>) -> Option<String> {
    value
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn mime_extension(mime: Option<&MimeType>) -> &'static str {
    match mime {
        Some(MimeType::Jpeg) => "jpg",
        Some(MimeType::Png) => "png",
        Some(MimeType::Gif) => "gif",
        Some(MimeType::Bmp) => "bmp",
        Some(MimeType::Tiff) => "tiff",
        _ => "img",
    }
}

fn cache_cover_art(
    pictures: &[lofty::picture::Picture],
    cover_dir: &Path,
) -> Option<PathBuf> {
    let pic = pictures
        .iter()
        .find(|p| p.pic_type() == PictureType::CoverFront)
        .or_else(|| pictures.first())?;
    let data = pic.data();
    if data.is_empty() {
        return None;
    }

    let hash = fnv1a_64(data);
    let ext = mime_extension(pic.mime_type());
    let dest = cover_dir.join(format!("{hash:016x}.{ext}"));

    if dest.is_file() {
        return Some(dest);
    }
    if fs::create_dir_all(cover_dir).is_err() {
        return None;
    }
    if fs::write(&dest, data).is_err() {
        return None;
    }
    Some(dest)
}

fn looks_like_youtube_id(id: &str) -> bool {
    if id.len() != 11
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return false;
    }
    let has_digit = id.bytes().any(|b| b.is_ascii_digit());
    let has_upper = id.bytes().any(|b| b.is_ascii_uppercase());
    let has_lower = id.bytes().any(|b| b.is_ascii_lowercase());
    let has_dash_or_underscore = id.bytes().any(|b| b == b'-' || b == b'_');
    (has_digit && (has_upper || has_lower))
        || (has_upper && has_lower && has_dash_or_underscore)
}

/// Strips a trailing 11-character YouTube video ID (`-<id>` or ` [<id>]`).
pub fn strip_youtube_id(raw: &str) -> &str {
    let trimmed = raw.trim_end();
    if trimmed.len() >= 13 {
        let id_start = trimmed.len() - 11;
        let sep_idx = id_start - 1;
        if trimmed.is_char_boundary(sep_idx)
            && trimmed.as_bytes()[sep_idx] == b'-'
            && looks_like_youtube_id(&trimmed[id_start..])
        {
            let before = &trimmed[..sep_idx];
            if before
                .chars()
                .last()
                .map(|c| !c.is_whitespace())
                .unwrap_or(false)
            {
                return before.trim_end();
            }
        }
    }
    if trimmed.len() >= 14 && trimmed.ends_with(']') {
        let id_end = trimmed.len() - 1;
        let id_start = id_end - 11;
        let open_idx = id_start - 1;
        if trimmed.is_char_boundary(open_idx)
            && trimmed.as_bytes()[open_idx] == b'['
            && looks_like_youtube_id(&trimmed[id_start..id_end])
        {
            return trimmed[..open_idx].trim_end();
        }
    }
    trimmed
}

fn is_version_modifier(rhs: &str) -> bool {
    let lower = rhs
        .trim()
        .trim_start_matches(['(', '[', '{'])
        .trim_start()
        .to_lowercase();
    if lower.is_empty() {
        return true;
    }
    const MODIFIERS: &[&str] = &[
        "slowed",
        "sped up",
        "speed up",
        "super slowed",
        "ultra slowed",
        "reverb",
        "nightcore",
        "remix",
        "instrumental",
        "lyrics",
        "lyric video",
        "audio",
        "official",
        "live",
        "acoustic",
        "demo",
        "edit",
        "version",
        "extended",
        "clean",
        "explicit",
        "full",
    ];
    MODIFIERS.iter().any(|m| {
        lower == *m
            || lower
                .strip_prefix(m)
                .and_then(|rest| rest.chars().next())
                .map(|c| !c.is_alphanumeric())
                .unwrap_or(false)
    })
}

fn canonical_artist_key(s: &str) -> String {
    s.trim()
        .trim_start_matches('@')
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Cleans trailing YouTube IDs and strips a redundant artist prefix only when it matches
/// the file's real artist tag. Never fabricates an artist when `raw_artist` is missing.
pub fn normalize_title_and_artist(
    raw_title: &str,
    raw_artist: Option<String>,
) -> (String, Option<String>) {
    let cleaned = strip_youtube_id(raw_title).trim();
    let artist = raw_artist
        .map(|a| a.trim().to_string())
        .filter(|a| !a.is_empty());

    let Some(tag_artist) = artist else {
        return (cleaned.to_string(), None);
    };

    let mut earliest: Option<(usize, &str)> = None;
    for sep in [" - ", " – ", " — "] {
        if let Some(pos) = cleaned.find(sep) {
            if earliest.map(|(best, _)| pos < best).unwrap_or(true) {
                earliest = Some((pos, sep));
            }
        }
    }

    if let Some((pos, sep)) = earliest {
        let lhs = cleaned[..pos].trim();
        let rhs = cleaned[pos + sep.len()..].trim();
        if !lhs.is_empty()
            && !rhs.is_empty()
            && !is_version_modifier(rhs)
            && canonical_artist_key(lhs) == canonical_artist_key(&tag_artist)
        {
            return (rhs.to_string(), Some(tag_artist));
        }
    }

    (cleaned.to_string(), Some(tag_artist))
}

/// Extracts metadata and optional embedded cover art from `path`.
///
/// Never fails on missing or unsupported tags; falls back to the filename stem.
pub fn extract_metadata(path: &Path, cover_dir: &Path) -> Track {
    let (mtime_secs, file_size) = file_stat(path);
    let fallback_title = filename_fallback(path);

    let mut track = Track {
        path: path.to_path_buf(),
        title: fallback_title,
        artist: None,
        album: None,
        album_artist: None,
        genre: None,
        track_number: None,
        duration_ms: 0,
        mtime_secs,
        file_size,
        cover_art_path: None,
        bitrate_kbps: None,
        sample_rate_hz: None,
        channels: None,
    };

    if let Ok(tagged_file) = lofty::read_from_path(path) {
        let props = tagged_file.properties();
        track.duration_ms = props.duration().as_millis() as u64;
        track.bitrate_kbps = props.audio_bitrate();
        track.sample_rate_hz = props.sample_rate();
        track.channels = props.channels();

        if let Some(tag) = tagged_file.primary_tag().or_else(|| tagged_file.first_tag()) {
            if let Some(title) = non_empty(tag.title()) {
                track.title = title;
            }
            track.artist = non_empty(tag.artist());
            track.album = non_empty(tag.album());
            track.album_artist = tag
                .get_string(&ItemKey::AlbumArtist)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            track.genre = non_empty(tag.genre());
            track.track_number = tag.track();
            track.cover_art_path = cache_cover_art(tag.pictures(), cover_dir);
        }
    }

    let (title, artist) = normalize_title_and_artist(&track.title, track.artist.take());
    track.title = title;
    track.artist = artist;
    track
}

/// Writes updated tag fields directly to the audio file via `lofty`.
pub fn write_track_tags(
    path: &Path,
    title: &str,
    artist: Option<&str>,
    album: Option<&str>,
    genre: Option<&str>,
    track_number: Option<u32>,
) -> anyhow::Result<()> {
    let mut tagged_file = lofty::read_from_path(path)
        .map_err(|err| anyhow::anyhow!("failed to read tags from '{}': {err}", path.display()))?;
    if tagged_file.primary_tag().is_none() {
        let tag_type = tagged_file.primary_tag_type();
        tagged_file.insert_tag(lofty::tag::Tag::new(tag_type));
    }
    let Some(tag) = tagged_file.primary_tag_mut() else {
        anyhow::bail!("file format does not support editable tags");
    };

    let clean_title = title.trim();
    if !clean_title.is_empty() {
        tag.set_title(clean_title.to_string());
    }
    match artist.map(str::trim).filter(|s| !s.is_empty()) {
        Some(a) => tag.set_artist(a.to_string()),
        None => tag.remove_artist(),
    }
    match album.map(str::trim).filter(|s| !s.is_empty()) {
        Some(a) => tag.set_album(a.to_string()),
        None => tag.remove_album(),
    }
    match genre.map(str::trim).filter(|s| !s.is_empty()) {
        Some(g) => tag.set_genre(g.to_string()),
        None => tag.remove_genre(),
    }
    match track_number {
        Some(n) => tag.set_track(n),
        None => tag.remove_track(),
    }

    tagged_file
        .save_to_path(path, lofty::config::WriteOptions::default())
        .map_err(|err| anyhow::anyhow!("failed to save tags to '{}': {err}", path.display()))?;
    Ok(())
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
    fn path_to_file_url_encodes_spaces_and_preserves_slashes() {
        let url = path_to_file_url(Path::new("/home/user/My Music/01 Track Name.flac"));
        assert_eq!(url, "file:///home/user/My%20Music/01%20Track%20Name.flac");
    }

    #[test]
    fn extract_metadata_falls_back_to_filename_on_untagged_wav() {
        let dir = unique_tmp_dir("reverie_meta_test");
        let _ = fs::create_dir_all(&dir);
        let wav_path = dir.join("Night Drive.wav");
        let cover_dir = dir.join("covers");

        // Write a minimal valid 44-byte silent WAV header (0 samples).
        let mut wav = Vec::with_capacity(44);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&36u32.to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&1u16.to_le_bytes()); // mono
        wav.extend_from_slice(&44100u32.to_le_bytes());
        wav.extend_from_slice(&88200u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&0u32.to_le_bytes());
        let _ = fs::write(&wav_path, wav);

        let track = extract_metadata(&wav_path, &cover_dir);
        assert_eq!(track.title, "Night Drive");
        assert_eq!(track.artist, None);
        assert_eq!(track.display_artist(), "Unknown Artist");
        assert_eq!(track.format_label(), "Night Drive");
        assert_eq!(track.cover_art_path, None);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn strip_youtube_id_removes_trailing_ids_only() {
        assert_eq!(
            strip_youtube_id("highest in the room-8wsgLaGUW7s"),
            "highest in the room"
        );
        assert_eq!(
            strip_youtube_id("Give Me Hope (Official Demo)-mEk9lQeTNA8"),
            "Give Me Hope (Official Demo)"
        );
        assert_eq!(
            strip_youtube_id("Lost Sky - Fearless pt.II-S19UcWdOA-I"),
            "Lost Sky - Fearless pt.II"
        );
        assert_eq!(
            strip_youtube_id("Cartoon - On & On (slowed-reverb)"),
            "Cartoon - On & On (slowed-reverb)"
        );
    }

    #[test]
    fn normalize_title_and_artist_splits_and_guards_modifiers() {
        assert_eq!(
            normalize_title_and_artist("Djo - End of Beginning (live at Laneway 2025)", None),
            (
                "Djo - End of Beginning (live at Laneway 2025)".to_string(),
                None
            )
        );
        assert_eq!(
            normalize_title_and_artist(
                "Capital Cities - Safe and Sound (slowed + reverb)",
                Some("ashk".to_string())
            ),
            (
                "Capital Cities - Safe and Sound (slowed + reverb)".to_string(),
                Some("ashk".to_string())
            )
        );
        assert_eq!(
            normalize_title_and_artist(
                "LAKEY INSPIRED - Better Days",
                Some("@LAKEYINSPIRED".to_string())
            ),
            ("Better Days".to_string(), Some("@LAKEYINSPIRED".to_string()))
        );
        assert_eq!(
            normalize_title_and_artist("EsDeeKid - Century", Some("EsDeeKid".to_string())),
            ("Century".to_string(), Some("EsDeeKid".to_string()))
        );
        assert_eq!(
            normalize_title_and_artist("lilacs - slowed", Some("azrxel, abxddon".to_string())),
            ("lilacs - slowed".to_string(), Some("azrxel, abxddon".to_string()))
        );
        assert_eq!(
            normalize_title_and_artist("Pani Da Rang", Some("Ayushmann Khurrana".to_string())),
            ("Pani Da Rang".to_string(), Some("Ayushmann Khurrana".to_string()))
        );
    }
}
