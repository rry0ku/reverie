mod config;
mod input;
mod library;
mod mpris;
mod player;
mod ui;

use std::env;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

struct BgScan {
    started_empty: bool,
    silent: bool,
    cancel: Arc<AtomicBool>,
    rx: std::sync::mpsc::Receiver<Result<Library>>,
}

fn spawn_fingerprint_check(paths: &[PathBuf]) -> std::sync::mpsc::Receiver<u64> {
    let roots = paths.to_vec();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(Library::fingerprint_paths(&roots));
    });
    rx
}

use anyhow::Result;
use crossterm::event::{self, Event, MouseButton, MouseEventKind};

use crate::config::playlists as pl_store;
use crate::config::session::SessionState;
use crate::config::settings::{AppConfig, FavoritesStore, HistoryStore};
use crate::input::{
    Action, ExCommand, InputMode, MouseAction, MouseState, SleepArg, map_key_event_with_overrides,
    parse_ex_command,
};
use crate::library::{
    Library, LyricsLoader, LyricsQuery, extract_metadata, load_cached_lyrics, load_lyrics,
    path_to_file_url, write_track_tags,
};
use crate::mpris::{
    MprisCommand, MprisHandle, MprisPlaylistInfo, MprisSnapshot, MprisTrackInfo, fallback_title,
    index_from_track_id, track_id_for_index,
};
use crate::player::{
    AbLoopState, EQ_PRESETS, PlaybackStatus, Player, PlayerEvent, Visualizer,
};
use crate::ui::{
    BrowserEntryKind, ControlId, FocusPane, HomeItem, LibraryView, PaletteAction, Screen,
    TerminalGuard, Theme, ThemeCategory, UiState, format_hex, parse_hex,
};

#[derive(Debug, Clone, Copy)]
enum SleepTimer {
    Off,
    Until(Instant, u64),
    EndOfTrack,
}

impl SleepTimer {
    fn cycle(self) -> Self {
        match self {
            Self::Off => Self::Until(Instant::now() + Duration::from_secs(15 * 60), 15),
            Self::Until(_, 15) => Self::Until(Instant::now() + Duration::from_secs(30 * 60), 30),
            Self::Until(_, 30) => Self::Until(Instant::now() + Duration::from_secs(60 * 60), 60),
            Self::Until(_, _) => Self::EndOfTrack,
            Self::EndOfTrack => Self::Off,
        }
    }

    fn label(self) -> Option<String> {
        match self {
            Self::Off => None,
            Self::EndOfTrack => Some("⏱ eot".to_string()),
            Self::Until(deadline, _) => {
                let secs = deadline.saturating_duration_since(Instant::now()).as_secs();
                let mins = secs.div_ceil(60);
                Some(format!("⏱ {mins}m"))
            }
        }
    }
}

fn send_track_notification(track: &crate::library::Track, enabled: bool) {
    if !enabled {
        return;
    }
    let body = track.artist.as_deref().unwrap_or("");
    let mut cmd = std::process::Command::new("notify-send");
    cmd.args(["-a", "reverie", "-t", "3500"]);
    if let Some(cover) = &track.cover_art_path {
        if cover.is_file() {
            cmd.arg("-i").arg(cover);
        }
    }
    cmd.arg(&track.title).arg(body);
    cmd.stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let _ = cmd.spawn();
}

fn notify_and_record_current(
    player: &Player,
    library: &Library,
    ui: &mut UiState,
    cfg: &AppConfig,
) {
    let Some(path) = player.queue().current_path() else {
        return;
    };
    ui.history.record_play(path);
    let _ = ui.history.save(&config::history_path());
    if let Some(track) = library.get_by_path(path) {
        send_track_notification(track, cfg.notifications);
    }
    if (!ui.zen_mode && ui.show_lyrics)
        || (ui.zen_mode && ui.zen_show_lyrics && !ui.zen_menu_open)
    {
        ui.lyrics = load_lyrics(path).or_else(|| {
            if ui.online_lyrics {
                load_cached_lyrics(&config::lyrics_cache_dir(), path, ui.lyrics_provider)
            } else {
                None
            }
        });
        ui.lyrics_scroll = 0;
        ui.lyrics_loading = false;
    }
}

fn load_local_or_cached_lyrics(path: &std::path::Path, ui: &UiState) -> Option<crate::library::Lyrics> {
    load_lyrics(path).or_else(|| {
        if ui.online_lyrics {
            load_cached_lyrics(&config::lyrics_cache_dir(), path, ui.lyrics_provider)
        } else {
            None
        }
    })
}

fn activate_zen_menu_item(
    idx: usize,
    player: &Player,
    ui: &mut UiState,
    visualizer: &mut Visualizer,
    cfg: &mut AppConfig,
) {
    match idx {
        0 => {
            ui.zen_show_lyrics = true;
            ui.show_visualizer = false;
            ui.zen_menu_open = false;
            if let Some(p) = player.queue().current_path() {
                ui.lyrics = load_local_or_cached_lyrics(p, ui);
                ui.lyrics_scroll = 0;
            }
            sync_visualizer(visualizer, ui);
        }
        1 => {
            ui.zen_show_lyrics = false;
            ui.show_visualizer = true;
            ui.zen_menu_open = false;
            ui.lyrics_loading = false;
            sync_visualizer(visualizer, ui);
        }
        2 => {
            ui.zen_show_lyrics = true;
            ui.show_visualizer = true;
            ui.zen_menu_open = false;
            if let Some(p) = player.queue().current_path() {
                ui.lyrics = load_local_or_cached_lyrics(p, ui);
                ui.lyrics_scroll = 0;
            }
            sync_visualizer(visualizer, ui);
        }
        3 => {
            ui.zen_show_lyrics = false;
            ui.show_visualizer = false;
            ui.zen_menu_open = false;
            ui.lyrics_loading = false;
            sync_visualizer(visualizer, ui);
        }
        4 => {
            cfg.online_lyrics = !cfg.online_lyrics;
            ui.online_lyrics = cfg.online_lyrics;
            let _ = cfg.save(&config::config_path());
        }
        5 => {
            cfg.lyrics_provider = cfg.lyrics_provider.cycle();
            ui.lyrics_provider = cfg.lyrics_provider;
            let _ = cfg.save(&config::config_path());
        }
        _ => {}
    }
    ui.dirty = true;
}

fn maybe_request_online_lyrics(
    player: &Player,
    library: &Library,
    ui: &mut UiState,
    lyrics_loader: &mut LyricsLoader,
    force: bool,
) {
    if !ui.online_lyrics
        || !((!ui.zen_mode && ui.show_lyrics)
            || (ui.zen_mode && ui.zen_show_lyrics && !ui.zen_menu_open))
    {
        return;
    }
    if !force && ui.lyrics.is_some() {
        return;
    }
    let Some(path) = player.queue().current_path() else {
        return;
    };
    let (title, artist, album, mut duration_secs) = if let Some(track) = library.get_by_path(path) {
        (
            track.title.clone(),
            track.artist.clone().unwrap_or_default(),
            track.album.clone().unwrap_or_default(),
            track.duration_secs().max(0.0).round() as u64,
        )
    } else {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        (stem, String::new(), String::new(), 0)
    };
    if duration_secs == 0 {
        let eff = effective_duration(player, library);
        if eff > 0.0 {
            duration_secs = eff.round() as u64;
        }
    }
    let query = LyricsQuery {
        track_path: path.to_path_buf(),
        title,
        artist,
        album,
        duration_secs,
    };
    if lyrics_loader.request(query, ui.lyrics_provider, force) {
        ui.lyrics_loading = true;
        ui.dirty = true;
    }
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

fn save_session(player: &Player, last_paths: &[PathBuf], visualizer_fps: u32) {
    let path = config::session_path();
    if last_paths.is_empty() && player.queue().is_empty() {
        // Preserve existing library/track resume target when quitting from Home.
        if let Some(mut existing) = SessionState::load(&path) {
            existing.volume = player.volume();
            existing.rate = player.rate();
            existing.shuffle = player.queue().shuffle();
            existing.repeat = player.queue().repeat();
            existing.visualizer_fps = visualizer_fps.clamp(1, 60);
            let _ = existing.save(&path);
        }
        return;
    }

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
    let _ = state.save(&path);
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
            | Action::OpenTrackInfo
            | Action::ToggleLyrics
            | Action::ToggleLyricsWithVisualizer
            | Action::ToggleOnlineLyrics
            | Action::CycleLyricsProvider
            | Action::RefetchLyrics
            | Action::OpenEqualizer
            | Action::OpenAudioDevices
            | Action::OpenTagEditor
            | Action::ToggleZen
            | Action::ToggleChameleon
            | Action::OpenCommandPalette
            | Action::PaletteChar(_)
            | Action::PaletteBackspace
            | Action::PaletteConfirm
            | Action::OpenCommandLine
            | Action::CmdChar(_)
            | Action::CmdBackspace
            | Action::CmdTab
            | Action::CmdBackTab
            | Action::CmdHistoryUp
            | Action::CmdHistoryDown
            | Action::SetLibraryView(_)
            | Action::CycleSort
            | Action::CategoryBack
            | Action::ToggleFavorite
            | Action::CycleSleepTimer
            | Action::CycleCrossfade
            | Action::ToggleNotifications
            | Action::PlaylistExportM3u
            | Action::PlaylistImportM3u
            | Action::EqPrevBand
            | Action::EqNextBand
            | Action::EqGainUp
            | Action::EqGainDown
            | Action::EqCyclePreset
            | Action::EqReset
            | Action::AudioDeviceSelect
            | Action::TagNextField
            | Action::TagPrevField
            | Action::TagChar(_)
            | Action::TagBackspace
            | Action::ThemeApply
            | Action::ThemePrevCategory
            | Action::ThemeNextCategory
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
            | Action::OpenResetConfirm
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
    if player.status() != PlaybackStatus::Stopped {
        player.refresh_timing();
    }
    let restarting = player.status() != PlaybackStatus::Stopped
        && (player.position() > 3.0 || player.queue().current_index() == Some(0));
    if player.prev_track().is_ok() && restarting {
        mpris.emit_seeked(0.0);
    }
}

fn request_track_extras(
    player: &Player,
    library: &Library,
    ui: &mut UiState,
    palette_cache: &std::collections::HashMap<PathBuf, ui::art::RgbPalette>,
    palette_rx: &mut Option<(PathBuf, std::sync::mpsc::Receiver<Option<ui::art::RgbPalette>>)>,
) {
    let Some(path) = player.queue().current_path() else {
        return;
    };

    if ui.chameleon_enabled {
        let cover_opt = library
            .get_by_path(path)
            .and_then(|t| t.cover_art_path.clone());
        if let Some(cover) = cover_opt {
            if let Some(&(accent, secondary)) = palette_cache.get(&cover) {
                ui.target_theme = Some(ui.base_theme.with_chameleon(accent, secondary));
            } else {
                let already_pending = palette_rx
                    .as_ref()
                    .map(|(p, _)| p == &cover)
                    .unwrap_or(false);
                if !already_pending {
                    let (tx, rx) = std::sync::mpsc::channel();
                    let spawn_path = cover.clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(ui::art::extract_palette_from_cover(&spawn_path));
                    });
                    *palette_rx = Some((cover, rx));
                }
            }
        } else {
            ui.target_theme = Some(ui.base_theme.clone());
        }
    }
}

