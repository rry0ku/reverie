mod config;
mod input;
mod library;
mod mpris;
mod player;
mod ui;

use std::io::{self, BufRead};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;

use anyhow::{Result, bail};
use clap::Parser;

use crate::library::Library;
use crate::player::{Player, PlayerEvent, RepeatMode};

#[derive(Debug, Parser)]
#[command(name = "reverie", version, about = "Minimal CLI/TUI music player")]
struct Cli {
    /// One or more audio files or directories
    #[arg(required = true)]
    paths: Vec<PathBuf>,
}

enum StdinMsg {
    Line(String),
    Eof,
}

fn format_track(library: &Library, path: &Path) -> String {
    if let Some(track) = library.get_by_path(path) {
        return track.format_label();
    }
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("unknown")
        .to_string()
}

fn format_time(secs: f64) -> String {
    let total = secs.max(0.0) as u64;
    let m = total / 60;
    let s = total % 60;
    format!("{m:02}:{s:02}")
}

fn print_help() {
    println!(
        "Commands:
  play | pause | p (toggle) | stop (s) | next (n) | prev (b)
  seek <+s|-s|s>   vol <0-100|+d|-d>   rate <0.25-4.0>
  shuffle          repeat [off|one|all]
  lib (library)    info                queue (ls)
  add <path>       rm <idx>            mv <from> <to>   jump <idx>
  status           help (?)            quit (q)"
    );
}

fn print_library(library: &Library) {
    println!("Library ({} tracks):", library.len());
    for (i, track) in library.tracks().iter().enumerate() {
        let album = track.album.as_deref().unwrap_or("");
        let dur = if track.duration_ms > 0 {
            format_time(track.duration_secs())
        } else {
            "--:--".to_string()
        };
        if album.is_empty() {
            println!("  {:>3}. {} [{dur}]", i + 1, track.format_label());
        } else {
            println!(
                "  {:>3}. {} — {} [{dur}]",
                i + 1,
                track.format_label(),
                album
            );
        }
    }
}

fn print_info(player: &Player, library: &Library) {
    let Some(path) = player.queue().current_path() else {
        println!("No current track.");
        return;
    };
    let Some(track) = library.get_by_path(path) else {
        println!("Path: {}", path.display());
        return;
    };
    println!("Title:        {}", track.display_title());
    println!(
        "Artist:       {}",
        track.artist.as_deref().unwrap_or("(none)")
    );
    println!(
        "Album:        {}",
        track.album.as_deref().unwrap_or("(none)")
    );
    println!(
        "Album Artist: {}",
        track.album_artist.as_deref().unwrap_or("(none)")
    );
    println!(
        "Genre:        {}",
        track.genre.as_deref().unwrap_or("(none)")
    );
    println!(
        "Track #:      {}",
        track
            .track_number
            .map(|n| n.to_string())
            .unwrap_or_else(|| "(none)".to_string())
    );
    println!("Duration:     {}", format_time(track.duration_secs()));
    println!("File URL:     {}", track.file_url());
    println!(
        "Cover Art:    {}",
        track
            .cover_art_url()
            .unwrap_or_else(|| "(none)".to_string())
    );
}

fn print_queue(player: &Player, library: &Library) {
    let current = player.queue().current_index();
    for (i, path) in player.queue().items().iter().enumerate() {
        let marker = if current == Some(i) { ">" } else { " " };
        println!("  {marker} {:>2}. {}", i + 1, format_track(library, path));
    }
}

fn print_status(player: &Player, library: &Library) {
    let track = player
        .queue()
        .current_path()
        .map(|p| format_track(library, p))
        .unwrap_or_else(|| "(none)".to_string());
    let total_dur = {
        let mpv_dur = player.duration();
        if mpv_dur > 0.0 {
            mpv_dur
        } else {
            player
                .queue()
                .current_path()
                .and_then(|p| library.get_by_path(p))
                .map(|t| t.duration_secs())
                .unwrap_or(0.0)
        }
    };
    println!(
        "[{:?}] {} | {}/{} | vol {:.0}% | rate {:.2}x | shuffle {} | repeat {}",
        player.status(),
        track,
        format_time(player.position()),
        format_time(total_dur),
        player.volume(),
        player.rate(),
        if player.queue().shuffle() { "on" } else { "off" },
        player.queue().repeat(),
    );
}

