//! Lyrics loader supporting local `.lrc`/embedded tags plus opt-in online providers
//! with ephemeral runtime caching (`$XDG_RUNTIME_DIR/reverie/lyrics/`).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use lofty::prelude::TaggedFileExt;
use lofty::tag::ItemKey;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::settings::LyricsProvider;

/// One line of synced or unsynced lyrics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LyricLine {
    pub time_secs: Option<f64>,
    pub text: String,
}

/// Parsed lyrics for a track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lyrics {
    pub lines: Vec<LyricLine>,
    pub synced: bool,
    pub source: String,
}

/// Metadata query passed to online lyrics providers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricsQuery {
    pub track_path: PathBuf,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_secs: u64,
}

impl Lyrics {
    /// Returns the index of the active lyric line for playback position `pos_secs`.
    pub fn active_line_index(&self, pos_secs: f64) -> Option<usize> {
        if !self.synced || self.lines.is_empty() {
            return None;
        }
        let mut active = None;
        for (idx, line) in self.lines.iter().enumerate() {
            if let Some(t) = line.time_secs {
                if t <= pos_secs {
                    active = Some(idx);
                } else {
                    break;
                }
            }
        }
        active
    }
}

fn parse_timestamp(tag: &str) -> Option<f64> {
    let mut parts = tag.split(':');
    let first = parts.next()?.trim();
    let second = parts.next()?.trim();
    if let Some(third) = parts.next() {
        if parts.next().is_some() {
            return None;
        }
        let hrs: f64 = first.parse().ok()?;
        let mins: f64 = second.parse().ok()?;
        let secs: f64 = third.trim().parse().ok()?;
        if hrs.is_finite()
            && mins.is_finite()
            && secs.is_finite()
            && hrs >= 0.0
            && mins >= 0.0
            && secs >= 0.0
        {
            Some(hrs * 3600.0 + mins * 60.0 + secs)
        } else {
            None
        }
    } else {
        let mins: f64 = first.parse().ok()?;
        let secs: f64 = second.parse().ok()?;
        if mins.is_finite() && secs.is_finite() && mins >= 0.0 && secs >= 0.0 {
            Some(mins * 60.0 + secs)
        } else {
            None
        }
    }
}

fn parse_ttml_time(raw: &str) -> Option<f64> {
    let s = raw.trim().trim_end_matches('s');
    if s.contains(':') {
        parse_timestamp(s)
    } else {
        let v: f64 = s.parse().ok()?;
        (v.is_finite() && v >= 0.0).then_some(v)
    }
}

fn parse_lrc_timestamp(tag: &str) -> Option<f64> {
    let mut parts = tag.split(':');
    let first = parts.next()?.trim();
    let second = parts.next()?.trim();
    if let Some(frac) = parts.next() {
        if parts.next().is_some() {
            return None;
        }
        // Handle [mm:ss:xx] (2-digit centiseconds or 3-digit milliseconds) used by KuGou/older LRC files.
        let mins: f64 = first.parse().ok()?;
        let secs: f64 = second.parse().ok()?;
        let frac_str = frac.trim();
        let frac_val: f64 = frac_str.parse().ok()?;
        let divisor = match frac_str.len() {
            1 => 10.0,
            2 => 100.0,
            3 => 1000.0,
            _ => return None,
        };
        if mins.is_finite()
            && secs.is_finite()
            && frac_val.is_finite()
            && mins >= 0.0
            && secs >= 0.0
            && frac_val >= 0.0
        {
            Some(mins * 60.0 + secs + frac_val / divisor)
        } else {
            None
        }
    } else {
        let mins: f64 = first.parse().ok()?;
        let secs: f64 = second.parse().ok()?;
        if mins.is_finite() && secs.is_finite() && mins >= 0.0 && secs >= 0.0 {
            Some(mins * 60.0 + secs)
        } else {
            None
        }
    }
}

