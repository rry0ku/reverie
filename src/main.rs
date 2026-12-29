mod config;
mod input;
mod library;
mod mpris;
mod player;
mod ui;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use clap::Parser;
use crossterm::event::{self, Event};

use crate::config::playlists as pl_store;
use crate::config::session::SessionState;
use crate::input::{Action, InputMode, MouseAction, MouseState, map_key_event};
use crate::library::{Library, extract_metadata, path_to_file_url};
use crate::mpris::{
    MprisCommand, MprisHandle, MprisPlaylistInfo, MprisSnapshot, MprisTrackInfo, fallback_title,
    index_from_track_id, track_id_for_index,
};
use crate::player::{PlaybackStatus, Player, PlayerEvent};
use crate::ui::{ControlId, FocusPane, TerminalGuard, UiState};

#[derive(Debug, Parser)]
#[command(name = "reverie", version, about = "Minimal CLI/TUI music player")]
struct Cli {
    /// One or more audio files or directories
    #[arg(required = true)]
    paths: Vec<PathBuf>,
}

fn effective_duration(player: &Player, library: &Library) -> f64 {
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
}

fn save_session(player: &Player) {
    let state = SessionState {
        last_track: player.queue().current_path().map(PathBuf::from),
        position_secs: player.position(),
        volume: player.volume(),
        rate: player.rate(),
        shuffle: player.queue().shuffle(),
        repeat: player.queue().repeat(),
    };
    let _ = state.save(&config::session_path());
}

fn playlist_id_for_index(index: usize) -> String {
    format!("/org/reverie/playlist/{index}")
}

fn index_from_playlist_id(id: &str) -> Option<usize> {
    id.strip_prefix("/org/reverie/playlist/")?.parse().ok()
}

fn build_mpris_snapshot(player: &Player, library: &Library, ui: &UiState) -> MprisSnapshot {
    let tracks = player
        .queue()
        .items()
        .iter()
        .enumerate()
        .map(|(idx, path)| {
            if let Some(track) = library.get_by_path(path) {
                MprisTrackInfo {
                    id: track_id_for_index(idx),
                    path: track.path.clone(),
                    title: track.title.clone(),
                    artist: track.artist.clone(),
                    album: track.album.clone(),
                    album_artist: track.album_artist.clone(),
                    genre: track.genre.clone(),
                    track_number: track.track_number,
                    duration_us: (track.duration_ms as i64) * 1000,
                    file_url: track.file_url(),
                    cover_art_url: track.cover_art_url(),
                }
            } else {
                MprisTrackInfo {
                    id: track_id_for_index(idx),
                    path: path.clone(),
                    title: fallback_title(path),
                    artist: None,
                    album: None,
                    album_artist: None,
                    genre: None,
                    track_number: None,
                    duration_us: 0,
                    file_url: path_to_file_url(path),
                    cover_art_url: None,
                }
            }
        })
        .collect();

    let playlists = ui
        .playlists
        .iter()
        .enumerate()
        .map(|(idx, pl)| MprisPlaylistInfo {
            id: playlist_id_for_index(idx),
            name: pl.name.clone(),
            active: ui.active_playlist.as_deref() == Some(pl.name.as_str()),
        })
        .collect();

    MprisSnapshot {
        status: player.status(),
        position_us: (player.position().max(0.0) * 1_000_000.0) as i64,
        position_updated_at: Instant::now(),
        volume: (player.volume() / 100.0).clamp(0.0, 1.0),
        rate: player.rate(),
        repeat: player.queue().repeat(),
        shuffle: player.queue().shuffle(),
        current_index: player.queue().current_index(),
        tracks,
        playlists,
    }
}

