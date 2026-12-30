//! Vim-style `:` Ex-command parser and fuzzy completion engine.

use crate::config::settings::{LyricsProvider, ReplayGainMode};
use crate::library::search::fuzzy_score;
use crate::player::RepeatMode;
use crate::ui::{LibraryView, SortMode};

/// Argument for `:sleep`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SleepArg {
    Off,
    Minutes(u64),
    EndOfTrack,
}

/// Parsed Vim-style Ex command.
#[derive(Debug, Clone, PartialEq)]
pub enum ExCommand {
    // Playback
    Play,
    Pause,
    TogglePause,
    Stop,
    Next,
    Prev,
    SeekRelative(f64),
    SeekAbsolute(f64),
    Volume(f64),
    Rate(f64),
    Mute,
    AbLoop,
    // Queue & Modes
    Shuffle(Option<bool>),
    Repeat(Option<RepeatMode>),
    ClearQueue,
    PlayNext,
    // Views & Library
    View(LibraryView),
    Sort(Option<SortMode>),
    Rescan,
    Favorite,
    // Audio & Visuals
    Zen,
    VizToggle,
    VizFps(Option<u32>),
    Chameleon,
    EqOpen,
    EqPreset(String),
    ReplayGain(Option<ReplayGainMode>),
    Sleep(SleepArg),
    Crossfade(Option<u8>),
    Device,
    Notifications,
    // Themes & Playlists
    ThemeOpen,
    ThemeApply(String),
    PlaylistOpen,
    PlaylistLoad(String),
    PlaylistSave(String),
    PlaylistDelete(String),
    PlaylistExport,
    PlaylistImport,
    // App
    Quit,
    Home,
    Help,
    Lyrics,
    LyricsOnline(Option<bool>),
    LyricsProvider(LyricsProvider),
    LyricsFetch,
    LyricsVisualizer,
    TrackInfo,
    TagEdit,
    Browse,
    Reset,
}

/// One completion candidate shown in the wildmenu / ghost text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExSuggestion {
    pub command: String,
    pub desc: String,
}

fn parse_timestamp_secs(s: &str) -> Option<f64> {
    let trimmed = s.trim();
    if trimmed.contains(':') {
        let parts: Vec<&str> = trimmed.split(':').collect();
        match parts.as_slice() {
            [m, sec] => {
                let mins: f64 = m.parse().ok()?;
                let secs: f64 = sec.parse().ok()?;
                (mins.is_finite() && secs.is_finite() && mins >= 0.0 && secs >= 0.0)
                    .then_some(mins * 60.0 + secs)
            }
            [h, m, sec] => {
                let hrs: f64 = h.parse().ok()?;
                let mins: f64 = m.parse().ok()?;
                let secs: f64 = sec.parse().ok()?;
                (hrs.is_finite()
                    && mins.is_finite()
                    && secs.is_finite()
                    && hrs >= 0.0
                    && mins >= 0.0
                    && secs >= 0.0)
                    .then_some(hrs * 3600.0 + mins * 60.0 + secs)
            }
            _ => None,
        }
    } else {
        let v: f64 = trimmed.trim_end_matches('s').parse().ok()?;
        (v.is_finite() && v >= 0.0).then_some(v)
    }
}