/// Parses `.lrc` formatted text (falling back to plain unsynced lines).
pub fn parse_lrc(raw: &str, source: &str) -> Lyrics {
    let mut synced_lines: Vec<LyricLine> = Vec::new();
    let mut plain_lines: Vec<LyricLine> = Vec::new();
    let mut offset_ms: f64 = 0.0;

    for raw_line in raw.lines() {
        let mut rest = raw_line.trim();
        let mut times = Vec::new();

        while let Some(after_open) = rest.strip_prefix('[') {
            let Some(close_idx) = after_open.find(']') else {
                break;
            };
            let inside = &after_open[..close_idx];
            if let Some(t) = parse_lrc_timestamp(inside) {
                times.push(t);
                rest = after_open[close_idx + 1..].trim();
            } else {
                let is_metadata_tag = times.is_empty()
                    && inside.split_once(':').is_some_and(|(tag, val)| {
                        let key = tag.trim().to_ascii_lowercase();
                        if key == "offset" {
                            if let Ok(ms) = val.trim().parse::<f64>() {
                                if ms.is_finite() {
                                    offset_ms = ms;
                                }
                            }
                            return true;
                        }
                        matches!(
                            key.as_str(),
                            "ar" | "ti" | "al" | "by" | "length" | "re" | "ve" | "au" | "la"
                        )
                    });
                if is_metadata_tag {
                    rest = "";
                }
                break;
            }
        }

        if !times.is_empty() {
            for t in times {
                synced_lines.push(LyricLine {
                    time_secs: Some(t),
                    text: rest.to_string(),
                });
            }
        } else if !rest.is_empty() {
            plain_lines.push(LyricLine {
                time_secs: None,
                text: rest.to_string(),
            });
        }
    }

    if !synced_lines.is_empty() {
        if offset_ms != 0.0 {
            let shift_secs = offset_ms / 1000.0;
            for line in &mut synced_lines {
                if let Some(t) = line.time_secs.as_mut() {
                    *t = (*t - shift_secs).max(0.0);
                }
            }
        }
        synced_lines.sort_by(|a, b| {
            a.time_secs
                .unwrap_or(0.0)
                .total_cmp(&b.time_secs.unwrap_or(0.0))
        });
        Lyrics {
            lines: synced_lines,
            synced: true,
            source: source.to_string(),
        }
    } else {
        Lyrics {
            lines: plain_lines,
            synced: false,
            source: source.to_string(),
        }
    }
}

fn decode_xml_entities(input: &str) -> String {
    input
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
}

fn strip_xml_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    decode_xml_entities(&out)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn extract_attr(attrs: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=\"");
    let start = attrs.find(&needle)? + needle.len();
    let rest = &attrs[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

/// Parses TTML XML (`<p begin="...">...</p>`) into line-synced `Lyrics`.
pub fn parse_ttml(xml: &str, source: &str) -> Option<Lyrics> {
    let mut lines = Vec::new();
    let mut cursor = xml;

    while let Some(p_idx) = cursor.find("<p ") {
        let after_p = &cursor[p_idx + 3..];
        let Some(gt_idx) = after_p.find('>') else {
            break;
        };
        let attrs = &after_p[..gt_idx];
        let content_start = &after_p[gt_idx + 1..];
        if attrs.trim_end().ends_with('/') {
            cursor = content_start;
            continue;
        }
        let Some(end_p_idx) = content_start.find("</p>") else {
            break;
        };
        let inner = &content_start[..end_p_idx];
        let time_secs = extract_attr(attrs, "begin").and_then(|b| parse_ttml_time(&b));
        let text = strip_xml_tags(inner);
        if !text.is_empty() {
            lines.push(LyricLine { time_secs, text });
        }
        cursor = &content_start[end_p_idx + 4..];
    }

    if lines.is_empty() {
        return None;
    }
    let synced = lines.iter().any(|l| l.time_secs.is_some());
    if synced {
        lines.sort_by(|a, b| {
            a.time_secs
                .unwrap_or(0.0)
                .total_cmp(&b.time_secs.unwrap_or(0.0))
        });
    }
    Some(Lyrics {
        lines,
        synced,
        source: source.to_string(),
    })
}

/// Loads lyrics from a sidecar `<stem>.lrc` file or embedded `ItemKey::Lyrics` tag.
pub fn load_lyrics(track_path: &Path) -> Option<Lyrics> {
    let lrc_path = track_path.with_extension("lrc");
    if lrc_path.is_file() {
        if let Ok(raw) = fs::read_to_string(&lrc_path) {
            let parsed = parse_lrc(&raw, "sidecar .lrc");
            if !parsed.lines.is_empty() {
                return Some(parsed);
            }
        }
    }

    let tagged = lofty::read_from_path(track_path).ok()?;
    let tag = tagged.primary_tag().or_else(|| tagged.first_tag())?;
    let embedded = tag.get_string(&ItemKey::Lyrics)?;
    let parsed = parse_lrc(embedded, "embedded tag");
    if parsed.lines.is_empty() {
        None
    } else {
        Some(parsed)
    }
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn cache_file_path(cache_dir: &Path, path: &Path, provider: LyricsProvider) -> PathBuf {
    let key = format!("{}|{}", path.to_string_lossy(), provider.cache_key());
    let hash = fnv1a_64(key.as_bytes());
    cache_dir.join(format!("{hash:016x}.json"))
}

pub fn load_cached_lyrics(cache_dir: &Path, path: &Path, provider: LyricsProvider) -> Option<Lyrics> {
    let raw = fs::read_to_string(cache_file_path(cache_dir, path, provider)).ok()?;
    serde_json::from_str(&raw).ok()
}

fn save_cached_lyrics(cache_dir: &Path, path: &Path, provider: LyricsProvider, lyrics: &Lyrics) {
    if fs::create_dir_all(cache_dir).is_err() {
        return;
    }
    if let Ok(json) = serde_json::to_string(lyrics) {
        let _ = fs::write(cache_file_path(cache_dir, path, provider), json);
    }
}

fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push_str(&format!("{b:02X}"));
        }
    }
    out
}