fn load_playlist_into_player(
    index: usize,
    player: &mut Player,
    library: &mut Library,
    ui: &mut UiState,
) {
    let Some(pl) = ui.playlists.get(index).cloned() else {
        return;
    };
    let valid_paths: Vec<PathBuf> = pl.tracks.into_iter().filter(|p| p.is_file()).collect();
    if valid_paths.is_empty() {
        ui.status_message = Some(format!("Playlist '{}' has no valid files", pl.name));
        return;
    }

    player.queue_mut().clear();
    for path in valid_paths {
        if library.get_by_path(&path).is_none() {
            let track = extract_metadata(&path, &config::cover_cache_dir());
            library.add_track(track);
        }
        player.queue_mut().add(path);
    }
    player.queue_mut().select(0);
    let _ = player.load_and_play_current();
    ui.update_filter(library);
    ui.queue_state.select(Some(0));
    ui.active_playlist = Some(pl.name.clone());
    ui.status_message = Some(format!("Loaded playlist: {}", pl.name));
}

fn play_library_row(player: &mut Player, library: &Library, ui: &mut UiState, row_idx: usize) {
    let Some(&lib_idx) = ui.filtered_library.get(row_idx) else {
        return;
    };
    let Some(track) = library.tracks().get(lib_idx) else {
        return;
    };
    if let Some(qpos) = player.queue().items().iter().position(|p| p == &track.path) {
        let _ = player.play_index(qpos);
        ui.queue_state.select(Some(qpos));
    } else {
        let _ = player.add_to_queue(track.path.clone());
        let last = player.queue().len().saturating_sub(1);
        let _ = player.play_index(last);
        ui.queue_state.select(Some(last));
    }
    ui.status_message = None;
}