/// Parses a Vim-style Ex command line (with or without leading `:`).
pub fn parse_ex_command(input: &str) -> Result<ExCommand, String> {
    let trimmed = input.trim().trim_start_matches(':').trim();
    if trimmed.is_empty() {
        return Err("empty command".to_string());
    }
    let (cmd_raw, rest) = match trimmed.split_once(char::is_whitespace) {
        Some((c, r)) => (c, r.trim()),
        None => (trimmed, ""),
    };
    let cmd = cmd_raw.to_lowercase();

    match cmd.as_str() {
        "q" | "quit" | "qa" | "exit" => Ok(ExCommand::Quit),
        "home" => Ok(ExCommand::Home),
        "h" | "help" => Ok(ExCommand::Help),
        "play" => Ok(ExCommand::Play),
        "pause" => Ok(ExCommand::Pause),
        "toggle" | "pp" => Ok(ExCommand::TogglePause),
        "stop" => Ok(ExCommand::Stop),
        "n" | "next" => Ok(ExCommand::Next),
        "p" | "prev" | "previous" => Ok(ExCommand::Prev),
        "mute" => Ok(ExCommand::Mute),
        "ab" | "loop" => Ok(ExCommand::AbLoop),
        "seek" => {
            if rest.is_empty() {
                return Err("usage: :seek +30 | -15 | 1:45".to_string());
            }
            if let Some(after) = rest.strip_prefix('+') {
                let secs = parse_timestamp_secs(after)
                    .ok_or_else(|| format!("invalid seek offset: {rest}"))?;
                Ok(ExCommand::SeekRelative(secs))
            } else if let Some(after) = rest.strip_prefix('-') {
                let secs = parse_timestamp_secs(after)
                    .ok_or_else(|| format!("invalid seek offset: {rest}"))?;
                Ok(ExCommand::SeekRelative(-secs))
            } else {
                let secs = parse_timestamp_secs(rest)
                    .ok_or_else(|| format!("invalid seek time: {rest}"))?;
                Ok(ExCommand::SeekAbsolute(secs))
            }
        }
        "vol" | "volume" => {
            let v: f64 = rest
                .trim_end_matches('%')
                .parse()
                .map_err(|_| "usage: :vol 0..100".to_string())?;
            if !v.is_finite() {
                return Err("volume must be finite".to_string());
            }
            Ok(ExCommand::Volume(v.clamp(0.0, 100.0)))
        }
        "rate" | "speed" => {
            let r: f64 = rest
                .trim_end_matches('x')
                .parse()
                .map_err(|_| "usage: :rate 0.25..4.0".to_string())?;
            if !r.is_finite() {
                return Err("rate must be finite".to_string());
            }
            Ok(ExCommand::Rate(r.clamp(0.25, 4.0)))
        }
        "shuffle" | "shf" => match rest.to_lowercase().as_str() {
            "" => Ok(ExCommand::Shuffle(None)),
            "on" | "true" | "1" => Ok(ExCommand::Shuffle(Some(true))),
            "off" | "false" | "0" => Ok(ExCommand::Shuffle(Some(false))),
            _ => Err("usage: :shuffle [on|off]".to_string()),
        },
        "repeat" | "rpt" => match rest.to_lowercase().as_str() {
            "" => Ok(ExCommand::Repeat(None)),
            "off" | "none" => Ok(ExCommand::Repeat(Some(RepeatMode::Off))),
            "one" | "track" => Ok(ExCommand::Repeat(Some(RepeatMode::One))),
            "all" | "playlist" => Ok(ExCommand::Repeat(Some(RepeatMode::All))),
            _ => Err("usage: :repeat [off|one|all]".to_string()),
        },
        "clear" => Ok(ExCommand::ClearQueue),
        "next-up" | "nextup" | "playnext" => Ok(ExCommand::PlayNext),
        "all" | "library" | "lib" => Ok(ExCommand::View(LibraryView::All)),
        "artists" | "artist" => Ok(ExCommand::View(LibraryView::Artists)),
        "albums" | "album" => Ok(ExCommand::View(LibraryView::Albums)),
        "genres" | "genre" => Ok(ExCommand::View(LibraryView::Genres)),
        "fav" | "favs" | "favorites" => {
            if rest == "toggle" {
                Ok(ExCommand::Favorite)
            } else {
                Ok(ExCommand::View(LibraryView::Favorites))
            }
        }
        "like" => Ok(ExCommand::Favorite),
        "history" | "hist" | "recent" => Ok(ExCommand::View(LibraryView::History)),
        "sort" => match rest.to_lowercase().as_str() {
            "" => Ok(ExCommand::Sort(None)),
            "artist" => Ok(ExCommand::Sort(Some(SortMode::Artist))),
            "title" => Ok(ExCommand::Sort(Some(SortMode::Title))),
            "album" => Ok(ExCommand::Sort(Some(SortMode::Album))),
            "time" | "duration" => Ok(ExCommand::Sort(Some(SortMode::Duration))),
            "recent" | "date" => Ok(ExCommand::Sort(Some(SortMode::DateAdded))),
            "file" | "filename" => Ok(ExCommand::Sort(Some(SortMode::Filename))),
            _ => Err("usage: :sort artist|title|album|time|recent|file".to_string()),
        },
        "rescan" | "scan" => Ok(ExCommand::Rescan),
        "zen" | "focus" => Ok(ExCommand::Zen),
        "viz" | "visualizer" => {
            if rest.is_empty() {
                return Ok(ExCommand::VizToggle);
            }
            let (sub, val) = match rest.split_once(char::is_whitespace) {
                Some((s, v)) => (s.to_lowercase(), v.trim().to_lowercase()),
                None => (rest.to_lowercase(), String::new()),
            };
            match sub.as_str() {
                "fps" => {
                    if val.is_empty() {
                        Ok(ExCommand::VizFps(None))
                    } else {
                        let fps: u32 = val
                            .parse()
                            .map_err(|_| "usage: :viz fps 30|45|60".to_string())?;
                        Ok(ExCommand::VizFps(Some(fps.clamp(15, 60))))
                    }
                }
                _ => Err("usage: :viz [fps <n>]".to_string()),
            }
        }
        "chameleon" | "adaptive" => Ok(ExCommand::Chameleon),
        "eq" | "equalizer" => {
            if rest.is_empty() {
                Ok(ExCommand::EqOpen)
            } else {
                Ok(ExCommand::EqPreset(rest.to_string()))
            }
        }
        "rg" | "replaygain" => match rest.to_lowercase().as_str() {
            "" => Ok(ExCommand::ReplayGain(None)),
            "off" | "no" | "none" => Ok(ExCommand::ReplayGain(Some(ReplayGainMode::Off))),
            "track" => Ok(ExCommand::ReplayGain(Some(ReplayGainMode::Track))),
            "album" => Ok(ExCommand::ReplayGain(Some(ReplayGainMode::Album))),
            _ => Err("usage: :rg off|track|album".to_string()),
        },
        "sleep" => {
            let r = rest.to_lowercase();
            match r.as_str() {
                "" | "off" | "cancel" => Ok(ExCommand::Sleep(SleepArg::Off)),
                "eot" | "end" => Ok(ExCommand::Sleep(SleepArg::EndOfTrack)),
                _ => {
                    let mins: u64 = r
                        .trim_end_matches('m')
                        .parse()
                        .map_err(|_| "usage: :sleep 30m|eot|off".to_string())?;
                    if mins == 0 {
                        Ok(ExCommand::Sleep(SleepArg::Off))
                    } else {
                        Ok(ExCommand::Sleep(SleepArg::Minutes(mins.min(600))))
                    }
                }
            }
        }
        "xfade" | "crossfade" => {
            if rest.is_empty() {
                Ok(ExCommand::Crossfade(None))
            } else if rest.eq_ignore_ascii_case("off") {
                Ok(ExCommand::Crossfade(Some(0)))
            } else {
                let secs: u8 = rest
                    .trim_end_matches('s')
                    .parse()
                    .map_err(|_| "usage: :xfade 0..12".to_string())?;
                Ok(ExCommand::Crossfade(Some(secs.min(12))))
            }
        }
        "device" | "devices" | "dev" | "output" => Ok(ExCommand::Device),
        "notify" | "notifications" => Ok(ExCommand::Notifications),
        "theme" | "themes" => {
            if rest.is_empty() {
                Ok(ExCommand::ThemeOpen)
            } else {
                Ok(ExCommand::ThemeApply(rest.to_string()))
            }
        }
        "pl" | "playlist" | "playlists" => {
            if rest.is_empty() {
                return Ok(ExCommand::PlaylistOpen);
            }
            let (sub, arg) = match rest.split_once(char::is_whitespace) {
                Some((s, a)) => (s.to_lowercase(), a.trim()),
                None => (rest.to_lowercase(), ""),
            };
            match sub.as_str() {
                "load" | "open" if !arg.is_empty() => Ok(ExCommand::PlaylistLoad(arg.to_string())),
                "save" | "new" if !arg.is_empty() => Ok(ExCommand::PlaylistSave(arg.to_string())),
                "del" | "delete" | "rm" if !arg.is_empty() => {
                    Ok(ExCommand::PlaylistDelete(arg.to_string()))
                }
                "export" => Ok(ExCommand::PlaylistExport),
                "import" => Ok(ExCommand::PlaylistImport),
                _ => Err("usage: :pl load|save|del <name> | export | import".to_string()),
            }
        }
        "lyrics" => match rest.to_lowercase().as_str() {
            "" => Ok(ExCommand::Lyrics),
            "online" => Ok(ExCommand::LyricsOnline(None)),
            "online on" | "online true" | "on" => Ok(ExCommand::LyricsOnline(Some(true))),
            "online off" | "online false" | "off" => Ok(ExCommand::LyricsOnline(Some(false))),
            "fetch" | "refresh" | "reload" => Ok(ExCommand::LyricsFetch),
            "viz" | "visualizer" => Ok(ExCommand::LyricsVisualizer),
            other => {
                let p_arg = other.strip_prefix("provider ").unwrap_or(other).trim();
                let p = LyricsProvider::from_str_loose(p_arg).ok_or_else(|| {
                    "usage: :lyrics [online on|off | fetch | auto|better|unison|lyricsplus|kugou|lrclib|ytmusic]".to_string()
                })?;
                Ok(ExCommand::LyricsProvider(p))
            }
        },
        "info" => Ok(ExCommand::TrackInfo),
        "tag" | "tags" | "edit" => Ok(ExCommand::TagEdit),
        "browse" | "open" => Ok(ExCommand::Browse),
        "reset" | "factory-reset" | "wipe" => Ok(ExCommand::Reset),
        _ => Err(format!("unknown command: {cmd_raw}")),
    }
}

