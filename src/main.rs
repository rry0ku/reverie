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

use crate::player::{Player, PlayerEvent, RepeatMode};

#[derive(Debug, Parser)]
#[command(name = "reverie", version, about = "Minimal CLI/TUI music player")]
struct Cli {
    /// One or more audio files (folder scanning arrives in Stage 3)
    #[arg(required = true)]
    paths: Vec<PathBuf>,
}

enum StdinMsg {
    Line(String),
    Eof,
}

fn validate_file(path: &Path) -> Result<()> {
    if !path.exists() {
        bail!("path does not exist: {}", path.display());
    }
    if path.is_dir() {
        bail!(
            "folder playback is not implemented yet (Stage 3): {}",
            path.display()
        );
    }
    if !path.is_file() {
        bail!("path is not a regular file: {}", path.display());
    }
    Ok(())
}

fn display_name(path: &Path) -> &str {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("unknown")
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
  queue (ls)       add <path>          rm <idx>   mv <from> <to>   jump <idx>
  status           help (?)            quit (q)"
    );
}

fn print_queue(player: &Player) {
    let current = player.queue().current_index();
    for (i, path) in player.queue().items().iter().enumerate() {
        let marker = if current == Some(i) { ">" } else { " " };
        println!("  {marker} {:>2}. {}", i + 1, display_name(path));
    }
}

fn print_status(player: &Player) {
    let track = player
        .queue()
        .current_path()
        .map(display_name)
        .unwrap_or("(none)");
    println!(
        "[{:?}] {} | {}/{} | vol {:.0}% | rate {:.2}x | shuffle {} | repeat {}",
        player.status(),
        track,
        format_time(player.position()),
        format_time(player.duration()),
        player.volume(),
        player.rate(),
        if player.queue().shuffle() { "on" } else { "off" },
        player.queue().repeat(),
    );
}

/// Handles one command line. Returns `true` if the application should exit.
fn handle_command(player: &mut Player, line: &str) -> Result<bool> {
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
        "status" => print_status(player),
        "play" => {
            player.play()?;
            print_status(player);
        }
        "pause" => {
            player.pause()?;
            print_status(player);
        }
        "p" | "toggle" => {
            player.toggle_pause()?;
            print_status(player);
        }
        "s" | "stop" => {
            player.stop()?;
            print_status(player);
        }
        "n" | "next" => match player.next_track()? {
            Some(path) => println!("Playing: {}", display_name(&path)),
            None => println!("End of queue."),
        },
        "b" | "prev" => match player.prev_track()? {
            Some(path) => println!("Playing: {}", display_name(&path)),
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
        "ls" | "queue" => print_queue(player),
        "add" => {
            if rest.is_empty() {
                println!("Usage: add <path>");
            } else {
                let path = PathBuf::from(rest);
                validate_file(&path)?;
                player.add_to_queue(path.clone())?;
                println!("Added: {}", display_name(&path));
            }
        }
        "rm" => match rest.parse::<usize>() {
            Ok(idx) if idx >= 1 => match player.remove_from_queue(idx - 1)? {
                Some(path) => println!("Removed: {}", display_name(&path)),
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
                Some(path) => println!("Playing: {}", display_name(&path)),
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
    for path in &cli.paths {
        validate_file(path)?;
    }

    let mut player = Player::new()?;
    for path in cli.paths {
        player.queue_mut().add(path);
    }

    if let Some(first) = player.queue().current_path().map(Path::to_path_buf) {
        println!("Playing: {} (type 'help' for commands)", display_name(&first));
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
                    if handle_command(&mut player, &line)? {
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
                    println!("Now playing: {}", display_name(&path));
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