fn handle_action(
    action: Action,
    player: &mut Player,
    library: &mut Library,
    ui: &mut UiState,
    mpris: &mut MprisHandle,
) -> Result<bool> {
    match action {
        Action::Quit => return Ok(true),
        Action::None => {}
        Action::MoveUp => {
            if ui.mode == InputMode::Playlists {
                ui.move_playlist_selection(-1);
            } else {
                ui.move_selection(-1, player.queue().len());
            }
            ui.dirty = true;
        }
        Action::MoveDown => {
            if ui.mode == InputMode::Playlists {
                ui.move_playlist_selection(1);
            } else {
                ui.move_selection(1, player.queue().len());
            }
            ui.dirty = true;
        }
        Action::PageUp => {
            ui.move_selection(-10, player.queue().len());
            ui.dirty = true;
        }
        Action::PageDown => {
            ui.move_selection(10, player.queue().len());
            ui.dirty = true;
        }
        Action::GoTop => {
            ui.jump_selection(true, player.queue().len());
            ui.dirty = true;
        }
        Action::GoBottom => {
            ui.jump_selection(false, player.queue().len());
            ui.dirty = true;
        }
        Action::SeekBackward(secs) => {
            if player.seek_relative(-secs).is_ok() {
                mpris.emit_seeked(player.position());
            }
            ui.dirty = true;
        }
        Action::SeekForward(secs) => {
            if player.seek_relative(secs).is_ok() {
                mpris.emit_seeked(player.position());
            }
            ui.dirty = true;
        }
        Action::PlaySelected => {
            match ui.focus {
                FocusPane::Library => {
                    if let Some(row_idx) = ui.library_state.selected() {
                        play_library_row(player, library, ui, row_idx);
                    }
                }
                FocusPane::Queue => {
                    if let Some(qidx) = ui.selected_queue_index() {
                        let _ = player.play_index(qidx);
                        ui.status_message = None;
                    }
                }
            }
            ui.dirty = true;
        }
        Action::TogglePause => {
            let _ = player.toggle_pause();
            ui.dirty = true;
        }
        Action::Stop => {
            let _ = player.stop();
            ui.dirty = true;
        }
        Action::NextTrack => {
            if let Ok(None) = player.next_track() {
                ui.status_message = Some("End of queue".to_string());
            } else {
                ui.status_message = None;
            }
            ui.dirty = true;
        }
        Action::PrevTrack => {
            let _ = player.prev_track();
            ui.status_message = None;
            ui.dirty = true;
        }
        Action::VolumeUp => {
            let vol = player.adjust_volume(5.0).unwrap_or_else(|_| player.volume());
            ui.status_message = Some(format!("Volume: {vol:.0}%"));
            ui.dirty = true;
        }
        Action::VolumeDown => {
            let vol = player.adjust_volume(-5.0).unwrap_or_else(|_| player.volume());
            ui.status_message = Some(format!("Volume: {vol:.0}%"));
            ui.dirty = true;
        }
        Action::RateUp => {
            let rate = player.set_rate(player.rate() + 0.1).unwrap_or_else(|_| player.rate());
            ui.status_message = Some(format!("Rate: {rate:.2}x"));
            ui.dirty = true;
        }
        Action::RateDown => {
            let rate = player.set_rate(player.rate() - 0.1).unwrap_or_else(|_| player.rate());
            ui.status_message = Some(format!("Rate: {rate:.2}x"));
            ui.dirty = true;
        }
        Action::ToggleShuffle => {
            if let Ok(on) = player.toggle_shuffle() {
                ui.status_message = Some(format!("Shuffle: {}", if on { "on" } else { "off" }));
            }
            ui.dirty = true;
        }
        Action::CycleRepeat => {
            if let Ok(mode) = player.cycle_repeat() {
                ui.status_message = Some(format!("Repeat: {mode}"));
            }
            ui.dirty = true;
        }
        Action::SwitchPane => {
            ui.focus = match ui.focus {
                FocusPane::Library => FocusPane::Queue,
                FocusPane::Queue => FocusPane::Library,
            };
            ui.dirty = true;
        }
        Action::AddToQueue => {
            if ui.focus == FocusPane::Library {
                if let Some(lib_idx) = ui.selected_library_track_index() {
                    if let Some(track) = library.tracks().get(lib_idx) {
                        let _ = player.add_to_queue(track.path.clone());
                        ui.clamp_selections(player.queue().len());
                        ui.status_message = Some(format!("Queued: {}", track.display_title()));
                    }
                }
            }
            ui.dirty = true;
        }
        Action::RemoveFromQueue => {
            if ui.focus == FocusPane::Queue {
                if let Some(qidx) = ui.selected_queue_index() {
                    let _ = player.remove_from_queue(qidx);
                    ui.clamp_selections(player.queue().len());
                    ui.status_message = Some("Removed from queue".to_string());
                }
            }
            ui.dirty = true;
        }
        Action::MoveQueueUp => {
            if ui.focus == FocusPane::Queue {
                if let Some(qidx) = ui.selected_queue_index() {
                    if qidx > 0 && player.reorder_queue(qidx, qidx - 1).unwrap_or(false) {
                        ui.queue_state.select(Some(qidx - 1));
                    }
                }
            }
            ui.dirty = true;
        }
        Action::MoveQueueDown => {
            if ui.focus == FocusPane::Queue {
                if let Some(qidx) = ui.selected_queue_index() {
                    let len = player.queue().len();
                    if qidx + 1 < len && player.reorder_queue(qidx, qidx + 1).unwrap_or(false) {
                        ui.queue_state.select(Some(qidx + 1));
                    }
                }
            }
            ui.dirty = true;
        }
        Action::OpenSearch => {
            ui.focus = FocusPane::Library;
            ui.mode = InputMode::Search;
            ui.status_message = None;
            ui.dirty = true;
        }
        Action::OpenPlaylists => {
            ui.playlists = pl_store::list_playlists(&config::playlists_dir());
            ui.clamp_playlist_selection();
            ui.mode = InputMode::Playlists;
            ui.dirty = true;
        }
        Action::PlaylistLoad => {
            if let Some(idx) = ui.playlist_state.selected() {
                load_playlist_into_player(idx, player, library, ui);
                ui.mode = InputMode::Normal;
            }
            ui.dirty = true;
        }
        Action::PlaylistNew => {
            ui.playlist_name_input.clear();
            ui.mode = InputMode::PlaylistCreate;
            ui.dirty = true;
        }
        Action::PlaylistOverwrite => {
            if let Some(idx) = ui.playlist_state.selected() {
                if let Some(name) = ui.playlists.get(idx).map(|p| p.name.clone()) {
                    match pl_store::save_playlist(
                        &config::playlists_dir(),
                        &name,
                        player.queue().items(),
                    ) {
                        Ok(_) => {
                            ui.playlists = pl_store::list_playlists(&config::playlists_dir());
                            ui.clamp_playlist_selection();
                            ui.active_playlist = Some(name.clone());
                            ui.status_message = Some(format!("Saved playlist: {name}"));
                        }
                        Err(err) => ui.status_message = Some(format!("Save error: {err}")),
                    }
                }
            }
            ui.dirty = true;
        }
        Action::PlaylistDelete => {
            if let Some(idx) = ui.playlist_state.selected() {
                if let Some(name) = ui.playlists.get(idx).map(|p| p.name.clone()) {
                    match pl_store::delete_playlist(&config::playlists_dir(), &name) {
                        Ok(true) => {
                            if ui.active_playlist.as_deref() == Some(name.as_str()) {
                                ui.active_playlist = None;
                            }
                            ui.playlists = pl_store::list_playlists(&config::playlists_dir());
                            ui.clamp_playlist_selection();
                            ui.status_message = Some(format!("Deleted playlist: {name}"));
                        }
                        Ok(false) => {}
                        Err(err) => ui.status_message = Some(format!("Delete error: {err}")),
                    }
                }
            }
            ui.dirty = true;
        }
        Action::PlaylistNameChar(c) => {
            ui.playlist_name_input.push(c);
            ui.dirty = true;
        }
        Action::PlaylistNameBackspace => {
            ui.playlist_name_input.pop();
            ui.dirty = true;
        }
        Action::PlaylistNameConfirm => {
            let name = ui.playlist_name_input.trim().to_string();
            if !name.is_empty() {
                match pl_store::save_playlist(
                    &config::playlists_dir(),
                    &name,
                    player.queue().items(),
                ) {
                    Ok(_) => {
                        ui.playlists = pl_store::list_playlists(&config::playlists_dir());
                        if let Some(pos) = ui.playlists.iter().position(|p| p.name == name) {
                            ui.playlist_state.select(Some(pos));
                        }
                        ui.active_playlist = Some(name.clone());
                        ui.status_message = Some(format!("Created playlist: {name}"));
                    }
                    Err(err) => ui.status_message = Some(format!("Save error: {err}")),
                }
            }
            ui.playlist_name_input.clear();
            ui.mode = InputMode::Playlists;
            ui.dirty = true;
        }
        Action::CloseOverlay => {
            match ui.mode {
                InputMode::Search => {
                    ui.search_query.clear();
                    ui.update_filter(library);
                    ui.mode = InputMode::Normal;
                }
                InputMode::Help | InputMode::Playlists => {
                    ui.mode = InputMode::Normal;
                }
                InputMode::PlaylistCreate => {
                    ui.playlist_name_input.clear();
                    ui.mode = InputMode::Playlists;
                }
                InputMode::Normal => {
                    if !ui.search_query.is_empty() {
                        ui.search_query.clear();
                        ui.update_filter(library);
                    }
                }
            }
            ui.dirty = true;
        }
        Action::SearchChar(c) => {
            ui.search_query.push(c);
            ui.update_filter(library);
            ui.dirty = true;
        }
        Action::SearchBackspace => {
            ui.search_query.pop();
            ui.update_filter(library);
            ui.dirty = true;
        }
        Action::SearchConfirm => {
            ui.mode = InputMode::Normal;
            ui.dirty = true;
        }
        Action::ToggleHelp => {
            ui.mode = if ui.mode == InputMode::Help {
                InputMode::Normal
            } else {
                InputMode::Help
            };
            ui.dirty = true;
        }
    }
    Ok(false)
}