const BASE_COMMANDS: &[(&str, &str)] = &[
    ("play", "resume playback"),
    ("pause", "pause playback"),
    ("stop", "stop playback"),
    ("next", "next track"),
    ("prev", "previous track"),
    ("seek +30", "seek forward/back or 1:45"),
    ("vol 80", "set volume 0..100"),
    ("rate 1.0", "set speed 0.25..4.0"),
    ("mute", "toggle mute"),
    ("ab", "cycle A-B loop"),
    ("shuffle", "toggle shuffle"),
    ("repeat off", "set repeat off|one|all"),
    ("repeat one", "repeat current track"),
    ("repeat all", "repeat queue"),
    ("clear", "clear queue"),
    ("next-up", "queue selected track next"),
    ("all", "all tracks view"),
    ("artists", "artists view"),
    ("albums", "albums view"),
    ("genres", "genres view"),
    ("fav", "favorites view"),
    ("like", "toggle favorite"),
    ("history", "play history view"),
    ("sort artist", "sort artist|title|album|time|recent|file"),
    ("rescan", "rescan library in background"),
    ("zen", "toggle zen now-playing view"),
    ("viz", "toggle visualizer"),
    ("viz fps 60", "set visualizer fps"),
    ("chameleon", "toggle adaptive cover-art theme"),
    ("eq", "open equalizer"),
    ("rg track", "replaygain off|track|album"),
    ("sleep 30m", "sleep timer 30m|eot|off"),
    ("sleep eot", "sleep after current track"),
    ("sleep off", "cancel sleep timer"),
    ("xfade 4", "crossfade seconds"),
    ("device", "switch audio output"),
    ("notify", "toggle desktop notifications"),
    ("theme", "open themes menu"),
    ("pl", "open playlists"),
    ("pl export", "export playlist as .m3u8"),
    ("pl import", "import .m3u/.m3u8 playlists"),
    ("lyrics", "open lyrics viewer"),
    ("lyrics online", "toggle online lyrics"),
    ("lyrics online on", "enable online lyrics"),
    ("lyrics online off", "disable online lyrics"),
    ("lyrics fetch", "fetch lyrics online now"),
    ("lyrics viz", "show lyrics with visualizer"),
    ("lyrics auto", "auto best lyrics provider"),
    ("lyrics better", "provider · Better Lyrics"),
    ("lyrics unison", "provider · Unison"),
    ("lyrics lyricsplus", "provider · LyricsPlus"),
    ("lyrics kugou", "provider · KuGou"),
    ("lyrics lrclib", "provider · LRCLIB"),
    ("lyrics ytmusic", "provider · YouTube Music"),
    ("info", "track info & cover art"),
    ("tag", "edit track tags"),
    ("browse", "browse folders"),
    ("reset", "reset player & delete all cache/data"),
    ("home", "return to home screen"),
    ("help", "show keybindings"),
    ("quit", "quit reverie"),
];

