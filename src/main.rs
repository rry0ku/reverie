mod config;
mod input;
mod library;
mod mpris;
mod player;
mod ui;

use std::env;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::Result;
use crossterm::event::{self, Event, MouseButton, MouseEventKind};

use crate::config::playlists as pl_store;
use crate::config::session::SessionState;
use crate::input::{Action, InputMode, MouseAction, MouseState, map_key_event};
use crate::library::{Library, extract_metadata, path_to_file_url};
use crate::mpris::{
    MprisCommand, MprisHandle, MprisPlaylistInfo, MprisSnapshot, MprisTrackInfo, fallback_title,
    index_from_track_id, track_id_for_index,
};
use crate::player::{PlaybackStatus, Player, PlayerEvent, Visualizer};
use crate::ui::{
    BrowserEntryKind, ControlId, FocusPane, HomeItem, Screen, TerminalGuard, Theme, UiState,
    format_hex, parse_hex,
};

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

fn save_session(player: &Player, last_paths: &[PathBuf], visualizer_fps: u32) {
    let state = SessionState {
        last_paths: last_paths.to_vec(),
        last_track: player.queue().current_path().map(PathBuf::from),
        position_secs: player.position(),
        volume: player.volume(),
        rate: player.rate(),
        shuffle: player.queue().shuffle(),
        repeat: player.queue().repeat(),
        visualizer_fps: visualizer_fps.clamp(1, 60),
    };
    let _ = state.save(&config::session_path());
}

fn next_visualizer_fps(current: u32) -> u32 {
    match current {
        0..=37 => 45,
        38..=52 => 60,
        _ => 30,
    }
}

fn build_home_items(session: Option<&SessionState>) -> (Vec<HomeItem>, Option<String>) {
    let mut items = Vec::new();
    let mut resume_label = None;
    if let Some(s) = session {
        let has_valid = s.last_paths.iter().any(|p| p.exists());
        if has_valid {
            items.push(HomeItem::Resume);
            resume_label = s.last_track.as_deref().map(fallback_title);
        }
    }
    if let Some(music_dir) = config::default_music_dir() {
        items.push(HomeItem::OpenMusic(music_dir));
    }
    items.push(HomeItem::Browse);
    items.push(HomeItem::Playlists);
    items.push(HomeItem::Themes);
    items.push(HomeItem::Quit);
    (items, resume_label)
}

fn source_label_for_paths(paths: &[PathBuf]) -> String {
    if paths.len() == 1 {
        paths[0]
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("library")
            .to_string()
    } else {
        format!("{} sources", paths.len())
    }
}

fn sync_visualizer(visualizer: &mut Visualizer, ui: &UiState) {
    visualizer.set_enabled(ui.show_visualizer && ui.screen == Screen::Player);
}

fn action_mutates_player_state(action: &Action) -> bool {
    !matches!(
        action,
        Action::None
            | Action::MoveUp
            | Action::MoveDown
            | Action::PageUp
            | Action::PageDown
            | Action::GoTop
            | Action::GoBottom
            | Action::SwitchPane
            | Action::ToggleQueue
            | Action::ToggleVisualizer
            | Action::CycleVisualizerFps
            | Action::OpenSearch
            | Action::OpenPlaylists
            | Action::OpenBrowser
            | Action::OpenThemes
            | Action::ThemeApply
            | Action::ThemeCustomize
            | Action::ThemeHueLeft
            | Action::ThemeHueRight
            | Action::ThemeDarken
            | Action::ThemeBrighten
            | Action::ThemeEditHex
            | Action::ThemeHexChar(_)
            | Action::ThemeHexBackspace
            | Action::ThemeHexConfirm
            | Action::GoHome
            | Action::BrowseSearchOpen
            | Action::BrowseSearchChar(_)
            | Action::BrowseSearchBackspace
            | Action::SearchChar(_)
            | Action::SearchBackspace
            | Action::PlaylistNameChar(_)
            | Action::PlaylistNameBackspace
            | Action::ToggleHelp
            | Action::CloseOverlay
            | Action::BrowserUpDir
    )
}

fn mouse_action_mutates_player_state(action: &MouseAction) -> bool {
    !matches!(
        action,
        MouseAction::None
            | MouseAction::HoverChanged(_)
            | MouseAction::DismissOverlay
            | MouseAction::SelectLibrary(_)
            | MouseAction::SelectQueue(_)
            | MouseAction::ScrollLibrary(_)
            | MouseAction::ScrollQueue(_)
    )
}

fn seek_relative_and_emit(
    player: &mut Player,
    library: &Library,
    mpris: &mut MprisHandle,
    delta_secs: f64,
) {
    let dur = effective_duration(player, library);
    let mut target = (player.position() + delta_secs).max(0.0);
    if dur > 0.0 {
        target = target.min(dur);
    }
    if player.seek_relative(delta_secs).is_ok() {
        mpris.emit_seeked(target);
    }
}

fn prev_track_and_emit(player: &mut Player, mpris: &mut MprisHandle) {
    let restarting = player.status() != PlaybackStatus::Stopped && player.position() > 3.0;
    if player.prev_track().is_ok() && restarting {
        mpris.emit_seeked(0.0);
    }
}