/// Handles one command line. Returns `true` if the application should exit.
fn handle_command(player: &mut Player, library: &mut Library, line: &str) -> Result<bool> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Ok(false);
    }

    let (cmd, rest) = match trimmed.split_once(char::is_whitespace) {
        Some((c, r)) => (c, r.trim()),
        None => (trimmed, ""),
    };

    match cmd {
        "q" | "quit" | "exit" => return Ok(true),
        "?" | "help" => print_help(),
        "status" => print_status(player, library),
        "lib" | "library" => print_library(library),
        "info" => print_info(player, library),
        "play" => {
            player.play()?;
            print_status(player, library);
        }
        "pause" => {
            player.pause()?;
            print_status(player, library);
        }
        "p" | "toggle" => {
            player.toggle_pause()?;
            print_status(player, library);
        }
        "s" | "stop" => {
            player.stop()?;
            print_status(player, library);
        }
        "n" | "next" => match player.next_track()? {
            Some(path) => println!("Playing: {}", format_track(library, &path)),
            None => println!("End of queue."),
        },
        "b" | "prev" => match player.prev_track()? {
            Some(path) => println!("Playing: {}", format_track(library, &path)),
            None => println!("No previous track."),
        },
        "seek" => {
            if rest.is_empty() {
                println!("Usage: seek <+sec|-sec|sec>");
            } else if let Ok(val) = rest.parse::<f64>() {
                if rest.starts_with('+') || rest.starts_with('-') {
                    player.seek_relative(val)?;
                } else {
                    player.seek_absolute(val)?;
                }
                println!("Seeked to {}", format_time(player.position()));
            } else {
                println!("Invalid seek value: {rest}");
            }
        }
        "vol" | "volume" => {
            if rest.is_empty() {
                println!("Volume: {:.0}%", player.volume());
            } else if let Ok(val) = rest.parse::<f64>() {
                let updated = if rest.starts_with('+') || rest.starts_with('-') {
                    player.adjust_volume(val)?
                } else {
                    player.set_volume(val)?
                };
                println!("Volume: {updated:.0}%");
            } else {
                println!("Invalid volume value: {rest}");
            }
        }
        "rate" | "speed" => {
            if rest.is_empty() {
                println!("Rate: {:.2}x", player.rate());
            } else if let Ok(val) = rest.parse::<f64>() {
                let updated = player.set_rate(val)?;
                println!("Rate: {updated:.2}x");
            } else {
                println!("Invalid rate value: {rest}");
            }
        }
        "shuffle" => {
            let enabled = player.toggle_shuffle()?;
            println!("Shuffle: {}", if enabled { "on" } else { "off" });
        }
        "repeat" => match rest {
            "" => {
                let mode = player.cycle_repeat()?;
                println!("Repeat: {mode}");
            }
            "off" => {
                player.set_repeat(RepeatMode::Off)?;
                println!("Repeat: off");
            }
            "one" => {
                player.set_repeat(RepeatMode::One)?;
                println!("Repeat: one");
            }
            "all" => {
                player.set_repeat(RepeatMode::All)?;
                println!("Repeat: all");
            }
            _ => println!("Usage: repeat [off|one|all]"),
        },
        "ls" | "queue" => print_queue(player, library),
        "add" => {
            if rest.is_empty() {
                println!("Usage: add <path>");
            } else {
                let target = PathBuf::from(rest);
                let scanned = Library::scan_paths(
                    &[target],
                    &config::library_cache_path(),
                    &config::cover_cache_dir(),
                )?;
                let count = scanned.len();
                for track in scanned.tracks() {
                    let path = track.path.clone();
                    library.add_track(track.clone());
                    player.add_to_queue(path)?;
                }
                println!("Added {count} track(s).");
            }
        }
        "rm" => match rest.parse::<usize>() {
            Ok(idx) if idx >= 1 => match player.remove_from_queue(idx - 1)? {
                Some(path) => println!("Removed: {}", format_track(library, &path)),
                None => println!("Index out of range: {idx}"),
            },
            _ => println!("Usage: rm <1-based-index>"),
        },
        "mv" => {
            let mut parts = rest.split_whitespace();
            match (
                parts.next().and_then(|s| s.parse::<usize>().ok()),
                parts.next().and_then(|s| s.parse::<usize>().ok()),
            ) {
                (Some(from), Some(to)) if from >= 1 && to >= 1 => {
                    if player.reorder_queue(from - 1, to - 1)? {
                        println!("Moved {from} -> {to}");
                    } else {
                        println!("Index out of range: {from} -> {to}");
                    }
                }
                _ => println!("Usage: mv <from> <to>"),
            }
        }
        "jump" => match rest.parse::<usize>() {
            Ok(idx) if idx >= 1 => match player.play_index(idx - 1)? {
                Some(path) => println!("Playing: {}", format_track(library, &path)),
                None => println!("Index out of range: {idx}"),
            },
            _ => println!("Usage: jump <1-based-index>"),
        },
        _ => println!("Unknown command: {cmd} (type 'help' for commands)"),
    }

    Ok(false)
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    let mut library = Library::scan_paths(
        &cli.paths,
        &config::library_cache_path(),
        &config::cover_cache_dir(),
    )?;
    if library.is_empty() {
        bail!("no audio files found in the provided path(s)");
    }

    let mut player = Player::new()?;
    for path in library.paths() {
        player.queue_mut().add(path);
    }

    println!("Indexed {} track(s).", library.len());
    if let Some(first) = player.queue().current_path().map(Path::to_path_buf) {
        println!(
            "Playing: {} (type 'help' for commands)",
            format_track(&library, &first)
        );
    }
    player.load_and_play_current()?;

    let (tx, rx) = mpsc::channel::<StdinMsg>();
    thread::spawn(move || {
        let stdin = io::stdin();
        for line in stdin.lock().lines() {
            match line {
                Ok(text) => {
                    if tx.send(StdinMsg::Line(text)).is_err() {
                        return;
                    }
                }
                Err(_) => break,
            }
        }
        let _ = tx.send(StdinMsg::Eof);
    });

    let mut stdin_open = true;
    loop {
        while stdin_open {
            match rx.try_recv() {
                Ok(StdinMsg::Line(line)) => {
                    if handle_command(&mut player, &mut library, &line)? {
                        return Ok(());
                    }
                }
                Ok(StdinMsg::Eof) | Err(mpsc::TryRecvError::Disconnected) => {
                    stdin_open = false;
                }
                Err(mpsc::TryRecvError::Empty) => break,
            }
        }

        if let Some(event) = player.poll_event(0.1)? {
            match event {
                PlayerEvent::TrackAdvanced(path) => {
                    println!("Now playing: {}", format_track(&library, &path));
                }
                PlayerEvent::QueueEnded => {
                    println!("Queue ended.");
                    if !stdin_open {
                        return Ok(());
                    }
                }
                PlayerEvent::PlaybackError(msg) => {
                    eprintln!("Error: {msg}");
                }
                PlayerEvent::Shutdown => return Ok(()),
                PlayerEvent::FileLoaded => {}
            }
        }
    }
}