fn load_paths_into_app(
    paths: &[PathBuf],
    player: &mut Player,
    library: &mut Library,
    ui: &mut UiState,
    active_paths: &mut Vec<PathBuf>,
    resume_session: Option<&SessionState>,
    bg_scan_rx: &mut Option<BgScan>,
) -> Option<f64> {
    if !paths.iter().any(|p| p.exists()) {
        ui.set_status("could not scan path");
        return None;
    }

    // Zero-latency startup: load cached tracks immediately and scan in background.
    let cached = Library::load_cached_for_paths(paths, &config::library_cache_path());
    let started_empty = cached.is_empty();

    *library = cached;
    *active_paths = paths.to_vec();
    player.queue_mut().clear();
    let mut pending_seek = None;

    if !started_empty {
        for p in library.paths() {
            player.queue_mut().add(p);
        }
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
        if let Err(err) = player.load_and_play_current() {
            ui.set_status(format!("playback error: {err}"));
        }
    }

    ui.search_query.clear();
    ui.update_filter(library);
    ui.clamp_selections(player.queue().len());
    ui.active_playlist = None;
    ui.source_label = source_label_for_paths(paths);
    ui.screen = Screen::Player;
    ui.mode = InputMode::Normal;
    ui.scanning = true;
    if started_empty {
        ui.set_status("scanning library…");
    } else {
        ui.clear_status();
    }
    ui.dirty = true;

    if let Some(prev) = bg_scan_rx.take() {
        prev.cancel.store(true, Ordering::Relaxed);
    }
    let (cancel, rx) = Library::spawn_background_scan(
        paths.to_vec(),
        config::library_cache_path(),
        config::cover_cache_dir(),
    );
    *bg_scan_rx = Some(BgScan {
        started_empty,
        silent: false,
        cancel,
        rx,
    });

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
        can_go_next: player.queue().can_go_next_manual(),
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
    active_paths: &mut Vec<PathBuf>,
) {
    let Some(pl) = ui.playlists.get(index).cloned() else {
        return;
    };
    let valid_paths: Vec<PathBuf> = pl
        .tracks
        .into_iter()
        .filter(|p| p.is_file())
        .map(|p| std::fs::canonicalize(&p).unwrap_or(p))
        .collect();
    if valid_paths.is_empty() {
        ui.set_status(format!("playlist '{}' has no valid files", pl.name));
        return;
    }

    *active_paths = valid_paths.clone();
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
    ui.theme_category = ThemeCategory::All;
    ui.update_theme_filter();
    let active_idx = ui
        .theme_filtered
        .iter()
        .position(|&idx| {
            ui.theme_presets
                .get(idx)
                .is_some_and(|p| p.name == ui.theme.name)
        })
        .unwrap_or(0);
    ui.theme_state.select(Some(active_idx));
    ui.mode = InputMode::Themes;
    ui.dirty = true;
}

fn preview_selected_theme(ui: &mut UiState) {
    if let Some(idx) = ui
        .theme_state
        .selected()
        .and_then(|pos| ui.theme_filtered.get(pos).copied())
    {
        if let Some(preset) = ui.theme_presets.get(idx) {
            ui.theme = preset.clone();
        }
    }
}

fn save_current_theme(ui: &mut UiState) {
    ui.base_theme = ui.theme.clone();
    let _ = ui.theme.save(&config::theme_path());
}