fn load_paths_into_app(
    paths: &[PathBuf],
    player: &mut Player,
    library: &mut Library,
    ui: &mut UiState,
    active_paths: &mut Vec<PathBuf>,
    resume_session: Option<&SessionState>,
) -> Option<f64> {
    let Ok(scanned) = Library::scan_paths(
        paths,
        &config::library_cache_path(),
        &config::cover_cache_dir(),
    ) else {
        ui.set_status("could not scan path");
        return None;
    };

    if scanned.is_empty() {
        ui.set_status("no audio files found");
        return None;
    }

    *library = scanned;
    *active_paths = paths.to_vec();
    player.queue_mut().clear();
    for p in library.paths() {
        player.queue_mut().add(p);
    }

    let mut pending_seek = None;
    if let Some(session) = resume_session {
        let _ = player.set_volume(session.volume);
        let _ = player.set_rate(session.rate);
        player.queue_mut().set_shuffle(session.shuffle);
        player.queue_mut().set_repeat(session.repeat);
        if let Some(last_path) = &session.last_track {
            if let Some(pos) = player.queue().items().iter().position(|p| p == last_path) {
                player.queue_mut().select(pos);
                ui.queue_state.select(Some(pos));
                if session.position_secs > 1.0 {
                    pending_seek = Some(session.position_secs);
                }
            }
        }
    } else {
        player.queue_mut().select(0);
        ui.queue_state.select(Some(0));
    }

    ui.search_query.clear();
    ui.update_filter(library);
    ui.clamp_selections(player.queue().len());
    ui.active_playlist = None;
    ui.source_label = source_label_for_paths(paths);
    ui.screen = Screen::Player;
    ui.mode = InputMode::Normal;
    ui.clear_status();
    ui.dirty = true;

    if let Err(err) = player.load_and_play_current() {
        ui.set_status(format!("playback error: {err}"));
    }

    pending_seek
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
        ui.set_status(format!("playlist '{}' has no valid files", pl.name));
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
    ui.source_label = pl.name.clone();
    ui.screen = Screen::Player;
    ui.set_status(format!("loaded playlist: {}", pl.name));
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
    ui.clear_status();
}

fn open_themes_menu(ui: &mut UiState) {
    ui.theme_before_menu = Some(ui.theme.clone());
    let active_idx = ui
        .theme_presets
        .iter()
        .position(|p| p.name == ui.theme.name)
        .unwrap_or(0);
    ui.theme_state.select(Some(active_idx));
    ui.mode = InputMode::Themes;
    ui.dirty = true;
}

fn preview_selected_theme(ui: &mut UiState) {
    if let Some(idx) = ui.theme_state.selected() {
        if let Some(preset) = ui.theme_presets.get(idx) {
            ui.theme = preset.clone();
        }
    }
}

fn save_current_theme(ui: &mut UiState) {
    let _ = ui.theme.save(&config::theme_path());
}