/// Returns ranked completion candidates for the current `:` command-line input.
pub fn ex_completions(
    input: &str,
    theme_names: &[&str],
    eq_names: &[&str],
    playlist_names: &[&str],
) -> Vec<ExSuggestion> {
    let q = input.trim().trim_start_matches(':').trim_start();
    let mut pool: Vec<ExSuggestion> = BASE_COMMANDS
        .iter()
        .map(|&(c, d)| ExSuggestion {
            command: c.to_string(),
            desc: d.to_string(),
        })
        .collect();

    for &name in theme_names {
        pool.push(ExSuggestion {
            command: format!("theme {}", name.to_lowercase()),
            desc: format!("theme · {name}"),
        });
    }
    for &name in eq_names {
        pool.push(ExSuggestion {
            command: format!("eq {}", name.to_lowercase()),
            desc: format!("eq · {name}"),
        });
    }
    for &name in playlist_names {
        pool.push(ExSuggestion {
            command: format!("pl load {name}"),
            desc: "playlist".to_string(),
        });
    }

    if q.is_empty() {
        return pool.into_iter().take(12).collect();
    }

    let q_lower = q.to_lowercase();
    let mut scored: Vec<(i64, ExSuggestion)> = pool
        .into_iter()
        .filter_map(|item| {
            let cmd_lower = item.command.to_lowercase();
            let prefix_bonus = if cmd_lower.starts_with(&q_lower) {
                200
            } else {
                0
            };
            fuzzy_score(q, &item.command)
                .or_else(|| fuzzy_score(q, &item.desc))
                .map(|s| (s + prefix_bonus, item))
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.command.cmp(&b.1.command)));
    scored.into_iter().take(12).map(|(_, s)| s).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_core_ex_commands() {
        assert_eq!(parse_ex_command("q"), Ok(ExCommand::Quit));
        assert_eq!(parse_ex_command(":vol 65"), Ok(ExCommand::Volume(65.0)));
        assert_eq!(parse_ex_command("rate 0.85"), Ok(ExCommand::Rate(0.85)));
        assert_eq!(
            parse_ex_command("seek +30"),
            Ok(ExCommand::SeekRelative(30.0))
        );
        assert_eq!(
            parse_ex_command("seek 1:45"),
            Ok(ExCommand::SeekAbsolute(105.0))
        );
        assert_eq!(parse_ex_command("viz fps 60"), Ok(ExCommand::VizFps(Some(60))));
        assert_eq!(
            parse_ex_command("repeat one"),
            Ok(ExCommand::Repeat(Some(RepeatMode::One)))
        );
        assert_eq!(
            parse_ex_command("rg album"),
            Ok(ExCommand::ReplayGain(Some(ReplayGainMode::Album)))
        );
        assert_eq!(
            parse_ex_command("sleep 30m"),
            Ok(ExCommand::Sleep(SleepArg::Minutes(30)))
        );
        assert_eq!(
            parse_ex_command("sleep eot"),
            Ok(ExCommand::Sleep(SleepArg::EndOfTrack))
        );
        assert_eq!(
            parse_ex_command("pl save late-night"),
            Ok(ExCommand::PlaylistSave("late-night".to_string()))
        );
        assert_eq!(
            parse_ex_command("theme nord"),
            Ok(ExCommand::ThemeApply("nord".to_string()))
        );
        assert_eq!(parse_ex_command("reset"), Ok(ExCommand::Reset));
        assert_eq!(parse_ex_command(":wipe"), Ok(ExCommand::Reset));
        assert_eq!(
            parse_ex_command("lyrics online on"),
            Ok(ExCommand::LyricsOnline(Some(true)))
        );
        assert_eq!(
            parse_ex_command("lyrics kugou"),
            Ok(ExCommand::LyricsProvider(LyricsProvider::KuGou))
        );
        assert_eq!(
            parse_ex_command("lyrics fetch"),
            Ok(ExCommand::LyricsFetch)
        );
    }

    #[test]
    fn completions_match_prefix_and_fuzzy_themes() {
        let themes = ["Glacier", "Nord", "Gruvbox"];
        let eqs = ["Flat", "Bass Boost"];
        let pls = ["Chill"];

        let nor = ex_completions("nor", &themes, &eqs, &pls);
        assert!(!nor.is_empty());
        assert_eq!(nor[0].command, "theme nord");

        let bas = ex_completions("bas", &themes, &eqs, &pls);
        assert!(!bas.is_empty());
        assert_eq!(bas[0].command, "eq bass boost");
    }
}