fn handle_mouse_action(
    action: MouseAction,
    player: &mut Player,
    library: &Library,
    ui: &mut UiState,
    mpris: &mut MprisHandle,
) {
    match action {
        MouseAction::None => {}
        MouseAction::DismissOverlay => {
            ui.mode = InputMode::Normal;
            ui.dirty = true;
        }
        MouseAction::SelectLibrary(idx) => {
            ui.focus = FocusPane::Library;
            ui.library_state.select(Some(idx));
            ui.dirty = true;
        }
        MouseAction::PlayLibrary(idx) => {
            ui.focus = FocusPane::Library;
            ui.library_state.select(Some(idx));
            play_library_row(player, library, ui, idx);
            ui.dirty = true;
        }
        MouseAction::SelectQueue(idx) => {
            ui.focus = FocusPane::Queue;
            ui.queue_state.select(Some(idx));
            ui.dirty = true;
        }
        MouseAction::PlayQueue(idx) => {
            ui.focus = FocusPane::Queue;
            ui.queue_state.select(Some(idx));
            let _ = player.play_index(idx);
            ui.status_message = None;
            ui.dirty = true;
        }
        MouseAction::ReorderQueue { from, to } => {
            if player.reorder_queue(from, to).unwrap_or(false) {
                ui.queue_state.select(Some(to));
                ui.dirty = true;
            }
        }
        MouseAction::SeekRatio(ratio) => {
            let dur = effective_duration(player, library);
            if dur > 0.0 {
                let target = dur * ratio.clamp(0.0, 1.0);
                if player.seek_absolute(target).is_ok() {
                    mpris.emit_seeked(target);
                }
                ui.dirty = true;
            }
        }
        MouseAction::SetVolumeRatio(ratio) => {
            let target = (ratio.clamp(0.0, 1.0) * 100.0).round();
            if let Ok(vol) = player.set_volume(target) {
                ui.status_message = Some(format!("Volume: {vol:.0}%"));
            }
            ui.dirty = true;
        }
        MouseAction::ScrollLibrary(delta) => {
            ui.scroll_library(delta);
            ui.dirty = true;
        }
        MouseAction::ScrollQueue(delta) => {
            ui.scroll_queue(player.queue().len(), delta);
            ui.dirty = true;
        }
        MouseAction::ClickControl(ctrl) => {
            match ctrl {
                ControlId::Prev => {
                    let _ = player.prev_track();
                    ui.status_message = None;
                }
                ControlId::PlayPause => {
                    let _ = player.toggle_pause();
                }
                ControlId::Next => {
                    if let Ok(None) = player.next_track() {
                        ui.status_message = Some("End of queue".to_string());
                    } else {
                        ui.status_message = None;
                    }
                }
                ControlId::Shuffle => {
                    if let Ok(on) = player.toggle_shuffle() {
                        ui.status_message =
                            Some(format!("Shuffle: {}", if on { "on" } else { "off" }));
                    }
                }
                ControlId::Repeat => {
                    if let Ok(mode) = player.cycle_repeat() {
                        ui.status_message = Some(format!("Repeat: {mode}"));
                    }
                }
            }
            ui.dirty = true;
        }
        MouseAction::HoverChanged(next) => {
            ui.hovered = next;
            ui.dirty = true;
        }
    }
}