fn activate_home_item(
    item: HomeItem,
    player: &mut Player,
    library: &mut Library,
    ui: &mut UiState,
    active_paths: &mut Vec<PathBuf>,
    pending_seek: &mut Option<f64>,
    bg_scan_rx: &mut Option<BgScan>,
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
                        bg_scan_rx,
                    );
                }
            }
        }
        HomeItem::OpenMusic(dir) => {
            *pending_seek =
                load_paths_into_app(&[dir], player, library, ui, active_paths, None, bg_scan_rx);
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
    cfg: &mut AppConfig,
    favorites: &mut FavoritesStore,
    sleep_timer: &mut SleepTimer,
    bg_scan_rx: &mut Option<BgScan>,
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
                        bg_scan_rx,
                    ));
                }
            }
            Action::OpenCommandPalette => {
                ui.open_command_palette();
            }
            Action::OpenCommandLine => {
                ui.open_command_line();
            }
            Action::OpenThemes => {
                open_themes_menu(ui);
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
                ui.help_scroll = 0;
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
                InputMode::CommandPalette => {
                    let cur = ui.palette_state.selected().unwrap_or(0);
                    ui.palette_state.select(Some(cur.saturating_sub(1)));
                }
                InputMode::Help => ui.help_scroll = ui.help_scroll.saturating_sub(1),
                InputMode::AudioDevices => {
                    let len = ui.audio_devices.len();
                    if len > 0 {
                        let cur = ui.audio_device_state.selected().unwrap_or(0);
                        ui.audio_device_state.select(Some(cur.saturating_sub(1)));
                    }
                }
                _ if ui.is_browsing_categories() && ui.focus == FocusPane::Library => {
                    let len = ui.categories.len();
                    if len > 0 {
                        let cur = ui.category_state.selected().unwrap_or(0);
                        ui.category_state.select(Some(cur.saturating_sub(1)));
                    }
                }
                InputMode::Normal if ui.zen_mode && ui.zen_menu_open => {
                    ui.zen_menu_selected = if ui.zen_menu_selected == 0 {
                        5
                    } else {
                        ui.zen_menu_selected - 1
                    };
                }
                InputMode::Normal if ui.zen_mode && ui.zen_show_lyrics => {
                    ui.lyrics_scroll = ui.lyrics_scroll.saturating_sub(1);
                }
                InputMode::Normal if ui.zen_mode => {}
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
                InputMode::CommandPalette => {
                    let len = ui.palette_filtered.len();
                    if len > 0 {
                        let cur = ui.palette_state.selected().unwrap_or(0);
                        ui.palette_state.select(Some((cur + 1).min(len - 1)));
                    }
                }
                InputMode::Help => ui.help_scroll = ui.help_scroll.saturating_add(1),
                InputMode::AudioDevices => {
                    let len = ui.audio_devices.len();
                    if len > 0 {
                        let cur = ui.audio_device_state.selected().unwrap_or(0);
                        ui.audio_device_state.select(Some((cur + 1).min(len - 1)));
                    }
                }
                _ if ui.is_browsing_categories() && ui.focus == FocusPane::Library => {
                    let len = ui.categories.len();
                    if len > 0 {
                        let cur = ui.category_state.selected().unwrap_or(0);
                        ui.category_state.select(Some((cur + 1).min(len - 1)));
                    }
                }
                InputMode::Normal if ui.zen_mode && ui.zen_menu_open => {
                    ui.zen_menu_selected = (ui.zen_menu_selected + 1) % 6;
                }
                InputMode::Normal if ui.zen_mode && ui.zen_show_lyrics => {
                    ui.lyrics_scroll = ui.lyrics_scroll.saturating_add(1);
                }
                InputMode::Normal if ui.zen_mode => {}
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
                InputMode::Help => ui.help_scroll = ui.help_scroll.saturating_sub(10),
                InputMode::AudioDevices => {
                    let cur = ui.audio_device_state.selected().unwrap_or(0);
                    ui.audio_device_state.select(Some(cur.saturating_sub(8)));
                }
                _ if ui.is_browsing_categories() && ui.focus == FocusPane::Library => {
                    let cur = ui.category_state.selected().unwrap_or(0);
                    ui.category_state.select(Some(cur.saturating_sub(10)));
                }
                InputMode::Normal if ui.zen_mode && !ui.zen_menu_open && ui.zen_show_lyrics => {
                    ui.lyrics_scroll = ui.lyrics_scroll.saturating_sub(10);
                }
                InputMode::Normal if ui.zen_mode => {}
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
                InputMode::Help => ui.help_scroll = ui.help_scroll.saturating_add(10),
                InputMode::AudioDevices => {
                    let len = ui.audio_devices.len();
                    if len > 0 {
                        let cur = ui.audio_device_state.selected().unwrap_or(0);
                        ui.audio_device_state
                            .select(Some(cur.saturating_add(8).min(len - 1)));
                    }
                }
                _ if ui.is_browsing_categories() && ui.focus == FocusPane::Library => {
                    let len = ui.categories.len();
                    if len > 0 {
                        let cur = ui.category_state.selected().unwrap_or(0);
                        ui.category_state
                            .select(Some(cur.saturating_add(10).min(len - 1)));
                    }
                }
                InputMode::Normal if ui.zen_mode && !ui.zen_menu_open && ui.zen_show_lyrics => {
                    ui.lyrics_scroll = ui.lyrics_scroll.saturating_add(10);
                }
                InputMode::Normal if ui.zen_mode => {}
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
                InputMode::Help => ui.help_scroll = 0,
                InputMode::AudioDevices => {
                    if !ui.audio_devices.is_empty() {
                        ui.audio_device_state.select(Some(0));
                    }
                }
                _ if ui.is_browsing_categories() && ui.focus == FocusPane::Library => {
                    if !ui.categories.is_empty() {
                        ui.category_state.select(Some(0));
                    }
                }
                InputMode::Normal if ui.zen_mode && !ui.zen_menu_open && ui.zen_show_lyrics => {
                    ui.lyrics_scroll = 0;
                }
                InputMode::Normal if ui.zen_mode => {}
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
                InputMode::Help => ui.help_scroll = 200,
                InputMode::AudioDevices => {
                    if !ui.audio_devices.is_empty() {
                        ui.audio_device_state.select(Some(ui.audio_devices.len() - 1));
                    }
                }
                _ if ui.is_browsing_categories() && ui.focus == FocusPane::Library => {
                    if !ui.categories.is_empty() {
                        ui.category_state.select(Some(ui.categories.len() - 1));
                    }
                }
                InputMode::Normal if ui.zen_mode && !ui.zen_menu_open && ui.zen_show_lyrics => {
                    if let Some(ref l) = ui.lyrics {
                        ui.lyrics_scroll = l.lines.len();
                    }
                }
                InputMode::Normal if ui.zen_mode => {}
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
            if ui.mode == InputMode::Normal && ui.zen_mode && ui.zen_menu_open {
                activate_zen_menu_item(ui.zen_menu_selected, player, ui, visualizer, cfg);
                return Ok(false);
            }
            match ui.focus {
                FocusPane::Library => {
                    if ui.is_browsing_categories() {
                        if let Some((name, _)) = ui
                            .category_state
                            .selected()
                            .and_then(|i| ui.categories.get(i))
                            .cloned()
                        {
                            ui.category_filter = Some(name);
                            ui.update_filter(library);
                        }
                    } else if let Some(row_idx) = ui.library_state.selected() {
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
        Action::CategoryBack => {
            if ui.category_filter.take().is_some() {
                ui.update_filter(library);
                ui.dirty = true;
            }
        }
        Action::SetLibraryView(idx) => {
            ui.library_view = LibraryView::from_index(idx);
            ui.category_filter = None;
            ui.focus = FocusPane::Library;
            ui.update_filter(library);
            ui.set_status(ui.library_view.label());
            ui.dirty = true;
        }
        Action::CycleSort => {
            ui.sort_mode = ui.sort_mode.cycle();
            ui.update_filter(library);
            ui.set_status(format!("sort: {}", ui.sort_mode.label()));
            ui.dirty = true;
        }
        Action::ToggleFavorite => {
            let target = if ui.focus == FocusPane::Library && !ui.is_browsing_categories() {
                ui.selected_library_track_index()
                    .and_then(|i| library.tracks().get(i))
                    .map(|t| t.path.clone())
            } else {
                player.queue().current_path().map(PathBuf::from)
            };
            if let Some(path) = target {
                let on = favorites.toggle(&path);
                let _ = favorites.save(&config::favorites_path());
                ui.favorites = favorites.as_set().clone();
                if ui.library_view == LibraryView::Favorites {
                    ui.update_filter(library);
                }
                ui.set_status(if on { "favorited" } else { "unfavorited" });
                ui.dirty = true;
            }
        }
        Action::ToggleMute => {
            if let Ok(muted) = player.toggle_mute() {
                ui.muted = muted;
                ui.set_status(if muted { "muted" } else { "unmuted" });
                ui.dirty = true;
            }
        }
        Action::PlayNext => {
            if ui.focus == FocusPane::Library && !ui.is_browsing_categories() {
                if let Some(lib_idx) = ui.selected_library_track_index() {
                    if let Some(track) = library.tracks().get(lib_idx) {
                        let insert_at = player
                            .queue()
                            .current_index()
                            .map(|c| c + 1)
                            .unwrap_or(0);
                        let _ = player.insert_in_queue(insert_at, track.path.clone());
                        ui.clamp_selections(player.queue().len());
                        ui.set_status(format!("next: {}", track.display_title()));
                    }
                }
            }
            ui.dirty = true;
        }
        Action::ClearQueue => {
            player.queue_mut().clear();
            let _ = player.stop();
            ui.clamp_selections(0);
            ui.set_status("queue cleared");
            ui.dirty = true;
        }
        Action::CycleAbLoop => {
            if let Ok(state) = player.cycle_ab_loop() {
                ui.ab_loop = state;
                match state {
                    AbLoopState::Off => ui.set_status("loop off"),
                    AbLoopState::PointA(a) => ui.set_status(format!("loop A @ {a:.1}s")),
                    AbLoopState::Active(a, b) => ui.set_status(format!("loop {a:.1}–{b:.1}s")),
                }
                ui.dirty = true;
            }
        }
        Action::CycleSleepTimer => {
            *sleep_timer = sleep_timer.cycle();
            ui.sleep_timer_label = sleep_timer.label();
            let msg = match *sleep_timer {
                SleepTimer::Off => "sleep timer off".to_string(),
                SleepTimer::EndOfTrack => "sleep: end of track".to_string(),
                SleepTimer::Until(_, m) => format!("sleep: {m} min"),
            };
            ui.set_status(msg);
            ui.dirty = true;
        }
        Action::CycleCrossfade => {
            let secs = cfg.cycle_crossfade();
            let _ = cfg.save(&config::config_path());
            if secs == 0 {
                player.set_volume_multiplier(1.0);
                ui.set_status("crossfade off");
            } else {
                ui.set_status(format!("crossfade {secs}s"));
            }
            ui.dirty = true;
        }
        Action::CycleReplayGain => {
            cfg.replaygain = cfg.replaygain.cycle();
            let _ = player.set_replaygain(cfg.replaygain);
            let _ = cfg.save(&config::config_path());
            ui.set_status(format!("replaygain: {}", cfg.replaygain));
            ui.dirty = true;
        }
        Action::ToggleNotifications => {
            cfg.notifications = !cfg.notifications;
            let _ = cfg.save(&config::config_path());
            ui.set_status(if cfg.notifications {
                "notifications on"
            } else {
                "notifications off"
            });
            ui.dirty = true;
        }
        Action::RescanLibrary => {
            let paths = if !active_paths.is_empty() {
                active_paths.clone()
            } else {
                cfg.library_paths.clone()
            };
            if paths.is_empty() {
                ui.set_status("no library folder to rescan");
            } else {
                ui.scanning = true;
                ui.set_status("rescanning library…");
                if let Some(prev) = bg_scan_rx.take() {
                    prev.cancel.store(true, Ordering::Relaxed);
                }
                let (cancel, rx) = Library::spawn_background_scan(
                    paths,
                    config::library_cache_path(),
                    config::cover_cache_dir(),
                );
                *bg_scan_rx = Some(BgScan {
                    started_empty: library.is_empty(),
                    silent: false,
                    cancel,
                    rx,
                });
            }
            ui.dirty = true;
        }
        Action::ToggleZen => {
            ui.zen_mode = !ui.zen_mode;
            if ui.zen_mode {
                ui.zen_menu_open = true;
                ui.zen_menu_selected = 0;
                ui.zen_show_lyrics = false;
                ui.lyrics_loading = false;
            } else {
                ui.zen_menu_open = false;
            }
            ui.dirty = true;
        }
        Action::ToggleChameleon => {
            ui.chameleon_enabled = !ui.chameleon_enabled;
            cfg.chameleon_theme = ui.chameleon_enabled;
            let _ = cfg.save(&config::config_path());
            if !ui.chameleon_enabled {
                ui.target_theme = Some(ui.base_theme.clone());
                ui.set_status("chameleon theme off");
            } else {
                ui.set_status("chameleon theme on");
            }
            ui.dirty = true;
        }
        Action::OpenCommandPalette => {
            ui.open_command_palette();
        }
        Action::OpenCommandLine => {
            ui.open_command_line();
        }
        Action::CmdChar(c) => {
            ui.cmd_input.push(c);
            ui.cmd_selected = None;
            ui.cmd_history_idx = None;
            ui.update_cmd_suggestions();
            ui.dirty = true;
        }
        Action::CmdBackspace => {
            ui.cmd_input.pop();
            ui.cmd_selected = None;
            ui.cmd_history_idx = None;
            ui.update_cmd_suggestions();
            ui.dirty = true;
        }
        Action::CmdTab => {
            if !ui.cmd_suggestions.is_empty() {
                let next = match ui.cmd_selected {
                    Some(i) => (i + 1) % ui.cmd_suggestions.len(),
                    None => 0,
                };
                ui.cmd_selected = Some(next);
                ui.cmd_input = ui.cmd_suggestions[next].command.clone();
                ui.dirty = true;
            }
        }
        Action::CmdBackTab => {
            if !ui.cmd_suggestions.is_empty() {
                let len = ui.cmd_suggestions.len();
                let prev = match ui.cmd_selected {
                    Some(0) | None => len - 1,
                    Some(i) => i - 1,
                };
                ui.cmd_selected = Some(prev);
                ui.cmd_input = ui.cmd_suggestions[prev].command.clone();
                ui.dirty = true;
            }
        }
        Action::CmdHistoryUp => {
            if !ui.cmd_history.is_empty() {
                let next = match ui.cmd_history_idx {
                    None => ui.cmd_history.len() - 1,
                    Some(i) => i.saturating_sub(1),
                };
                ui.cmd_history_idx = Some(next);
                ui.cmd_input = ui.cmd_history[next].clone();
                ui.cmd_selected = None;
                ui.update_cmd_suggestions();
                ui.dirty = true;
            }
        }
        Action::CmdHistoryDown => {
            if let Some(i) = ui.cmd_history_idx {
                if i + 1 < ui.cmd_history.len() {
                    let next = i + 1;
                    ui.cmd_history_idx = Some(next);
                    ui.cmd_input = ui.cmd_history[next].clone();
                } else {
                    ui.cmd_history_idx = None;
                    ui.cmd_input.clear();
                }
                ui.cmd_selected = None;
                ui.update_cmd_suggestions();
                ui.dirty = true;
            }
        }
        Action::CmdSubmit => {
            let raw = ui.cmd_input.trim().to_string();
            let selected_sug = ui
                .cmd_selected
                .and_then(|i| ui.cmd_suggestions.get(i))
                .map(|s| s.command.clone());
            let top_sug = ui.cmd_suggestions.first().map(|s| s.command.clone());
            ui.mode = InputMode::Normal;
            ui.cmd_input.clear();
            ui.cmd_history_idx = None;
            ui.cmd_selected = None;
            ui.dirty = true;

            if raw.is_empty() {
                return Ok(false);
            }
            if ui.cmd_history.last().map(String::as_str) != Some(raw.as_str()) {
                ui.cmd_history.push(raw.clone());
                if ui.cmd_history.len() > 100 {
                    ui.cmd_history.remove(0);
                }
            }

            let parsed = parse_ex_command(&raw).or_else(|err| {
                if let Some(sug) = selected_sug.or(top_sug) {
                    parse_ex_command(&sug)
                } else {
                    Err(err)
                }
            });

            let cmd = match parsed {
                Ok(c) => c,
                Err(err) => {
                    ui.set_status(err);
                    return Ok(false);
                }
            };

            return execute_ex_command(
                cmd,
                player,
                library,
                ui,
                mpris,
                visualizer,
                active_paths,
                pending_seek,
                cfg,
                favorites,
                sleep_timer,
                bg_scan_rx,
            );
        }
        Action::PaletteChar(c) => {
            ui.palette_query.push(c);
            ui.update_palette_filter();
            ui.dirty = true;
        }
        Action::PaletteBackspace => {
            ui.palette_query.pop();
            ui.update_palette_filter();
            ui.dirty = true;
        }
        Action::PaletteConfirm => {
            let selected = ui.selected_palette_action();
            ui.mode = InputMode::Normal;
            ui.dirty = true;
            if let Some(kind) = selected {
                match kind {
                    PaletteAction::Run(sub) => {
                        return handle_action(
                            sub,
                            player,
                            library,
                            ui,
                            mpris,
                            visualizer,
                            active_paths,
                            pending_seek,
                            cfg,
                            favorites,
                            sleep_timer,
                            bg_scan_rx,
                        );
                    }
                    PaletteAction::ApplyTheme(idx) => {
                        if let Some(preset) = ui.theme_presets.get(idx).cloned() {
                            ui.theme = preset.clone();
                            ui.base_theme = preset;
                            ui.target_theme = None;
                            save_current_theme(ui);
                            let name = ui.theme.name.clone();
                            ui.set_status(format!("theme: {name}"));
                        }
                    }
                    PaletteAction::ApplyEqPreset(idx) => {
                        if let Some(&(name, bands)) = EQ_PRESETS.get(idx) {
                            ui.eq_preset_idx = idx;
                            ui.eq_bands = bands;
                            cfg.eq_bands = bands;
                            cfg.eq_preset = name.to_string();
                            let _ = player.apply_equalizer(&bands);
                            let _ = cfg.save(&config::config_path());
                            ui.set_status(format!("eq: {name}"));
                        }
                    }
                    PaletteAction::LoadPlaylist(idx) => {
                        load_playlist_into_player(idx, player, library, ui, active_paths);
                    }
                }
            }
        }
        Action::OpenTrackInfo => {
            let idx = if ui.focus == FocusPane::Library && !ui.is_browsing_categories() {
                ui.selected_library_track_index()
            } else {
                player
                    .queue()
                    .current_path()
                    .and_then(|p| library.tracks().iter().position(|t| t.path == p))
            };
            if idx.is_some() {
                ui.info_track_idx = idx;
                ui.mode = InputMode::TrackInfo;
            }
            ui.dirty = true;
        }
        Action::ToggleLyrics => {
            if ui.zen_mode {
                if ui.zen_menu_open {
                    activate_zen_menu_item(0, player, ui, visualizer, cfg);
                    return Ok(false);
                }
                ui.zen_show_lyrics = !ui.zen_show_lyrics;
                if ui.zen_show_lyrics {
                    if let Some(path) = player.queue().current_path() {
                        ui.lyrics = load_local_or_cached_lyrics(path, ui);
                        ui.lyrics_scroll = 0;
                    }
                } else {
                    ui.lyrics_loading = false;
                    if !ui.show_visualizer {
                        ui.zen_menu_open = true;
                    }
                }
            } else {
                ui.show_lyrics = !ui.show_lyrics;
                if ui.show_lyrics {
                    if let Some(path) = player.queue().current_path() {
                        ui.lyrics = load_local_or_cached_lyrics(path, ui);
                        ui.lyrics_scroll = 0;
                        ui.lyrics_loading = false;
                    }
                } else {
                    ui.lyrics_loading = false;
                }
            }
            ui.dirty = true;
        }
        Action::ToggleLyricsWithVisualizer => {
            if ui.zen_mode {
                if !ui.zen_show_lyrics || !ui.show_visualizer {
                    ui.zen_show_lyrics = true;
                    ui.show_visualizer = true;
                    if let Some(path) = player.queue().current_path() {
                        ui.lyrics = load_local_or_cached_lyrics(path, ui);
                        ui.lyrics_scroll = 0;
                    }
                } else {
                    ui.show_visualizer = false;
                }
                sync_visualizer(visualizer, ui);
            } else {
                ui.show_lyrics = true;
                ui.show_visualizer = true;
                if let Some(path) = player.queue().current_path() {
                    ui.lyrics = load_local_or_cached_lyrics(path, ui);
                    ui.lyrics_scroll = 0;
                    ui.lyrics_loading = false;
                }
                sync_visualizer(visualizer, ui);
            }
            ui.dirty = true;
        }
        Action::ToggleOnlineLyrics => {
            cfg.online_lyrics = !cfg.online_lyrics;
            ui.online_lyrics = cfg.online_lyrics;
            let _ = cfg.save(&config::config_path());
            if ui.online_lyrics {
                ui.lyrics_force_fetch = true;
                ui.set_status(format!("online lyrics on · {}", ui.lyrics_provider.label()));
            } else {
                ui.lyrics_loading = false;
                ui.lyrics_force_fetch = false;
                ui.set_status("online lyrics off (local only)");
            }
            ui.dirty = true;
        }
        Action::CycleLyricsProvider => {
            cfg.lyrics_provider = cfg.lyrics_provider.cycle();
            ui.lyrics_provider = cfg.lyrics_provider;
            let _ = cfg.save(&config::config_path());
            ui.set_status(format!("lyrics provider: {}", ui.lyrics_provider.label()));
            if ui.online_lyrics {
                ui.lyrics = None;
                ui.lyrics_force_fetch = true;
            }
            ui.dirty = true;
        }
        Action::RefetchLyrics => {
            if !ui.online_lyrics {
                ui.set_status("online lyrics off · press o to enable");
            } else {
                ui.lyrics = None;
                ui.lyrics_force_fetch = true;
                ui.set_status(format!("fetching lyrics ({})…", ui.lyrics_provider.label()));
            }
            ui.dirty = true;
        }
        Action::OpenEqualizer => {
            ui.eq_bands = cfg.eq_bands;
            ui.mode = InputMode::Equalizer;
            ui.dirty = true;
        }
        Action::EqPrevBand => {
            ui.eq_selected_band = ui.eq_selected_band.saturating_sub(1);
            ui.dirty = true;
        }
        Action::EqNextBand => {
            ui.eq_selected_band = (ui.eq_selected_band + 1).min(4);
            ui.dirty = true;
        }
        Action::EqGainUp => {
            let i = ui.eq_selected_band;
            ui.eq_bands[i] = (ui.eq_bands[i] + 1).clamp(-12, 12);
            ui.eq_preset_idx = EQ_PRESETS.len();
            cfg.eq_bands = ui.eq_bands;
            cfg.eq_preset = "Custom".to_string();
            let _ = player.apply_equalizer(&cfg.eq_bands);
            let _ = cfg.save(&config::config_path());
            ui.dirty = true;
        }
        Action::EqGainDown => {
            let i = ui.eq_selected_band;
            ui.eq_bands[i] = (ui.eq_bands[i] - 1).clamp(-12, 12);
            ui.eq_preset_idx = EQ_PRESETS.len();
            cfg.eq_bands = ui.eq_bands;
            cfg.eq_preset = "Custom".to_string();
            let _ = player.apply_equalizer(&cfg.eq_bands);
            let _ = cfg.save(&config::config_path());
            ui.dirty = true;
        }
        Action::EqCyclePreset => {
            ui.eq_preset_idx = (ui.eq_preset_idx + 1) % EQ_PRESETS.len();
            let (name, bands) = EQ_PRESETS[ui.eq_preset_idx];
            ui.eq_bands = bands;
            cfg.eq_bands = bands;
            cfg.eq_preset = name.to_string();
            let _ = player.apply_equalizer(&bands);
            let _ = cfg.save(&config::config_path());
            ui.dirty = true;
        }
        Action::EqReset => {
            ui.eq_preset_idx = 0;
            ui.eq_bands = [0; 5];
            cfg.eq_bands = [0; 5];
            cfg.eq_preset = "Flat".to_string();
            let _ = player.apply_equalizer(&[0; 5]);
            let _ = cfg.save(&config::config_path());
            ui.dirty = true;
        }
        Action::OpenAudioDevices => {
            ui.audio_devices = player.list_audio_devices();
            ui.current_audio_device = player.current_audio_device();
            let pos = ui
                .audio_devices
                .iter()
                .position(|d| d.name == ui.current_audio_device)
                .unwrap_or(0);
            ui.audio_device_state.select(Some(pos));
            ui.mode = InputMode::AudioDevices;
            ui.dirty = true;
        }
        Action::AudioDeviceSelect => {
            if let Some(dev) = ui
                .audio_device_state
                .selected()
                .and_then(|i| ui.audio_devices.get(i))
            {
                let name = dev.name.clone();
                let desc = dev.description.clone();
                if player.set_audio_device(&name).is_ok() {
                    ui.current_audio_device = name;
                    ui.set_status(format!("output: {desc}"));
                }
            }
            ui.mode = InputMode::Normal;
            ui.dirty = true;
        }
        Action::OpenTagEditor => {
            let track = if ui.mode == InputMode::TrackInfo {
                ui.info_track_idx.and_then(|i| library.tracks().get(i))
            } else if ui.focus == FocusPane::Library && !ui.is_browsing_categories() {
                ui.selected_library_track_index()
                    .and_then(|i| library.tracks().get(i))
            } else {
                player
                    .queue()
                    .current_path()
                    .and_then(|p| library.get_by_path(p))
            };
            if let Some(t) = track {
                ui.tag_edit_path = Some(t.path.clone());
                ui.tag_edit_fields = [
                    t.title.clone(),
                    t.artist.clone().unwrap_or_default(),
                    t.album.clone().unwrap_or_default(),
                    t.genre.clone().unwrap_or_default(),
                    t.track_number.map(|n| n.to_string()).unwrap_or_default(),
                ];
                ui.tag_edit_focus = 0;
                ui.mode = InputMode::TagEdit;
            }
            ui.dirty = true;
        }
        Action::TagNextField => {
            ui.tag_edit_focus = (ui.tag_edit_focus + 1) % 5;
            ui.dirty = true;
        }
        Action::TagPrevField => {
            ui.tag_edit_focus = if ui.tag_edit_focus == 0 {
                4
            } else {
                ui.tag_edit_focus - 1
            };
            ui.dirty = true;
        }
        Action::TagChar(c) => {
            ui.tag_edit_fields[ui.tag_edit_focus].push(c);
            ui.dirty = true;
        }
        Action::TagBackspace => {
            ui.tag_edit_fields[ui.tag_edit_focus].pop();
            ui.dirty = true;
        }
        Action::TagSave => {
            if let Some(path) = ui.tag_edit_path.take() {
                let title = ui.tag_edit_fields[0].trim();
                let artist = (!ui.tag_edit_fields[1].trim().is_empty())
                    .then_some(ui.tag_edit_fields[1].trim());
                let album = (!ui.tag_edit_fields[2].trim().is_empty())
                    .then_some(ui.tag_edit_fields[2].trim());
                let genre = (!ui.tag_edit_fields[3].trim().is_empty())
                    .then_some(ui.tag_edit_fields[3].trim());
                let num = ui.tag_edit_fields[4].trim().parse::<u32>().ok();
                match write_track_tags(&path, title, artist, album, genre, num) {
                    Ok(()) => {
                        let updated = extract_metadata(&path, &config::cover_cache_dir());
                        library.add_track(updated);
                        ui.update_filter(library);
                        ui.set_status("tags saved");
                    }
                    Err(err) => ui.set_status(format!("tag error: {err}")),
                }
            }
            ui.mode = InputMode::Normal;
            ui.dirty = true;
        }
        Action::PlaylistExportM3u => {
            if let Some(pl) = ui
                .playlist_state
                .selected()
                .and_then(|i| ui.playlists.get(i))
            {
                match pl_store::export_m3u8(&config::playlists_dir(), pl) {
                    Ok(p) => ui.set_status(format!(
                        "exported {}",
                        p.file_name().and_then(|n| n.to_str()).unwrap_or("m3u8")
                    )),
                    Err(err) => ui.set_status(format!("export error: {err}")),
                }
            }
            ui.dirty = true;
        }
        Action::PlaylistImportM3u => {
            let mut imported = pl_store::import_m3u_from_dir(
                &config::playlists_dir(),
                &config::playlists_dir(),
            );
            if let Some(music_dir) = config::default_music_dir() {
                imported += pl_store::import_m3u_from_dir(&music_dir, &config::playlists_dir());
            }
            ui.playlists = pl_store::list_playlists(&config::playlists_dir());
            ui.clamp_playlist_selection();
            ui.set_status(format!("imported {imported} m3u playlist(s)"));
            ui.dirty = true;
        }
        Action::TogglePause => {
            let _ = player.toggle_pause();
            ui.dirty = true;
        }
        Action::Stop => {
            let _ = player.stop();
            ui.ab_loop = player.ab_loop();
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
            if ui.zen_mode && ui.zen_menu_open {
                ui.zen_menu_open = false;
                ui.show_visualizer = true;
            } else {
                ui.show_visualizer = !ui.show_visualizer;
                if ui.zen_mode && !ui.show_visualizer && !ui.zen_show_lyrics {
                    ui.zen_menu_open = true;
                }
            }
            sync_visualizer(visualizer, ui);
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
            if ui.zen_mode {
                ui.zen_mode = false;
                ui.zen_menu_open = false;
            }
            if ui.is_browsing_categories() {
                ui.library_view = LibraryView::All;
                ui.update_filter(library);
            }
            ui.focus = FocusPane::Library;
            ui.mode = InputMode::Search;
            ui.watch_check_now = true;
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
        Action::ThemePrevCategory => {
            ui.theme_category = ui.theme_category.prev();
            ui.update_theme_filter();
            ui.theme_state.select((!ui.theme_filtered.is_empty()).then_some(0));
            preview_selected_theme(ui);
            ui.dirty = true;
        }
        Action::ThemeNextCategory => {
            ui.theme_category = ui.theme_category.next();
            ui.update_theme_filter();
            ui.theme_state.select((!ui.theme_filtered.is_empty()).then_some(0));
            preview_selected_theme(ui);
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
        Action::OpenResetConfirm => {
            ui.reset_confirm_step = 1;
            ui.mode = InputMode::ResetConfirm;
            ui.dirty = true;
        }
        Action::ConfirmReset => {
            if ui.reset_confirm_step < 2 {
                ui.reset_confirm_step = 2;
                ui.dirty = true;
            } else {
                let _ = player.stop();
                player.queue_mut().clear();
                player.queue_mut().set_shuffle(false);
                player.queue_mut().set_repeat(player::RepeatMode::Off);
                player.clear_ab_loop();
                player.set_volume_multiplier(1.0);
                let _ = player.set_volume(100.0);
                let _ = player.set_rate(1.0);
                if player.is_muted() {
                    let _ = player.toggle_mute();
                }
                let _ = player.set_replaygain(config::settings::ReplayGainMode::Off);
                let _ = player.apply_equalizer(&[0i8; 5]);

                if let Some(prev) = bg_scan_rx.take() {
                    prev.cancel.store(true, Ordering::Relaxed);
                }
                config::reset_all_data();

                *library = Library::default();
                active_paths.clear();
                *pending_seek = None;
                *cfg = AppConfig::default();
                *favorites = FavoritesStore::default();
                *sleep_timer = SleepTimer::Off;

                ui.reset_to_defaults();
                ui.just_reset = true;
                let (items, resume_label) = build_home_items(None);
                ui.home_items = items;
                ui.home_resume_label = resume_label;
                sync_visualizer(visualizer, ui);
                ui.set_status("reverie reset — all cache and data deleted");
                ui.dirty = true;
                mpris.sync_state(build_mpris_snapshot(player, library, ui));
            }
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
                            bg_scan_rx,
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
                            bg_scan_rx,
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
                load_paths_into_app(&[dir], player, library, ui, active_paths, None, bg_scan_rx);
            ui.dirty = true;
        }
        Action::PlaylistLoad => {
            if let Some(idx) = ui.playlist_state.selected() {
                load_playlist_into_player(idx, player, library, ui, active_paths);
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
                InputMode::Help
                | InputMode::Playlists
                | InputMode::TrackInfo
                | InputMode::Equalizer
                | InputMode::AudioDevices
                | InputMode::TagEdit
                | InputMode::CommandPalette
                | InputMode::CommandLine => {
                    ui.mode = InputMode::Normal;
                }
                InputMode::ResetConfirm => {
                    ui.reset_confirm_step = 0;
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
                    if ui.zen_mode {
                        ui.zen_menu_open = !ui.zen_menu_open;
                    } else if !ui.search_query.is_empty() {
                        ui.search_query.clear();
                        ui.update_filter(library);
                    } else if ui.category_filter.take().is_some() {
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
                ui.help_scroll = 0;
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
            if ui.is_browsing_categories() {
                ui.category_state.select(Some(idx));
            } else {
                ui.library_state.select(Some(idx));
            }
            ui.dirty = true;
        }
        MouseAction::PlayLibrary(idx) => {
            ui.focus = FocusPane::Library;
            if ui.is_browsing_categories() {
                if let Some((name, _)) = ui.categories.get(idx).cloned() {
                    ui.category_filter = Some(name);
                    ui.update_filter(library);
                }
            } else {
                ui.library_state.select(Some(idx));
                play_library_row(player, library, ui, idx);
            }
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
            if ui.is_browsing_categories() {
                let len = ui.categories.len();
                if len > 0 {
                    let cur = ui.category_state.selected().unwrap_or(0) as isize;
                    let next = (cur + delta).clamp(0, len as isize - 1) as usize;
                    ui.category_state.select(Some(next));
                }
            } else {
                ui.scroll_library(delta);
            }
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
    active_paths: &mut Vec<PathBuf>,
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
            if position_us >= 0 {
                if let Some(target_idx) = index_from_track_id(&track_id) {
                    if player.queue().current_index() == Some(target_idx) {
                        let target_secs = position_us as f64 / 1_000_000.0;
                        let dur = effective_duration(player, library);
                        if dur <= 0.0 || target_secs <= dur {
                            if player.seek_absolute(target_secs).is_ok() {
                                mpris.emit_seeked(target_secs);
                            }
                        }
                    }
                }
            }
        }
        MprisCommand::OpenUri(path) => {
            if path.is_file() {
                let path = std::fs::canonicalize(&path).unwrap_or(path);
                let track = extract_metadata(&path, &config::cover_cache_dir());
                library.add_track(track);
                ui.update_filter(library);
                let qpos = player.queue().items().iter().position(|p| p == &path);
                if let Some(idx) = qpos {
                    let _ = player.play_index(idx);
                    ui.queue_state.select(Some(idx));
                } else {
                    if active_paths.is_empty() {
                        active_paths.push(path.clone());
                    }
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
            after_track,
            set_as_current,
        } => {
            if path.is_file() {
                let path = std::fs::canonicalize(&path).unwrap_or(path);
                let track = extract_metadata(&path, &config::cover_cache_dir());
                library.add_track(track);
                ui.update_filter(library);
                let insert_idx = if after_track == "/org/mpris/MediaPlayer2/TrackList/NoTrack" {
                    0
                } else if let Some(idx) = index_from_track_id(&after_track) {
                    idx.saturating_add(1)
                } else {
                    player.queue().len()
                };
                let actual_idx = player
                    .insert_in_queue(insert_idx, path)
                    .unwrap_or_else(|_| player.queue().len().saturating_sub(1));
                ui.clamp_selections(player.queue().len());
                if set_as_current {
                    let _ = player.play_index(actual_idx);
                    ui.queue_state.select(Some(actual_idx));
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
                load_playlist_into_player(idx, player, library, ui, active_paths);
            }
        }
    }
    ui.dirty = true;
    false
}

fn rect_contains(r: ratatui::layout::Rect, col: u16, row: u16) -> bool {
    r.width > 0 && r.height > 0 && col >= r.x && col < r.x + r.width && row >= r.y && row < r.y + r.height
}

#[allow(clippy::too_many_arguments)]
fn execute_ex_command(
    cmd: ExCommand,
    player: &mut Player,
    library: &mut Library,
    ui: &mut UiState,
    mpris: &mut MprisHandle,
    visualizer: &mut Visualizer,
    active_paths: &mut Vec<PathBuf>,
    pending_seek: &mut Option<f64>,
    cfg: &mut AppConfig,
    favorites: &mut FavoritesStore,
    sleep_timer: &mut SleepTimer,
    bg_scan_rx: &mut Option<BgScan>,
) -> Result<bool> {
    let mut dispatch = |a: Action| {
        handle_action(
            a,
            player,
            library,
            ui,
            mpris,
            visualizer,
            active_paths,
            pending_seek,
            cfg,
            favorites,
            sleep_timer,
            bg_scan_rx,
        )
    };

    match cmd {
        ExCommand::Quit => return Ok(true),
        ExCommand::Home => return dispatch(Action::GoHome),
        ExCommand::Reset => return dispatch(Action::OpenResetConfirm),
        ExCommand::Help => return dispatch(Action::ToggleHelp),
        ExCommand::Play => {
            let _ = player.play();
            ui.dirty = true;
        }
        ExCommand::Pause => {
            let _ = player.pause();
            ui.dirty = true;
        }
        ExCommand::TogglePause => return dispatch(Action::TogglePause),
        ExCommand::Stop => return dispatch(Action::Stop),
        ExCommand::Next => return dispatch(Action::NextTrack),
        ExCommand::Prev => return dispatch(Action::PrevTrack),
        ExCommand::Mute => return dispatch(Action::ToggleMute),
        ExCommand::AbLoop => return dispatch(Action::CycleAbLoop),
        ExCommand::SeekRelative(secs) => {
            seek_relative_and_emit(player, library, mpris, secs);
            ui.dirty = true;
        }
        ExCommand::SeekAbsolute(secs) => {
            if player.seek_absolute(secs).is_ok() {
                mpris.emit_seeked(secs);
            }
            ui.dirty = true;
        }
        ExCommand::Volume(v) => {
            if let Ok(vol) = player.set_volume(v) {
                ui.set_status(format!("volume {vol:.0}%"));
            }
            ui.dirty = true;
        }
        ExCommand::Rate(r) => {
            if let Ok(rate) = player.set_rate(r) {
                ui.set_status(format!("rate {rate:.2}x"));
            }
            ui.dirty = true;
        }
        ExCommand::Shuffle(None) => return dispatch(Action::ToggleShuffle),
        ExCommand::Shuffle(Some(on)) => {
            player.queue_mut().set_shuffle(on);
            if player.status() != PlaybackStatus::Stopped {
                let _ = player.sync_gapless_next();
            }
            ui.set_status(format!("shuffle {}", if on { "on" } else { "off" }));
            ui.dirty = true;
        }
        ExCommand::Repeat(None) => return dispatch(Action::CycleRepeat),
        ExCommand::Repeat(Some(mode)) => {
            let _ = player.set_repeat(mode);
            ui.set_status(format!("repeat {mode}"));
            ui.dirty = true;
        }
        ExCommand::ClearQueue => return dispatch(Action::ClearQueue),
        ExCommand::PlayNext => return dispatch(Action::PlayNext),
        ExCommand::View(v) => {
            ui.library_view = v;
            ui.category_filter = None;
            ui.focus = FocusPane::Library;
            ui.screen = Screen::Player;
            ui.update_filter(library);
            ui.set_status(v.label());
            ui.dirty = true;
        }
        ExCommand::Sort(None) => return dispatch(Action::CycleSort),
        ExCommand::Sort(Some(mode)) => {
            ui.sort_mode = mode;
            ui.update_filter(library);
            ui.set_status(format!("sort: {}", mode.label()));
            ui.dirty = true;
        }
        ExCommand::Rescan => return dispatch(Action::RescanLibrary),
        ExCommand::Favorite => return dispatch(Action::ToggleFavorite),
        ExCommand::Zen => return dispatch(Action::ToggleZen),
        ExCommand::VizToggle => return dispatch(Action::ToggleVisualizer),
        ExCommand::VizFps(None) => return dispatch(Action::CycleVisualizerFps),
        ExCommand::VizFps(Some(fps)) => {
            ui.visualizer_fps = fps;
            ui.set_status(format!("viz {fps} fps"));
            ui.dirty = true;
        }
        ExCommand::Chameleon => return dispatch(Action::ToggleChameleon),
        ExCommand::EqOpen => return dispatch(Action::OpenEqualizer),
        ExCommand::EqPreset(query) => {
            let ql = query.to_lowercase();
            let found = EQ_PRESETS
                .iter()
                .enumerate()
                .find(|(_, (n, _))| n.to_lowercase().contains(&ql));
            if let Some((idx, (name, bands))) = found {
                ui.eq_preset_idx = idx;
                ui.eq_bands = *bands;
                cfg.eq_bands = *bands;
                cfg.eq_preset = (*name).to_string();
                let _ = player.apply_equalizer(bands);
                let _ = cfg.save(&config::config_path());
                ui.set_status(format!("eq: {name}"));
            } else {
                ui.set_status(format!("unknown eq preset: {query}"));
            }
            ui.dirty = true;
        }
        ExCommand::ReplayGain(None) => return dispatch(Action::CycleReplayGain),
        ExCommand::ReplayGain(Some(mode)) => {
            cfg.replaygain = mode;
            let _ = player.set_replaygain(mode);
            let _ = cfg.save(&config::config_path());
            ui.set_status(format!("replaygain: {mode}"));
            ui.dirty = true;
        }
        ExCommand::Sleep(arg) => {
            *sleep_timer = match arg {
                SleepArg::Off => SleepTimer::Off,
                SleepArg::EndOfTrack => SleepTimer::EndOfTrack,
                SleepArg::Minutes(m) => {
                    SleepTimer::Until(Instant::now() + Duration::from_secs(m * 60), m)
                }
            };
            ui.sleep_timer_label = sleep_timer.label();
            ui.set_status(match arg {
                SleepArg::Off => "sleep timer off".to_string(),
                SleepArg::EndOfTrack => "sleep: end of track".to_string(),
                SleepArg::Minutes(m) => format!("sleep: {m} min"),
            });
            ui.dirty = true;
        }
        ExCommand::Crossfade(None) => return dispatch(Action::CycleCrossfade),
        ExCommand::Crossfade(Some(secs)) => {
            cfg.crossfade_secs = secs;
            let _ = cfg.save(&config::config_path());
            if secs == 0 {
                player.set_volume_multiplier(1.0);
                ui.set_status("crossfade off");
            } else {
                ui.set_status(format!("crossfade {secs}s"));
            }
            ui.dirty = true;
        }
        ExCommand::Device => return dispatch(Action::OpenAudioDevices),
        ExCommand::Notifications => return dispatch(Action::ToggleNotifications),
        ExCommand::ThemeOpen => return dispatch(Action::OpenThemes),
        ExCommand::ThemeApply(query) => {
            let ql = query.to_lowercase();
            let found = ui
                .theme_presets
                .iter()
                .find(|t| t.name.to_lowercase().contains(&ql))
                .cloned();
            if let Some(preset) = found {
                let name = preset.name.clone();
                ui.theme = preset.clone();
                ui.base_theme = preset;
                ui.target_theme = None;
                save_current_theme(ui);
                ui.set_status(format!("theme: {name}"));
            } else {
                ui.set_status(format!("unknown theme: {query}"));
            }
            ui.dirty = true;
        }
        ExCommand::PlaylistOpen => return dispatch(Action::OpenPlaylists),
        ExCommand::PlaylistLoad(query) => {
            let ql = query.to_lowercase();
            let found = ui
                .playlists
                .iter()
                .position(|p| p.name.to_lowercase().contains(&ql));
            if let Some(idx) = found {
                load_playlist_into_player(idx, player, library, ui, active_paths);
            } else {
                ui.set_status(format!("playlist not found: {query}"));
            }
            ui.dirty = true;
        }
        ExCommand::PlaylistSave(name) => {
            if player.queue().is_empty() {
                ui.set_status("queue is empty");
            } else {
                match pl_store::save_playlist(&config::playlists_dir(), &name, player.queue().items())
                {
                    Ok(_) => {
                        ui.playlists = pl_store::list_playlists(&config::playlists_dir());
                        ui.clamp_playlist_selection();
                        ui.active_playlist = Some(name.clone());
                        ui.set_status(format!("saved playlist: {name}"));
                    }
                    Err(err) => ui.set_status(format!("save error: {err}")),
                }
            }
            ui.dirty = true;
        }
        ExCommand::PlaylistDelete(name) => {
            match pl_store::delete_playlist(&config::playlists_dir(), &name) {
                Ok(true) => {
                    if ui.active_playlist.as_deref() == Some(name.as_str()) {
                        ui.active_playlist = None;
                    }
                    ui.playlists = pl_store::list_playlists(&config::playlists_dir());
                    ui.clamp_playlist_selection();
                    ui.set_status(format!("deleted playlist: {name}"));
                }
                Ok(false) => ui.set_status(format!("playlist not found: {name}")),
                Err(err) => ui.set_status(format!("delete error: {err}")),
            }
            ui.dirty = true;
        }
        ExCommand::PlaylistExport => return dispatch(Action::PlaylistExportM3u),
        ExCommand::PlaylistImport => return dispatch(Action::PlaylistImportM3u),
        ExCommand::Lyrics => return dispatch(Action::ToggleLyrics),
        ExCommand::LyricsOnline(target) => {
            let next = target.unwrap_or(!cfg.online_lyrics);
            cfg.online_lyrics = next;
            ui.online_lyrics = next;
            let _ = cfg.save(&config::config_path());
            if next {
                ui.lyrics_force_fetch = true;
                ui.set_status(format!("online lyrics on · {}", ui.lyrics_provider.label()));
            } else {
                ui.lyrics_loading = false;
                ui.lyrics_force_fetch = false;
                ui.set_status("online lyrics off (local only)");
            }
            ui.dirty = true;
        }
        ExCommand::LyricsProvider(provider) => {
            cfg.lyrics_provider = provider;
            ui.lyrics_provider = provider;
            let _ = cfg.save(&config::config_path());
            ui.set_status(format!("lyrics provider: {}", provider.label()));
            if ui.online_lyrics {
                ui.lyrics = None;
                ui.lyrics_force_fetch = true;
            }
            ui.dirty = true;
        }
        ExCommand::LyricsFetch => return dispatch(Action::RefetchLyrics),
        ExCommand::LyricsVisualizer => return dispatch(Action::ToggleLyricsWithVisualizer),
        ExCommand::TrackInfo => return dispatch(Action::OpenTrackInfo),
        ExCommand::TagEdit => return dispatch(Action::OpenTagEditor),
        ExCommand::Browse => return dispatch(Action::OpenBrowser),
    }
    Ok(false)
}

fn apply_eq_band_at_col(
    band: usize,
    col: u16,
    rect: ratatui::layout::Rect,
    player: &mut Player,
    ui: &mut UiState,
    cfg: &mut AppConfig,
) {
    if band >= 5 || rect.width == 0 {
        return;
    }
    let clamped_col = col.clamp(rect.x, rect.x + rect.width.saturating_sub(1));
    let rel = clamped_col.saturating_sub(rect.x) as f32;
    let gain = if rect.width == 25 {
        (rel as i8 - 12).clamp(-12, 12)
    } else if rect.width <= 1 {
        0
    } else {
        let ratio = rel / (rect.width - 1) as f32;
        ((ratio * 24.0).round() as i8 - 12).clamp(-12, 12)
    };
    if ui.eq_bands[band] != gain {
        ui.eq_bands[band] = gain;
        ui.eq_preset_idx = EQ_PRESETS.len();
        cfg.eq_bands = ui.eq_bands;
        cfg.eq_preset = "Custom".to_string();
        let _ = player.apply_equalizer(&cfg.eq_bands);
        let _ = cfg.save(&config::config_path());
        ui.dirty = true;
    }
}

fn main() -> Result<()> {
    // Pure TUI: optional positional paths only, zero CLI flags.
    let initial_paths: Vec<PathBuf> = env::args_os()
        .skip(1)
        .filter(|arg| !arg.is_empty())
        .map(PathBuf::from)
        .collect();

    let saved_session = SessionState::load(&config::session_path());
    let mut app_config = AppConfig::load(&config::config_path());
    let mut favorites = FavoritesStore::load(&config::favorites_path());
    let history = HistoryStore::load(&config::history_path());
    let mut sleep_timer = SleepTimer::Off;

    let mut library = Library::default();
    let mut player = Player::new()?;
    let mut guard = TerminalGuard::enter()?;
    let mut ui = UiState::new(0, 0);
    ui.favorites = favorites.as_set().clone();
    ui.history = history;
    ui.eq_bands = app_config.eq_bands;
    ui.chameleon_enabled = app_config.chameleon_theme;
    ui.online_lyrics = app_config.online_lyrics;
    ui.lyrics_provider = app_config.lyrics_provider;
    ui.eq_preset_idx = EQ_PRESETS
        .iter()
        .position(|(n, _)| *n == app_config.eq_preset)
        .unwrap_or(0);
    let _ = player.set_replaygain(app_config.replaygain);
    let _ = player.apply_equalizer(&app_config.eq_bands);
    if let Some(saved_theme) = Theme::load(&config::theme_path()) {
        ui.theme = saved_theme.clone();
        ui.base_theme = saved_theme;
    } else {
        ui.base_theme = ui.theme.clone();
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
    let mut bg_scan_rx: Option<BgScan> = None;
    let mut palette_cache: std::collections::HashMap<PathBuf, ui::art::RgbPalette> =
        std::collections::HashMap::new();
    let mut palette_rx: Option<(PathBuf, std::sync::mpsc::Receiver<Option<ui::art::RgbPalette>>)> =
        None;
    config::cleanup_legacy_caches();
    let mut lyrics_loader = LyricsLoader::new(config::lyrics_cache_dir());

    if !initial_paths.is_empty() {
        pending_resume_seek = load_paths_into_app(
            &initial_paths,
            &mut player,
            &mut library,
            &mut ui,
            &mut active_paths,
            saved_session.as_ref(),
            &mut bg_scan_rx,
        );
    }

    let mut mouse = MouseState::default();
    let mut overlay_last_click: Option<(usize, Instant)> = None;
    let mut dragging_eq_band: Option<usize> = None;
    let mut visualizer = Visualizer::new();
    let mut mpris = MprisHandle::start(build_mpris_snapshot(&player, &library, &ui));

    let mut last_tick = Instant::now();
    let mut last_viz_tick = Instant::now();
    let mut last_lyrics_tick = Instant::now();
    let mut last_active_lyric: Option<usize> = None;
    let mut watch_paths: Vec<PathBuf> = Vec::new();
    let mut last_library_fingerprint: Option<u64> = None;
    let mut last_watch_check = Instant::now();
    let mut watch_rx: Option<std::sync::mpsc::Receiver<u64>> = None;

    let mut quit = false;
    loop {
        if ui.dirty {
            let _ = guard
                .terminal_mut()
                .draw(|frame| ui::render(frame, &mut ui, &player, &library));
            ui.dirty = false;

            if ui.layout.art_rect.width > 0
                && ui.image_protocol != ui::art::ImageProtocol::HalfBlock
            {
                if let (Some(cover), Some((cached_p, png))) =
                    (ui.art_cover_path.as_ref(), ui.native_art_cache.as_ref())
                {
                    if cover == cached_p {
                        let needs_draw = ui
                            .native_art_placed
                            .as_ref()
                            .map(|(p, r)| p != cover || *r != ui.layout.art_rect)
                            .unwrap_or(true);
                        if needs_draw {
                            let _ = ui::art::draw_native_image(
                                &mut std::io::stdout(),
                                ui.image_protocol,
                                png,
                                ui.layout.art_rect,
                            );
                            ui.native_art_placed = Some((cover.clone(), ui.layout.art_rect));
                        }
                    }
                }
            } else if ui.native_art_placed.take().is_some() {
                let _ = ui::art::clear_native_image(&mut std::io::stdout(), ui.image_protocol);
            }
        }

        let mut state_changed = false;

        while let Some(cmd) = mpris.try_recv_command() {
            if handle_mpris_command(
                cmd,
                &mut player,
                &mut library,
                &mut ui,
                &mut mpris,
                &mut active_paths,
            ) {
                save_session(&player, &active_paths, ui.visualizer_fps);
                return Ok(());
            }
            sync_visualizer(&mut visualizer, &ui);
            state_changed = true;
        }

        let viz_active = ui.show_visualizer && ui.screen == Screen::Player;
        let synced_lyrics_visible = player.status() == PlaybackStatus::Playing
            && ui.lyrics.as_ref().is_some_and(|l| l.synced)
            && ((!ui.zen_mode && ui.show_lyrics)
                || (ui.zen_mode && ui.zen_show_lyrics && !ui.zen_menu_open));
        let viz_interval = Duration::from_secs_f64(1.0 / ui.visualizer_fps.clamp(1, 60) as f64);
        let mut poll_timeout = if viz_active && (player.status() == PlaybackStatus::Playing || visualizer.has_motion()) {
            viz_interval.min(Duration::from_millis(50))
        } else {
            Duration::from_millis(50)
        };
        if synced_lyrics_visible {
            poll_timeout = poll_timeout.min(Duration::from_millis(40));
        }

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
                    let action =
                        map_key_event_with_overrides(key, ui.mode, &app_config.keybindings);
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
                        &mut app_config,
                        &mut favorites,
                        &mut sleep_timer,
                        &mut bg_scan_rx,
                    )? {
                        quit = true;
                        break;
                    }
                    sync_visualizer(&mut visualizer, &ui);
                    if ui.chameleon_enabled {
                        request_track_extras(
                            &player,
                            &library,
                            &mut ui,
                            &palette_cache,
                            &mut palette_rx,
                        );
                    }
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
                            | InputMode::TrackInfo
                            | InputMode::Equalizer
                            | InputMode::AudioDevices
                            | InputMode::TagEdit
                            | InputMode::CommandPalette
                            | InputMode::CommandLine
                            | InputMode::ResetConfirm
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
                                        InputMode::ResetConfirm => {
                                            ui.reset_confirm_step = 0;
                                            InputMode::Normal
                                        }
                                        _ => InputMode::Normal,
                                    };
                                    overlay_last_click = None;
                                    dragging_eq_band = None;
                                    ui.dirty = true;
                                } else if ui.mode == InputMode::Equalizer {
                                    if let Some(band) = ui
                                        .layout
                                        .eq_slider_rects
                                        .iter()
                                        .position(|r| r.width > 0 && r.y == row)
                                    {
                                        ui.eq_selected_band = band;
                                        dragging_eq_band = Some(band);
                                        let sr = ui.layout.eq_slider_rects[band];
                                        if col >= sr.x && col < sr.x + sr.width {
                                            apply_eq_band_at_col(
                                                band,
                                                col,
                                                sr,
                                                &mut player,
                                                &mut ui,
                                                &mut app_config,
                                            );
                                        }
                                        ui.dirty = true;
                                    }
                                } else if ui.mode == InputMode::Themes
                                    && ui
                                        .theme_tab_rects
                                        .iter()
                                        .any(|(_, r)| rect_contains(*r, col, row))
                                {
                                    if let Some(&(cat, _)) = ui
                                        .theme_tab_rects
                                        .iter()
                                        .find(|(_, r)| rect_contains(*r, col, row))
                                    {
                                        ui.theme_category = cat;
                                        ui.update_theme_filter();
                                        ui.theme_state
                                            .select((!ui.theme_filtered.is_empty()).then_some(0));
                                        preview_selected_theme(&mut ui);
                                        ui.dirty = true;
                                    }
                                } else if ui.mode == InputMode::Themes
                                    && rect_contains(ui.layout.overlay_list_inner, col, row)
                                {
                                    let idx = ui.theme_state.offset()
                                        + (row - ui.layout.overlay_list_inner.y) as usize;
                                    if idx < ui.theme_filtered.len() {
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
                                                                    &mut bg_scan_rx,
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
                                } else if ui.mode == InputMode::AudioDevices
                                    && rect_contains(ui.layout.overlay_list_inner, col, row)
                                {
                                    let idx = ui.audio_device_state.offset()
                                        + (row - ui.layout.overlay_list_inner.y) as usize;
                                    if idx < ui.audio_devices.len() {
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
                                        ui.audio_device_state.select(Some(idx));
                                        if is_double {
                                            if let Some(dev) = ui.audio_devices.get(idx) {
                                                let name = dev.name.clone();
                                                let desc = dev.description.clone();
                                                if player.set_audio_device(&name).is_ok() {
                                                    ui.current_audio_device = name;
                                                    ui.set_status(format!("output: {desc}"));
                                                }
                                            }
                                            ui.mode = InputMode::Normal;
                                        }
                                        ui.dirty = true;
                                    }
                                } else if ui.mode == InputMode::CommandLine
                                    && rect_contains(ui.layout.overlay_list_inner, col, row)
                                {
                                    let idx = ui.cmd_menu_offset
                                        + (row - ui.layout.overlay_list_inner.y) as usize;
                                    if let Some(sug) = ui.cmd_suggestions.get(idx).cloned() {
                                        ui.cmd_input = sug.command;
                                        ui.cmd_selected = Some(idx);
                                        if handle_action(
                                            Action::CmdSubmit,
                                            &mut player,
                                            &mut library,
                                            &mut ui,
                                            &mut mpris,
                                            &mut visualizer,
                                            &mut active_paths,
                                            &mut pending_resume_seek,
                                            &mut app_config,
                                            &mut favorites,
                                            &mut sleep_timer,
                                            &mut bg_scan_rx,
                                        )? {
                                            quit = true;
                                            break;
                                        }
                                        sync_visualizer(&mut visualizer, &ui);
                                        state_changed = true;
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
                                                &mut active_paths,
                                            );
                                            ui.mode = InputMode::Normal;
                                            sync_visualizer(&mut visualizer, &ui);
                                            state_changed = true;
                                        }
                                        ui.dirty = true;
                                    }
                                }
                            }
                            MouseEventKind::Drag(MouseButton::Left) => {
                                if ui.mode == InputMode::Equalizer {
                                    if let Some(band) = dragging_eq_band {
                                        let sr = ui.layout.eq_slider_rects[band];
                                        apply_eq_band_at_col(
                                            band,
                                            col,
                                            sr,
                                            &mut player,
                                            &mut ui,
                                            &mut app_config,
                                        );
                                    }
                                }
                            }
                            MouseEventKind::Up(MouseButton::Left) => {
                                dragging_eq_band = None;
                            }
                            MouseEventKind::ScrollUp => {
                                if matches!(ui.mode, InputMode::Browse | InputMode::BrowseSearch) {
                                    ui.scroll_browser(-3);
                                    ui.dirty = true;
                                } else if ui.mode == InputMode::CommandLine {
                                    if !ui.cmd_suggestions.is_empty() {
                                        let len = ui.cmd_suggestions.len();
                                        let prev = match ui.cmd_selected {
                                            Some(0) | None => len - 1,
                                            Some(i) => i - 1,
                                        };
                                        ui.cmd_selected = Some(prev);
                                        ui.cmd_input = ui.cmd_suggestions[prev].command.clone();
                                        ui.dirty = true;
                                    }
                                } else if ui.mode == InputMode::CommandPalette {
                                    if !ui.palette_filtered.is_empty() {
                                        let cur = ui.palette_state.selected().unwrap_or(0);
                                        let next = cur.saturating_sub(1);
                                        ui.palette_state.select(Some(next));
                                        ui.dirty = true;
                                    }
                                } else if ui.mode == InputMode::Playlists {
                                    ui.scroll_playlists(-3);
                                    ui.dirty = true;
                                } else if ui.mode == InputMode::Themes {
                                    ui.scroll_themes(-3);
                                    preview_selected_theme(&mut ui);
                                    ui.dirty = true;
                                } else if ui.mode == InputMode::Help {
                                    ui.help_scroll = ui.help_scroll.saturating_sub(3);
                                    ui.dirty = true;
                                } else if ui.mode == InputMode::AudioDevices {
                                    let cur = ui.audio_device_state.selected().unwrap_or(0);
                                    ui.audio_device_state.select(Some(cur.saturating_sub(1)));
                                    ui.dirty = true;
                                } else if ui.mode == InputMode::Equalizer {
                                    let band = ui
                                        .layout
                                        .eq_slider_rects
                                        .iter()
                                        .position(|r| r.width > 0 && r.y == row)
                                        .unwrap_or(ui.eq_selected_band);
                                    ui.eq_selected_band = band;
                                    ui.eq_bands[band] = (ui.eq_bands[band] + 1).clamp(-12, 12);
                                    ui.eq_preset_idx = EQ_PRESETS.len();
                                    app_config.eq_bands = ui.eq_bands;
                                    app_config.eq_preset = "Custom".to_string();
                                    let _ = player.apply_equalizer(&app_config.eq_bands);
                                    let _ = app_config.save(&config::config_path());
                                    ui.dirty = true;
                                }
                            }
                            MouseEventKind::ScrollDown => {
                                if matches!(ui.mode, InputMode::Browse | InputMode::BrowseSearch) {
                                    ui.scroll_browser(3);
                                    ui.dirty = true;
                                } else if ui.mode == InputMode::CommandLine {
                                    if !ui.cmd_suggestions.is_empty() {
                                        let next = match ui.cmd_selected {
                                            Some(i) => (i + 1) % ui.cmd_suggestions.len(),
                                            None => 0,
                                        };
                                        ui.cmd_selected = Some(next);
                                        ui.cmd_input = ui.cmd_suggestions[next].command.clone();
                                        ui.dirty = true;
                                    }
                                } else if ui.mode == InputMode::CommandPalette {
                                    if !ui.palette_filtered.is_empty() {
                                        let cur = ui.palette_state.selected().unwrap_or(0);
                                        let max = ui.palette_filtered.len() - 1;
                                        ui.palette_state.select(Some((cur + 1).min(max)));
                                        ui.dirty = true;
                                    }
                                } else if ui.mode == InputMode::Playlists {
                                    ui.scroll_playlists(3);
                                    ui.dirty = true;
                                } else if ui.mode == InputMode::Themes {
                                    ui.scroll_themes(3);
                                    preview_selected_theme(&mut ui);
                                    ui.dirty = true;
                                } else if ui.mode == InputMode::Help {
                                    ui.help_scroll = ui.help_scroll.saturating_add(3);
                                    ui.dirty = true;
                                } else if ui.mode == InputMode::AudioDevices {
                                    let len = ui.audio_devices.len();
                                    if len > 0 {
                                        let cur = ui.audio_device_state.selected().unwrap_or(0);
                                        ui.audio_device_state.select(Some((cur + 1).min(len - 1)));
                                    }
                                    ui.dirty = true;
                                } else if ui.mode == InputMode::Equalizer {
                                    let band = ui
                                        .layout
                                        .eq_slider_rects
                                        .iter()
                                        .position(|r| r.width > 0 && r.y == row)
                                        .unwrap_or(ui.eq_selected_band);
                                    ui.eq_selected_band = band;
                                    ui.eq_bands[band] = (ui.eq_bands[band] - 1).clamp(-12, 12);
                                    ui.eq_preset_idx = EQ_PRESETS.len();
                                    app_config.eq_bands = ui.eq_bands;
                                    app_config.eq_preset = "Custom".to_string();
                                    let _ = player.apply_equalizer(&app_config.eq_bands);
                                    let _ = app_config.save(&config::config_path());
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
                                            &mut bg_scan_rx,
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
                        && ui.zen_mode
                        && matches!(mouse_event.kind, MouseEventKind::Moved)
                        && ui.zen_menu_open
                        && ui.zen_menu_rects.iter().any(|&r| rect_contains(r, col, row))
                    {
                        if let Some(idx) = ui
                            .zen_menu_rects
                            .iter()
                            .position(|&r| rect_contains(r, col, row))
                        {
                            if ui.zen_menu_selected != idx {
                                ui.zen_menu_selected = idx;
                                ui.dirty = true;
                            }
                        }
                    } else if ui.screen == Screen::Player
                        && ui.mode == InputMode::Normal
                        && ui.zen_mode
                        && matches!(
                            mouse_event.kind,
                            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
                        )
                    {
                        let down = matches!(mouse_event.kind, MouseEventKind::ScrollDown);
                        if ui.zen_menu_open {
                            ui.zen_menu_selected = if down {
                                (ui.zen_menu_selected + 1) % 6
                            } else if ui.zen_menu_selected == 0 {
                                5
                            } else {
                                ui.zen_menu_selected - 1
                            };
                        } else if ui.zen_show_lyrics {
                            ui.lyrics_scroll = if down {
                                ui.lyrics_scroll.saturating_add(3)
                            } else {
                                ui.lyrics_scroll.saturating_sub(3)
                            };
                        }
                        ui.dirty = true;
                    } else if ui.screen == Screen::Player
                        && ui.mode == InputMode::Normal
                        && ui.zen_mode
                        && ui.zen_menu_open
                        && matches!(mouse_event.kind, MouseEventKind::Down(MouseButton::Left))
                        && ui.zen_menu_rects.iter().any(|&r| rect_contains(r, col, row))
                    {
                        if let Some(idx) = ui
                            .zen_menu_rects
                            .iter()
                            .position(|&r| rect_contains(r, col, row))
                        {
                            ui.zen_menu_selected = idx;
                            activate_zen_menu_item(
                                idx,
                                &player,
                                &mut ui,
                                &mut visualizer,
                                &mut app_config,
                            );
                        }
                    } else if ui.screen == Screen::Player
                        && ui.mode == InputMode::Normal
                        && ui.show_lyrics
                        && !ui.zen_mode
                        && matches!(
                            mouse_event.kind,
                            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
                        )
                        && rect_contains(ui.layout.lyrics_pane_rect, col, row)
                    {
                        ui.lyrics_scroll = if matches!(mouse_event.kind, MouseEventKind::ScrollDown)
                        {
                            ui.lyrics_scroll.saturating_add(3)
                        } else {
                            ui.lyrics_scroll.saturating_sub(3)
                        };
                        ui.dirty = true;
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
                        if ui.zen_mode && ui.zen_menu_open {
                            ui.zen_menu_open = false;
                            ui.show_visualizer = true;
                        } else {
                            ui.show_visualizer = !ui.show_visualizer;
                        }
                        sync_visualizer(&mut visualizer, &ui);
                        ui.dirty = true;
                    } else if ui.screen == Screen::Player
                        && ui.mode == InputMode::Normal
                        && matches!(mouse_event.kind, MouseEventKind::Down(MouseButton::Left))
                        && rect_contains(ui.layout.header_queue, col, row)
                    {
                        if ui.zen_mode {
                            ui.zen_mode = false;
                            ui.zen_menu_open = false;
                            ui.show_queue = true;
                        } else {
                            ui.show_queue = !ui.show_queue;
                        }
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
                        let (lib_offset, lib_len) = if ui.is_browsing_categories() {
                            (ui.category_state.offset(), ui.categories.len())
                        } else {
                            (ui.library_state.offset(), ui.filtered_library.len())
                        };
                        let action = mouse.handle_mouse_event(
                            mouse_event,
                            &ui.layout,
                            lib_offset,
                            lib_len,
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
                    ui.native_art_placed = None;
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

        loop {
            match player.poll_event(0.0) {
                Ok(Some(ev)) => match ev {
                    PlayerEvent::FileLoaded => {
                        if let Some(seek_to) = pending_resume_seek.take() {
                            if player.seek_absolute(seek_to).is_ok() {
                                mpris.emit_seeked(seek_to);
                            }
                        }
                        ui.ab_loop = player.ab_loop();
                        notify_and_record_current(&player, &library, &mut ui, &app_config);
                        request_track_extras(
                            &player,
                            &library,
                            &mut ui,
                            &palette_cache,
                            &mut palette_rx,
                        );
                        ui.clear_status();
                        ui.dirty = true;
                        state_changed = true;
                    }
                    PlayerEvent::TrackAdvanced(_) => {
                        if matches!(sleep_timer, SleepTimer::EndOfTrack) {
                            sleep_timer = SleepTimer::Off;
                            ui.sleep_timer_label = None;
                            let _ = player.pause();
                            ui.set_status("sleep timer paused playback");
                        } else {
                            notify_and_record_current(&player, &library, &mut ui, &app_config);
                            request_track_extras(
                                &player,
                                &library,
                                &mut ui,
                                &palette_cache,
                                &mut palette_rx,
                            );
                            ui.clear_status();
                        }
                        ui.ab_loop = player.ab_loop();
                        save_session(&player, &active_paths, ui.visualizer_fps);
                        ui.dirty = true;
                        state_changed = true;
                    }
                    PlayerEvent::QueueEnded => {
                        ui.ab_loop = player.ab_loop();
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
                },
                Ok(None) => break,
                Err(err) => {
                    ui.set_status(format!("player error: {err}"));
                    ui.dirty = true;
                    break;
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

        if ui.just_reset {
            ui.just_reset = false;
            lyrics_loader.reset();
            palette_cache.clear();
            palette_rx = None;
            watch_paths.clear();
            last_library_fingerprint = None;
            watch_rx = None;
        }

        if watch_paths != active_paths {
            watch_paths = active_paths.clone();
            last_library_fingerprint = None;
            watch_rx = None;
            last_watch_check = Instant::now();
        }

        if ui.screen == Screen::Player
            && !active_paths.is_empty()
            && bg_scan_rx.is_none()
            && watch_rx.is_none()
            && (ui.watch_check_now || last_watch_check.elapsed() >= Duration::from_secs(2))
        {
            ui.watch_check_now = false;
            last_watch_check = Instant::now();
            watch_rx = Some(spawn_fingerprint_check(&active_paths));
        }

        if let Some(rx) = watch_rx.take() {
            match rx.try_recv() {
                Ok(fp) => {
                    if last_library_fingerprint.is_none() {
                        last_library_fingerprint = Some(fp);
                    } else if last_library_fingerprint != Some(fp) {
                        last_library_fingerprint = Some(fp);
                        if bg_scan_rx.is_none() && !active_paths.is_empty() {
                            let (cancel, scan_rx) = Library::spawn_background_scan(
                                active_paths.clone(),
                                config::library_cache_path(),
                                config::cover_cache_dir(),
                            );
                            bg_scan_rx = Some(BgScan {
                                started_empty: library.is_empty(),
                                silent: true,
                                cancel,
                                rx: scan_rx,
                            });
                        }
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    watch_rx = Some(rx);
                }
            }
        }

        if ui.lyrics_force_fetch {
            ui.lyrics_force_fetch = false;
            lyrics_loader.clear_dedup();
            maybe_request_online_lyrics(&player, &library, &mut ui, &mut lyrics_loader, true);
        } else if ui.online_lyrics
            && ((!ui.zen_mode && ui.show_lyrics)
                || (ui.zen_mode && ui.zen_show_lyrics && !ui.zen_menu_open))
            && ui.lyrics.is_none()
        {
            maybe_request_online_lyrics(&player, &library, &mut ui, &mut lyrics_loader, false);
        }

        if let Some((path, fetched)) = lyrics_loader.try_recv() {
            if player.queue().current_path() == Some(path.as_path()) {
                ui.lyrics_loading = false;
                if let Some(lyrics) = fetched {
                    ui.lyrics = Some(lyrics);
                    ui.lyrics_scroll = 0;
                }
                ui.dirty = true;
            }
        }

        if let Some((cover_path, rx)) = palette_rx.take() {
            match rx.try_recv() {
                Ok(Some((accent, secondary))) => {
                    palette_cache.insert(cover_path, (accent, secondary));
                    if ui.chameleon_enabled {
                        ui.target_theme = Some(ui.base_theme.with_chameleon(accent, secondary));
                    }
                }
                Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    palette_rx = Some((cover_path, rx));
                }
            }
        }

        if let Some(scan) = bg_scan_rx.take() {
            match scan.rx.try_recv() {
                Ok(Ok(scanned)) => {
                    ui.scanning = false;
                    if scanned.is_empty() {
                        ui.set_status("no audio files found");
                    } else {
                        let old_count = library.tracks().len();
                        let new_count = scanned.len();
                        library = scanned;
                        ui.update_filter(&library);
                        if scan.started_empty {
                            player.queue_mut().clear();
                            for p in library.paths() {
                                player.queue_mut().add(p);
                            }
                            player.queue_mut().select(0);
                            ui.queue_state.select(Some(0));
                            let _ = player.load_and_play_current();
                            ui.set_status(format!("loaded {new_count} tracks"));
                        } else if scan.silent {
                            if new_count != old_count {
                                ui.set_status(format!("library updated · {new_count} tracks"));
                            }
                        } else {
                            ui.set_status(format!("library synced · {new_count} tracks"));
                        }
                        state_changed = true;
                    }
                    ui.dirty = true;
                }
                Ok(Err(err)) => {
                    ui.scanning = false;
                    ui.set_status(format!("scan error: {err}"));
                    ui.dirty = true;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    ui.scanning = false;
                    ui.dirty = true;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    bg_scan_rx = Some(scan);
                }
            }
        }

        if let Some(target) = ui.target_theme.clone() {
            if ui.theme.lerp_toward(&target, 0.22) {
                ui.dirty = true;
            } else {
                ui.target_theme = None;
            }
        }

        if synced_lyrics_visible && last_lyrics_tick.elapsed() >= Duration::from_millis(40) {
            last_lyrics_tick = Instant::now();
            player.refresh_timing();
            let cur = ui
                .lyrics
                .as_ref()
                .and_then(|l| l.active_line_index(player.position()));
            if cur != last_active_lyric {
                last_active_lyric = cur;
                ui.dirty = true;
            }
        } else if !synced_lyrics_visible {
            last_active_lyric = None;
        }

        if last_tick.elapsed() >= Duration::from_millis(250) {
            last_tick = Instant::now();
            if ui.scanning {
                ui.spinner_frame = ui.spinner_frame.wrapping_add(1);
                ui.dirty = true;
            }
            if let SleepTimer::Until(deadline, _) = sleep_timer {
                if Instant::now() >= deadline {
                    sleep_timer = SleepTimer::Off;
                    ui.sleep_timer_label = None;
                    let _ = player.pause();
                    ui.set_status("sleep timer paused playback");
                    ui.dirty = true;
                    state_changed = true;
                } else {
                    let next_label = sleep_timer.label();
                    if ui.sleep_timer_label != next_label {
                        ui.sleep_timer_label = next_label;
                        ui.dirty = true;
                    }
                }
            }
            if player.status() == PlaybackStatus::Playing {
                player.refresh_timing();
                if app_config.crossfade_secs > 0 {
                    let fade = app_config.crossfade_secs as f64;
                    let pos = player.position();
                    let dur = effective_duration(&player, &library);
                    let mult = if pos < 1.5 {
                        (pos / 1.5).clamp(0.05, 1.0)
                    } else if dur > fade && dur - pos < fade {
                        ((dur - pos) / fade).clamp(0.05, 1.0)
                    } else {
                        1.0
                    };
                    player.set_volume_multiplier(mult);
                }
                ui.dirty = true;
                state_changed = true;
            } else {
                player.set_volume_multiplier(1.0);
            }
        }

        if ui.tick_status() {
            ui.dirty = true;
        }

        if state_changed {
            mpris.sync_state(build_mpris_snapshot(&player, &library, &ui));
        }
    }

    if ui.native_art_placed.take().is_some() {
        let _ = ui::art::clear_native_image(&mut std::io::stdout(), ui.image_protocol);
    }
    save_session(&player, &active_paths, ui.visualizer_fps);
    Ok(())
}