fn base64_decode(input: &str) -> Option<Vec<u8>> {
    fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let clean: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if clean.is_empty() {
        return Some(Vec::new());
    }
    let mut out = Vec::with_capacity((clean.len() * 3) / 4);
    for chunk in clean.chunks(4) {
        if chunk.len() < 2 {
            break;
        }
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        out.push((a << 2) | (b >> 4));
        if chunk.len() > 2 && chunk[2] != b'=' {
            let c = val(chunk[2])?;
            out.push((b << 4) | (c >> 2));
            if chunk.len() > 3 && chunk[3] != b'=' {
                let d = val(chunk[3])?;
                out.push((c << 6) | d);
            }
        }
    }
    Some(out)
}

fn curl_get(url: &str, extra_headers: &[&str]) -> Option<String> {
    let mut cmd = Command::new("curl");
    cmd.args(["-sS", "-L", "--fail", "--connect-timeout", "2", "--max-time", "4"]);
    for h in extra_headers {
        cmd.arg("-H").arg(h);
    }
    cmd.arg(url)
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

fn curl_post_json(url: &str, body: &str, extra_headers: &[&str]) -> Option<String> {
    let mut cmd = Command::new("curl");
    cmd.args([
        "-sS",
        "-L",
        "--fail",
        "--connect-timeout",
        "2",
        "--max-time",
        "4",
        "-X",
        "POST",
        "-H",
        "Content-Type: application/json",
    ]);
    for h in extra_headers {
        cmd.arg("-H").arg(h);
    }
    cmd.args(["-d", body])
        .arg(url)
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

fn parse_text_as_lyrics(raw: &str, source: &str) -> Option<Lyrics> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.contains("<tt") || trimmed.contains("<p begin=") {
        if let Some(ttml) = parse_ttml(trimmed, source) {
            return Some(ttml);
        }
    }
    let lrc = parse_lrc(trimmed, source);
    (!lrc.lines.is_empty()).then_some(lrc)
}

fn parse_lrclib_entry(v: &Value) -> Option<Lyrics> {
    if let Some(synced) = v.get("syncedLyrics").and_then(Value::as_str) {
        let parsed = parse_lrc(synced, "LRCLIB");
        if parsed.synced && !parsed.lines.is_empty() {
            return Some(parsed);
        }
    }
    if let Some(plain) = v.get("plainLyrics").and_then(Value::as_str) {
        let parsed = parse_lrc(plain, "LRCLIB");
        if !parsed.lines.is_empty() {
            return Some(parsed);
        }
    }
    None
}

fn parse_lrclib_json(body: &str, target_dur: u64) -> Option<Lyrics> {
    let val: Value = serde_json::from_str(body).ok()?;
    if let Some(arr) = val.as_array() {
        let mut best_synced: Option<(u64, Lyrics)> = None;
        let mut first_plain: Option<Lyrics> = None;
        for entry in arr {
            let dur = entry
                .get("duration")
                .and_then(Value::as_f64)
                .map(|d| d.max(0.0) as u64)
                .unwrap_or(0);
            let diff = dur.abs_diff(target_dur);
            if let Some(lyrics) = parse_lrclib_entry(entry) {
                if lyrics.synced {
                    let replace = match &best_synced {
                        Some((best_diff, _)) => diff < *best_diff,
                        None => true,
                    };
                    if replace {
                        best_synced = Some((diff, lyrics));
                    }
                } else if first_plain.is_none() {
                    first_plain = Some(lyrics);
                }
            }
        }
        best_synced.map(|(_, l)| l).or(first_plain)
    } else {
        parse_lrclib_entry(&val)
    }
}

fn fetch_lrclib(q: &LyricsQuery) -> Option<Lyrics> {
    const UA: &str = "User-Agent: reverie/0.1.0 (https://github.com/rry0ku/reverie)";
    if !q.artist.is_empty() {
        let mut url = format!(
            "https://lrclib.net/api/get?track_name={}&artist_name={}",
            url_encode(&q.title),
            url_encode(&q.artist)
        );
        if !q.album.is_empty() {
            url.push_str("&album_name=");
            url.push_str(&url_encode(&q.album));
        }
        if q.duration_secs > 0 {
            url.push_str(&format!("&duration={}", q.duration_secs));
        }
        if let Some(body) = curl_get(&url, &[UA]) {
            if let Some(lyrics) = parse_lrclib_json(&body, q.duration_secs) {
                return Some(lyrics);
            }
        }
    }

    let search_q = if q.artist.is_empty() {
        q.title.clone()
    } else {
        format!("{} {}", q.artist, q.title)
    };
    let url = format!("https://lrclib.net/api/search?q={}", url_encode(&search_q));
    if let Some(body) = curl_get(&url, &[UA]) {
        if let Some(lyrics) = parse_lrclib_json(&body, q.duration_secs) {
            return Some(lyrics);
        }
    }
    if !q.artist.is_empty() {
        let title_url = format!("https://lrclib.net/api/search?q={}", url_encode(&q.title));
        if let Some(body) = curl_get(&title_url, &[UA]) {
            return parse_lrclib_json(&body, q.duration_secs);
        }
    }
    None
}

fn parse_lyricsplus_json(body: &str, source: &str) -> Option<Lyrics> {
    let val: Value = serde_json::from_str(body).ok()?;
    let root = val.get("data").unwrap_or(&val);

    if let Some(lyrics_str) = root.get("lyrics").and_then(Value::as_str) {
        if let Some(parsed) = parse_text_as_lyrics(lyrics_str, source) {
            return Some(parsed);
        }
    }
    if let Some(ttml) = root.get("ttml").and_then(Value::as_str) {
        if let Some(parsed) = parse_ttml(ttml, source) {
            return Some(parsed);
        }
    }

    let arr = root
        .get("lyrics")
        .and_then(Value::as_array)
        .or_else(|| root.get("lines").and_then(Value::as_array))?;
    let mut lines = Vec::new();
    for item in arr {
        let text = item
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if text.is_empty() {
            continue;
        }
        let ms = item
            .get("time")
            .or_else(|| item.get("startTime"))
            .and_then(Value::as_f64);
        let time_secs = ms.map(|t| (t / 1000.0).max(0.0));
        lines.push(LyricLine { time_secs, text });
    }
    if lines.is_empty() {
        return None;
    }
    let synced = lines.iter().any(|l| l.time_secs.is_some());
    if synced {
        lines.sort_by(|a, b| {
            a.time_secs
                .unwrap_or(0.0)
                .total_cmp(&b.time_secs.unwrap_or(0.0))
        });
    }
    Some(Lyrics {
        lines,
        synced,
        source: source.to_string(),
    })
}

fn fetch_lyricsplus(q: &LyricsQuery) -> Option<Lyrics> {
    let mut params = format!(
        "title={}&artist={}&source=apple,lyricsplus,musixmatch,spotify",
        url_encode(&q.title),
        url_encode(&q.artist)
    );
    if !q.album.is_empty() {
        params.push_str("&album=");
        params.push_str(&url_encode(&q.album));
    }
    if q.duration_secs > 0 {
        params.push_str(&format!("&duration={}", q.duration_secs));
    }
    for base in [
        "https://lyricsplus.atomix.one",
        "https://lyricsplus.binimum.org",
    ] {
        let url = format!("{base}/v2/lyrics/get?{params}");
        if let Some(body) = curl_get(&url, &[]) {
            if let Some(lyrics) = parse_lyricsplus_json(&body, "LyricsPlus") {
                return Some(lyrics);
            }
        }
    }
    None
}

fn parse_generic_lyrics_payload(body: &str, source: &str) -> Option<Lyrics> {
    if let Ok(val) = serde_json::from_str::<Value>(body) {
        for key in ["ttml", "syncedLyrics", "lyrics", "plainLyrics"] {
            if let Some(s) = val.get(key).and_then(Value::as_str) {
                if let Some(parsed) = parse_text_as_lyrics(s, source) {
                    return Some(parsed);
                }
            }
        }
        if let Some(data) = val.get("data") {
            for key in ["ttml", "syncedLyrics", "lyrics", "plainLyrics"] {
                if let Some(s) = data.get(key).and_then(Value::as_str) {
                    if let Some(parsed) = parse_text_as_lyrics(s, source) {
                        return Some(parsed);
                    }
                }
            }
        }
    }
    parse_text_as_lyrics(body, source)
}

fn fetch_better_lyrics(q: &LyricsQuery) -> Option<Lyrics> {
    let mut url = format!(
        "https://lyrics-api.boidu.dev/getLyrics?s={}&a={}",
        url_encode(&q.title),
        url_encode(&q.artist)
    );
    if q.duration_secs > 0 {
        url.push_str(&format!("&d={}", q.duration_secs));
    }
    let body = curl_get(&url, &[])?;
    parse_generic_lyrics_payload(&body, "Better Lyrics")
}

fn fetch_unison(q: &LyricsQuery) -> Option<Lyrics> {
    let mut url = format!(
        "https://unison.betterlyrics.org/lyrics?s={}&a={}",
        url_encode(&q.title),
        url_encode(&q.artist)
    );
    if q.duration_secs > 0 {
        url.push_str(&format!("&d={}", q.duration_secs));
    }
    let body = curl_get(&url, &[])?;
    parse_generic_lyrics_payload(&body, "Unison")
}

fn fetch_kugou(q: &LyricsQuery) -> Option<Lyrics> {
    let keyword = if q.artist.is_empty() {
        q.title.clone()
    } else {
        format!("{} - {}", q.artist, q.title)
    };
    let dur_ms = q.duration_secs.saturating_mul(1000);
    let search_url = format!(
        "http://krcs.kugou.com/search?ver=1&man=yes&client=mobi&keyword={}&duration={dur_ms}",
        url_encode(&keyword)
    );
    let search_body = curl_get(&search_url, &[])?;
    let val: Value = serde_json::from_str(&search_body).ok()?;
    let cand = val.get("candidates")?.as_array()?.first()?;
    let id = cand.get("id")?.as_str()?;
    let accesskey = cand.get("accesskey")?.as_str()?;

    let dl_url = format!(
        "http://lyrics.kugou.com/download?ver=1&client=pc&id={}&accesskey={}&fmt=lrc&charset=utf8",
        url_encode(id),
        url_encode(accesskey)
    );
    let dl_body = curl_get(&dl_url, &[])?;
    let dl_val: Value = serde_json::from_str(&dl_body).ok()?;
    let encoded = dl_val.get("content")?.as_str()?;
    let decoded = base64_decode(encoded)?;
    let lrc_text = String::from_utf8(decoded).ok()?;
    let parsed = parse_lrc(&lrc_text, "KuGou");
    (!parsed.lines.is_empty()).then_some(parsed)
}

fn find_first_string_field<'a>(val: &'a Value, field: &str) -> Option<&'a str> {
    match val {
        Value::Object(map) => {
            if let Some(s) = map.get(field).and_then(Value::as_str) {
                if !s.is_empty() {
                    return Some(s);
                }
            }
            for child in map.values() {
                if let Some(found) = find_first_string_field(child, field) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => {
            for child in arr {
                if let Some(found) = find_first_string_field(child, field) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn find_mplyt_browse_id(val: &Value) -> Option<&str> {
    match val {
        Value::Object(map) => {
            if let Some(s) = map.get("browseId").and_then(Value::as_str) {
                if s.starts_with("MPLYt") {
                    return Some(s);
                }
            }
            for child in map.values() {
                if let Some(found) = find_mplyt_browse_id(child) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => {
            for child in arr {
                if let Some(found) = find_mplyt_browse_id(child) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn extract_ytm_description_text(val: &Value) -> Option<String> {
    match val {
        Value::Object(map) => {
            if let Some(shelf) = map.get("musicDescriptionShelfRenderer") {
                if let Some(runs) = shelf
                    .get("description")
                    .and_then(|d| d.get("runs"))
                    .and_then(Value::as_array)
                {
                    let text: String = runs
                        .iter()
                        .filter_map(|r| r.get("text").and_then(Value::as_str))
                        .collect();
                    if !text.trim().is_empty() {
                        return Some(text);
                    }
                }
            }
            for child in map.values() {
                if let Some(found) = extract_ytm_description_text(child) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => {
            for child in arr {
                if let Some(found) = extract_ytm_description_text(child) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn parse_ytmusic_browse_json(body: &str) -> Option<Lyrics> {
    let val: Value = serde_json::from_str(body).ok()?;
    let text = extract_ytm_description_text(&val)?;
    parse_text_as_lyrics(&text, "YouTube Music")
}

fn fetch_youtube_music(q: &LyricsQuery) -> Option<Lyrics> {
    const CTX: &str =
        r#""context":{"client":{"clientName":"WEB_REMIX","clientVersion":"1.20260101.01.00"}}"#;
    let query = if q.artist.is_empty() {
        q.title.clone()
    } else {
        format!("{} {}", q.artist, q.title)
    };
    let search_body = serde_json::json!({
        "context": {
            "client": {
                "clientName": "WEB_REMIX",
                "clientVersion": "1.20260101.01.00"
            }
        },
        "query": query
    })
    .to_string();
    let search_resp = curl_post_json(
        "https://music.youtube.com/youtubei/v1/search?prettyPrint=false",
        &search_body,
        &[],
    )?;
    let search_val: Value = serde_json::from_str(&search_resp).ok()?;
    let video_id = find_first_string_field(&search_val, "videoId")?;

    let next_body = format!(r#"{{{CTX},"videoId":"{}"}}"#, video_id);
    let next_resp = curl_post_json(
        "https://music.youtube.com/youtubei/v1/next?prettyPrint=false",
        &next_body,
        &[],
    )?;
    let next_val: Value = serde_json::from_str(&next_resp).ok()?;
    let browse_id = find_mplyt_browse_id(&next_val)?;

    let browse_body = format!(r#"{{{CTX},"browseId":"{}"}}"#, browse_id);
    let browse_resp = curl_post_json(
        "https://music.youtube.com/youtubei/v1/browse?prettyPrint=false",
        &browse_body,
        &[],
    )?;
    parse_ytmusic_browse_json(&browse_resp)
}

fn fetch_single_provider(q: &LyricsQuery, provider: LyricsProvider) -> Option<Lyrics> {
    match provider {
        LyricsProvider::BetterLyrics => fetch_better_lyrics(q),
        LyricsProvider::Unison => fetch_unison(q),
        LyricsProvider::LyricsPlus => fetch_lyricsplus(q),
        LyricsProvider::KuGou => fetch_kugou(q),
        LyricsProvider::Lrclib => fetch_lrclib(q),
        LyricsProvider::YouTubeMusic => fetch_youtube_music(q),
        LyricsProvider::Auto => None,
    }
}

fn is_noise_bracket(inner: &str) -> bool {
    let lower = inner.trim().to_lowercase();
    const KEYWORDS: &[&str] = &[
        "slowed",
        "sped up",
        "speed up",
        "reverb",
        "lyric",
        "official",
        "audio",
        "music video",
        "video",
        "live",
        "remaster",
        "explicit",
        "outro edit",
        "visualizer",
        "bass boosted",
        "rain effect",
        "best part",
        "hd",
        "hq",
        "4k",
    ];
    KEYWORDS.iter().any(|k| lower.contains(k))
}

fn strip_noise_brackets(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '(' || c == '[' || c == '{' {
            let close = match c {
                '(' => ')',
                '[' => ']',
                _ => '}',
            };
            if let Some(rel) = chars[i + 1..].iter().position(|&ch| ch == close) {
                let inner: String = chars[i + 1..i + 1 + rel].iter().collect();
                if is_noise_bracket(&inner) {
                    i += rel + 2;
                    continue;
                }
            }
        }
        out.push(c);
        i += 1;
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Cleans YouTube-ripped noise and splits embedded `"Artist - Title"` from `title`.
pub fn sanitize_query(q: &LyricsQuery) -> LyricsQuery {
    let mut title = q.title.trim().to_string();
    for sep in [" // ", " | "] {
        if let Some((left, _)) = title.split_once(sep) {
            if !left.trim().is_empty() {
                title = left.trim().to_string();
            }
        }
    }
    title = strip_noise_brackets(&title);
    let mut artist = q.artist.trim().trim_start_matches('@').trim().to_string();

    if let Some((left, right)) = title.split_once(" - ") {
        let l = left.trim();
        let r = right.trim();
        if !l.is_empty() && !r.is_empty() {
            artist = l.to_string();
            title = r.to_string();
        }
    }

    LyricsQuery {
        track_path: q.track_path.clone(),
        title,
        artist,
        album: q.album.trim().to_string(),
        duration_secs: q.duration_secs,
    }
}

/// Fetches online lyrics from `provider` (in `Auto` mode, races all 6 providers in parallel).
pub fn fetch_online_lyrics(q: &LyricsQuery, provider: LyricsProvider) -> Option<Lyrics> {
    let clean = sanitize_query(q);
    if clean.title.trim().is_empty() {
        return None;
    }
    if provider != LyricsProvider::Auto {
        return fetch_single_provider(&clean, provider);
    }

    const PROVIDERS: [LyricsProvider; 6] = [
        LyricsProvider::Lrclib,
        LyricsProvider::LyricsPlus,
        LyricsProvider::BetterLyrics,
        LyricsProvider::Unison,
        LyricsProvider::KuGou,
        LyricsProvider::YouTubeMusic,
    ];
    let (tx, rx) = mpsc::channel::<Option<Lyrics>>();
    for p in PROVIDERS {
        let tx = tx.clone();
        let q_clone = clean.clone();
        thread::spawn(move || {
            let _ = tx.send(fetch_single_provider(&q_clone, p));
        });
    }
    drop(tx);

    let deadline = Instant::now() + Duration::from_millis(3500);
    let mut plain_fallback: Option<Lyrics> = None;
    for _ in 0..PROVIDERS.len() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match rx.recv_timeout(remaining) {
            Ok(Some(lyrics)) if lyrics.synced => return Some(lyrics),
            Ok(Some(lyrics)) => {
                if plain_fallback.is_none() {
                    plain_fallback = Some(lyrics);
                }
            }
            Ok(None) => {}
            Err(_) => break,
        }
    }
    plain_fallback
}

/// Non-blocking generation-based online lyrics loader backed by the reboot-cleared runtime cache.
pub struct LyricsLoader {
    cache_dir: PathBuf,
    res_tx: Sender<(u64, PathBuf, Option<Lyrics>)>,
    res_rx: Receiver<(u64, PathBuf, Option<Lyrics>)>,
    generation: Arc<AtomicU64>,
    last_requested: Option<(PathBuf, LyricsProvider)>,
}

impl LyricsLoader {
    pub fn new(cache_dir: PathBuf) -> Self {
        let (res_tx, res_rx) = mpsc::channel::<(u64, PathBuf, Option<Lyrics>)>();
        Self {
            cache_dir,
            res_tx,
            res_rx,
            generation: Arc::new(AtomicU64::new(0)),
            last_requested: None,
        }
    }

    /// Starts a non-blocking lyrics lookup; returns `true` if a new lookup was spawned.
    pub fn request(&mut self, query: LyricsQuery, provider: LyricsProvider, force_refresh: bool) -> bool {
        let key = (query.track_path.clone(), provider);
        if !force_refresh && self.last_requested.as_ref() == Some(&key) {
            return false;
        }
        self.last_requested = Some(key);
        let my_gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let gen_ref = Arc::clone(&self.generation);
        let tx = self.res_tx.clone();
        let cache_dir = self.cache_dir.clone();

        thread::spawn(move || {
            let fetched = if !force_refresh {
                load_cached_lyrics(&cache_dir, &query.track_path, provider).or_else(|| {
                    let res = fetch_online_lyrics(&query, provider);
                    if let Some(ref l) = res {
                        save_cached_lyrics(&cache_dir, &query.track_path, provider, l);
                    }
                    res
                })
            } else {
                let res = fetch_online_lyrics(&query, provider);
                if let Some(ref l) = res {
                    save_cached_lyrics(&cache_dir, &query.track_path, provider, l);
                }
                res
            };
            if gen_ref.load(Ordering::SeqCst) == my_gen {
                let _ = tx.send((my_gen, query.track_path, fetched));
            }
        });
        true
    }

    pub fn try_recv(&self) -> Option<(PathBuf, Option<Lyrics>)> {
        let cur_gen = self.generation.load(Ordering::SeqCst);
        let mut latest = None;
        while let Ok((msg_gen, path, fetched)) = self.res_rx.try_recv() {
            if msg_gen == cur_gen {
                latest = Some((path, fetched));
            }
        }
        latest
    }

    /// Clears deduplication state so the next request runs even for the same track/provider.
    pub fn clear_dedup(&mut self) {
        self.last_requested = None;
    }

    /// Cancels in-flight lookups, clears deduplication state, and drains queued results.
    pub fn reset(&mut self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.last_requested = None;
        while self.res_rx.try_recv().is_ok() {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn parses_synced_lrc_and_tracks_active_line() {
        let raw = "[ti:Test]\n[00:12.50]First line\n[00:05.00][00:25.00]Repeated\n";
        let lyrics = parse_lrc(raw, "test");
        assert!(lyrics.synced);
        assert_eq!(lyrics.lines.len(), 3);
        assert_eq!(lyrics.lines[0].text, "Repeated");
        assert_eq!(lyrics.lines[1].text, "First line");
        assert_eq!(lyrics.lines[2].text, "Repeated");
        assert_eq!(lyrics.active_line_index(4.0), None);
        assert_eq!(lyrics.active_line_index(5.0), Some(0));
        assert_eq!(lyrics.active_line_index(13.0), Some(1));
        assert_eq!(lyrics.active_line_index(30.0), Some(2));
    }

    #[test]
    fn falls_back_to_plain_lyrics() {
        let lyrics = parse_lrc("Line one\nLine two\n", "test");
        assert!(!lyrics.synced);
        assert_eq!(lyrics.lines.len(), 2);
        assert_eq!(lyrics.active_line_index(10.0), None);
    }

    #[test]
    fn parses_ttml_xml_to_synced_lines() {
        let xml = r#"<tt><body><div><p begin="00:01.250" end="00:04.000"><span>Hello</span> <span>world &amp; sky</span></p></div></body></tt>"#;
        let lyrics = parse_ttml(xml, "Better Lyrics");
        assert!(lyrics.is_some());
        if let Some(l) = lyrics {
            assert!(l.synced);
            assert_eq!(l.lines.len(), 1);
            assert_eq!(l.lines[0].text, "Hello world & sky");
            assert_eq!(l.lines[0].time_secs, Some(1.25));
        }
    }

    #[test]
    fn base64_decode_handles_lrc_payload() {
        let decoded = base64_decode("WzAwOjAxLjAwXWhp");
        assert_eq!(decoded.as_deref(), Some(b"[00:01.00]hi".as_slice()));
    }

    #[test]
    fn parses_lrclib_search_json_picks_closest_synced() {
        let json = r#"[
            {"duration": 180.0, "plainLyrics": "plain only"},
            {"duration": 210.0, "syncedLyrics": "[00:02.00]far"},
            {"duration": 200.0, "syncedLyrics": "[00:01.00]close"}
        ]"#;
        let parsed = parse_lrclib_json(json, 199);
        assert!(parsed.is_some());
        if let Some(l) = parsed {
            assert!(l.synced);
            assert_eq!(l.lines[0].text, "close");
        }
    }

    #[test]
    fn parses_lyricsplus_and_ytmusic_json() {
        let lp = r#"{"data":{"lyrics":[{"time":1500,"text":"First"},{"time":3500,"text":"Second"}]}}"#;
        let lp_res = parse_lyricsplus_json(lp, "LyricsPlus");
        assert!(lp_res.is_some());
        if let Some(l) = lp_res {
            assert!(l.synced);
            assert_eq!(l.lines[0].time_secs, Some(1.5));
            assert_eq!(l.lines[1].text, "Second");
        }

        let ytm = r#"{"contents":{"sectionListRenderer":{"contents":[{"musicDescriptionShelfRenderer":{"description":{"runs":[{"text":"Line A\nLine B"}]}}}]}}}"#;
        let ytm_res = parse_ytmusic_browse_json(ytm);
        assert!(ytm_res.is_some());
        if let Some(l) = ytm_res {
            assert!(!l.synced);
            assert_eq!(l.lines.len(), 2);
            assert_eq!(l.lines[0].text, "Line A");
        }
    }

    #[test]
    fn runtime_lyrics_cache_roundtrip() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("reverie_lyrics_cache_{nanos}"));
        let track = PathBuf::from("/music/test.flac");
        let sample = Lyrics {
            lines: vec![LyricLine {
                time_secs: Some(1.0),
                text: "cached line".to_string(),
            }],
            synced: true,
            source: "LRCLIB".to_string(),
        };
        save_cached_lyrics(&dir, &track, LyricsProvider::Auto, &sample);
        let loaded = load_cached_lyrics(&dir, &track, LyricsProvider::Auto);
        assert_eq!(loaded, Some(sample));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sanitize_query_splits_artist_title_and_strips_noise() {
        let q1 = LyricsQuery {
            track_path: PathBuf::from("/music/pink.mp3"),
            title: "Frank Ocean - Pink + White".to_string(),
            artist: "Blonded".to_string(),
            album: "Blonded".to_string(),
            duration_secs: 184,
        };
        let c1 = sanitize_query(&q1);
        assert_eq!(c1.artist, "Frank Ocean");
        assert_eq!(c1.title, "Pink + White");

        let q2 = LyricsQuery {
            track_path: PathBuf::from("/music/after_dark.mp3"),
            title: "Mr.Kitty - After Dark (Slowed to Perfection + Rain Effect) // edit".to_string(),
            artist: "@Ava Rinzler".to_string(),
            album: String::new(),
            duration_secs: 302,
        };
        let c2 = sanitize_query(&q2);
        assert_eq!(c2.artist, "Mr.Kitty");
        assert_eq!(c2.title, "After Dark");
    }

    #[test]
    fn parses_lrc_offset_and_colon_centiseconds() {
        let raw = "[offset:500]\n[00:05:50]Exact line\n[00:02.00]Earlier line\n";
        let lyrics = parse_lrc(raw, "KuGou");
        assert!(lyrics.synced);
        assert_eq!(lyrics.lines.len(), 2);
        assert_eq!(lyrics.lines[0].time_secs, Some(1.5));
        assert_eq!(lyrics.lines[0].text, "Earlier line");
        assert_eq!(lyrics.lines[1].time_secs, Some(5.0));
        assert_eq!(lyrics.lines[1].text, "Exact line");
    }

    #[test]
    fn parses_lyricsplus_sub_second_ms_and_sorts() {
        let lp = r#"{"data":{"lyrics":[{"time":1500,"text":"Second"},{"time":500,"text":"First"}]}}"#;
        let res = parse_lyricsplus_json(lp, "LyricsPlus");
        assert!(res.is_some());
        if let Some(l) = res {
            assert!(l.synced);
            assert_eq!(l.lines[0].time_secs, Some(0.5));
            assert_eq!(l.lines[0].text, "First");
            assert_eq!(l.lines[1].time_secs, Some(1.5));
            assert_eq!(l.lines[1].text, "Second");
        }
    }

    #[test]
    fn parse_lrc_preserves_bracketed_section_labels_and_strips_metadata() {
        let raw = "[ar:Artist Name]\n[ti:Song Title]\n[Chorus]\n[00:01.00][Intro] Hello\n";
        let lyrics = parse_lrc(raw, "test");
        assert!(lyrics.synced);
        assert_eq!(lyrics.lines.len(), 1);
        assert_eq!(lyrics.lines[0].text, "[Intro] Hello");

        let plain = parse_lrc("[ar:Artist]\n[Verse 1]\nLine one\n", "test");
        assert!(!plain.synced);
        assert_eq!(plain.lines.len(), 2);
        assert_eq!(plain.lines[0].text, "[Verse 1]");
        assert_eq!(plain.lines[1].text, "Line one");
    }

    #[test]
    fn parse_ttml_skips_self_closing_p_tags() {
        let xml = r#"<tt><body><p begin="00:00:01.000"/><p begin="00:00:02.000">Second line</p></body></tt>"#;
        let parsed = parse_ttml(xml, "TTML");
        assert!(parsed.is_some());
        if let Some(l) = parsed {
            assert!(l.synced);
            assert_eq!(l.lines.len(), 1);
            assert_eq!(l.lines[0].time_secs, Some(2.0));
            assert_eq!(l.lines[0].text, "Second line");
        }
    }
}