fn activate_home_item(
    item: HomeItem,
    player: &mut Player,
    library: &mut Library,
    ui: &mut UiState,
    active_paths: &mut Vec<PathBuf>,
    pending_seek: &mut Option<f64>,
) -> bool {
    match item {
        HomeItem::Resume => {
            if let Some(session) = SessionState::load(&config::session_path()) {
                let paths: Vec<PathBuf> = session
                    .last_paths
                    .iter()
                    .filter(|p| p.exists())
                    .cloned()
                    .collect();
                if !paths.is_empty() {
                    *pending_seek = load_paths_into_app(
                        &paths,
                        player,
                        library,
                        ui,
                        active_paths,
                        Some(&session),
                    );
                }
            }
        }
        HomeItem::OpenMusic(dir) => {
            *pending_seek =
                load_paths_into_app(&[dir], player, library, ui, active_paths, None);
        }
        HomeItem::Browse => {
            let start_dir = ui.browser_dir.clone();
            ui.load_browser_dir(start_dir);
            ui.mode = InputMode::Browse;
            ui.dirty = true;
        }
        HomeItem::Playlists => {
            ui.playlists = pl_store::list_playlists(&config::playlists_dir());
            ui.clamp_playlist_selection();
            ui.mode = InputMode::Playlists;
            ui.dirty = true;
        }
        HomeItem::Themes => {
            open_themes_menu(ui);
        }
        HomeItem::Quit => return true,
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn handle_action(
    action: Action,
    player: &mut Player,
    library: &mut Library,
    ui: &mut UiState,
    mpris: &mut MprisHandle,
    visualizer: &mut Visualizer,
    active_paths: &mut Vec<PathBuf>,
    pending_seek: &mut Option<f64>,
) -> Result<bool> {
    if ui.screen == Screen::Home && ui.mode == InputMode::Normal {
        match action {
            Action::Quit => return Ok(true),
            Action::MoveUp => {
                ui.move_home_selection(-1);
                ui.dirty = true;
            }
            Action::MoveDown => {
                ui.move_home_selection(1);
                ui.dirty = true;
            }
            Action::PlaySelected => {
                if let Some(item) = ui.home_items.get(ui.home_selected).cloned() {
                    return Ok(activate_home_item(
                        item,
                        player,
                        library,
                        ui,
                        active_paths,
                        pending_seek,
                    ));
                }
            }
            Action::OpenThemes => {
            open_themes_menu(ui);
        }
        Action::ThemeApply => {
            preview_selected_theme(ui);
            ui.theme_before_menu = None;
            save_current_theme(ui);
            let name = ui.theme.name.clone();
            ui.set_status(format!("theme: {name}"));
            ui.mode = InputMode::Normal;
            ui.dirty = true;
        }
        Action::ThemeCustomize => {
            ui.theme_slot_state.select(Some(3)); // start on accent
            ui.mode = InputMode::ThemeCustom;
            ui.dirty = true;
        }
        Action::ThemeHueLeft => {
            if let Some(slot) = ui.theme_slot_state.selected() {
                ui.theme.shift_slot_hue(slot, -10.0);
                save_current_theme(ui);
            }
            ui.dirty = true;
        }
        Action::ThemeHueRight => {
            if let Some(slot) = ui.theme_slot_state.selected() {
                ui.theme.shift_slot_hue(slot, 10.0);
                save_current_theme(ui);
            }
            ui.dirty = true;
        }
        Action::ThemeDarken => {
            if let Some(slot) = ui.theme_slot_state.selected() {
                ui.theme.shift_slot_lightness(slot, -0.04);
                save_current_theme(ui);
            }
            ui.dirty = true;
        }
        Action::ThemeBrighten => {
            if let Some(slot) = ui.theme_slot_state.selected() {
                ui.theme.shift_slot_lightness(slot, 0.04);
                save_current_theme(ui);
            }
            ui.dirty = true;
        }
        Action::ThemeEditHex => {
            if let Some(slot) = ui.theme_slot_state.selected() {
                let hex = format_hex(ui.theme.slot_rgb(slot));
                ui.theme_hex_input = hex.trim_start_matches('#').to_string();
                ui.mode = InputMode::ThemeHexEdit;
            }
            ui.dirty = true;
        }
        Action::ThemeHexChar(c) => {
            if c.is_ascii_hexdigit() && ui.theme_hex_input.len() < 6 {
                ui.theme_hex_input.push(c.to_ascii_uppercase());
                ui.dirty = true;
            }
        }
        Action::ThemeHexBackspace => {
            ui.theme_hex_input.pop();
            ui.dirty = true;
        }
        Action::ThemeHexConfirm => {
            if let (Some(slot), Some(rgb)) = (
                ui.theme_slot_state.selected(),
                parse_hex(&ui.theme_hex_input),
            ) {
                ui.theme.set_slot_rgb(slot, rgb);
                save_current_theme(ui);
            } else {
                ui.set_status("invalid hex color");
            }
            ui.mode = InputMode::ThemeCustom;
            ui.dirty = true;
        }
        Action::OpenBrowser => {
                let start_dir = ui.browser_dir.clone();
                ui.load_browser_dir(start_dir);
                ui.mode = InputMode::Browse;
                ui.dirty = true;
            }
            Action::OpenPlaylists => {
                ui.playlists = pl_store::list_playlists(&config::playlists_dir());
                ui.clamp_playlist_selection();
                ui.mode = InputMode::Playlists;
                ui.dirty = true;
            }
            Action::ToggleHelp => {
                ui.mode = InputMode::Help;
                ui.dirty = true;
            }
            _ => {}
        }
        return Ok(false);
    }

    match action {
        Action::Quit => return Ok(true),
        Action::None => {}
        Action::MoveUp => {
            match ui.mode {
                InputMode::Playlists => ui.move_playlist_selection(-1),
                InputMode::Browse | InputMode::BrowseSearch => ui.move_browser_selection(-1),
                InputMode::Themes => {
                    ui.move_theme_selection(-1);
                    preview_selected_theme(ui);
                }
                InputMode::ThemeCustom => ui.move_theme_slot_selection(-1),
                _ => ui.move_selection(-1, player.queue().len()),
            }
            ui.dirty = true;
        }
        Action::MoveDown => {
            match ui.mode {
                InputMode::Playlists => ui.move_playlist_selection(1),
                InputMode::Browse | InputMode::BrowseSearch => ui.move_browser_selection(1),
                InputMode::Themes => {
                    ui.move_theme_selection(1);
                    preview_selected_theme(ui);
                }
                InputMode::ThemeCustom => ui.move_theme_slot_selection(1),
                _ => ui.move_selection(1, player.queue().len()),
            }
            ui.dirty = true;
        }
        Action::PageUp => {
            match ui.mode {
                InputMode::Playlists => ui.move_playlist_selection(-10),
                InputMode::Browse | InputMode::BrowseSearch => ui.move_browser_selection(-10),
                InputMode::Themes => {
                    ui.move_theme_selection(-8);
                    preview_selected_theme(ui);
                }
                _ => ui.move_selection(-10, player.queue().len()),
            }
            ui.dirty = true;
        }
        Action::PageDown => {
            match ui.mode {
                InputMode::Playlists => ui.move_playlist_selection(10),
                InputMode::Browse | InputMode::BrowseSearch => ui.move_browser_selection(10),
                InputMode::Themes => {
                    ui.move_theme_selection(8);
                    preview_selected_theme(ui);
                }
                _ => ui.move_selection(10, player.queue().len()),
            }
            ui.dirty = true;
        }
        Action::GoTop => {
            match ui.mode {
                InputMode::Playlists => ui.move_playlist_selection(isize::MIN / 2),
                InputMode::Browse | InputMode::BrowseSearch => ui.move_browser_selection(isize::MIN / 2),
                InputMode::Themes => {
                    ui.move_theme_selection(isize::MIN / 2);
                    preview_selected_theme(ui);
                }
                _ => ui.jump_selection(true, player.queue().len()),
            }
            ui.dirty = true;
        }
        Action::GoBottom => {
            match ui.mode {
                InputMode::Playlists => ui.move_playlist_selection(isize::MAX / 2),
                InputMode::Browse | InputMode::BrowseSearch => ui.move_browser_selection(isize::MAX / 2),
                InputMode::Themes => {
                    ui.move_theme_selection(isize::MAX / 2);
                    preview_selected_theme(ui);
                }
                _ => ui.jump_selection(false, player.queue().len()),
            }
            ui.dirty = true;
        }
        Action::SeekBackward(secs) => {
            seek_relative_and_emit(player, library, mpris, -secs);
            ui.dirty = true;
        }
        Action::SeekForward(secs) => {
            seek_relative_and_emit(player, library, mpris, secs);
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
                        ui.clear_status();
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
                ui.set_status("end of queue");
            } else {
                ui.clear_status();
            }
            ui.dirty = true;
        }
        Action::PrevTrack => {
            prev_track_and_emit(player, mpris);
            ui.clear_status();
            ui.dirty = true;
        }
        Action::VolumeUp => {
            let vol = player.adjust_volume(5.0).unwrap_or_else(|_| player.volume());
            ui.set_status(format!("volume {vol:.0}%"));
        }
        Action::VolumeDown => {
            let vol = player.adjust_volume(-5.0).unwrap_or_else(|_| player.volume());
            ui.set_status(format!("volume {vol:.0}%"));
        }
        Action::RateUp => {
            let rate = player.set_rate(player.rate() + 0.1).unwrap_or_else(|_| player.rate());
            ui.set_status(format!("rate {rate:.2}x"));
        }
        Action::RateDown => {
            let rate = player.set_rate(player.rate() - 0.1).unwrap_or_else(|_| player.rate());
            ui.set_status(format!("rate {rate:.2}x"));
        }
        Action::ToggleShuffle => {
            if let Ok(on) = player.toggle_shuffle() {
                ui.set_status(format!("shuffle {}", if on { "on" } else { "off" }));
            }
            ui.dirty = true;
        }
        Action::CycleRepeat => {
            if let Ok(mode) = player.cycle_repeat() {
                ui.set_status(format!("repeat {mode}"));
            }
            ui.dirty = true;
        }
        Action::SwitchPane => {
            if !ui.show_queue {
                ui.show_queue = true;
                ui.focus = FocusPane::Queue;
            } else {
                ui.focus = match ui.focus {
                    FocusPane::Library => FocusPane::Queue,
                    FocusPane::Queue => FocusPane::Library,
                };
            }
            ui.dirty = true;
        }
        Action::ToggleQueue => {
            ui.show_queue = !ui.show_queue;
            ui.focus = if ui.show_queue {
                FocusPane::Queue
            } else {
                FocusPane::Library
            };
            ui.dirty = true;
        }
        Action::ToggleVisualizer => {
            ui.show_visualizer = !ui.show_visualizer;
            visualizer.set_enabled(ui.show_visualizer);
            ui.dirty = true;
        }
        Action::CycleVisualizerFps => {
            ui.visualizer_fps = next_visualizer_fps(ui.visualizer_fps);
            ui.set_status(format!("viz {} fps", ui.visualizer_fps));
        }
        Action::AddToQueue => {
            if ui.focus == FocusPane::Library {
                if let Some(lib_idx) = ui.selected_library_track_index() {
                    if let Some(track) = library.tracks().get(lib_idx) {
                        let _ = player.add_to_queue(track.path.clone());
                        ui.clamp_selections(player.queue().len());
                        ui.set_status(format!("queued: {}", track.display_title()));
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
                    ui.set_status("removed from queue");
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
            ui.clear_status();
            ui.dirty = true;
        }
        Action::OpenPlaylists => {
            ui.playlists = pl_store::list_playlists(&config::playlists_dir());
            ui.clamp_playlist_selection();
            ui.mode = InputMode::Playlists;
            ui.dirty = true;
        }
        Action::OpenThemes => {
            open_themes_menu(ui);
        }
        Action::ThemeApply => {
            preview_selected_theme(ui);
            ui.theme_before_menu = None;
            save_current_theme(ui);
            let name = ui.theme.name.clone();
            ui.set_status(format!("theme: {name}"));
            ui.mode = InputMode::Normal;
            ui.dirty = true;
        }
        Action::ThemeCustomize => {
            ui.theme_slot_state.select(Some(3)); // start on accent
            ui.mode = InputMode::ThemeCustom;
            ui.dirty = true;
        }
        Action::ThemeHueLeft => {
            if let Some(slot) = ui.theme_slot_state.selected() {
                ui.theme.shift_slot_hue(slot, -10.0);
                save_current_theme(ui);
            }
            ui.dirty = true;
        }
        Action::ThemeHueRight => {
            if let Some(slot) = ui.theme_slot_state.selected() {
                ui.theme.shift_slot_hue(slot, 10.0);
                save_current_theme(ui);
            }
            ui.dirty = true;
        }
        Action::ThemeDarken => {
            if let Some(slot) = ui.theme_slot_state.selected() {
                ui.theme.shift_slot_lightness(slot, -0.04);
                save_current_theme(ui);
            }
            ui.dirty = true;
        }
        Action::ThemeBrighten => {
            if let Some(slot) = ui.theme_slot_state.selected() {
                ui.theme.shift_slot_lightness(slot, 0.04);
                save_current_theme(ui);
            }
            ui.dirty = true;
        }
        Action::ThemeEditHex => {
            if let Some(slot) = ui.theme_slot_state.selected() {
                let hex = format_hex(ui.theme.slot_rgb(slot));
                ui.theme_hex_input = hex.trim_start_matches('#').to_string();
                ui.mode = InputMode::ThemeHexEdit;
            }
            ui.dirty = true;
        }
        Action::ThemeHexChar(c) => {
            if c.is_ascii_hexdigit() && ui.theme_hex_input.len() < 6 {
                ui.theme_hex_input.push(c.to_ascii_uppercase());
                ui.dirty = true;
            }
        }
        Action::ThemeHexBackspace => {
            ui.theme_hex_input.pop();
            ui.dirty = true;
        }
        Action::ThemeHexConfirm => {
            if let (Some(slot), Some(rgb)) = (
                ui.theme_slot_state.selected(),
                parse_hex(&ui.theme_hex_input),
            ) {
                ui.theme.set_slot_rgb(slot, rgb);
                save_current_theme(ui);
            } else {
                ui.set_status("invalid hex color");
            }
            ui.mode = InputMode::ThemeCustom;
            ui.dirty = true;
        }
        Action::OpenBrowser => {
            let start_dir = ui.browser_dir.clone();
            ui.load_browser_dir(start_dir);
            ui.mode = InputMode::Browse;
            ui.dirty = true;
        }
        Action::GoHome => {
            save_session(player, active_paths, ui.visualizer_fps);
            let (items, resume_label) = build_home_items(SessionState::load(&config::session_path()).as_ref());
            ui.home_items = items;
            ui.home_resume_label = resume_label;
            ui.home_selected = 0;
            ui.screen = Screen::Home;
            ui.mode = InputMode::Normal;
            sync_visualizer(visualizer, ui);
            ui.dirty = true;
        }
        Action::BrowserEnter => {
            if let Some(entry) = ui.selected_browser_entry().cloned() {
                match entry.kind {
                    BrowserEntryKind::OpenCurrent => {
                        *pending_seek = load_paths_into_app(
                            &[entry.path],
                            player,
                            library,
                            ui,
                            active_paths,
                            None,
                        );
                    }
                    BrowserEntryKind::Parent | BrowserEntryKind::SubDir => {
                        ui.load_browser_dir(entry.path);
                    }
                }
            }
            ui.dirty = true;
        }
        Action::BrowseSearchOpen => {
            ui.mode = InputMode::BrowseSearch;
            ui.dirty = true;
        }
        Action::BrowseSearchChar(c) => {
            ui.browser_query.push(c);
            ui.update_browser_filter();
            ui.dirty = true;
        }
        Action::BrowseSearchBackspace => {
            ui.browser_query.pop();
            ui.update_browser_filter();
            ui.dirty = true;
        }
        Action::BrowseSearchConfirm => {
            if let Some(entry) = ui.selected_browser_entry().cloned() {
                match entry.kind {
                    BrowserEntryKind::OpenCurrent => {
                        *pending_seek = load_paths_into_app(
                            &[entry.path],
                            player,
                            library,
                            ui,
                            active_paths,
                            None,
                        );
                    }
                    BrowserEntryKind::Parent | BrowserEntryKind::SubDir => {
                        ui.load_browser_dir(entry.path);
                        ui.mode = InputMode::Browse;
                    }
                }
            } else {
                ui.mode = InputMode::Browse;
            }
            ui.dirty = true;
        }
        Action::BrowserUpDir => {
            if let Some(parent) = ui.browser_dir.parent().map(PathBuf::from) {
                ui.load_browser_dir(parent);
            }
            ui.dirty = true;
        }
        Action::BrowserSelectCurrentDir => {
            let dir = match ui.selected_browser_entry() {
                Some(entry) if entry.kind == BrowserEntryKind::SubDir => entry.path.clone(),
                _ => ui.browser_dir.clone(),
            };
            *pending_seek =
                load_paths_into_app(&[dir], player, library, ui, active_paths, None);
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
            if player.queue().is_empty() {
                ui.set_status("queue is empty");
            } else {
                ui.playlist_name_input.clear();
                ui.mode = InputMode::PlaylistCreate;
            }
            ui.dirty = true;
        }
        Action::PlaylistOverwrite => {
            if player.queue().is_empty() {
                ui.set_status("queue is empty");
            } else if let Some(idx) = ui.playlist_state.selected() {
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
                            ui.set_status(format!("saved playlist: {name}"));
                        }
                        Err(err) => ui.set_status(format!("save error: {err}")),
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
                            ui.set_status(format!("deleted playlist: {name}"));
                        }
                        Ok(false) => {}
                        Err(err) => ui.set_status(format!("delete error: {err}")),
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
                        ui.set_status(format!("created playlist: {name}"));
                    }
                    Err(err) => ui.set_status(format!("save error: {err}")),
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
                InputMode::Themes => {
                    if let Some(prev) = ui.theme_before_menu.take() {
                        ui.theme = prev;
                    }
                    ui.mode = InputMode::Normal;
                }
                InputMode::ThemeCustom => {
                    ui.theme_before_menu = None;
                    save_current_theme(ui);
                    ui.mode = InputMode::Themes;
                }
                InputMode::ThemeHexEdit => {
                    ui.mode = InputMode::ThemeCustom;
                }
                InputMode::Browse => {
                    if !ui.browser_query.is_empty() {
                        ui.browser_query.clear();
                        ui.update_browser_filter();
                    } else {
                        ui.mode = InputMode::Normal;
                    }
                }
                InputMode::BrowseSearch => {
                    ui.browser_query.clear();
                    ui.update_browser_filter();
                    ui.mode = InputMode::Browse;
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
            if let Some(row_idx) = ui.library_state.selected() {
                play_library_row(player, library, ui, row_idx);
            }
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
            ui.clear_status();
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
                ui.set_status(format!("volume {vol:.0}%"));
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
                    prev_track_and_emit(player, mpris);
                    ui.clear_status();
                }
                ControlId::PlayPause => {
                    let _ = player.toggle_pause();
                }
                ControlId::Next => {
                    if let Ok(None) = player.next_track() {
                        ui.set_status("end of queue");
                    } else {
                        ui.clear_status();
                    }
                }
                ControlId::Shuffle => {
                    if let Ok(on) = player.toggle_shuffle() {
                        ui.set_status(format!("shuffle {}", if on { "on" } else { "off" }));
                    }
                }
                ControlId::Repeat => {
                    if let Ok(mode) = player.cycle_repeat() {
                        ui.set_status(format!("repeat {mode}"));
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
            prev_track_and_emit(player, mpris);
        }
        MprisCommand::Seek(offset_us) => {
            let offset_secs = offset_us as f64 / 1_000_000.0;
            seek_relative_and_emit(player, library, mpris, offset_secs);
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
                ui.screen = Screen::Player;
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

fn rect_contains(r: ratatui::layout::Rect, col: u16, row: u16) -> bool {
    r.width > 0 && r.height > 0 && col >= r.x && col < r.x + r.width && row >= r.y && row < r.y + r.height
}

fn main() -> Result<()> {
    // Pure TUI: optional positional paths only, zero CLI flags.
    let initial_paths: Vec<PathBuf> = env::args_os()
        .skip(1)
        .filter(|arg| !arg.is_empty())
        .map(PathBuf::from)
        .collect();

    let saved_session = SessionState::load(&config::session_path());
    let mut library = Library::default();
    let mut player = Player::new()?;
    let mut guard = TerminalGuard::enter()?;
    let mut ui = UiState::new(0, 0);
    if let Some(saved_theme) = Theme::load(&config::theme_path()) {
        ui.theme = saved_theme;
    }
    if let Some(session) = &saved_session {
        ui.visualizer_fps = session.visualizer_fps.clamp(1, 60);
        let _ = player.set_volume(session.volume);
        let _ = player.set_rate(session.rate);
        player.queue_mut().set_shuffle(session.shuffle);
        player.queue_mut().set_repeat(session.repeat);
    }
    ui.playlists = pl_store::list_playlists(&config::playlists_dir());
    ui.clamp_playlist_selection();

    let (home_items, resume_label) = build_home_items(saved_session.as_ref());
    ui.home_items = home_items;
    ui.home_resume_label = resume_label;

    let mut active_paths: Vec<PathBuf> = Vec::new();
    let mut pending_resume_seek: Option<f64> = None;

    if !initial_paths.is_empty() {
        pending_resume_seek = load_paths_into_app(
            &initial_paths,
            &mut player,
            &mut library,
            &mut ui,
            &mut active_paths,
            saved_session.as_ref(),
        );
    }

    let mut mouse = MouseState::default();
    let mut overlay_last_click: Option<(usize, Instant)> = None;
    let mut visualizer = Visualizer::new();
    let mut mpris = MprisHandle::start(build_mpris_snapshot(&player, &library, &ui));

    let mut last_tick = Instant::now();
    let mut last_viz_tick = Instant::now();

    let mut quit = false;
    loop {
        if ui.dirty {
            let _ = guard
                .terminal_mut()
                .draw(|frame| ui::render(frame, &mut ui, &player, &library));
            ui.dirty = false;
        }

        let mut state_changed = false;

        while let Some(cmd) = mpris.try_recv_command() {
            if handle_mpris_command(cmd, &mut player, &mut library, &mut ui, &mut mpris) {
                save_session(&player, &active_paths, ui.visualizer_fps);
                return Ok(());
            }
            sync_visualizer(&mut visualizer, &ui);
            state_changed = true;
        }

        let viz_active = ui.show_visualizer && ui.screen == Screen::Player;
        let viz_interval = Duration::from_secs_f64(1.0 / ui.visualizer_fps.clamp(1, 60) as f64);
        let poll_timeout = if viz_active && (player.status() == PlaybackStatus::Playing || visualizer.has_motion()) {
            viz_interval.min(Duration::from_millis(50))
        } else {
            Duration::from_millis(50)
        };

        let first_ready = match event::poll(poll_timeout) {
            Ok(ready) => ready,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => false,
            Err(_) => false,
        };

        if first_ready {
            for idx_ev in 0..64 {
                if idx_ev > 0 {
                    match event::poll(Duration::ZERO) {
                        Ok(true) => {}
                        _ => break,
                    }
                }
                let ev = match event::read() {
                    Ok(ev) => ev,
                    Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                };
                match ev {
                Event::Key(key) => {
                    let action = map_key_event(key, ui.mode);
                    let mutates = action_mutates_player_state(&action);
                    if handle_action(
                        action,
                        &mut player,
                        &mut library,
                        &mut ui,
                        &mut mpris,
                        &mut visualizer,
                        &mut active_paths,
                        &mut pending_resume_seek,
                    )? {
                        quit = true;
                        break;
                    }
                    sync_visualizer(&mut visualizer, &ui);
                    if mutates {
                        state_changed = true;
                    }
                }
                Event::Mouse(mouse_event) => {
                    let col = mouse_event.column;
                    let row = mouse_event.row;
                    if matches!(
                        ui.mode,
                        InputMode::Browse
                            | InputMode::BrowseSearch
                            | InputMode::Playlists
                            | InputMode::PlaylistCreate
                            | InputMode::Themes
                            | InputMode::ThemeCustom
                            | InputMode::ThemeHexEdit
                            | InputMode::Help
                    ) {
                        match mouse_event.kind {
                            MouseEventKind::Down(MouseButton::Left) => {
                                if !rect_contains(ui.layout.overlay_rect, col, row) {
                                    ui.mode = match ui.mode {
                                        InputMode::BrowseSearch => InputMode::Browse,
                                        InputMode::PlaylistCreate => InputMode::Playlists,
                                        InputMode::ThemeHexEdit => InputMode::ThemeCustom,
                                        InputMode::ThemeCustom => {
                                            ui.theme_before_menu = None;
                                            save_current_theme(&mut ui);
                                            InputMode::Normal
                                        }
                                        InputMode::Themes => {
                                            if let Some(prev) = ui.theme_before_menu.take() {
                                                ui.theme = prev;
                                            }
                                            InputMode::Normal
                                        }
                                        _ => InputMode::Normal,
                                    };
                                    overlay_last_click = None;
                                    ui.dirty = true;
                                } else if ui.mode == InputMode::Themes
                                    && rect_contains(ui.layout.overlay_list_inner, col, row)
                                {
                                    let idx = ui.theme_state.offset()
                                        + (row - ui.layout.overlay_list_inner.y) as usize;
                                    if idx < ui.theme_presets.len() {
                                        let now = Instant::now();
                                        let is_double = overlay_last_click
                                            .map(|(p, t)| {
                                                p == idx
                                                    && now.duration_since(t)
                                                        <= Duration::from_millis(400)
                                            })
                                            .unwrap_or(false);
                                        overlay_last_click =
                                            if is_double { None } else { Some((idx, now)) };
                                        ui.theme_state.select(Some(idx));
                                        preview_selected_theme(&mut ui);
                                        if is_double {
                                            ui.theme_before_menu = None;
                                            save_current_theme(&mut ui);
                                            let name = ui.theme.name.clone();
                                            ui.set_status(format!("theme: {name}"));
                                            ui.mode = InputMode::Normal;
                                        }
                                        ui.dirty = true;
                                    }
                                } else if ui.mode == InputMode::ThemeCustom
                                    && rect_contains(ui.layout.overlay_list_inner, col, row)
                                {
                                    let idx = ui.theme_slot_state.offset()
                                        + (row - ui.layout.overlay_list_inner.y) as usize;
                                    if idx < ui::THEME_SLOTS.len() {
                                        ui.theme_slot_state.select(Some(idx));
                                        ui.dirty = true;
                                    }
                                } else if matches!(
                                    ui.mode,
                                    InputMode::Browse | InputMode::BrowseSearch
                                ) {
                                    if rect_contains(ui.layout.overlay_search_bar, col, row) {
                                        ui.mode = InputMode::BrowseSearch;
                                        ui.dirty = true;
                                    } else if rect_contains(
                                        ui.layout.overlay_list_inner,
                                        col,
                                        row,
                                    ) {
                                        let idx = ui.browser_state.offset()
                                            + (row - ui.layout.overlay_list_inner.y) as usize;
                                        if idx < ui.browser_filtered.len() {
                                            let now = Instant::now();
                                            let is_double = overlay_last_click
                                                .map(|(p, t)| {
                                                    p == idx
                                                        && now.duration_since(t)
                                                            <= Duration::from_millis(400)
                                                })
                                                .unwrap_or(false);
                                            overlay_last_click =
                                                if is_double { None } else { Some((idx, now)) };
                                            ui.browser_state.select(Some(idx));
                                            if is_double {
                                                if let Some(entry) =
                                                    ui.selected_browser_entry().cloned()
                                                {
                                                    match entry.kind {
                                                        BrowserEntryKind::OpenCurrent => {
                                                            pending_resume_seek =
                                                                load_paths_into_app(
                                                                    &[entry.path],
                                                                    &mut player,
                                                                    &mut library,
                                                                    &mut ui,
                                                                    &mut active_paths,
                                                                    None,
                                                                );
                                                            sync_visualizer(&mut visualizer, &ui);
                                                            state_changed = true;
                                                        }
                                                        BrowserEntryKind::Parent
                                                        | BrowserEntryKind::SubDir => {
                                                            ui.load_browser_dir(entry.path);
                                                            ui.mode = InputMode::Browse;
                                                        }
                                                    }
                                                }
                                            }
                                            ui.dirty = true;
                                        }
                                    }
                                } else if ui.mode == InputMode::Playlists
                                    && rect_contains(ui.layout.overlay_list_inner, col, row)
                                {
                                    let idx = ui.playlist_state.offset()
                                        + (row - ui.layout.overlay_list_inner.y) as usize;
                                    if idx < ui.playlists.len() {
                                        let now = Instant::now();
                                        let is_double = overlay_last_click
                                            .map(|(p, t)| {
                                                p == idx
                                                    && now.duration_since(t)
                                                        <= Duration::from_millis(400)
                                            })
                                            .unwrap_or(false);
                                        overlay_last_click =
                                            if is_double { None } else { Some((idx, now)) };
                                        ui.playlist_state.select(Some(idx));
                                        if is_double {
                                            load_playlist_into_player(
                                                idx,
                                                &mut player,
                                                &mut library,
                                                &mut ui,
                                            );
                                            ui.mode = InputMode::Normal;
                                            sync_visualizer(&mut visualizer, &ui);
                                            state_changed = true;
                                        }
                                        ui.dirty = true;
                                    }
                                }
                            }
                            MouseEventKind::ScrollUp => {
                                if matches!(ui.mode, InputMode::Browse | InputMode::BrowseSearch) {
                                    ui.scroll_browser(-3);
                                    ui.dirty = true;
                                } else if ui.mode == InputMode::Playlists {
                                    ui.scroll_playlists(-3);
                                    ui.dirty = true;
                                } else if ui.mode == InputMode::Themes {
                                    ui.scroll_themes(-3);
                                    preview_selected_theme(&mut ui);
                                    ui.dirty = true;
                                }
                            }
                            MouseEventKind::ScrollDown => {
                                if matches!(ui.mode, InputMode::Browse | InputMode::BrowseSearch) {
                                    ui.scroll_browser(3);
                                    ui.dirty = true;
                                } else if ui.mode == InputMode::Playlists {
                                    ui.scroll_playlists(3);
                                    ui.dirty = true;
                                } else if ui.mode == InputMode::Themes {
                                    ui.scroll_themes(3);
                                    preview_selected_theme(&mut ui);
                                    ui.dirty = true;
                                }
                            }
                            _ => {}
                        }
                    } else if ui.screen == Screen::Home && ui.mode == InputMode::Normal {
                        match mouse_event.kind {
                            MouseEventKind::Moved => {
                                let next_hover = ui
                                    .home_item_rects
                                    .iter()
                                    .position(|&r| rect_contains(r, col, row));
                                if next_hover != ui.home_hovered {
                                    ui.home_hovered = next_hover;
                                    if let Some(idx) = next_hover {
                                        ui.home_selected = idx;
                                    }
                                    ui.dirty = true;
                                }
                            }
                            MouseEventKind::Down(MouseButton::Left) => {
                                if let Some(idx) = ui
                                    .home_item_rects
                                    .iter()
                                    .position(|&r| rect_contains(r, col, row))
                                {
                                    ui.home_selected = idx;
                                    if let Some(item) = ui.home_items.get(idx).cloned() {
                                        if activate_home_item(
                                            item,
                                            &mut player,
                                            &mut library,
                                            &mut ui,
                                            &mut active_paths,
                                            &mut pending_resume_seek,
                                        ) {
                                            quit = true;
                                            break;
                                        }
                                        sync_visualizer(&mut visualizer, &ui);
                                        state_changed = true;
                                    }
                                }
                            }
                            MouseEventKind::ScrollUp => {
                                ui.move_home_selection(-1);
                                ui.dirty = true;
                            }
                            MouseEventKind::ScrollDown => {
                                ui.move_home_selection(1);
                                ui.dirty = true;
                            }
                            _ => {}
                        }
                    } else if ui.screen == Screen::Player
                        && ui.mode == InputMode::Normal
                        && matches!(mouse_event.kind, MouseEventKind::Down(MouseButton::Left))
                        && rect_contains(ui.layout.header_home, col, row)
                    {
                        save_session(&player, &active_paths, ui.visualizer_fps);
                        let (items, resume_label) =
                            build_home_items(SessionState::load(&config::session_path()).as_ref());
                        ui.home_items = items;
                        ui.home_resume_label = resume_label;
                        ui.home_selected = 0;
                        ui.screen = Screen::Home;
                        sync_visualizer(&mut visualizer, &ui);
                        ui.dirty = true;
                    } else if ui.screen == Screen::Player
                        && ui.mode == InputMode::Normal
                        && matches!(mouse_event.kind, MouseEventKind::Down(MouseButton::Left))
                        && rect_contains(ui.layout.header_viz, col, row)
                    {
                        ui.show_visualizer = !ui.show_visualizer;
                        sync_visualizer(&mut visualizer, &ui);
                        ui.dirty = true;
                    } else if ui.screen == Screen::Player
                        && ui.mode == InputMode::Normal
                        && matches!(mouse_event.kind, MouseEventKind::Down(MouseButton::Left))
                        && rect_contains(ui.layout.header_queue, col, row)
                    {
                        ui.show_queue = !ui.show_queue;
                        ui.focus = if ui.show_queue {
                            FocusPane::Queue
                        } else {
                            FocusPane::Library
                        };
                        ui.dirty = true;
                    } else if ui.screen == Screen::Player
                        && ui.mode == InputMode::Normal
                        && matches!(mouse_event.kind, MouseEventKind::Down(MouseButton::Left))
                        && rect_contains(ui.layout.header_theme, col, row)
                    {
                        open_themes_menu(&mut ui);
                        ui.dirty = true;
                    } else if ui.screen == Screen::Player
                        && ui.mode == InputMode::Normal
                        && matches!(mouse_event.kind, MouseEventKind::Down(MouseButton::Left))
                        && rect_contains(ui.layout.header_help, col, row)
                    {
                        ui.mode = InputMode::Help;
                        ui.dirty = true;
                    } else {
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
                        let mutates = mouse_action_mutates_player_state(&action);
                        handle_mouse_action(action, &mut player, &library, &mut ui, &mut mpris);
                        if mutates {
                            state_changed = true;
                        }
                    }
                }
                Event::Resize(_, _) => {
                    ui.dirty = true;
                }
                _ => {}
                }
                if quit {
                    break;
                }
            }
        }
        if quit {
            break;
        }

        while let Ok(Some(ev)) = player.poll_event(0.0) {
            match ev {
                PlayerEvent::FileLoaded => {
                    if let Some(seek_to) = pending_resume_seek.take() {
                        if player.seek_absolute(seek_to).is_ok() {
                            mpris.emit_seeked(seek_to);
                        }
                    }
                    ui.clear_status();
                    ui.dirty = true;
                    state_changed = true;
                }
                PlayerEvent::TrackAdvanced(_) => {
                    save_session(&player, &active_paths, ui.visualizer_fps);
                    ui.clear_status();
                    ui.dirty = true;
                    state_changed = true;
                }
                PlayerEvent::QueueEnded => {
                    ui.set_status("queue ended");
                    state_changed = true;
                }
                PlayerEvent::PlaybackError(msg) => {
                    ui.set_status(format!("error: {msg}"));
                    state_changed = true;
                }
                PlayerEvent::Shutdown => {
                    save_session(&player, &active_paths, ui.visualizer_fps);
                    return Ok(());
                }
            }
        }

        if viz_active && last_viz_tick.elapsed() >= viz_interval {
            let dt = last_viz_tick.elapsed().as_secs_f32();
            last_viz_tick = Instant::now();
            let playing = player.status() == PlaybackStatus::Playing;
            let was_moving = visualizer.has_motion();
            let bars = visualizer.update_and_get(playing, dt);
            if playing || was_moving {
                ui.viz_bars.clear();
                ui.viz_bars.extend_from_slice(bars);
                ui.dirty = true;
            }
        }

        if last_tick.elapsed() >= Duration::from_millis(250) {
            last_tick = Instant::now();
            if player.status() == PlaybackStatus::Playing {
                player.refresh_timing();
                ui.dirty = true;
                state_changed = true;
            }
        }

        if ui.tick_status() {
            ui.dirty = true;
        }

        if state_changed {
            mpris.sync_state(build_mpris_snapshot(&player, &library, &ui));
        }
    }

    save_session(&player, &active_paths, ui.visualizer_fps);
    Ok(())
}
