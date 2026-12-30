//! Fuzzy search and ranking for library tracks.

use crate::library::Track;

fn is_word_boundary(ch: char) -> bool {
    matches!(ch, ' ' | '-' | '_' | '/' | '.' | '(' | '[' | ':')
}

/// Computes a case-insensitive subsequence match score, or `None` if `query` does not match.
///
/// Higher scores indicate better matches (rewards consecutive chars, word-boundary hits,
/// exact substring containment, and shorter candidate strings).
pub fn fuzzy_score(query: &str, candidate: &str) -> Option<i64> {
    let q_lower: Vec<char> = query.trim().to_lowercase().chars().collect();
    if q_lower.is_empty() {
        return Some(0);
    }
    let c_lower: Vec<char> = candidate.to_lowercase().chars().collect();
    if c_lower.is_empty() {
        return None;
    }

    let mut score: i64 = 0;
    let mut qi = 0;
    let mut prev_match: Option<usize> = None;

    for (ci, &ch) in c_lower.iter().enumerate() {
        if qi < q_lower.len() && ch == q_lower[qi] {
            score += 10;
            if ci == 0 || is_word_boundary(c_lower[ci - 1]) {
                score += 8;
            }
            if prev_match == Some(ci.saturating_sub(1)) && ci > 0 {
                score += 12;
            }
            prev_match = Some(ci);
            qi += 1;
        }
    }

    if qi != q_lower.len() {
        return None;
    }

    // Bonus for exact substring match.
    let q_str: String = q_lower.iter().collect();
    let c_str: String = c_lower.iter().collect();
    if c_str.contains(&q_str) {
        score += 20;
    }

    // Mild preference for shorter candidates.
    score -= (c_lower.len() as i64) / 4;
    Some(score)
}

/// Returns indices of matching tracks sorted by descending fuzzy relevance.
///
/// Space-separated tokens must each match at least one of title, artist, album, or filename.
pub fn fuzzy_search_tracks(query: &str, tracks: &[Track]) -> Vec<usize> {
    let tokens: Vec<&str> = query.split_whitespace().collect();
    if tokens.is_empty() {
        return (0..tracks.len()).collect();
    }

    let mut scored: Vec<(usize, i64)> = Vec::new();
    for (idx, track) in tracks.iter().enumerate() {
        let filename = track
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");
        let artist = track.artist.as_deref().unwrap_or("");
        let album_artist = track.album_artist.as_deref().unwrap_or("");
        let album = track.album.as_deref().unwrap_or("");
        let combined = format!("{artist} {album_artist} {}", track.title);

        let mut total: i64 = 0;
        let mut all_matched = true;
        for token in &tokens {
            let best = [
                fuzzy_score(token, &track.title).map(|s| s + 4),
                fuzzy_score(token, artist).map(|s| s + 4),
                fuzzy_score(token, album_artist).map(|s| s + 2),
                fuzzy_score(token, album),
                fuzzy_score(token, filename),
                fuzzy_score(token, &combined),
            ]
            .into_iter()
            .flatten()
            .max();

            match best {
                Some(s) => total += s,
                None => {
                    all_matched = false;
                    break;
                }
            }
        }

        if all_matched {
            scored.push((idx, total));
        }
    }

    scored.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    scored.into_iter().map(|(idx, _)| idx).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn make_track(title: &str, artist: &str, album: &str) -> Track {
        Track {
            path: PathBuf::from(format!("/music/{title}.flac")),
            title: title.to_string(),
            artist: Some(artist.to_string()),
            album: Some(album.to_string()),
            album_artist: None,
            genre: None,
            track_number: None,
            duration_ms: 180_000,
            mtime_secs: 0,
            file_size: 0,
            cover_art_path: None,
            bitrate_kbps: None,
            sample_rate_hz: None,
            channels: None,
        }
    }

    #[test]
    fn fuzzy_score_matches_subsequence_and_prefers_exact_and_boundaries() {
        assert!(fuzzy_score("ndrv", "Night Drive").is_some());
        assert!(fuzzy_score("xyz", "Night Drive").is_none());

        let exact = fuzzy_score("night", "Night Drive").unwrap_or(i64::MIN);
        let scattered = fuzzy_score("night", "No Idea Going Home Today").unwrap_or(i64::MIN);
        assert!(exact > scattered);
    }

    #[test]
    fn fuzzy_search_ranks_and_supports_multi_token() {
        let tracks = vec![
            make_track("Feather", "Nujabes", "Modal Soul"),
            make_track("Night Drive", "Kavinsky", "OutRun"),
            make_track("Midnight", "Nujabes", "Metaphorical Music"),
        ];

        assert_eq!(fuzzy_search_tracks("", &tracks), vec![0, 1, 2]);
        assert_eq!(fuzzy_search_tracks("nuj fth", &tracks), vec![0]);
        assert_eq!(fuzzy_search_tracks("modal", &tracks), vec![0]);
        assert!(fuzzy_search_tracks("zzzz", &tracks).is_empty());
    }

    #[test]
    fn fuzzy_search_matches_artist_title_album_artist_and_combined() {
        let mut t = make_track("Pink + White", "Frank Ocean", "Blonde");
        t.album_artist = Some("Boys Dont Cry".to_string());
        let tracks = vec![t, make_track("Other Song", "Someone Else", "Other")];

        assert_eq!(fuzzy_search_tracks("frank ocean", &tracks), vec![0]);
        assert_eq!(fuzzy_search_tracks("pink", &tracks), vec![0]);
        assert_eq!(fuzzy_search_tracks("frank white", &tracks), vec![0]);
        assert_eq!(fuzzy_search_tracks("boys dont", &tracks), vec![0]);
        assert_eq!(fuzzy_search_tracks("frankpink", &tracks), vec![0]);
    }
}