fn handle_mpris_command(
    cmd: MprisCommand,
    player: &mut Player,
    library: &mut Library,
    ui: &mut UiState,
    mpris: &mut MprisHandle,
) -> bool {
    match cmd {
        MprisCommand::Quit => return true,
        MprisCommand::Play => {
            let _ = player.play();
        }
        MprisCommand::Pause => {
            let _ = player.pause();
        }
        MprisCommand::PlayPause => {
            let _ = player.toggle_pause();
        }
        MprisCommand::Stop => {
            let _ = player.stop();
        }
        MprisCommand::Next => {
            let _ = player.next_track();
        }
        MprisCommand::Previous => {
            let _ = player.prev_track();
        }
        MprisCommand::Seek(offset_us) => {
            let offset_secs = offset_us as f64 / 1_000_000.0;
            if player.seek_relative(offset_secs).is_ok() {
                mpris.emit_seeked(player.position());
            }
        }
        MprisCommand::SetPosition {
            track_id,
            position_us,
        } => {
            if let Some(target_idx) = index_from_track_id(&track_id) {
                if player.queue().current_index() == Some(target_idx) {
                    let target_secs = (position_us as f64 / 1_000_000.0).max(0.0);
                    if player.seek_absolute(target_secs).is_ok() {
                        mpris.emit_seeked(target_secs);
                    }
                }
            }
        }
        MprisCommand::OpenUri(path) => {
            if path.is_file() {
                let track = extract_metadata(&path, &config::cover_cache_dir());
                library.add_track(track);
                ui.update_filter(library);
                let qpos = player.queue().items().iter().position(|p| p == &path);
                if let Some(idx) = qpos {
                    let _ = player.play_index(idx);
                    ui.queue_state.select(Some(idx));
                } else {
                    let _ = player.add_to_queue(path);
                    let last = player.queue().len().saturating_sub(1);
                    let _ = player.play_index(last);
                    ui.queue_state.select(Some(last));
                }
            }
        }
        MprisCommand::SetVolume(vol) => {
            let _ = player.set_volume((vol * 100.0).clamp(0.0, 100.0));
        }
        MprisCommand::SetRate(rate) => {
            let _ = player.set_rate(rate);
        }
        MprisCommand::SetLoopStatus(mode) => {
            let _ = player.set_repeat(mode);
        }
        MprisCommand::SetShuffle(enabled) => {
            player.queue_mut().set_shuffle(enabled);
            if player.status() != PlaybackStatus::Stopped {
                let _ = player.sync_gapless_next();
            }
        }
        MprisCommand::TrackListAdd {
            path,
            after_track: _,
            set_as_current,
        } => {
            if path.is_file() {
                let track = extract_metadata(&path, &config::cover_cache_dir());
                library.add_track(track);
                ui.update_filter(library);
                let _ = player.add_to_queue(path);
                ui.clamp_selections(player.queue().len());
                if set_as_current {
                    let last = player.queue().len().saturating_sub(1);
                    let _ = player.play_index(last);
                    ui.queue_state.select(Some(last));
                }
            }
        }
        MprisCommand::TrackListRemove(track_id) => {
            if let Some(idx) = index_from_track_id(&track_id) {
                let _ = player.remove_from_queue(idx);
                ui.clamp_selections(player.queue().len());
            }
        }
        MprisCommand::TrackListGoTo(track_id) => {
            if let Some(idx) = index_from_track_id(&track_id) {
                let _ = player.play_index(idx);
                ui.queue_state.select(Some(idx));
            }
        }
        MprisCommand::ActivatePlaylist(id) => {
            if let Some(idx) = index_from_playlist_id(&id) {
                load_playlist_into_player(idx, player, library, ui);
            }
        }
    }
    ui.dirty = true;
    false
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

    let mut guard = TerminalGuard::enter()?;
    let mut ui = UiState::new(library.len(), player.queue().len());
    ui.playlists = pl_store::list_playlists(&config::playlists_dir());
    ui.clamp_playlist_selection();
    let mut mouse = MouseState::default();

    // Restore last session settings and resume position if the track is in the queue.
    let mut pending_resume_seek: Option<f64> = None;
    if let Some(session) = SessionState::load(&config::session_path()) {
        let _ = player.set_volume(session.volume);
        let _ = player.set_rate(session.rate);
        player.queue_mut().set_shuffle(session.shuffle);
        player.queue_mut().set_repeat(session.repeat);
        if let Some(last_path) = session.last_track {
            if let Some(pos) = player.queue().items().iter().position(|p| p == &last_path) {
                player.queue_mut().select(pos);
                ui.queue_state.select(Some(pos));
                if session.position_secs > 1.0 {
                    pending_resume_seek = Some(session.position_secs);
                }
            }
        }
    }

    if let Err(err) = player.load_and_play_current() {
        ui.status_message = Some(format!("Playback error: {err}"));
    }

    let mut mpris = MprisHandle::start(build_mpris_snapshot(&player, &library, &ui));

    let tick_rate = Duration::from_millis(250);
    let mut last_tick = Instant::now();

    loop {
        if ui.dirty {
            guard
                .terminal_mut()
                .draw(|frame| ui::render(frame, &mut ui, &player, &library))?;
            ui.dirty = false;
        }

        let mut state_changed = false;

        while let Some(cmd) = mpris.try_recv_command() {
            if handle_mpris_command(cmd, &mut player, &mut library, &mut ui, &mut mpris) {
                save_session(&player);
                return Ok(());
            }
            state_changed = true;
        }

        if event::poll(Duration::from_millis(50))? {
            match event::read()? {
                Event::Key(key) => {
                    let action = map_key_event(key, ui.mode);
                    if handle_action(action, &mut player, &mut library, &mut ui, &mut mpris)? {
                        break;
                    }
                    state_changed = true;
                }
                Event::Mouse(mouse_event) => {
                    let action = mouse.handle_mouse_event(
                        mouse_event,
                        &ui.layout,
                        ui.library_state.offset(),
                        ui.filtered_library.len(),
                        ui.queue_state.offset(),
                        player.queue().len(),
                        ui.mode,
                        ui.hovered,
                        Instant::now(),
                    );
                    let next_drag = mouse.dragging_queue_index();
                    if ui.dragging_queue_index != next_drag {
                        ui.dragging_queue_index = next_drag;
                        ui.dirty = true;
                    }
                    handle_mouse_action(action, &mut player, &library, &mut ui, &mut mpris);
                    state_changed = true;
                }
                Event::Resize(_, _) => {
                    ui.dirty = true;
                }
                _ => {}
            }
        }

        while let Ok(Some(ev)) = player.poll_event(0.0) {
            match ev {
                PlayerEvent::FileLoaded => {
                    if let Some(seek_to) = pending_resume_seek.take() {
                        if player.seek_absolute(seek_to).is_ok() {
                            mpris.emit_seeked(seek_to);
                        }
                    }
                    ui.status_message = None;
                    ui.dirty = true;
                    state_changed = true;
                }
                PlayerEvent::TrackAdvanced(_) => {
                    save_session(&player);
                    ui.status_message = None;
                    ui.dirty = true;
                    state_changed = true;
                }
                PlayerEvent::QueueEnded => {
                    ui.status_message = Some("Queue ended".to_string());
                    ui.dirty = true;
                    state_changed = true;
                }
                PlayerEvent::PlaybackError(msg) => {
                    ui.status_message = Some(format!("Error: {msg}"));
                    ui.dirty = true;
                    state_changed = true;
                }
                PlayerEvent::Shutdown => {
                    save_session(&player);
                    return Ok(());
                }
            }
        }

        if last_tick.elapsed() >= tick_rate {
            last_tick = Instant::now();
            if player.status() == PlaybackStatus::Playing {
                ui.dirty = true;
                state_changed = true;
            }
        }

        if state_changed {
            mpris.sync_state(build_mpris_snapshot(&player, &library, &ui));
        }
    }

    save_session(&player);
    Ok(())
}
