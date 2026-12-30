//! Offline lyrics loader supporting synced `.lrc` sidecar files and embedded lyrics tags.

use std::fs;
use std::path::Path;

use lofty::prelude::TaggedFileExt;
use lofty::tag::ItemKey;

/// One line of synced or unsynced lyrics.
#[derive(Debug, Clone, PartialEq)]
pub struct LyricLine {
    pub time_secs: Option<f64>,
    pub text: String,
}

/// Parsed lyrics for a track.
#[derive(Debug, Clone, PartialEq)]
pub struct Lyrics {
    pub lines: Vec<LyricLine>,
    pub synced: bool,
    pub source: String,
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
    let mins: f64 = parts.next()?.trim().parse().ok()?;
    let secs_str = parts.next()?.trim();
    if parts.next().is_some() {
        return None;
    }
    let secs: f64 = secs_str.parse().ok()?;
    if mins.is_finite() && secs.is_finite() && mins >= 0.0 && secs >= 0.0 {
        Some(mins * 60.0 + secs)
    } else {
        None
    }
}

/// Parses `.lrc` formatted text (falling back to plain unsynced lines).
pub fn parse_lrc(raw: &str, source: &str) -> Lyrics {
    let mut synced_lines: Vec<LyricLine> = Vec::new();
    let mut plain_lines: Vec<LyricLine> = Vec::new();

    for raw_line in raw.lines() {
        let mut rest = raw_line.trim();
        let mut times = Vec::new();

        while let Some(after_open) = rest.strip_prefix('[') {
            let Some(close_idx) = after_open.find(']') else {
                break;
            };
            let inside = &after_open[..close_idx];
            if let Some(t) = parse_timestamp(inside) {
                times.push(t);
                rest = after_open[close_idx + 1..].trim();
            } else {
                // Skip metadata tags like [ar:Artist] or [ti:Title]
                rest = "";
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
