mod config;
mod input;
mod library;
mod mpris;
mod player;
mod ui;

use std::path::PathBuf;

use anyhow::{Result, bail};
use clap::Parser;

use crate::player::Player;

#[derive(Debug, Parser)]
#[command(name = "reverie", version, about = "Minimal CLI/TUI music player")]
struct Cli {
    /// Path to an audio file (folder scanning arrives in Stage 3)
    path: PathBuf,
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    if !cli.path.exists() {
        bail!("path does not exist: {}", cli.path.display());
    }
    if cli.path.is_dir() {
        bail!(
            "folder playback is not implemented yet (Stage 3): {}",
            cli.path.display()
        );
    }
    if !cli.path.is_file() {
        bail!("path is not a regular file: {}", cli.path.display());
    }

    let display_name = cli
        .path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("unknown");

    let mut player = Player::new()?;
    println!("Playing: {display_name}");
    player.play_file(&cli.path)?;
    player.wait_until_finished()?;

    Ok(())
}
