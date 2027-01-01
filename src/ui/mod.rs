//! Minimal, nostalgic ratatui interface with an italic Home screen and rounded panels.

pub mod art;
pub mod terminal;
pub mod theme;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Borders, Clear, List, ListItem, ListState, Padding, Paragraph, Wrap,
};

use crate::config::playlists::PlaylistFile;
use crate::config::settings::{HistoryStore, LyricsProvider};
use crate::input::{Action, ExSuggestion, InputMode, ex_completions};
use crate::library::search::fuzzy_score;
use crate::library::{Library, Lyrics, fuzzy_search_tracks};
use crate::player::{AbLoopState, AudioDevice, EQ_FREQS, EQ_PRESETS, PlaybackStatus, Player, RepeatMode};

/// Action represented by an entry in the Command Palette (`:` / `Ctrl+P`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PaletteAction {
    Run(Action),
    ApplyTheme(usize),
    ApplyEqPreset(usize),
    LoadPlaylist(usize),
}

/// One searchable entry in the Command Palette.
#[derive(Debug, Clone)]
pub struct PaletteItem {
    pub label: String,
    pub hint: String,
    pub kind: PaletteAction,
}

/// Library browse view mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LibraryView {
    #[default]
    All,
    Artists,
    Albums,
    Genres,
    Favorites,
    History,
}

impl LibraryView {
    pub fn from_index(idx: u8) -> Self {
        match idx {
            1 => Self::Artists,
            2 => Self::Albums,
            3 => Self::Genres,
            4 => Self::Favorites,
            5 => Self::History,
            _ => Self::All,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "library",
            Self::Artists => "artists",
            Self::Albums => "albums",
            Self::Genres => "genres",
            Self::Favorites => "favorites",
            Self::History => "history",
        }
    }
}

/// Library sort order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortMode {
    #[default]
    Artist,
    Title,
    Album,
    Duration,
    DateAdded,
    Filename,
}

impl SortMode {
    pub fn cycle(self) -> Self {
        match self {
            Self::Artist => Self::Title,
            Self::Title => Self::Album,
            Self::Album => Self::Duration,
            Self::Duration => Self::DateAdded,
            Self::DateAdded => Self::Filename,
            Self::Filename => Self::Artist,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Artist => "artist",
            Self::Title => "title",
            Self::Album => "album",
            Self::Duration => "time",
            Self::DateAdded => "recent",
            Self::Filename => "file",
        }
    }
}

pub const TAG_FIELD_LABELS: [&str; 5] = ["title", "artist", "album", "genre", "track #"];

pub use terminal::TerminalGuard;
pub use theme::{THEME_SLOTS, Theme, ThemeCategory, format_hex, parse_hex};

// Colors are sourced dynamically from UiState::theme.

const WORDMARK_ANSI: &[&str] = &[
    "[0;97m▐[0;96;46m▄▄▄▄▄▄[0;37m▌  [0;97m▐[0;96;46m▄▄▄▄▄[0;37m▌[0;97m▐[0;96;46m▄▄[0;37m▌ [0;97m▐[0;96;46m▄▄[0;37m▌ [0;97m▐[0;96;46m▄▄▄▄▄[0;37m▌[0;97m▐[0;96;46m▄▄▄▄▄▄[0;37m▌ [0;97m▐[0;96;46m▄▄[0;37m▌ [0;97m▐[0;96;46m▄▄▄▄▄[0;37m▌[0m",
    "[0;97m▐[0;96m██[0;36m▌[0;37m [0;97m▐[0;96m██[0;37m▌[0;97m▐[0;96m██[0;36m▌[0;37m    [0;97m▐[0;96m██[0;37m▌ [0;97m▐[0;96m██[0;37m▌[0;97m▐[0;96m██[0;36m▌[0;37m    [0;97m▐[0;96m██[0;36m▌[0;37m [0;97m▐[0;96m██[0;37m▌[0;97m▐[0;96m██[0;37m▌[0;97m▐[0;96m██[0;36m▌[0;37m    [0m",
    "[0;97m▐[0;96m██████[0;36m▌[0;37m [0;97m▐[0;96m████[0;37m▌  [0;97m▐[0;96m██[0;37m▌ [0;97m▐[0;96m██[0;37m▌[0;97m▐[0;96m████[0;37m▌  [0;97m▐[0;96m██████[0;36m▌[0;37m [0;97m▐[0;96m██[0;36m▌[0;97m▐[0;96m████[0;37m▌  [0m",
    "[0;94m▐[0;97m▀▀[0;34m▌[0;37m [0;94m▐[0;97m▀▀[0;34m▌[0;94m▐[0;97m▀▀[0;34m▌[0;37m     [0;94m▐[0;97m▀▀[0;94;44m▌[0;97m▀▀[0;34m▌[0;37m [0;94m▐[0;97m▀▀[0;34m▌[0;37m    [0;94m▐[0;97m▀▀[0;34m▌[0;37m [0;94m▐[0;97m▀▀[0;34m▌[0;94m▐[0;97m▀▀[0;34m▌[0;94m▐[0;97m▀▀[0;34m▌[0;37m    [0m",
    "[0;96m▐[0;94;44m▄▄[0;36m▌[0;37m [0;96m▐[0;94;44m▄▄[0;36m▌[0;37m [0;96m▐[0;94;44m▄▄▄▄▄[0;36m▌[0;37m [0;34m·[0;96m▐[0;94;44m▄▄▄[0;36m▌[0;37m   [0;96m▐[0;94;44m▄▄▄▄▄[0;36m▌[0;96m▐[0;94;44m▄▄[0;36m▌[0;37m [0;96m▐[0;94;44m▄▄[0;36m▌[0;96m▐[0;94;44m▄▄[0;36m▌[0;37m [0;96m▐[0;94;44m▄▄▄▄▄[0;36m▌[0m",
];

fn parse_ansi_logo_line(raw: &'static str, theme: &Theme) -> Line<'static> {
    let mut spans = Vec::new();
    let mut style = Style::default();
    let mut rest = raw;

    while let Some(open) = rest.find('[') {
        if open > 0 {
            spans.push(Span::styled(&rest[..open], style));
        }
        let after_open = &rest[open + 1..];
        let Some(close) = after_open.find('m') else {
            spans.push(Span::styled(after_open, style));
            rest = "";
            break;
        };
        let codes = &after_open[..close];
        for code in codes.split(';') {
            match code {
                "0" => style = Style::default(),
                "34" => style = style.fg(theme.c_border()),
                "36" => style = style.fg(theme.c_secondary()),
                "37" => style = style.fg(theme.c_ink_soft()),
                "44" => style = style.bg(theme.c_secondary()),
                "46" => style = style.bg(theme.c_accent()),
                "94" => style = style.fg(theme.c_secondary()),
                "96" => style = style.fg(theme.c_accent()),
                "97" => style = style.fg(theme.c_ink_primary()),
                _ => {}
            }
        }
        rest = &after_open[close + 1..];
    }

    if !rest.is_empty() {
        spans.push(Span::styled(rest, style));
    }
    Line::from(spans)
}

/// Active top-level screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Screen {
    #[default]
    Home,
    Player,
}

/// Interactive actions listed on the Home screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HomeItem {
    Resume,
    OpenMusic(PathBuf),
    Browse,
    Playlists,
    Themes,
    Quit,
}

/// Entry kind inside the folders-only browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserEntryKind {
    OpenCurrent,
    Parent,
    SubDir,
}

/// One row inside the built-in folder browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserEntry {
    pub name: String,
    pub path: PathBuf,
    pub kind: BrowserEntryKind,
    pub track_count: Option<usize>,
}

/// Clickable controls inside the now-playing bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlId {
    Prev,
    PlayPause,
    Next,
    Shuffle,
    Repeat,
}

/// Interactive region currently under the mouse pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoverTarget {
    LibraryRow(usize),
    QueueRow(usize),
    Control(ControlId),
    ProgressBar,
    VolumeBar,
}

/// Terminal rects captured during render for accurate mouse hit-testing.
#[derive(Debug, Default, Clone)]
pub struct LayoutRects {
    pub header_home: Rect,
    pub header_viz: Rect,
    pub header_queue: Rect,
    pub header_theme: Rect,
    pub header_help: Rect,
    pub overlay_rect: Rect,
    pub overlay_list_inner: Rect,
    pub overlay_search_bar: Rect,
    pub art_rect: Rect,
    pub eq_slider_rects: [Rect; 5],
    pub library_list_inner: Rect,
    pub queue_list_inner: Rect,
    pub lyrics_pane_rect: Rect,
    pub progress_bar: Rect,
    pub volume_bar: Rect,
    pub btn_prev: Rect,
    pub btn_play_pause: Rect,
    pub btn_next: Rect,
    pub btn_shuffle: Rect,
    pub btn_repeat: Rect,
}

/// Currently focused list pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FocusPane {
    #[default]
    Library,
    Queue,
}

/// UI state decoupled from audio playback.
pub struct UiState {
    pub screen: Screen,
    pub focus: FocusPane,
    pub show_queue: bool,
    pub show_lyrics: bool,
    pub show_visualizer: bool,
    pub visualizer_fps: u32,
    pub viz_bars: Vec<f32>,
    pub mode: InputMode,
    pub library_state: ListState,
    pub queue_state: ListState,
    pub search_query: String,
    pub filtered_library: Vec<usize>,
    pub playlists: Vec<PlaylistFile>,
    pub playlist_state: ListState,
    pub playlist_name_input: String,
    pub active_playlist: Option<String>,
    pub source_label: String,
    pub home_items: Vec<HomeItem>,
    pub home_selected: usize,
    pub home_hovered: Option<usize>,
    pub home_item_rects: Vec<Rect>,
    pub home_resume_label: Option<String>,
    pub browser_dir: PathBuf,
    pub browser_entries: Vec<BrowserEntry>,
    pub browser_query: String,
    pub browser_filtered: Vec<usize>,
    pub browser_state: ListState,
    status_message: Option<(String, Instant)>,
    pub layout: LayoutRects,
    pub hovered: Option<HoverTarget>,
    pub theme: Theme,
    pub theme_before_menu: Option<Theme>,
    pub theme_presets: Vec<Theme>,
    pub theme_category: ThemeCategory,
    pub theme_filtered: Vec<usize>,
    pub theme_tab_rects: Vec<(ThemeCategory, Rect)>,
    pub theme_state: ListState,
    pub theme_slot_state: ListState,
    pub theme_hex_input: String,
    pub library_view: LibraryView,
    pub category_filter: Option<String>,
    pub categories: Vec<(String, usize)>,
    pub category_state: ListState,
    pub sort_mode: SortMode,
    pub favorites: HashSet<PathBuf>,
    pub history: HistoryStore,
    pub ab_loop: AbLoopState,
    pub sleep_timer_label: Option<String>,
    pub muted: bool,
    pub lyrics: Option<Lyrics>,
    pub lyrics_scroll: usize,
    pub online_lyrics: bool,
    pub lyrics_provider: LyricsProvider,
    pub lyrics_loading: bool,
    pub lyrics_force_fetch: bool,
    pub eq_bands: [i8; 5],
    pub eq_preset_idx: usize,
    pub eq_selected_band: usize,
    pub audio_devices: Vec<AudioDevice>,
    pub audio_device_state: ListState,
    pub current_audio_device: String,
    pub tag_edit_path: Option<PathBuf>,
    pub tag_edit_fields: [String; 5],
    pub tag_edit_focus: usize,
    pub info_track_idx: Option<usize>,
    pub art_cache: Option<(PathBuf, u16, u16, Vec<Line<'static>>)>,
    pub image_protocol: art::ImageProtocol,
    pub native_art_cache: Option<(PathBuf, Vec<u8>)>,
    pub native_art_placed: Option<(PathBuf, Rect)>,
    pub art_cover_path: Option<PathBuf>,
    pub zen_mode: bool,
    pub zen_show_lyrics: bool,
    pub zen_menu_open: bool,
    pub zen_menu_selected: usize,
    pub zen_menu_rects: Vec<Rect>,
    pub chameleon_enabled: bool,
    pub base_theme: Theme,
    pub target_theme: Option<Theme>,
    pub scanning: bool,
    pub spinner_frame: usize,
    pub palette_query: String,
    pub palette_items: Vec<PaletteItem>,
    pub palette_filtered: Vec<usize>,
    pub palette_state: ListState,
    pub cmd_input: String,
    pub cmd_history: Vec<String>,
    pub cmd_history_idx: Option<usize>,
    pub cmd_suggestions: Vec<ExSuggestion>,
    pub cmd_selected: Option<usize>,
    pub cmd_menu_offset: usize,
    pub reset_confirm_step: u8,
    pub just_reset: bool,
    pub watch_check_now: bool,
    pub help_scroll: usize,
    pub dragging_queue_index: Option<usize>,
    pub dirty: bool,
}

impl UiState {
    pub fn new(library_len: usize, queue_len: usize) -> Self {
        let mut library_state = ListState::default();
        if library_len > 0 {
            library_state.select(Some(0));
        }
        let mut queue_state = ListState::default();
        if queue_len > 0 {
            queue_state.select(Some(0));
        }
        let browser_dir = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            screen: Screen::Home,
            focus: FocusPane::Library,
            show_queue: false,
            show_lyrics: false,
            show_visualizer: false,
            visualizer_fps: 60,
            viz_bars: Vec::new(),
            mode: InputMode::Normal,
            library_state,
            queue_state,
            search_query: String::new(),
            filtered_library: (0..library_len).collect(),
            playlists: Vec::new(),
            playlist_state: ListState::default(),
            playlist_name_input: String::new(),
            active_playlist: None,
            source_label: String::new(),
            home_items: Vec::new(),
            home_selected: 0,
            home_hovered: None,
            home_item_rects: Vec::new(),
            home_resume_label: None,
            browser_dir,
            browser_entries: Vec::new(),
            browser_query: String::new(),
            browser_filtered: Vec::new(),
            browser_state: ListState::default(),
            status_message: None,
            layout: LayoutRects::default(),
            hovered: None,
            theme: Theme::default(),
            theme_before_menu: None,
            theme_presets: Theme::presets(),
            theme_category: ThemeCategory::All,
            theme_filtered: (0..Theme::presets().len()).collect(),
            theme_tab_rects: Vec::new(),
            theme_state: ListState::default(),
            theme_slot_state: ListState::default(),
            theme_hex_input: String::new(),
            library_view: LibraryView::All,
            category_filter: None,
            categories: Vec::new(),
            category_state: ListState::default(),
            sort_mode: SortMode::Artist,
            favorites: HashSet::new(),
            history: HistoryStore::default(),
            ab_loop: AbLoopState::Off,
            sleep_timer_label: None,
            muted: false,
            lyrics: None,
            lyrics_scroll: 0,
            online_lyrics: false,
            lyrics_provider: LyricsProvider::Auto,
            lyrics_loading: false,
            lyrics_force_fetch: false,
            eq_bands: [0; 5],
            eq_preset_idx: 0,
            eq_selected_band: 0,
            audio_devices: Vec::new(),
            audio_device_state: ListState::default(),
            current_audio_device: "auto".to_string(),
            tag_edit_path: None,
            tag_edit_fields: Default::default(),
            tag_edit_focus: 0,
            info_track_idx: None,
            art_cache: None,
            image_protocol: art::detect_protocol(),
            native_art_cache: None,
            native_art_placed: None,
            art_cover_path: None,
            zen_mode: false,
            zen_show_lyrics: false,
            zen_menu_open: false,
            zen_menu_selected: 0,
            zen_menu_rects: Vec::new(),
            chameleon_enabled: false,
            base_theme: Theme::default(),
            target_theme: None,
            scanning: false,
            spinner_frame: 0,
            palette_query: String::new(),
            palette_items: Vec::new(),
            palette_filtered: Vec::new(),
            palette_state: ListState::default(),
            cmd_input: String::new(),
            cmd_history: Vec::new(),
            cmd_history_idx: None,
            cmd_suggestions: Vec::new(),
            cmd_selected: None,
            cmd_menu_offset: 0,
            reset_confirm_step: 0,
            just_reset: false,
            watch_check_now: false,
            help_scroll: 0,
            dragging_queue_index: None,
            dirty: true,
        }
    }

    pub fn reset_to_defaults(&mut self) {
        let placed = self.native_art_placed.take();
        let proto = self.image_protocol;
        *self = Self::new(0, 0);
        self.native_art_placed = placed;
        self.image_protocol = proto;
    }

    pub fn is_browsing_categories(&self) -> bool {
        matches!(
            self.library_view,
            LibraryView::Artists | LibraryView::Albums | LibraryView::Genres
        ) && self.category_filter.is_none()
            && self.search_query.is_empty()
    }

    pub fn open_command_palette(&mut self) {
        let mut items = vec![
            PaletteItem { label: "Toggle Zen Now-Playing View".into(), hint: "z".into(), kind: PaletteAction::Run(Action::ToggleZen) },
            PaletteItem { label: "Toggle Chameleon Cover-Art Theme".into(), hint: "M".into(), kind: PaletteAction::Run(Action::ToggleChameleon) },
            PaletteItem { label: "Toggle Visualizer".into(), hint: "v".into(), kind: PaletteAction::Run(Action::ToggleVisualizer) },
            PaletteItem { label: "Cycle Visualizer FPS".into(), hint: "V".into(), kind: PaletteAction::Run(Action::CycleVisualizerFps) },
            PaletteItem { label: "Toggle Queue".into(), hint: "Q".into(), kind: PaletteAction::Run(Action::ToggleQueue) },
            PaletteItem { label: "Toggle Lyrics".into(), hint: "L".into(), kind: PaletteAction::Run(Action::ToggleLyrics) },
            PaletteItem { label: "Lyrics with Visualizer".into(), hint: ":lyrics viz".into(), kind: PaletteAction::Run(Action::ToggleLyricsWithVisualizer) },
            PaletteItem { label: "Toggle Online Lyrics".into(), hint: ":lyrics online".into(), kind: PaletteAction::Run(Action::ToggleOnlineLyrics) },
            PaletteItem { label: "Cycle Lyrics Provider".into(), hint: ":lyrics auto".into(), kind: PaletteAction::Run(Action::CycleLyricsProvider) },
            PaletteItem { label: "Track Info & Cover Art".into(), hint: "i".into(), kind: PaletteAction::Run(Action::OpenTrackInfo) },
            PaletteItem { label: "Edit Track Tags".into(), hint: "E".into(), kind: PaletteAction::Run(Action::OpenTagEditor) },
            PaletteItem { label: "Open Equalizer".into(), hint: "e".into(), kind: PaletteAction::Run(Action::OpenEqualizer) },
            PaletteItem { label: "Switch Audio Output Device".into(), hint: "D".into(), kind: PaletteAction::Run(Action::OpenAudioDevices) },
            PaletteItem { label: "Toggle Mute".into(), hint: "m".into(), kind: PaletteAction::Run(Action::ToggleMute) },
            PaletteItem { label: "Toggle Shuffle".into(), hint: "s".into(), kind: PaletteAction::Run(Action::ToggleShuffle) },
            PaletteItem { label: "Cycle Repeat Mode".into(), hint: "r".into(), kind: PaletteAction::Run(Action::CycleRepeat) },
            PaletteItem { label: "Cycle A–B Loop".into(), hint: "b".into(), kind: PaletteAction::Run(Action::CycleAbLoop) },
            PaletteItem { label: "Cycle Sleep Timer".into(), hint: "T".into(), kind: PaletteAction::Run(Action::CycleSleepTimer) },
            PaletteItem { label: "Cycle Crossfade".into(), hint: "F".into(), kind: PaletteAction::Run(Action::CycleCrossfade) },
            PaletteItem { label: "Cycle ReplayGain".into(), hint: "y".into(), kind: PaletteAction::Run(Action::CycleReplayGain) },
            PaletteItem { label: "Toggle Desktop Notifications".into(), hint: "N".into(), kind: PaletteAction::Run(Action::ToggleNotifications) },
            PaletteItem { label: "Cycle Sort Order".into(), hint: "S".into(), kind: PaletteAction::Run(Action::CycleSort) },
            PaletteItem { label: "Rescan Library".into(), hint: "R".into(), kind: PaletteAction::Run(Action::RescanLibrary) },
            PaletteItem { label: "Toggle Favorite".into(), hint: "f".into(), kind: PaletteAction::Run(Action::ToggleFavorite) },
            PaletteItem { label: "Clear Queue".into(), hint: "C".into(), kind: PaletteAction::Run(Action::ClearQueue) },
            PaletteItem { label: "View: All Tracks".into(), hint: "1".into(), kind: PaletteAction::Run(Action::SetLibraryView(0)) },
            PaletteItem { label: "View: Artists".into(), hint: "2".into(), kind: PaletteAction::Run(Action::SetLibraryView(1)) },
            PaletteItem { label: "View: Albums".into(), hint: "3".into(), kind: PaletteAction::Run(Action::SetLibraryView(2)) },
            PaletteItem { label: "View: Genres".into(), hint: "4".into(), kind: PaletteAction::Run(Action::SetLibraryView(3)) },
            PaletteItem { label: "View: Favorites".into(), hint: "5".into(), kind: PaletteAction::Run(Action::SetLibraryView(4)) },
            PaletteItem { label: "View: Play History".into(), hint: "6".into(), kind: PaletteAction::Run(Action::SetLibraryView(5)) },
            PaletteItem { label: "Browse Folder".into(), hint: "o".into(), kind: PaletteAction::Run(Action::OpenBrowser) },
            PaletteItem { label: "Open Playlists".into(), hint: "P".into(), kind: PaletteAction::Run(Action::OpenPlaylists) },
            PaletteItem { label: "Open Themes".into(), hint: "t".into(), kind: PaletteAction::Run(Action::OpenThemes) },
            PaletteItem { label: "Reset Player & Delete All Cache/Data".into(), hint: ":reset".into(), kind: PaletteAction::Run(Action::OpenResetConfirm) },
            PaletteItem { label: "Go Home".into(), hint: "H".into(), kind: PaletteAction::Run(Action::GoHome) },
            PaletteItem { label: "Help / Keybindings".into(), hint: "?".into(), kind: PaletteAction::Run(Action::ToggleHelp) },
            PaletteItem { label: "Quit Reverie".into(), hint: "q".into(), kind: PaletteAction::Run(Action::Quit) },
        ];
        for (i, preset) in self.theme_presets.iter().enumerate() {
            items.push(PaletteItem {
                label: format!("Theme: {}", preset.name),
                hint: "theme".into(),
                kind: PaletteAction::ApplyTheme(i),
            });
        }
        for (i, (name, _)) in EQ_PRESETS.iter().enumerate() {
            items.push(PaletteItem {
                label: format!("EQ: {name}"),
                hint: "eq".into(),
                kind: PaletteAction::ApplyEqPreset(i),
            });
        }
        for (i, pl) in self.playlists.iter().enumerate() {
            items.push(PaletteItem {
                label: format!("Playlist: {}", pl.name),
                hint: format!("{} tracks", pl.tracks.len()),
                kind: PaletteAction::LoadPlaylist(i),
            });
        }
        self.palette_items = items;
        self.palette_query.clear();
        self.update_palette_filter();
        self.mode = InputMode::CommandPalette;
        self.dirty = true;
    }

    pub fn update_palette_filter(&mut self) {
        let q = self.palette_query.trim();
        if q.is_empty() {
            self.palette_filtered = (0..self.palette_items.len()).collect();
        } else {
            let mut scored: Vec<(usize, i64)> = self
                .palette_items
                .iter()
                .enumerate()
                .filter_map(|(i, item)| {
                    fuzzy_score(q, &item.label)
                        .or_else(|| fuzzy_score(q, &item.hint))
                        .map(|s| (i, s))
                })
                .collect();
            scored.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            self.palette_filtered = scored.into_iter().map(|(i, _)| i).collect();
        }
        clamp_list_state(&mut self.palette_state, self.palette_filtered.len());
    }

    pub fn selected_palette_action(&self) -> Option<PaletteAction> {
        let row = self.palette_state.selected()?;
        let &idx = self.palette_filtered.get(row)?;
        self.palette_items.get(idx).map(|item| item.kind)
    }

    pub fn open_command_line(&mut self) {
        self.cmd_input.clear();
        self.cmd_history_idx = None;
        self.cmd_selected = None;
        self.update_cmd_suggestions();
        self.mode = InputMode::CommandLine;
        self.dirty = true;
    }

    pub fn update_cmd_suggestions(&mut self) {
        let theme_names: Vec<&str> = self.theme_presets.iter().map(|t| t.name.as_str()).collect();
        let eq_names: Vec<&str> = EQ_PRESETS.iter().map(|(n, _)| *n).collect();
        let pl_names: Vec<&str> = self.playlists.iter().map(|p| p.name.as_str()).collect();
        self.cmd_suggestions = ex_completions(&self.cmd_input, &theme_names, &eq_names, &pl_names);
        if self
            .cmd_selected
            .map(|i| i >= self.cmd_suggestions.len())
            .unwrap_or(false)
        {
            self.cmd_selected = None;
        }
    }

    pub fn set_status(&mut self, msg: impl Into<String>) {
        self.status_message = Some((msg.into(), Instant::now()));
        self.dirty = true;
    }

    pub fn clear_status(&mut self) {
        if self.status_message.take().is_some() {
            self.dirty = true;
        }
    }

    pub fn status_display(&self) -> Option<(&str, Color)> {
        let (msg, since) = self.status_message.as_ref()?;
        let elapsed = since.elapsed().as_secs_f32();
        const HOLD_SECS: f32 = 5.0;
        const FADE_SECS: f32 = 1.2;
        if elapsed < HOLD_SECS {
            return Some((msg.as_str(), self.theme.c_accent()));
        }
        let fade_t = (elapsed - HOLD_SECS) / FADE_SECS;
        if fade_t >= 1.0 {
            return None;
        }
        let inv = 1.0 - fade_t;
        let (ar, ag, ab) = self.theme.accent;
        let (br, bg, bb) = self.theme.selected_bg;
        let r = (ar as f32 * inv + br as f32 * fade_t) as u8;
        let g = (ag as f32 * inv + bg as f32 * fade_t) as u8;
        let b = (ab as f32 * inv + bb as f32 * fade_t) as u8;
        Some((msg.as_str(), Color::Rgb(r, g, b)))
    }

    pub fn tick_status(&mut self) -> bool {
        let Some((_, since)) = &self.status_message else {
            return false;
        };
        let elapsed = since.elapsed();
        if elapsed >= Duration::from_millis(6200) {
            self.status_message = None;
            return true;
        }
        elapsed >= Duration::from_secs(5)
    }

    pub fn update_filter(&mut self, library: &Library) {
        let tracks = library.tracks();

        // Build category buckets when in Artists / Albums / Genres view.
        if matches!(
            self.library_view,
            LibraryView::Artists | LibraryView::Albums | LibraryView::Genres
        ) {
            let mut counts: HashMap<String, usize> = HashMap::new();
            for t in tracks {
                let key = match self.library_view {
                    LibraryView::Artists => t.artist.as_deref().unwrap_or("Unknown Artist"),
                    LibraryView::Albums => t.album.as_deref().unwrap_or("Unknown Album"),
                    LibraryView::Genres => t.genre.as_deref().unwrap_or("Unknown Genre"),
                    _ => "",
                };
                *counts.entry(key.to_string()).or_insert(0) += 1;
            }
            let mut cats: Vec<(String, usize)> = counts.into_iter().collect();
            cats.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
            self.categories = cats;
            clamp_list_state(&mut self.category_state, self.categories.len());
        } else {
            self.categories.clear();
        }

        let mut indices = fuzzy_search_tracks(&self.search_query, tracks);

        match self.library_view {
            LibraryView::Favorites => {
                indices.retain(|&idx| {
                    tracks
                        .get(idx)
                        .map(|t| self.favorites.contains(&t.path))
                        .unwrap_or(false)
                });
            }
            LibraryView::History => {
                indices.retain(|&idx| {
                    tracks
                        .get(idx)
                        .map(|t| self.history.play_count(&t.path) > 0)
                        .unwrap_or(false)
                });
                indices.sort_by(|&a, &b| {
                    let ta = self.history.last_played_secs(&tracks[a].path);
                    let tb = self.history.last_played_secs(&tracks[b].path);
                    tb.cmp(&ta)
                });
            }
            LibraryView::Artists | LibraryView::Albums | LibraryView::Genres => {
                if let Some(filter) = &self.category_filter {
                    indices.retain(|&idx| {
                        let Some(t) = tracks.get(idx) else {
                            return false;
                        };
                        let val = match self.library_view {
                            LibraryView::Artists => t.artist.as_deref().unwrap_or("Unknown Artist"),
                            LibraryView::Albums => t.album.as_deref().unwrap_or("Unknown Album"),
                            LibraryView::Genres => t.genre.as_deref().unwrap_or("Unknown Genre"),
                            _ => "",
                        };
                        val == filter
                    });
                }
            }
            LibraryView::All => {}
        }

        if self.search_query.is_empty() && self.library_view != LibraryView::History {
            match self.sort_mode {
                SortMode::Artist => {} // already sorted by library scanner
                SortMode::Title => indices.sort_by(|&a, &b| {
                    tracks[a]
                        .title
                        .to_lowercase()
                        .cmp(&tracks[b].title.to_lowercase())
                }),
                SortMode::Album => indices.sort_by(|&a, &b| {
                    let aa = tracks[a].album.as_deref().unwrap_or("").to_lowercase();
                    let ab = tracks[b].album.as_deref().unwrap_or("").to_lowercase();
                    aa.cmp(&ab).then_with(|| tracks[a].track_number.cmp(&tracks[b].track_number))
                }),
                SortMode::Duration => indices.sort_by(|&a, &b| {
                    tracks[b].duration_ms.cmp(&tracks[a].duration_ms)
                }),
                SortMode::DateAdded => indices.sort_by(|&a, &b| {
                    tracks[b].mtime_secs.cmp(&tracks[a].mtime_secs)
                }),
                SortMode::Filename => indices.sort_by(|&a, &b| {
                    let fa = tracks[a].path.file_name().unwrap_or_default();
                    let fb = tracks[b].path.file_name().unwrap_or_default();
                    fa.cmp(fb)
                }),
            }
        }

        self.filtered_library = indices;
        clamp_list_state(&mut self.library_state, self.filtered_library.len());
    }

    pub fn move_playlist_selection(&mut self, delta: isize) {
        move_list_state(&mut self.playlist_state, self.playlists.len(), delta);
    }

    pub fn clamp_playlist_selection(&mut self) {
        clamp_list_state(&mut self.playlist_state, self.playlists.len());
    }

    pub fn move_home_selection(&mut self, delta: isize) {
        if self.home_items.is_empty() {
            self.home_selected = 0;
            return;
        }
        let next = (self.home_selected as isize + delta)
            .clamp(0, (self.home_items.len() - 1) as isize) as usize;
        self.home_selected = next;
    }

    pub fn load_browser_dir(&mut self, dir: PathBuf) {
        let mut dirs = Vec::new();

        if let Ok(read_dir) = fs::read_dir(&dir) {
            for entry in read_dir.flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') {
                    continue;
                }
                if path.is_dir() {
                    let count = fs::read_dir(&path)
                        .ok()
                        .map(|rd| {
                            rd.flatten()
                                .filter(|e| {
                                    let ep = e.path();
                                    ep.is_file() && crate::library::is_audio_file(&ep)
                                })
                                .count()
                        })
                        .filter(|&c| c > 0);
                    dirs.push(BrowserEntry {
                        name,
                        path,
                        kind: BrowserEntryKind::SubDir,
                        track_count: count,
                    });
                }
            }
        }

        dirs.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));

        let mut entries = Vec::with_capacity(dirs.len() + 2);
        entries.push(BrowserEntry {
            name: "open this folder".to_string(),
            path: dir.clone(),
            kind: BrowserEntryKind::OpenCurrent,
            track_count: None,
        });
        if let Some(parent) = dir.parent() {
            entries.push(BrowserEntry {
                name: "..".to_string(),
                path: parent.to_path_buf(),
                kind: BrowserEntryKind::Parent,
                track_count: None,
            });
        }
        entries.extend(dirs);

        self.browser_dir = dir;
        self.browser_entries = entries;
        self.browser_query.clear();
        self.update_browser_filter();
    }

    pub fn update_browser_filter(&mut self) {
        let q = self.browser_query.trim();
        if q.is_empty() {
            self.browser_filtered = (0..self.browser_entries.len()).collect();
        } else {
            let mut scored: Vec<(usize, i64)> = self
                .browser_entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.kind == BrowserEntryKind::SubDir)
                .filter_map(|(idx, entry)| fuzzy_score(q, &entry.name).map(|s| (idx, s)))
                .collect();
            scored.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            self.browser_filtered = scored.into_iter().map(|(idx, _)| idx).collect();
        }
        clamp_list_state(&mut self.browser_state, self.browser_filtered.len());
    }

    pub fn selected_browser_entry(&self) -> Option<&BrowserEntry> {
        let pos = self.browser_state.selected()?;
        let &entry_idx = self.browser_filtered.get(pos)?;
        self.browser_entries.get(entry_idx)
    }

    pub fn move_browser_selection(&mut self, delta: isize) {
        move_list_state(&mut self.browser_state, self.browser_filtered.len(), delta);
    }

    pub fn selected_library_track_index(&self) -> Option<usize> {
        let pos = self.library_state.selected()?;
        self.filtered_library.get(pos).copied()
    }

    pub fn selected_queue_index(&self) -> Option<usize> {
        self.queue_state.selected()
    }

    pub fn move_selection(&mut self, delta: isize, queue_len: usize) {
        match self.focus {
            FocusPane::Library => {
                move_list_state(&mut self.library_state, self.filtered_library.len(), delta);
            }
            FocusPane::Queue => {
                move_list_state(&mut self.queue_state, queue_len, delta);
            }
        }
    }

    pub fn scroll_library(&mut self, delta: isize) {
        let len = self.filtered_library.len();
        let height = self.layout.library_list_inner.height as usize;
        scroll_list_offset(&mut self.library_state, len, height, delta);
    }

    pub fn scroll_queue(&mut self, queue_len: usize, delta: isize) {
        let height = self.layout.queue_list_inner.height as usize;
        scroll_list_offset(&mut self.queue_state, queue_len, height, delta);
    }

    pub fn scroll_browser(&mut self, delta: isize) {
        let len = self.browser_filtered.len();
        let height = self.layout.overlay_list_inner.height as usize;
        scroll_list_offset(&mut self.browser_state, len, height, delta);
    }

    pub fn update_theme_filter(&mut self) {
        self.theme_filtered = self
            .theme_presets
            .iter()
            .enumerate()
            .filter(|(_, preset)| {
                self.theme_category == ThemeCategory::All
                    || Theme::category_of(&preset.name) == self.theme_category
            })
            .map(|(idx, _)| idx)
            .collect();
        clamp_list_state(&mut self.theme_state, self.theme_filtered.len());
    }

    pub fn move_theme_selection(&mut self, delta: isize) {
        move_list_state(&mut self.theme_state, self.theme_filtered.len(), delta);
    }

    pub fn move_theme_slot_selection(&mut self, delta: isize) {
        move_list_state(&mut self.theme_slot_state, THEME_SLOTS.len(), delta);
    }

    pub fn scroll_themes(&mut self, delta: isize) {
        let len = self.theme_filtered.len();
        let height = self.layout.overlay_list_inner.height as usize;
        scroll_list_offset(&mut self.theme_state, len, height, delta);
    }

    pub fn scroll_playlists(&mut self, delta: isize) {
        let len = self.playlists.len();
        let height = self.layout.overlay_list_inner.height as usize;
        scroll_list_offset(&mut self.playlist_state, len, height, delta);
    }

    pub fn jump_selection(&mut self, top: bool, queue_len: usize) {
        match self.focus {
            FocusPane::Library => {
                let len = self.filtered_library.len();
                self.library_state.select(if len == 0 {
                    None
                } else if top {
                    Some(0)
                } else {
                    Some(len - 1)
                });
            }
            FocusPane::Queue => {
                self.queue_state.select(if queue_len == 0 {
                    None
                } else if top {
                    Some(0)
                } else {
                    Some(queue_len - 1)
                });
            }
        }
    }

    pub fn clamp_selections(&mut self, queue_len: usize) {
        clamp_list_state(&mut self.library_state, self.filtered_library.len());
        clamp_list_state(&mut self.queue_state, queue_len);
    }
}

fn clamp_list_state(state: &mut ListState, len: usize) {
    if len == 0 {
        state.select(None);
    } else if let Some(sel) = state.selected() {
        if sel >= len {
            state.select(Some(len - 1));
        }
    } else {
        state.select(Some(0));
    }
}

fn move_list_state(state: &mut ListState, len: usize, delta: isize) {
    if len == 0 {
        state.select(None);
        return;
    }
    let current = state.selected().unwrap_or(0) as isize;
    let next = current.saturating_add(delta).clamp(0, (len - 1) as isize) as usize;
    state.select(Some(next));
}

fn scroll_list_offset(state: &mut ListState, len: usize, view_height: usize, delta: isize) {
    if len == 0 || view_height == 0 {
        return;
    }
    let max_offset = len.saturating_sub(view_height);
    let next = (state.offset() as isize + delta).clamp(0, max_offset as isize) as usize;
    *state.offset_mut() = next;
    // Keep selection inside the visible viewport so Ratatui's List does not snap offset back.
    let visible_end = (next + view_height - 1).min(len - 1);
    match state.selected() {
        Some(sel) if sel < next => state.select(Some(next)),
        Some(sel) if sel > visible_end => state.select(Some(visible_end)),
        None => state.select(Some(next)),
        _ => {}
    }
}

pub fn format_time(secs: f64) -> String {
    let total = secs.max(0.0) as u64;
    let m = total / 60;
    let s = total % 60;
    format!("{m:02}:{s:02}")
}

fn display_width(text: &str) -> usize {
    Span::raw(text).width()
}

fn truncate_display_width(text: &str, max_width: usize) -> String {
    if max_width == 0 {
        return String::new();
    }
    if display_width(text) <= max_width {
        return text.to_string();
    }
    if max_width == 1 {
        return "…".to_string();
    }
    let mut out = String::new();
    let mut used = 0;
    let limit = max_width - 1;
    for ch in text.chars() {
        let mut buf = [0u8; 4];
        let cw = display_width(ch.encode_utf8(&mut buf));
        if used + cw > limit {
            break;
        }
        out.push(ch);
        used += cw;
    }
    out.push('…');
    out
}

fn pad_to_display_width(text: &str, width: usize) -> String {
    let out = truncate_display_width(text, width);
    let pad = width.saturating_sub(display_width(&out));
    if pad > 0 {
        format!("{out}{}", " ".repeat(pad))
    } else {
        out
    }
}

fn track_parts_for_path<'a>(library: &'a Library, path: &'a Path) -> (String, Option<String>) {
    if let Some(track) = library.get_by_path(path) {
        return (track.title.clone(), track.artist.clone());
    }
    let name = path
        .file_stem()
        .or_else(|| path.file_name())
        .and_then(|n| n.to_str())
        .unwrap_or("unknown")
        .to_string();
    (name, None)
}

fn pane_border_style(focused: bool, theme: &Theme) -> Style {
    if focused {
        Style::default().fg(theme.c_accent())
    } else {
        Style::default().fg(theme.c_border())
    }
}

fn padded_inner_rect(rect: Rect) -> Rect {
    Rect::new(
        rect.x.saturating_add(2),
        rect.y.saturating_add(1),
        rect.width.saturating_sub(4),
        rect.height.saturating_sub(2),
    )
}

/// Renders either the aesthetic Home screen or the Player screen plus any active overlay.
pub fn render(frame: &mut Frame, state: &mut UiState, player: &Player, library: &Library) {
    let area = frame.area();
    state.layout.overlay_rect = Rect::default();
    state.layout.overlay_list_inner = Rect::default();
    state.layout.overlay_search_bar = Rect::default();
    state.layout.art_rect = Rect::default();
    state.layout.eq_slider_rects = [Rect::default(); 5];
    state.art_cover_path = None;

    match state.screen {
        Screen::Home => render_home_screen(frame, area, state),
        Screen::Player => render_player_screen(frame, area, state, player, library),
    }

    match state.mode {
        InputMode::Help => render_help_overlay(frame, area, state),
        InputMode::Playlists | InputMode::PlaylistCreate => {
            render_playlists_overlay(frame, area, state)
        }
        InputMode::Browse | InputMode::BrowseSearch => render_browser_overlay(frame, area, state),
        InputMode::Themes | InputMode::ThemeCustom | InputMode::ThemeHexEdit => {
            render_themes_overlay(frame, area, state)
        }
        InputMode::TrackInfo => render_track_info_overlay(frame, area, state, library),
        InputMode::Equalizer => render_equalizer_overlay(frame, area, state),
        InputMode::AudioDevices => render_audio_devices_overlay(frame, area, state),
        InputMode::TagEdit => render_tag_editor_overlay(frame, area, state),
        InputMode::CommandPalette => render_command_palette_overlay(frame, area, state),
        InputMode::CommandLine => render_command_line_bar(frame, area, state),
        InputMode::ResetConfirm => render_reset_confirm_overlay(frame, area, state),
        _ => {}
    }
}

fn render_home_screen(frame: &mut Frame, area: Rect, state: &mut UiState) {
    state.home_item_rects.clear();
    state.layout = LayoutRects::default();

    let use_big_wordmark = area.width >= 58 && area.height >= 17;
    let logo_h = if use_big_wordmark {
        WORDMARK_ANSI.len() as u16
    } else {
        1
    };
    let menu_items_h = state.home_items.len() as u16;
    let menu_box_h = menu_items_h.saturating_add(4).max(5);
    let total_h = logo_h + 1 + 1 + 1 + 1 + 1 + menu_box_h + 2;
    let top_pad = area.height.saturating_sub(total_h) / 2;

    let mut y = area.y + top_pad;

    if use_big_wordmark {
        let logo_rect = Rect::new(area.x, y, area.width, logo_h);
        let lines: Vec<Line> = WORDMARK_ANSI
            .iter()
            .map(|&row| parse_ansi_logo_line(row, &state.theme))
            .collect();
        frame.render_widget(Paragraph::new(lines).alignment(Alignment::Center), logo_rect);
        y += logo_h + 1;
    } else if y < area.y + area.height {
        let logo_rect = Rect::new(area.x, y, area.width, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(
                "reverie",
                Style::default()
                    .fg(state.theme.c_accent())
                    .add_modifier(Modifier::ITALIC | Modifier::BOLD),
            ))
            .alignment(Alignment::Center),
            logo_rect,
        );
        y += 2;
    }

    if y < area.y + area.height {
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(
                    "·  ",
                    Style::default().fg(state.theme.c_border()),
                ),
                Span::styled(
                    "music for the terminal",
                    Style::default()
                        .fg(state.theme.c_secondary())
                        .add_modifier(Modifier::ITALIC),
                ),
                Span::styled(
                    "  ·",
                    Style::default().fg(state.theme.c_border()),
                ),
            ]))
            .alignment(Alignment::Center),
            Rect::new(area.x, y, area.width, 1),
        );
        y += 2;
    }

    if y < area.y + area.height {
        let half = 12usize.min(area.width.saturating_sub(10) as usize / 2);
        let dash = "─".repeat(half);
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(dash.clone(), Style::default().fg(state.theme.c_border())),
                Span::styled("  ◦  ", Style::default().fg(state.theme.c_accent())),
                Span::styled(dash, Style::default().fg(state.theme.c_border())),
            ]))
            .alignment(Alignment::Center),
            Rect::new(area.x, y, area.width, 1),
        );
        y += 2;
    }

    let card_w = 52u16.min(area.width.saturating_sub(4));
    let card_x = area.x + (area.width.saturating_sub(card_w)) / 2;
    let remaining_h = (area.y + area.height).saturating_sub(y);
    if remaining_h >= 5 && card_w >= 14 {
        let card_h = menu_box_h.min(remaining_h);
        let card_rect = Rect::new(card_x, y, card_w, card_h);
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(state.theme.c_border()))
            .padding(Padding::new(1, 1, 1, 1));
        let inner = block.inner(card_rect);
        frame.render_widget(block, card_rect);

        let inner_w = inner.width as usize;
        for (i, item) in state.home_items.iter().enumerate() {
            if i as u16 >= inner.height {
                break;
            }
            let row_rect = Rect::new(inner.x, inner.y + i as u16, inner.width, 1);
            state.home_item_rects.push(row_rect);

            let selected = i == state.home_selected;
            let hovered = state.home_hovered == Some(i);

            let (icon, label, hint, is_themes) = match item {
                HomeItem::Resume => (
                    "▶",
                    "resume session".to_string(),
                    state.home_resume_label.clone().unwrap_or_default(),
                    false,
                ),
                HomeItem::OpenMusic(path) => (
                    "♪",
                    "open music".to_string(),
                    path.file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("Music")
                        .to_string(),
                    false,
                ),
                HomeItem::Browse => ("▸", "browse folder".to_string(), "o".to_string(), false),
                HomeItem::Playlists => {
                    let count = state.playlists.len();
                    (
                        "≡",
                        "playlists".to_string(),
                        if count == 0 {
                            "empty".to_string()
                        } else {
                            format!("{count}")
                        },
                        false,
                    )
                }
                HomeItem::Themes => ("◈", "themes".to_string(), state.theme.name.clone(), true),
                HomeItem::Quit => ("×", "quit".to_string(), "q".to_string(), false),
            };

            let bar = if selected { "▎ " } else { "  " };
            let icon_part = format!("{icon}  ");
            let dots_w = if is_themes { 4usize } else { 0usize }; // "••• "
            let left_w = display_width(bar) + display_width(&icon_part) + display_width(&label);
            let hint_budget = inner_w.saturating_sub(left_w + dots_w + 3);
            let hint_trimmed = truncate_display_width(&hint, hint_budget);
            let gap = inner_w
                .saturating_sub(left_w)
                .saturating_sub(dots_w)
                .saturating_sub(display_width(&hint_trimmed))
                .saturating_sub(1);

            let bg = if selected {
                state.theme.c_selected_bg()
            } else if hovered {
                state.theme.c_hover_bg()
            } else {
                Color::Reset
            };
            let label_style = if selected {
                Style::default()
                    .fg(state.theme.c_ink_primary())
                    .bg(bg)
                    .add_modifier(Modifier::ITALIC | Modifier::BOLD)
            } else {
                Style::default()
                    .fg(state.theme.c_ink_soft())
                    .bg(bg)
                    .add_modifier(Modifier::ITALIC)
            };
            let icon_color = if selected {
                state.theme.c_accent()
            } else {
                state.theme.c_ink_muted()
            };

            let mut spans = vec![
                Span::styled(bar, Style::default().fg(state.theme.c_accent()).bg(bg)),
                Span::styled(icon_part, Style::default().fg(icon_color).bg(bg)),
                Span::styled(label, label_style),
                Span::styled(" ".repeat(gap), Style::default().bg(bg)),
            ];
            if is_themes {
                spans.push(Span::styled("•", Style::default().fg(state.theme.c_accent()).bg(bg)));
                spans.push(Span::styled("•", Style::default().fg(state.theme.c_secondary()).bg(bg)));
                spans.push(Span::styled("•", Style::default().fg(state.theme.c_tertiary()).bg(bg)));
                spans.push(Span::styled(" ", Style::default().bg(bg)));
            }
            spans.push(Span::styled(
                hint_trimmed,
                Style::default()
                    .fg(state.theme.c_ink_muted())
                    .bg(bg)
                    .add_modifier(Modifier::ITALIC),
            ));
            spans.push(Span::styled(" ", Style::default().bg(bg)));

            frame.render_widget(Paragraph::new(Line::from(spans)), row_rect);
        }

        y += card_h + 1;
    }

    if let Some((msg, color)) = state.status_display() {
        if y < area.y + area.height {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    msg,
                    Style::default().fg(color).add_modifier(Modifier::ITALIC),
                ))
                .alignment(Alignment::Center),
                Rect::new(area.x, y, area.width, 1),
            );
        }
    }
}

fn render_player_screen(
    frame: &mut Frame,
    area: Rect,
    state: &mut UiState,
    player: &Player,
    library: &Library,
) {
    if state.zen_mode {
        render_zen_screen(frame, area, state, player, library);
        return;
    }

    let show_viz = state.show_visualizer && area.height >= 14;
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints(if show_viz {
            vec![
                Constraint::Length(1),
                Constraint::Min(5),
                Constraint::Length(6),
                Constraint::Length(4),
            ]
        } else {
            vec![
                Constraint::Length(1),
                Constraint::Min(5),
                Constraint::Length(4),
            ]
        })
        .split(area);

    render_header_bar(frame, vertical[0], state);

    let body_area = if state.show_lyrics && area.width >= 68 {
        let lyrics_w = compute_lyrics_pane_width(state, area.width);
        let split = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Length(lyrics_w), Constraint::Min(30)])
            .split(vertical[1]);
        render_lyrics_pane(frame, split[0], state, player);
        split[1]
    } else {
        state.layout.lyrics_pane_rect = Rect::default();
        vertical[1]
    };

    if state.show_queue {
        let panes = if body_area.width >= 76 {
            Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Percentage(58), Constraint::Percentage(42)])
                .split(body_area)
        } else {
            Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
                .split(body_area)
        };
        render_library_pane(frame, panes[0], state, player, library);
        render_queue_pane(frame, panes[1], state, player, library);
    } else {
        state.layout.queue_list_inner = Rect::default();
        render_library_pane(frame, body_area, state, player, library);
    }

    if show_viz {
        render_visualizer_pane(frame, vertical[2], state);
        render_now_playing_bar(frame, vertical[3], state, player, library);
    } else {
        render_now_playing_bar(frame, vertical[2], state, player, library);
    }
}

fn render_zen_cover_art(
    frame: &mut Frame,
    state: &mut UiState,
    cover_path: &Path,
    art_rect: Rect,
) {
    // Only expose native Kitty/iTerm2 placement when no overlay is open.
    if state.mode == InputMode::Normal {
        state.layout.art_rect = art_rect;
        state.art_cover_path = Some(cover_path.to_path_buf());
    }
    if state.image_protocol == art::ImageProtocol::HalfBlock {
        let cache_hit = state
            .art_cache
            .as_ref()
            .map(|(p, c, r, _)| p.as_path() == cover_path && *c == art_rect.width && *r == art_rect.height)
            .unwrap_or(false);
        if !cache_hit {
            if let Some(lines) = art::render_cover_art_lines(cover_path, art_rect.width, art_rect.height) {
                state.art_cache = Some((cover_path.to_path_buf(), art_rect.width, art_rect.height, lines));
            }
        }
        if let Some((p, _, _, lines)) = &state.art_cache {
            if p.as_path() == cover_path {
                frame.render_widget(Paragraph::new(lines.clone()), art_rect);
            }
        }
    } else {
        let cache_hit = state
            .native_art_cache
            .as_ref()
            .map(|(p, _)| p.as_path() == cover_path)
            .unwrap_or(false);
        if !cache_hit {
            if let Some(png) = art::encode_cover_png(cover_path) {
                state.native_art_cache = Some((cover_path.to_path_buf(), png));
            }
        }
    }
}

fn render_zen_screen(
    frame: &mut Frame,
    area: Rect,
    state: &mut UiState,
    player: &Player,
    library: &Library,
) {
    state.layout.library_list_inner = Rect::default();
    state.layout.queue_list_inner = Rect::default();
    state.layout.lyrics_pane_rect = Rect::default();
    state.zen_menu_rects.clear();

    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(8),
            Constraint::Length(4),
        ])
        .split(area);

    render_header_bar(frame, vertical[0], state);

    let track = player
        .queue()
        .current_path()
        .and_then(|p| library.get_by_path(p));
    let body = vertical[1];
    let mut outer = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(state.theme.c_border()))
        .title_bottom(
            Line::from(Span::styled(
                " Esc menu · z exit zen ",
                Style::default()
                    .fg(state.theme.c_ink_muted())
                    .add_modifier(Modifier::ITALIC),
            ))
            .alignment(Alignment::Center),
        )
        .padding(Padding::new(2, 2, 1, 1));
    if !state.zen_menu_open && state.zen_show_lyrics {
        let top_title = if let Some(l) = &state.lyrics {
            Some(format!(" lyrics · {} ", l.source))
        } else if state.lyrics_loading {
            Some(format!(" lyrics · {} ", state.lyrics_provider.label()))
        } else {
            None
        };
        if let Some(t) = top_title {
            outer = outer.title(Span::styled(
                t,
                Style::default()
                    .fg(state.theme.c_accent())
                    .add_modifier(Modifier::ITALIC),
            ));
        }
    }
    let inner = outer.inner(body);
    frame.render_widget(outer, body);

    let minimal_mode = !state.zen_menu_open && !state.zen_show_lyrics && !state.show_visualizer;
    let title_str = track
        .map(|t| t.title.as_str())
        .unwrap_or("nothing playing");
    let artist_str = track
        .and_then(|t| t.artist.as_deref())
        .unwrap_or("");

    if minimal_mode {
        let mut info_lines = vec![Line::from(Span::styled(
            truncate_display_width(title_str, inner.width as usize),
            Style::default()
                .fg(state.theme.c_ink_primary())
                .add_modifier(Modifier::BOLD),
        ))];
        if !artist_str.is_empty() {
            info_lines.push(Line::from(Span::styled(
                truncate_display_width(artist_str, inner.width as usize),
                Style::default()
                    .fg(state.theme.c_accent())
                    .add_modifier(Modifier::ITALIC),
            )));
        }
        let info_h = info_lines.len() as u16;

        if let Some(cover_path) = track.and_then(|t| t.cover_art_path.clone()) {
            if inner.width >= 20 && inner.height >= info_h + 6 {
                let art_h = inner.height.saturating_sub(info_h + 2).min(20);
                let art_w = (art_h * 2).min(inner.width.saturating_sub(4));
                let total_h = art_h + 1 + info_h;
                let top_y = inner.y + inner.height.saturating_sub(total_h) / 2;
                let art_x = inner.x + inner.width.saturating_sub(art_w) / 2;
                render_zen_cover_art(frame, state, &cover_path, Rect::new(art_x, top_y, art_w, art_h));
                frame.render_widget(
                    Paragraph::new(info_lines).alignment(Alignment::Center),
                    Rect::new(inner.x, top_y + art_h + 1, inner.width, info_h),
                );
            } else {
                let top_y = inner.y + inner.height.saturating_sub(info_h) / 2;
                frame.render_widget(
                    Paragraph::new(info_lines).alignment(Alignment::Center),
                    Rect::new(inner.x, top_y, inner.width, info_h),
                );
            }
        } else {
            let top_y = inner.y + inner.height.saturating_sub(info_h) / 2;
            frame.render_widget(
                Paragraph::new(info_lines).alignment(Alignment::Center),
                Rect::new(inner.x, top_y, inner.width, info_h),
            );
        }

        render_now_playing_bar(frame, vertical[2], state, player, library);
        return;
    }

    let has_cover = track.and_then(|t| t.cover_art_path.as_ref()).is_some();
    let show_art = has_cover && inner.width >= 56 && inner.height >= 10;

    let right_rect = if show_art {
        let art_h = inner.height.saturating_sub(2).min(18);
        let art_w = (art_h * 2).min((inner.width * 42 / 100).max(16));
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Length(art_w + 3),
                Constraint::Min(16),
            ])
            .split(inner);

        if let Some(cover_path) = track.and_then(|t| t.cover_art_path.clone()) {
            let art_y = cols[0].y + inner.height.saturating_sub(art_h) / 2;
            let art_rect = Rect::new(cols[0].x, art_y, art_w, art_h);
            render_zen_cover_art(frame, state, &cover_path, art_rect);
        }
        cols[1]
    } else {
        inner
    };

    let viz_only = !state.zen_menu_open && !state.zen_show_lyrics && state.show_visualizer;
    let lyrics_and_viz = !state.zen_menu_open
        && state.zen_show_lyrics
        && state.show_visualizer
        && right_rect.height >= 11;
    let right_rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints(if lyrics_and_viz {
            [
                Constraint::Length(4),
                Constraint::Min(3),
                Constraint::Length(1),
                Constraint::Length(5),
            ]
        } else {
            [
                Constraint::Length(4),
                Constraint::Min(3),
                Constraint::Length(0),
                Constraint::Length(0),
            ]
        })
        .split(right_rect);

    let mut header_lines = vec![Line::from(Span::styled(
        truncate_display_width(title_str, right_rows[0].width as usize),
        Style::default()
            .fg(state.theme.c_ink_primary())
            .add_modifier(Modifier::BOLD),
    ))];
    if !artist_str.is_empty() {
        header_lines.push(Line::from(Span::styled(
            truncate_display_width(artist_str, right_rows[0].width as usize),
            Style::default()
                .fg(state.theme.c_accent())
                .add_modifier(Modifier::ITALIC),
        )));
    }
    frame.render_widget(Paragraph::new(header_lines), right_rows[0]);

    if state.zen_menu_open {
        let menu_area = right_rows[1];
        let mut y = menu_area.y;
        let max_y = menu_area.y + menu_area.height;
        let row_w = 38u16.min(menu_area.width);
        let online_str = if state.online_lyrics { "on" } else { "off" };
        let items: [(&str, &str); 6] = [
            ("lyrics", "L"),
            ("visualizer", "v"),
            ("lyrics + visualizer", "L + v"),
            ("minimal (cover only)", "—"),
            ("online lyrics", online_str),
            ("provider", state.lyrics_provider.label()),
        ];

        if y < max_y {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    "what to show",
                    Style::default()
                        .fg(state.theme.c_ink_muted())
                        .add_modifier(Modifier::ITALIC),
                )),
                Rect::new(menu_area.x, y, row_w, 1),
            );
            y += 2;
        }

        for (i, (label, hint)) in items.iter().enumerate() {
            if i == 4 && y < max_y {
                let div = "─".repeat(row_w.saturating_sub(2) as usize);
                frame.render_widget(
                    Paragraph::new(Span::styled(div, Style::default().fg(state.theme.c_border()))),
                    Rect::new(menu_area.x, y, row_w, 1),
                );
                y += 1;
            }
            if y >= max_y {
                state.zen_menu_rects.push(Rect::default());
                continue;
            }
            let rect = Rect::new(menu_area.x, y, row_w, 1);
            state.zen_menu_rects.push(rect);
            let sel = i == state.zen_menu_selected;
            let bg = if sel {
                state.theme.c_selected_bg()
            } else {
                Color::Reset
            };
            let prefix = if sel { "▸ " } else { "  " };
            let fg = if sel {
                state.theme.c_accent()
            } else {
                state.theme.c_ink_primary()
            };
            let hint_fg = if sel {
                state.theme.c_ink_primary()
            } else {
                state.theme.c_ink_muted()
            };
            let label_w = (row_w as usize).saturating_sub(display_width(hint) + 4);
            let line = Line::from(vec![
                Span::styled(prefix, Style::default().fg(state.theme.c_accent()).bg(bg)),
                Span::styled(
                    pad_to_display_width(label, label_w),
                    Style::default()
                        .fg(fg)
                        .bg(bg)
                        .add_modifier(if sel { Modifier::BOLD } else { Modifier::empty() }),
                ),
                Span::styled(
                    (*hint).to_string(),
                    Style::default()
                        .fg(hint_fg)
                        .bg(bg)
                        .add_modifier(Modifier::ITALIC),
                ),
                Span::styled(" ", Style::default().bg(bg)),
            ]);
            frame.render_widget(Paragraph::new(line), rect);
            y += 1;
        }

        if y + 1 < max_y {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    "Enter select · Esc close · z exit zen",
                    Style::default()
                        .fg(state.theme.c_border())
                        .add_modifier(Modifier::ITALIC),
                )),
                Rect::new(menu_area.x, y + 1, menu_area.width, 1),
            );
        }
    } else if state.zen_show_lyrics {
        if let Some(lyrics) = &state.lyrics {
            let active = lyrics.active_line_index(player.position());
            let vh = right_rows[1].height as usize;
            let lines = build_lyrics_display_lines(
                lyrics,
                active,
                right_rows[1].width as usize,
                vh,
                state.lyrics_scroll,
                &state.theme,
            );
            frame.render_widget(Paragraph::new(lines), right_rows[1]);
        } else if state.lyrics_loading {
            let msg = format!("fetching lyrics ({})…", state.lyrics_provider.label());
            frame.render_widget(
                Paragraph::new(Span::styled(
                    msg,
                    Style::default()
                        .fg(state.theme.c_accent())
                        .add_modifier(Modifier::ITALIC),
                )),
                right_rows[1],
            );
        } else {
            let msg = if state.online_lyrics {
                "no lyrics found · :lyrics fetch  or  :lyrics auto"
            } else {
                "no local lyrics · :lyrics online on  or  L hide"
            };
            frame.render_widget(
                Paragraph::new(Span::styled(
                    msg,
                    Style::default()
                        .fg(state.theme.c_ink_muted())
                        .add_modifier(Modifier::ITALIC),
                )),
                right_rows[1],
            );
        }
    } else if viz_only {
        let vh = right_rows[1].height.min(10);
        let vy = right_rows[1].y + right_rows[1].height.saturating_sub(vh) / 2;
        let viz_rect = Rect::new(right_rows[1].x, vy, right_rows[1].width, vh);
        if viz_rect.height >= 3 {
            render_visualizer_content(frame, viz_rect, state);
        }
    }

    if lyrics_and_viz && right_rows[3].height >= 3 {
        render_visualizer_content(frame, right_rows[3], state);
    }

    render_now_playing_bar(frame, vertical[2], state, player, library);
}

fn resample_bars(src: &[f32], num_bars: usize) -> Vec<f32> {
    let mut out = Vec::with_capacity(num_bars);
    for b in 0..num_bars {
        let val = if src.is_empty() {
            0.0
        } else if src.len() == 1 || num_bars <= 1 {
            src[0].clamp(0.0, 1.0)
        } else {
            let pos = b as f32 * (src.len() - 1) as f32 / (num_bars - 1) as f32;
            let max_idx = src.len() - 1;
            let idx0 = (pos.floor().max(0.0) as usize).min(max_idx);
            let idx1 = (idx0 + 1).min(max_idx);
            let frac = (pos - idx0 as f32).clamp(0.0, 1.0);
            let interp = src[idx0] * (1.0 - frac) + src[idx1] * frac;
            if interp.is_finite() {
                interp.clamp(0.0, 1.0)
            } else {
                0.0
            }
        };
        out.push(val);
    }
    out
}

fn render_visualizer_content(frame: &mut Frame, inner: Rect, state: &UiState) {
    if inner.height == 0 || inner.width < 2 {
        return;
    }
    const BLOCKS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let num_bars = (inner.width as usize).div_ceil(2);
    let total_rows = inner.height as usize;
    let max_levels = total_rows * 8;
    let vals = resample_bars(&state.viz_bars, num_bars);
    let heights: Vec<usize> = vals
        .iter()
        .map(|&v| (v * max_levels as f32).round() as usize)
        .collect();

    let mut lines = Vec::with_capacity(total_rows);
    for row in 0..total_rows {
        let rfb = total_rows - 1 - row;
        let row_base = rfb * 8;
        let mut spans = Vec::with_capacity(num_bars * 2);
        for (b, &h) in heights.iter().enumerate() {
            if b > 0 {
                spans.push(Span::raw(" "));
            }
            if h > row_base {
                let level = (h - row_base).min(8);
                let color = if rfb + 1 >= total_rows && total_rows >= 3 {
                    state.theme.c_secondary()
                } else {
                    state.theme.c_accent()
                };
                spans.push(Span::styled(BLOCKS[level].to_string(), Style::default().fg(color)));
            } else if rfb == 0 {
                spans.push(Span::styled("▁", Style::default().fg(state.theme.c_border())));
            } else {
                spans.push(Span::raw(" "));
            }
        }
        lines.push(Line::from(spans));
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

fn render_visualizer_pane(frame: &mut Frame, area: Rect, state: &UiState) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(state.theme.c_border()))
        .padding(Padding::horizontal(1));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    render_visualizer_content(frame, inner, state);
}

fn render_header_bar(frame: &mut Frame, area: Rect, state: &mut UiState) {
    let brand_icon = " ◈ ";
    let brand_name = "reverie";
    let brand_w = (display_width(brand_icon) + display_width(brand_name)) as u16;
    state.layout.header_home = Rect::new(area.x, area.y, brand_w, 1);

    let source = if state.source_label.is_empty() {
        String::new()
    } else {
        format!("  ·  {}", state.source_label)
    };
    let viz_label = "▁▃▅ viz";
    let queue_label = "≡ queue";
    let theme_label = "◈ theme";
    let help_label = "?";
    let viz_w = display_width(viz_label);
    let queue_w = display_width(queue_label);
    let theme_w = display_width(theme_label);
    let help_w = display_width(help_label);
    let right_w = viz_w + 3 + queue_w + 3 + theme_w + 3 + help_w + 1;
    let left_used = brand_w as usize + display_width(&source);
    let show_right = (area.width as usize) > left_used + right_w + 2;

    state.layout.header_viz = Rect::default();
    state.layout.header_queue = Rect::default();
    state.layout.header_theme = Rect::default();
    state.layout.header_help = Rect::default();

    let mut spans = vec![
        Span::styled(brand_icon, Style::default().fg(state.theme.c_accent())),
        Span::styled(
            brand_name,
            Style::default()
                .fg(state.theme.c_accent())
                .add_modifier(Modifier::ITALIC | Modifier::BOLD),
        ),
        Span::styled(
            source,
            Style::default()
                .fg(state.theme.c_ink_muted())
                .add_modifier(Modifier::ITALIC),
        ),
    ];

    if show_right {
        let gap = (area.width as usize).saturating_sub(left_used + right_w);
        let vx = area.x.saturating_add((left_used + gap) as u16);
        let qx = vx.saturating_add(viz_w as u16 + 3);
        let tx = qx.saturating_add(queue_w as u16 + 3);
        let hx = tx.saturating_add(theme_w as u16 + 3);
        state.layout.header_viz = Rect::new(vx, area.y, viz_w as u16, 1);
        state.layout.header_queue = Rect::new(qx, area.y, queue_w as u16, 1);
        state.layout.header_theme = Rect::new(tx, area.y, theme_w as u16, 1);
        state.layout.header_help = Rect::new(hx, area.y, help_w as u16, 1);

        spans.push(Span::raw(" ".repeat(gap)));
        spans.push(Span::styled(
            viz_label,
            Style::default()
                .fg(if state.show_visualizer {
                    state.theme.c_accent()
                } else {
                    state.theme.c_ink_muted()
                })
                .add_modifier(Modifier::ITALIC),
        ));
        spans.push(Span::raw("   "));
        spans.push(Span::styled(
            queue_label,
            Style::default()
                .fg(if state.show_queue {
                    state.theme.c_accent()
                } else {
                    state.theme.c_ink_muted()
                })
                .add_modifier(Modifier::ITALIC),
        ));
        spans.push(Span::raw("   "));
        spans.push(Span::styled(
            theme_label,
            Style::default()
                .fg(state.theme.c_ink_muted())
                .add_modifier(Modifier::ITALIC),
        ));
        spans.push(Span::raw("   "));
        spans.push(Span::styled(
            help_label,
            Style::default()
                .fg(state.theme.c_ink_muted())
                .add_modifier(Modifier::ITALIC),
        ));
        spans.push(Span::raw(" "));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn render_library_pane(
    frame: &mut Frame,
    area: Rect,
    state: &mut UiState,
    player: &Player,
    library: &Library,
) {
    let show_search = state.mode == InputMode::Search || !state.search_query.is_empty();
    let list_area = if show_search && area.height >= 6 {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(3), Constraint::Min(3)])
            .split(area);

        let search_border = if state.mode == InputMode::Search {
            Style::default().fg(state.theme.c_accent())
        } else {
            Style::default().fg(state.theme.c_border())
        };
        let cursor = if state.mode == InputMode::Search {
            "_"
        } else {
            ""
        };
        let search_box = Paragraph::new(Line::from(vec![
            Span::styled("/ ", Style::default().fg(state.theme.c_accent())),
            Span::styled(
                format!("{}{cursor}", state.search_query),
                Style::default()
                    .fg(state.theme.c_ink_primary())
                    .add_modifier(Modifier::ITALIC),
            ),
        ]))
        .block(
            Block::default()
                .title_top(
                    Line::from(Span::styled(
                        format!(" {} / {} ", state.filtered_library.len(), library.tracks().len()),
                        Style::default()
                            .fg(state.theme.c_ink_muted())
                            .add_modifier(Modifier::ITALIC),
                    ))
                    .alignment(Alignment::Right),
                )
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(search_border)
                .padding(Padding::horizontal(1)),
        );
        frame.render_widget(search_box, chunks[0]);
        chunks[1]
    } else {
        area
    };

    let browsing_cats = state.is_browsing_categories();
    const SPINNER: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
    let spin_suffix = if state.scanning {
        format!(" · {}", SPINNER[state.spinner_frame % SPINNER.len()])
    } else {
        String::new()
    };
    let title = if browsing_cats {
        format!(" {} · {}{} ", state.library_view.label(), state.categories.len(), spin_suffix)
    } else if let Some(cat) = &state.category_filter {
        format!(
            " {} · {} · {}{} ",
            state.library_view.label(),
            truncate_display_width(cat, 24),
            state.filtered_library.len(),
            spin_suffix
        )
    } else if state.sort_mode != SortMode::Artist && state.library_view != LibraryView::History {
        format!(
            " {} · {} · by {}{} ",
            state.library_view.label(),
            state.filtered_library.len(),
            state.sort_mode.label(),
            spin_suffix
        )
    } else {
        format!(" {} · {}{} ", state.library_view.label(), state.filtered_library.len(), spin_suffix)
    };
    let focused = state.focus == FocusPane::Library || !state.show_queue;
    let outer_block = Block::default()
        .title(Span::styled(
            title,
            Style::default()
                .fg(if focused {
                    state.theme.c_accent()
                } else {
                    state.theme.c_ink_muted()
                })
                .add_modifier(Modifier::ITALIC),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(pane_border_style(focused, &state.theme))
        .padding(Padding::horizontal(1));
    let inner = outer_block.inner(list_area);
    frame.render_widget(outer_block, list_area);

    if browsing_cats {
        state.layout.library_list_inner = inner;
        let sel = state.category_state.selected();
        let w = inner.width as usize;
        let cat_items: Vec<ListItem> = if state.categories.is_empty() {
            vec![ListItem::new(Line::from(Span::styled(
                "  no categories",
                Style::default()
                    .fg(state.theme.c_ink_muted())
                    .add_modifier(Modifier::ITALIC),
            )))]
        } else {
            state
                .categories
                .iter()
                .enumerate()
                .map(|(i, (name, count))| {
                    let bar = if sel == Some(i) { "▎ " } else { "  " };
                    let count_str = format!("{count} track{}", if *count == 1 { "" } else { "s" });
                    let name_w = w.saturating_sub(4 + display_width(&count_str));
                    ListItem::new(Line::from(vec![
                        Span::styled(bar, Style::default().fg(state.theme.c_accent())),
                        Span::styled(
                            pad_to_display_width(name, name_w),
                            Style::default().fg(state.theme.c_ink_primary()),
                        ),
                        Span::styled("  ", Style::default()),
                        Span::styled(
                            count_str,
                            Style::default()
                                .fg(state.theme.c_ink_muted())
                                .add_modifier(Modifier::ITALIC),
                        ),
                    ]))
                })
                .collect()
        };
        let list = List::new(cat_items).highlight_style(
            Style::default()
                .bg(state.theme.c_selected_bg())
                .add_modifier(Modifier::BOLD),
        );
        frame.render_stateful_widget(list, inner, &mut state.category_state);
        return;
    }

    let show_cols = inner.height >= 4 && inner.width >= 36;
    let show_artist = inner.width >= 54;
    let w = inner.width as usize;
    let rem = w.saturating_sub(12);
    let split_artist = show_artist && rem >= 24;
    let (title_w, artist_w) = if split_artist {
        let aw = (rem * 34 / 100).clamp(14, 34);
        (rem.saturating_sub(aw + 2), aw)
    } else {
        (rem, 0)
    };

    let list_rect = if show_cols {
        let parts = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Min(1),
            ])
            .split(inner);

        let hdr_style = Style::default()
            .fg(state.theme.c_ink_muted())
            .add_modifier(Modifier::ITALIC);
        let mut hdr_spans = vec![Span::styled("  #   ", hdr_style)];
        if split_artist {
            hdr_spans.push(Span::styled(
                pad_to_display_width("title", title_w),
                hdr_style,
            ));
            hdr_spans.push(Span::raw("  "));
            hdr_spans.push(Span::styled(
                pad_to_display_width("artist", artist_w),
                hdr_style,
            ));
        } else {
            hdr_spans.push(Span::styled(pad_to_display_width("title", rem), hdr_style));
        }
        hdr_spans.push(Span::styled("  time", hdr_style));
        frame.render_widget(Paragraph::new(Line::from(hdr_spans)), parts[0]);
        frame.render_widget(
            Paragraph::new("─".repeat(w)).style(Style::default().fg(state.theme.c_border())),
            parts[1],
        );
        parts[2]
    } else {
        inner
    };

    state.layout.library_list_inner = list_rect;

    let current_path = player.queue().current_path();
    let is_paused = player.status() == PlaybackStatus::Paused;
    let hovered = state.hovered;
    let selected_idx = state.library_state.selected();

    let items: Vec<ListItem> = if state.filtered_library.is_empty() {
        vec![ListItem::new(Line::from(Span::styled(
            "  no matching tracks",
            Style::default()
                .fg(state.theme.c_ink_muted())
                .add_modifier(Modifier::ITALIC),
        )))]
    } else {
        state
            .filtered_library
            .iter()
            .enumerate()
            .filter_map(|(row_idx, &lib_idx)| library.tracks().get(lib_idx).map(|t| (row_idx, t)))
            .map(|(row_idx, track)| {
                let is_playing = current_path == Some(track.path.as_path());
                let is_selected = selected_idx == Some(row_idx);
                let is_hovered = hovered == Some(HoverTarget::LibraryRow(row_idx));

                let (idx_text, idx_style) = if is_playing {
                    let glyph = if is_paused { " ⏸ " } else { " ▸ " };
                    (glyph.to_string(), Style::default().fg(state.theme.c_accent()))
                } else {
                    (
                        format!("{:>3}", row_idx + 1),
                        Style::default().fg(if is_selected {
                            state.theme.c_ink_muted()
                        } else {
                            state.theme.c_border()
                        }),
                    )
                };

                let title_style = if is_playing {
                    Style::default()
                        .fg(state.theme.c_accent())
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(state.theme.c_ink_primary())
                };

                let dur_raw = if track.duration_ms > 0 {
                    format_time(track.duration_secs())
                } else {
                    String::new()
                };
                let dur_cell = if dur_raw.is_empty() {
                    "      ".to_string()
                } else {
                    format!(" {:>5}", dur_raw)
                };
                let dur_style = Style::default().fg(if is_playing {
                    state.theme.c_accent()
                } else {
                    state.theme.c_ink_muted()
                });

                let bar = if is_selected { "▎" } else { " " };
                let bar_style = Style::default().fg(state.theme.c_accent());
                let mut spans = vec![
                    Span::styled(bar, bar_style),
                    Span::styled(idx_text, idx_style),
                    Span::raw("  "),
                ];

                let hit_style = Style::default()
                    .fg(state.theme.c_accent())
                    .add_modifier(Modifier::BOLD);
                let has_query = !state.search_query.trim().is_empty();
                if split_artist {
                    let display_title = if state.favorites.contains(&track.path) {
                        format!("♥ {}", track.title)
                    } else {
                        track.title.clone()
                    };
                    if has_query {
                        spans.extend(highlight_padded_spans(
                            &display_title,
                            title_w,
                            &state.search_query,
                            title_style,
                            hit_style,
                        ));
                    } else {
                        spans.push(Span::styled(
                            pad_to_display_width(&display_title, title_w),
                            title_style,
                        ));
                    }
                    spans.push(Span::raw("  "));
                    let (artist_text, artist_style) = match track.artist.as_deref() {
                        Some(a) if !a.is_empty() => (
                            a,
                            Style::default()
                                .fg(state.theme.c_secondary())
                                .add_modifier(Modifier::ITALIC),
                        ),
                        _ => ("—", Style::default().fg(state.theme.c_border())),
                    };
                    if has_query && artist_text != "—" {
                        spans.extend(highlight_padded_spans(
                            artist_text,
                            artist_w,
                            &state.search_query,
                            artist_style,
                            hit_style.add_modifier(Modifier::ITALIC),
                        ));
                    } else {
                        spans.push(Span::styled(
                            pad_to_display_width(artist_text, artist_w),
                            artist_style,
                        ));
                    }
                } else {
                    let display_title = if state.favorites.contains(&track.path) {
                        format!("♥ {}", track.title)
                    } else {
                        track.title.clone()
                    };
                    if has_query {
                        spans.extend(highlight_padded_spans(
                            &display_title,
                            rem,
                            &state.search_query,
                            title_style,
                            hit_style,
                        ));
                    } else {
                        spans.push(Span::styled(
                            pad_to_display_width(&display_title, rem),
                            title_style,
                        ));
                    }
                }
                spans.push(Span::styled(dur_cell, dur_style));

                let mut item = ListItem::new(Line::from(spans));
                if is_hovered {
                    item = item.style(Style::default().bg(state.theme.c_hover_bg()));
                }
                item
            })
            .collect()
    };

    let list = List::new(items).highlight_style(
        Style::default()
            .bg(state.theme.c_selected_bg())
            .add_modifier(Modifier::BOLD),
    );

    frame.render_stateful_widget(list, list_rect, &mut state.library_state);
}

fn render_queue_pane(
    frame: &mut Frame,
    area: Rect,
    state: &mut UiState,
    player: &Player,
    library: &Library,
) {
    state.layout.queue_list_inner = padded_inner_rect(area);

    let current_idx = player.queue().current_index();
    let selected_idx = state.queue_state.selected();
    let inner_width = state.layout.queue_list_inner.width as usize;
    let hovered = state.hovered;
    let dragging = state.dragging_queue_index;

    let items: Vec<ListItem> = player
        .queue()
        .items()
        .iter()
        .enumerate()
        .map(|(idx, path)| {
            let is_playing = current_idx == Some(idx);
            let is_selected = selected_idx == Some(idx);
            let is_hovered = hovered == Some(HoverTarget::QueueRow(idx));
            let is_dragging = dragging == Some(idx);
            let bar = if is_selected { "▎" } else { " " };
            let prefix = if is_dragging {
                "≡ ".to_string()
            } else if is_playing {
                "▸ ".to_string()
            } else {
                format!("{:02} ", idx + 1)
            };
            let prefix_w = 1 + display_width(&prefix);
            let avail = inner_width.saturating_sub(prefix_w);
            let (title, artist) = track_parts_for_path(library, path);
            let (t_out, a_out) = if let Some(a) = artist {
                let sep = "  ·  ";
                if display_width(&title) + display_width(sep) + display_width(&a) <= avail {
                    (title, format!("{sep}{a}"))
                } else {
                    (truncate_display_width(&title, avail), String::new())
                }
            } else {
                (truncate_display_width(&title, avail), String::new())
            };

            let fg = if is_playing || is_dragging {
                state.theme.c_accent()
            } else {
                state.theme.c_ink_primary()
            };
            let mut item = ListItem::new(Line::from(vec![
                Span::styled(bar, Style::default().fg(state.theme.c_accent())),
                Span::styled(
                    prefix,
                    Style::default().fg(if is_playing || is_dragging {
                        state.theme.c_accent()
                    } else {
                        state.theme.c_ink_muted()
                    }),
                ),
                Span::styled(
                    t_out,
                    Style::default()
                        .fg(fg)
                        .add_modifier(if is_playing {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ),
                Span::styled(
                    a_out,
                    Style::default()
                        .fg(state.theme.c_ink_muted())
                        .add_modifier(Modifier::ITALIC),
                ),
            ]));
            if is_dragging {
                item = item.style(
                    Style::default()
                        .bg(state.theme.c_selected_bg())
                        .add_modifier(Modifier::BOLD),
                );
            } else if is_hovered {
                item = item.style(Style::default().bg(state.theme.c_hover_bg()));
            }
            item
        })
        .collect();

    let rem_secs: f64 = player
        .queue()
        .items()
        .iter()
        .skip(current_idx.unwrap_or(0))
        .map(|p| library.get_by_path(p).map(|t| t.duration_secs()).unwrap_or(0.0))
        .sum();
    let title = if rem_secs > 0.0 {
        format!(" queue · {} · {} ", player.queue().len(), format_duration_hm(rem_secs))
    } else {
        format!(" queue · {} ", player.queue().len())
    };
    let focused = state.focus == FocusPane::Queue;
    let list = List::new(items)
        .block(
            Block::default()
                .title(Span::styled(
                    title,
                    Style::default()
                        .fg(if focused { state.theme.c_accent() } else { state.theme.c_ink_muted() })
                        .add_modifier(Modifier::ITALIC),
                ))
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(pane_border_style(focused, &state.theme))
                .padding(Padding::horizontal(1)),
        )
        .highlight_style(
            Style::default()
                .bg(state.theme.c_selected_bg())
                .add_modifier(Modifier::BOLD),
        );

    frame.render_stateful_widget(list, area, &mut state.queue_state);
}

fn control_style(hovered: bool, active: bool, theme: &Theme) -> Style {
    let fg = if hovered || active {
        theme.c_accent()
    } else {
        theme.c_ink_muted()
    };
    let mut style = Style::default().fg(fg);
    if hovered {
        style = style.bg(theme.c_selected_bg()).add_modifier(Modifier::BOLD);
    }
    style
}

fn render_now_playing_bar(
    frame: &mut Frame,
    area: Rect,
    state: &mut UiState,
    player: &Player,
    library: &Library,
) {
    let (state_label, state_color) = match player.status() {
        PlaybackStatus::Playing => (" playing ", state.theme.c_accent()),
        PlaybackStatus::Paused => (" paused ", state.theme.c_secondary()),
        PlaybackStatus::Stopped => (" stopped ", state.theme.c_ink_muted()),
    };
    let mut block = Block::default()
        .title(Span::styled(
            state_label,
            Style::default()
                .fg(state_color)
                .add_modifier(Modifier::ITALIC),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(state.theme.c_border()))
        .padding(Padding::horizontal(1));
    let mut badges: Vec<String> = Vec::new();
    match state.ab_loop {
        AbLoopState::PointA(_) => badges.push("A-?".to_string()),
        AbLoopState::Active(_, _) => badges.push("A-B".to_string()),
        AbLoopState::Off => {}
    }
    let rate = player.rate();
    if (rate - 1.0).abs() > 0.01 {
        badges.push(format!("{rate:.2}x"));
    }
    if state.eq_bands.iter().any(|&g| g != 0) {
        badges.push("EQ".to_string());
    }
    if state.muted {
        badges.push("muted".to_string());
    }
    if let Some(ref timer) = state.sleep_timer_label {
        badges.push(timer.clone());
    }
    if !badges.is_empty() {
        block = block.title_top(
            Line::from(Span::styled(
                format!(" {} ", badges.join(" · ")),
                Style::default()
                    .fg(state.theme.c_secondary())
                    .add_modifier(Modifier::ITALIC),
            ))
            .alignment(Alignment::Right),
        );
    }
    if let Some((msg, color)) = state.status_display() {
        block = block.title_bottom(
            Line::from(Span::styled(
                format!(" {msg} "),
                Style::default().fg(color).add_modifier(Modifier::ITALIC),
            ))
            .alignment(Alignment::Right),
        );
    }
    let inner = block.inner(area);
    frame.render_widget(block, area);

    state.layout.progress_bar = Rect::default();
    state.layout.volume_bar = Rect::default();
    state.layout.btn_prev = Rect::default();
    state.layout.btn_play_pause = Rect::default();
    state.layout.btn_next = Rect::default();
    state.layout.btn_shuffle = Rect::default();
    state.layout.btn_repeat = Rect::default();

    if inner.height < 1 || inner.width < 10 {
        return;
    }

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Length(1)])
        .split(inner);

    let icon = match player.status() {
        PlaybackStatus::Playing => "▶",
        PlaybackStatus::Paused => "⏸",
        PlaybackStatus::Stopped => "■",
    };

    let (title_text, artist_text, album_text) = match player.queue().current_path() {
        Some(path) => {
            if let Some(track) = library.get_by_path(path) {
                let artist = track
                    .artist
                    .as_ref()
                    .map(|a| format!("  ·  {a}"))
                    .unwrap_or_default();
                let album = track
                    .album
                    .as_ref()
                    .map(|a| format!("  ·  {a}"))
                    .unwrap_or_default();
                (track.title.clone(), artist, album)
            } else {
                let (t, a) = track_parts_for_path(library, path);
                let artist = a.map(|s| format!("  ·  {s}")).unwrap_or_default();
                (t, artist, String::new())
            }
        }
        None => ("nothing playing".to_string(), String::new(), String::new()),
    };

    let pp_label = if player.status() == PlaybackStatus::Playing {
        "⏸"
    } else {
        "▶"
    };
    let prev_label = "«";
    let next_label = "»";
    let shf_label = "⇄";
    let rpt_label = match player.queue().repeat() {
        RepeatMode::Off => "↻",
        RepeatMode::One => "↻¹",
        RepeatMode::All => "↻",
    };
    let vol_pct = player.volume().clamp(0.0, 100.0);
    let vol_bar_len: usize = 8;
    let filled_vol = ((vol_pct / 100.0) * vol_bar_len as f64).round() as usize;
    let vol_bar_text = format!(
        "{}{}",
        "━".repeat(filled_vol),
        "─".repeat(vol_bar_len.saturating_sub(filled_vol))
    );
    let vol_pct_text = format!(" {:>3.0}%", vol_pct);

    let show_vol_bar = inner.width >= 56;
    let controls_width = display_width(prev_label)
        + 2
        + display_width(pp_label)
        + 2
        + display_width(next_label)
        + 3
        + display_width(shf_label)
        + 2
        + display_width(rpt_label)
        + if show_vol_bar {
            3 + vol_bar_len + display_width(&vol_pct_text)
        } else {
            0
        };

    let controls_x = inner.x + inner.width.saturating_sub(controls_width as u16);
    let mut cx = controls_x;
    let cy = rows[0].y;
    let place_btn = |cx: &mut u16, text: &str| -> Rect {
        let w = display_width(text) as u16;
        let r = Rect::new(*cx, cy, w, 1);
        *cx = cx.saturating_add(w);
        r
    };

    if inner.width >= 36 {
        state.layout.btn_prev = place_btn(&mut cx, prev_label);
        cx += 2;
        state.layout.btn_play_pause = place_btn(&mut cx, pp_label);
        cx += 2;
        state.layout.btn_next = place_btn(&mut cx, next_label);
        cx += 3;
        state.layout.btn_shuffle = place_btn(&mut cx, shf_label);
        cx += 2;
        state.layout.btn_repeat = place_btn(&mut cx, rpt_label);
        if show_vol_bar {
            cx += 3;
            state.layout.volume_bar = Rect::new(cx, cy, vol_bar_len as u16, 1);
        }
    }

    let left_budget = if inner.width >= 36 {
        (inner.width as usize).saturating_sub(controls_width + 5)
    } else {
        (inner.width as usize).saturating_sub(3)
    };
    let t_out = truncate_display_width(&title_text, left_budget);
    let after_title = left_budget.saturating_sub(display_width(&t_out));
    let a_out = if after_title >= 6 && !artist_text.is_empty() {
        truncate_display_width(&artist_text, after_title)
    } else {
        String::new()
    };
    let after_artist = after_title.saturating_sub(display_width(&a_out));
    let al_out = if after_artist >= 6 && !album_text.is_empty() {
        truncate_display_width(&album_text, after_artist)
    } else {
        String::new()
    };
    let gap = if inner.width >= 36 {
        (inner.width as usize)
            .saturating_sub(2)
            .saturating_sub(display_width(&t_out))
            .saturating_sub(display_width(&a_out))
            .saturating_sub(display_width(&al_out))
            .saturating_sub(controls_width)
    } else {
        0
    };

    let hovered = state.hovered;
    let mut top_spans = vec![
        Span::styled(format!("{icon} "), Style::default().fg(state.theme.c_accent())),
        Span::styled(
            t_out,
            Style::default()
                .fg(state.theme.c_ink_primary())
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            a_out,
            Style::default()
                .fg(state.theme.c_secondary())
                .add_modifier(Modifier::ITALIC),
        ),
        Span::styled(
            al_out,
            Style::default()
                .fg(state.theme.c_ink_muted())
                .add_modifier(Modifier::ITALIC),
        ),
        Span::raw(" ".repeat(gap)),
    ];

    if inner.width >= 36 {
        top_spans.push(Span::styled(
            prev_label,
            control_style(hovered == Some(HoverTarget::Control(ControlId::Prev)), false, &state.theme),
        ));
        top_spans.push(Span::raw("  "));
        top_spans.push(Span::styled(
            pp_label,
            control_style(
                hovered == Some(HoverTarget::Control(ControlId::PlayPause)),
                player.status() == PlaybackStatus::Playing,
                &state.theme,
            ),
        ));
        top_spans.push(Span::raw("  "));
        top_spans.push(Span::styled(
            next_label,
            control_style(hovered == Some(HoverTarget::Control(ControlId::Next)), false, &state.theme),
        ));
        top_spans.push(Span::raw("   "));
        top_spans.push(Span::styled(
            shf_label,
            control_style(
                hovered == Some(HoverTarget::Control(ControlId::Shuffle)),
                player.queue().shuffle(),
                &state.theme,
            ),
        ));
        top_spans.push(Span::raw("  "));
        top_spans.push(Span::styled(
            rpt_label,
            control_style(
                hovered == Some(HoverTarget::Control(ControlId::Repeat)),
                player.queue().repeat() != RepeatMode::Off,
                &state.theme,
            ),
        ));
        if show_vol_bar {
            let vol_hovered = hovered == Some(HoverTarget::VolumeBar);
            top_spans.push(Span::raw("   "));
            top_spans.push(Span::styled(
                vol_bar_text,
                Style::default()
                    .fg(if vol_hovered { state.theme.c_accent() } else { state.theme.c_tertiary() })
                    .bg(if vol_hovered {
                        state.theme.c_selected_bg()
                    } else {
                        Color::Reset
                    }),
            ));
            top_spans.push(Span::styled(vol_pct_text, Style::default().fg(state.theme.c_ink_muted())));
        }
    }

    frame.render_widget(Paragraph::new(Line::from(top_spans)), rows[0]);

    if inner.height >= 2 {
        let pos = player.position();
        let dur = {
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
        let ratio = if dur > 0.0 {
            (pos / dur).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let prog_cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Length(6),
                Constraint::Min(4),
                Constraint::Length(6),
            ])
            .split(rows[1]);

        state.layout.progress_bar = prog_cols[1];

        frame.render_widget(
            Paragraph::new(format_time(pos)).style(Style::default().fg(state.theme.c_ink_soft())),
            prog_cols[0],
        );
        let prog_hovered = hovered == Some(HoverTarget::ProgressBar);
        let bar_w = prog_cols[1].width as usize;

        let bar_line = if dur > 0.0 && bar_w >= 2 {
            let dot_pos = ((bar_w - 1) as f64 * ratio).round() as usize;
            let dot_pos = dot_pos.min(bar_w - 1);
            let filled_len = dot_pos;
            let rest_len = bar_w.saturating_sub(dot_pos + 1);
            let dot_style = if prog_hovered {
                Style::default()
                    .fg(state.theme.c_accent())
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(state.theme.c_ink_primary())
            };
            Line::from(vec![
                Span::styled(
                    "━".repeat(filled_len),
                    Style::default()
                        .fg(state.theme.c_accent())
                        .add_modifier(if prog_hovered {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ),
                Span::styled("●", dot_style),
                Span::styled(
                    "─".repeat(rest_len),
                    Style::default().fg(if prog_hovered {
                        state.theme.c_ink_muted()
                    } else {
                        state.theme.c_border()
                    }),
                ),
            ])
        } else {
            let filled = ((bar_w as f64) * ratio).round() as usize;
            let filled = filled.min(bar_w);
            Line::from(vec![
                Span::styled(
                    "━".repeat(filled),
                    Style::default()
                        .fg(state.theme.c_accent())
                        .add_modifier(if prog_hovered {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ),
                Span::styled(
                    "─".repeat(bar_w.saturating_sub(filled)),
                    Style::default().fg(if prog_hovered {
                        state.theme.c_ink_muted()
                    } else {
                        state.theme.c_border()
                    }),
                ),
            ])
        };
        frame.render_widget(Paragraph::new(bar_line), prog_cols[1]);
        frame.render_widget(
            Paragraph::new(format_time(dur))
                .alignment(Alignment::Right)
                .style(Style::default().fg(state.theme.c_ink_muted())),
            prog_cols[2],
        );
    }
}

fn format_duration_hm(secs: f64) -> String {
    let total = secs.max(0.0).round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

fn wrap_text_lines(text: &str, max_width: usize) -> Vec<String> {
    if max_width == 0 || text.is_empty() {
        return vec![String::new()];
    }
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut cur_w = 0usize;

    for word in text.split_whitespace() {
        let ww = display_width(word);
        if current.is_empty() {
            if ww <= max_width {
                current.push_str(word);
                cur_w = ww;
            } else {
                for ch in word.chars() {
                    let cw = display_width(&ch.to_string());
                    if cur_w + cw > max_width && !current.is_empty() {
                        lines.push(std::mem::take(&mut current));
                        cur_w = 0;
                    }
                    current.push(ch);
                    cur_w += cw;
                }
            }
        } else if cur_w + 1 + ww <= max_width {
            current.push(' ');
            current.push_str(word);
            cur_w += 1 + ww;
        } else {
            lines.push(std::mem::take(&mut current));
            if ww <= max_width {
                current.push_str(word);
                cur_w = ww;
            } else {
                cur_w = 0;
                for ch in word.chars() {
                    let cw = display_width(&ch.to_string());
                    if cur_w + cw > max_width && !current.is_empty() {
                        lines.push(std::mem::take(&mut current));
                        cur_w = 0;
                    }
                    current.push(ch);
                    cur_w += cw;
                }
            }
        }
    }
    if !current.is_empty() || lines.is_empty() {
        lines.push(current);
    }
    lines
}

fn build_lyrics_display_lines(
    lyrics: &Lyrics,
    active: Option<usize>,
    max_width: usize,
    vh: usize,
    scroll: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    if vh == 0 {
        return Vec::new();
    }
    let mut wrapped_rows: Vec<(usize, String)> = Vec::new();
    let mut active_first: Option<usize> = None;
    for (idx, line) in lyrics.lines.iter().enumerate() {
        if active == Some(idx) && active_first.is_none() {
            active_first = Some(wrapped_rows.len());
        }
        for part in wrap_text_lines(&line.text, max_width) {
            wrapped_rows.push((idx, part));
        }
    }
    let total = wrapped_rows.len();
    let start = if let Some(act_row) = active_first {
        act_row.saturating_sub(vh / 2).min(total.saturating_sub(vh))
    } else {
        scroll.min(total.saturating_sub(vh))
    };

    wrapped_rows
        .into_iter()
        .skip(start)
        .take(vh)
        .map(|(idx, text)| {
            let style = match active {
                Some(a) if idx == a => Style::default()
                    .fg(theme.c_accent())
                    .add_modifier(Modifier::BOLD | Modifier::ITALIC),
                Some(a) if idx < a => Style::default().fg(theme.c_border()),
                _ => Style::default().fg(theme.c_ink_muted()),
            };
            Line::from(Span::styled(text, style))
        })
        .collect()
}

fn highlight_padded_spans(
    text: &str,
    width: usize,
    query: &str,
    base: Style,
    hit: Style,
) -> Vec<Span<'static>> {
    let truncated = truncate_display_width(text, width);
    let pad = width.saturating_sub(display_width(&truncated));
    let chars: Vec<char> = truncated.chars().collect();
    let mut matched = vec![false; chars.len()];
    let lower_chars: Vec<char> = chars
        .iter()
        .map(|c| c.to_lowercase().next().unwrap_or(*c))
        .collect();
    let lower_str: String = lower_chars.iter().collect();

    for token in query.split_whitespace() {
        let t_low = token.to_lowercase();
        if t_low.is_empty() {
            continue;
        }
        if let Some(byte_pos) = lower_str.find(&t_low) {
            let char_start = lower_str[..byte_pos].chars().count();
            let char_len = t_low.chars().count();
            for m in matched.iter_mut().skip(char_start).take(char_len) {
                *m = true;
            }
        } else {
            let t_chars: Vec<char> = t_low.chars().collect();
            let mut ti = 0;
            for (ci, &ch) in lower_chars.iter().enumerate() {
                if ti < t_chars.len() && ch == t_chars[ti] {
                    matched[ci] = true;
                    ti += 1;
                }
            }
        }
    }

    let mut spans = Vec::new();
    let mut buf = String::new();
    let mut cur_hit: Option<bool> = None;
    for (ch, is_hit) in chars.into_iter().zip(matched) {
        if cur_hit == Some(is_hit) {
            buf.push(ch);
        } else {
            if !buf.is_empty() {
                spans.push(Span::styled(
                    std::mem::take(&mut buf),
                    if cur_hit == Some(true) { hit } else { base },
                ));
            }
            buf.push(ch);
            cur_hit = Some(is_hit);
        }
    }
    if !buf.is_empty() {
        spans.push(Span::styled(
            buf,
            if cur_hit == Some(true) { hit } else { base },
        ));
    }
    if pad > 0 {
        spans.push(Span::styled(" ".repeat(pad), base));
    }
    spans
}

fn render_help_overlay(frame: &mut Frame, area: Rect, state: &mut UiState) {
    let popup_w = 72u16.min(area.width.saturating_sub(4));
    let popup_h = 24u16.min(area.height.saturating_sub(4));
    let x = area.x + (area.width.saturating_sub(popup_w)) / 2;
    let y = area.y + (area.height.saturating_sub(popup_h)) / 2;
    let rect = Rect::new(x, y, popup_w, popup_h);
    state.layout.overlay_rect = rect;

    frame.render_widget(Clear, rect);

    let sections: &[(&str, &[(&str, &str)])] = &[
        (
            "Playback",
            &[
                ("Enter / 2x", "play selected track"),
                ("Space / x", "play-pause / stop"),
                ("h/l, ←/→", "seek -5s / +5s"),
                ("n / p", "next / previous track"),
                ("+ / - / m", "volume up/down / mute"),
                ("[ / ]", "playback rate -/+"),
                ("s / r / b", "shuffle / repeat / A–B loop"),
            ],
        ),
        (
            "Queue & Library",
            &[
                ("j/k, ↑/↓", "move selection (g / G top/end)"),
                ("Q / Tab", "toggle queue drawer"),
                ("a / A / d / C", "add / play next / remove / clear"),
                ("J / K", "reorder queue item"),
                ("1..6", "all / artists / albums / genres / fav / history"),
                ("S / R / f", "sort / rescan / toggle favorite"),
                ("/", "fuzzy search (artist & title, live watched)"),
            ],
        ),
        (
            "Zen & Lyrics",
            &[
                ("z", "Zen view (opens what-to-show menu)"),
                ("L", "toggle lyrics (inline in Zen)"),
                ("o / p / r", "in lyrics: online on/off / provider / refetch"),
                ("v / V", "toggle visualizer / cycle FPS (30/45/60)"),
            ],
        ),
        (
            "Audio & Themes",
            &[
                ("e / D", "5-band equalizer / audio output device"),
                ("T / F / y", "sleep timer / crossfade / ReplayGain"),
                ("t / M", "themes menu / Chameleon cover-art theme"),
                ("i / E / N", "track info / edit tags / notifications"),
            ],
        ),
        (
            "Vim : & App",
            &[
                (":", "floating command bar (Tab / ↑↓ history)"),
                ("Ctrl+P", "command palette"),
                ("o / P / H", "folder browser / playlists / home"),
                (":reset", "two-step reset & delete all cache/data"),
                ("? / q", "help / quit"),
            ],
        ),
    ];

    let mut lines: Vec<Line> = Vec::new();
    for (idx, (heading, rows)) in sections.iter().enumerate() {
        if idx > 0 {
            lines.push(Line::from(""));
        }
        lines.push(Line::from(Span::styled(
            format!("  {heading}"),
            Style::default()
                .fg(state.theme.c_secondary())
                .add_modifier(Modifier::BOLD | Modifier::ITALIC),
        )));
        for &(k, d) in *rows {
            lines.push(Line::from(vec![
                Span::styled(format!("    {k:<15}"), Style::default().fg(state.theme.c_accent())),
                Span::styled(
                    d,
                    Style::default()
                        .fg(state.theme.c_ink_primary())
                        .add_modifier(Modifier::ITALIC),
                ),
            ]));
        }
    }

    let inner_h = popup_h.saturating_sub(4) as usize;
    let max_scroll = lines.len().saturating_sub(inner_h);
    state.help_scroll = state.help_scroll.min(max_scroll);

    let popup = Paragraph::new(lines)
        .scroll((state.help_scroll as u16, 0))
        .block(
            Block::default()
                .title(Span::styled(
                    " keys ",
                    Style::default()
                        .fg(state.theme.c_accent())
                        .add_modifier(Modifier::ITALIC),
                ))
                .title_bottom(
                    Line::from(Span::styled(
                        if max_scroll > 0 {
                            " j/k scroll · Esc / ? close "
                        } else {
                            " Esc / ? close "
                        },
                        Style::default()
                            .fg(state.theme.c_ink_muted())
                            .add_modifier(Modifier::ITALIC),
                    ))
                    .alignment(Alignment::Center),
                )
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(state.theme.c_accent()))
                .padding(Padding::vertical(1)),
        );
    frame.render_widget(popup, rect);
}

fn render_playlists_overlay(frame: &mut Frame, area: Rect, state: &mut UiState) {
    let popup_w = 62u16.min(area.width.saturating_sub(4));
    let popup_h = 16u16.min(area.height.saturating_sub(4));
    let x = area.x + (area.width.saturating_sub(popup_w)) / 2;
    let y = area.y + (area.height.saturating_sub(popup_h)) / 2;
    let rect = Rect::new(x, y, popup_w, popup_h);
    state.layout.overlay_rect = rect;

    frame.render_widget(Clear, rect);

    let outer = Block::default()
        .title(Span::styled(
            " playlists ",
            Style::default()
                .fg(state.theme.c_accent())
                .add_modifier(Modifier::ITALIC),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(state.theme.c_accent()))
        .padding(Padding::horizontal(1));
    let inner = outer.inner(rect);
    frame.render_widget(outer, rect);

    if inner.height < 3 {
        return;
    }

    let creating = state.mode == InputMode::PlaylistCreate;
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints(if creating {
            vec![
                Constraint::Min(1),
                Constraint::Length(1),
                Constraint::Length(1),
            ]
        } else {
            vec![Constraint::Min(1), Constraint::Length(1)]
        })
        .split(inner);

    let items: Vec<ListItem> = if state.playlists.is_empty() {
        vec![ListItem::new(Line::from(Span::styled(
            "(no saved playlists)",
            Style::default()
                .fg(state.theme.c_ink_muted())
                .add_modifier(Modifier::ITALIC),
        )))]
    } else {
        state
            .playlists
            .iter()
            .map(|pl| {
                let is_active = state.active_playlist.as_deref() == Some(pl.name.as_str());
                let marker = if is_active { "▸ " } else { "  " };
                let count = format!(
                    "{} track{}",
                    pl.tracks.len(),
                    if pl.tracks.len() == 1 { "" } else { "s" }
                );
                let fg = if is_active { state.theme.c_accent() } else { state.theme.c_ink_primary() };
                ListItem::new(Line::from(vec![
                    Span::styled(marker, Style::default().fg(state.theme.c_accent())),
                    Span::styled(
                        &pl.name,
                        Style::default().fg(fg).add_modifier(Modifier::ITALIC),
                    ),
                    Span::styled(format!("  ({count})"), Style::default().fg(state.theme.c_ink_muted())),
                ]))
            })
            .collect()
    };

    let list = List::new(items).highlight_style(
        Style::default()
            .bg(state.theme.c_selected_bg())
            .add_modifier(Modifier::BOLD),
    );
    state.layout.overlay_list_inner = chunks[0];
    frame.render_stateful_widget(list, chunks[0], &mut state.playlist_state);

    if creating {
        let prompt = Paragraph::new(Line::from(vec![
            Span::styled(
                "new: ",
                Style::default().fg(state.theme.c_accent()).add_modifier(Modifier::ITALIC),
            ),
            Span::styled(
                format!("{}_", state.playlist_name_input),
                Style::default()
                    .fg(state.theme.c_ink_primary())
                    .add_modifier(Modifier::ITALIC),
            ),
        ]));
        frame.render_widget(prompt, chunks[1]);
        let hint = Paragraph::new(Line::from(Span::styled(
            "enter save  ·  esc cancel",
            Style::default()
                .fg(state.theme.c_ink_muted())
                .add_modifier(Modifier::ITALIC),
        )));
        frame.render_widget(hint, chunks[2]);
    } else {
        let hint = Paragraph::new(Line::from(Span::styled(
            truncate_display_width(
                "enter load · c new · w save · d del · i import · e m3u8",
                chunks[1].width as usize,
            ),
            Style::default()
                .fg(state.theme.c_ink_muted())
                .add_modifier(Modifier::ITALIC),
        )));
        frame.render_widget(hint, chunks[1]);
    }
}

fn render_browser_overlay(frame: &mut Frame, area: Rect, state: &mut UiState) {
    let popup_w = 64u16.min(area.width.saturating_sub(4));
    let popup_h = 22u16.min(area.height.saturating_sub(4));
    let x = area.x + (area.width.saturating_sub(popup_w)) / 2;
    let y = area.y + (area.height.saturating_sub(popup_h)) / 2;
    let rect = Rect::new(x, y, popup_w, popup_h);
    state.layout.overlay_rect = rect;

    frame.render_widget(Clear, rect);

    let dir_str = state.browser_dir.to_string_lossy();
    let title = format!(
        " {} ",
        truncate_display_width(&dir_str, popup_w.saturating_sub(6) as usize)
    );
    let outer = Block::default()
        .title(Span::styled(
            title,
            Style::default()
                .fg(state.theme.c_accent())
                .add_modifier(Modifier::ITALIC),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(state.theme.c_accent()))
        .padding(Padding::horizontal(1));
    let inner = outer.inner(rect);
    frame.render_widget(outer, rect);

    if inner.height < 4 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(1),
        ])
        .split(inner);

    // Inline search bar at the top of the folder picker.
    let searching = state.mode == InputMode::BrowseSearch;
    let search_line = if searching || !state.browser_query.is_empty() {
        let cursor = if searching { "_" } else { "" };
        Line::from(vec![
            Span::styled("/ ", Style::default().fg(state.theme.c_accent())),
            Span::styled(
                format!("{}{cursor}", state.browser_query),
                Style::default()
                    .fg(state.theme.c_ink_primary())
                    .add_modifier(Modifier::ITALIC),
            ),
        ])
    } else {
        Line::from(Span::styled(
            "/ search folders...",
            Style::default()
                .fg(state.theme.c_ink_muted())
                .add_modifier(Modifier::ITALIC),
        ))
    };
    frame.render_widget(Paragraph::new(search_line), chunks[0]);
    state.layout.overlay_search_bar = chunks[0];
    frame.render_widget(
        Paragraph::new(Span::styled(
            "─".repeat(chunks[1].width as usize),
            Style::default().fg(state.theme.c_border()),
        )),
        chunks[1],
    );

    let items: Vec<ListItem> = if state.browser_filtered.is_empty() {
        vec![ListItem::new(Line::from(Span::styled(
            "  no matches",
            Style::default()
                .fg(state.theme.c_ink_muted())
                .add_modifier(Modifier::ITALIC),
        )))]
    } else {
        state
            .browser_filtered
            .iter()
            .filter_map(|&idx| state.browser_entries.get(idx))
            .map(|entry| match entry.kind {
                BrowserEntryKind::OpenCurrent => ListItem::new(Line::from(vec![
                    Span::styled("  ✓ ", Style::default().fg(state.theme.c_tertiary())),
                    Span::styled(
                        entry.name.as_str(),
                        Style::default()
                            .fg(state.theme.c_tertiary())
                            .add_modifier(Modifier::ITALIC),
                    ),
                ])),
                BrowserEntryKind::Parent | BrowserEntryKind::SubDir => {
                    let row_w = chunks[2].width as usize;
                    let count_str = entry
                        .track_count
                        .map(|c| format!("{c} "))
                        .unwrap_or_default();
                    let label = format!("{}/", entry.name);
                    let name_w = row_w.saturating_sub(4 + display_width(&count_str));
                    let mut spans = vec![
                        Span::styled("  ▸ ", Style::default().fg(state.theme.c_accent())),
                        Span::styled(
                            pad_to_display_width(&label, name_w),
                            Style::default().fg(state.theme.c_ink_primary()),
                        ),
                    ];
                    if !count_str.is_empty() {
                        spans.push(Span::styled(
                            count_str,
                            Style::default()
                                .fg(state.theme.c_ink_muted())
                                .add_modifier(Modifier::ITALIC),
                        ));
                    }
                    ListItem::new(Line::from(spans))
                }
            })
            .collect()
    };

    let list = List::new(items).highlight_style(
        Style::default()
            .bg(state.theme.c_selected_bg())
            .add_modifier(Modifier::BOLD),
    );
    state.layout.overlay_list_inner = chunks[2];
    frame.render_stateful_widget(list, chunks[2], &mut state.browser_state);
}


fn render_themes_overlay(frame: &mut Frame, area: Rect, state: &mut UiState) {
    let popup_w = 68u16.min(area.width.saturating_sub(4));
    let popup_h = 20u16.min(area.height.saturating_sub(4));
    let x = area.x + (area.width.saturating_sub(popup_w)) / 2;
    let y = area.y + (area.height.saturating_sub(popup_h)) / 2;
    let rect = Rect::new(x, y, popup_w, popup_h);
    state.layout.overlay_rect = rect;

    frame.render_widget(Clear, rect);

    let customizing = matches!(state.mode, InputMode::ThemeCustom | InputMode::ThemeHexEdit);
    let title = if customizing {
        format!(" customize · {} ", state.theme.name)
    } else {
        format!(" themes · {} ", state.theme_presets.len())
    };
    let outer = Block::default()
        .title(Span::styled(
            title,
            Style::default()
                .fg(state.theme.c_accent())
                .add_modifier(Modifier::ITALIC),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(state.theme.c_accent()))
        .padding(Padding::horizontal(1));
    let inner = outer.inner(rect);
    frame.render_widget(outer, rect);

    if inner.height < 4 {
        return;
    }

    let editing_hex = state.mode == InputMode::ThemeHexEdit;
    state.theme_tab_rects.clear();
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints(if editing_hex {
            vec![
                Constraint::Min(1),
                Constraint::Length(1),
                Constraint::Length(1),
            ]
        } else if customizing {
            vec![Constraint::Min(1), Constraint::Length(1)]
        } else {
            vec![
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Min(1),
                Constraint::Length(1),
            ]
        })
        .split(inner);

    state.layout.overlay_list_inner = if customizing { chunks[0] } else { chunks[2] };

    if customizing {
        let items: Vec<ListItem> = THEME_SLOTS
            .iter()
            .enumerate()
            .map(|(idx, slot_name)| {
                let rgb = state.theme.slot_rgb(idx);
                let hex = format_hex(rgb);
                ListItem::new(Line::from(vec![
                    Span::styled(
                        format!("  {slot_name:<14}"),
                        Style::default()
                            .fg(state.theme.c_ink_primary())
                            .add_modifier(Modifier::ITALIC),
                    ),
                    Span::styled("████", Style::default().fg(Color::Rgb(rgb.0, rgb.1, rgb.2))),
                    Span::styled(
                        format!("  {hex}"),
                        Style::default().fg(state.theme.c_ink_muted()),
                    ),
                ]))
            })
            .collect();
        let list = List::new(items).highlight_style(
            Style::default()
                .bg(state.theme.c_selected_bg())
                .add_modifier(Modifier::BOLD),
        );
        frame.render_stateful_widget(list, chunks[0], &mut state.theme_slot_state);

        if editing_hex {
            let prompt = Paragraph::new(Line::from(vec![
                Span::styled(
                    "hex: #",
                    Style::default()
                        .fg(state.theme.c_accent())
                        .add_modifier(Modifier::ITALIC),
                ),
                Span::styled(
                    format!("{}_", state.theme_hex_input),
                    Style::default()
                        .fg(state.theme.c_ink_primary())
                        .add_modifier(Modifier::ITALIC),
                ),
            ]));
            frame.render_widget(prompt, chunks[1]);
            frame.render_widget(
                Paragraph::new(Span::styled(
                    "enter apply  ·  esc cancel",
                    Style::default()
                        .fg(state.theme.c_ink_muted())
                        .add_modifier(Modifier::ITALIC),
                )),
                chunks[2],
            );
        } else {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    truncate_display_width(
                        "←→ hue · +/- light · enter hex · esc done",
                        chunks[1].width as usize,
                    ),
                    Style::default()
                        .fg(state.theme.c_ink_muted())
                        .add_modifier(Modifier::ITALIC),
                )),
                chunks[1],
            );
        }
    } else {
        // Category tab bar.
        let tab_area = chunks[0];
        let full_labels: Vec<String> = ThemeCategory::ALL
            .iter()
            .map(|&cat| {
                let count = state
                    .theme_presets
                    .iter()
                    .filter(|p| cat == ThemeCategory::All || Theme::category_of(&p.name) == cat)
                    .count();
                format!("{} ({count})", cat.label())
            })
            .collect();
        let full_w: usize = full_labels
            .iter()
            .map(|s| display_width(s))
            .sum::<usize>()
            + 3 * (ThemeCategory::ALL.len().saturating_sub(1));
        let show_counts = full_w <= tab_area.width as usize;
        let mut x_cur = tab_area.x;
        let mut tab_spans: Vec<Span> = Vec::new();
        for (ti, &cat) in ThemeCategory::ALL.iter().enumerate() {
            if ti > 0 {
                tab_spans.push(Span::styled(" · ", Style::default().fg(state.theme.c_border())));
                x_cur = x_cur.saturating_add(3);
            }
            let text = if show_counts {
                full_labels[ti].clone()
            } else {
                cat.label().to_string()
            };
            let tw = display_width(&text) as u16;
            let active = cat == state.theme_category;
            tab_spans.push(Span::styled(
                text,
                Style::default()
                    .fg(if active {
                        state.theme.c_accent()
                    } else {
                        state.theme.c_ink_muted()
                    })
                    .add_modifier(if active {
                        Modifier::BOLD | Modifier::ITALIC
                    } else {
                        Modifier::ITALIC
                    }),
            ));
            state
                .theme_tab_rects
                .push((cat, Rect::new(x_cur, tab_area.y, tw, 1)));
            x_cur = x_cur.saturating_add(tw);
        }
        frame.render_widget(Paragraph::new(Line::from(tab_spans)), tab_area);
        frame.render_widget(
            Paragraph::new(Span::styled(
                "─".repeat(chunks[1].width as usize),
                Style::default().fg(state.theme.c_border()),
            )),
            chunks[1],
        );

        let items: Vec<ListItem> = state
            .theme_filtered
            .iter()
            .filter_map(|&idx| state.theme_presets.get(idx))
            .map(|preset| {
                let is_active = state.theme.name == preset.name;
                let marker = if is_active { "▸ " } else { "  " };
                let name_w = 24usize;
                let name_padded = format!("{:<name_w$}", truncate_display_width(&preset.name, name_w));
                ListItem::new(Line::from(vec![
                    Span::styled(marker, Style::default().fg(state.theme.c_accent())),
                    Span::styled(
                        name_padded,
                        Style::default()
                            .fg(if is_active {
                                state.theme.c_accent()
                            } else {
                                state.theme.c_ink_primary()
                            })
                            .add_modifier(Modifier::ITALIC),
                    ),
                    Span::styled("██", Style::default().fg(preset.c_accent())),
                    Span::raw(" "),
                    Span::styled("██", Style::default().fg(preset.c_secondary())),
                    Span::raw(" "),
                    Span::styled("██", Style::default().fg(preset.c_tertiary())),
                    Span::raw(" "),
                    Span::styled("██", Style::default().fg(preset.c_ink_primary())),
                ]))
            })
            .collect();
        let list = List::new(items).highlight_style(
            Style::default()
                .bg(state.theme.c_selected_bg())
                .add_modifier(Modifier::BOLD),
        );
        frame.render_stateful_widget(list, chunks[2], &mut state.theme_state);

        frame.render_widget(
            Paragraph::new(Span::styled(
                truncate_display_width(
                    "←→ tab · enter apply · c customize · esc cancel",
                    chunks[3].width as usize,
                ),
                Style::default()
                    .fg(state.theme.c_ink_muted())
                    .add_modifier(Modifier::ITALIC),
            )),
            chunks[3],
        );
    }
}

fn render_track_info_overlay(
    frame: &mut Frame,
    area: Rect,
    state: &mut UiState,
    library: &Library,
) {
    let popup_w = 72u16.min(area.width.saturating_sub(4));
    let popup_h = 16u16.min(area.height.saturating_sub(4));
    let x = area.x + (area.width.saturating_sub(popup_w)) / 2;
    let y = area.y + (area.height.saturating_sub(popup_h)) / 2;
    let rect = Rect::new(x, y, popup_w, popup_h);
    state.layout.overlay_rect = rect;
    frame.render_widget(Clear, rect);

    let outer = Block::default()
        .title(Span::styled(
            " track info ",
            Style::default()
                .fg(state.theme.c_accent())
                .add_modifier(Modifier::ITALIC),
        ))
        .title_bottom(
            Line::from(Span::styled(
                " E edit tags · esc close ",
                Style::default()
                    .fg(state.theme.c_ink_muted())
                    .add_modifier(Modifier::ITALIC),
            ))
            .alignment(Alignment::Right),
        )
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(state.theme.c_accent()))
        .padding(Padding::horizontal(1));
    let inner = outer.inner(rect);
    frame.render_widget(outer, rect);

    let Some(track) = state.info_track_idx.and_then(|i| library.tracks().get(i)) else {
        frame.render_widget(
            Paragraph::new("no track selected")
                .style(Style::default().fg(state.theme.c_ink_muted())),
            inner,
        );
        return;
    };

    let art_cols = 20u16;
    let art_rows = inner.height.saturating_sub(2).min(10);
    let show_art = inner.width >= 48 && art_rows >= 4 && track.cover_art_path.is_some();
    let meta_rect = if show_art {
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Length(art_cols + 2), Constraint::Min(10)])
            .split(inner);
        if let Some(cover_path) = &track.cover_art_path {
            let art_y = cols[0].y + inner.height.saturating_sub(art_rows) / 2;
            let art_rect = Rect::new(cols[0].x, art_y, art_cols, art_rows);
            state.layout.art_rect = art_rect;
            state.art_cover_path = Some(cover_path.clone());
            if state.image_protocol == art::ImageProtocol::HalfBlock {
                let cache_hit = state
                    .art_cache
                    .as_ref()
                    .map(|(p, c, r, _)| p == cover_path && *c == art_cols && *r == art_rows)
                    .unwrap_or(false);
                if !cache_hit {
                    if let Some(lines) =
                        art::render_cover_art_lines(cover_path, art_cols, art_rows)
                    {
                        state.art_cache = Some((cover_path.clone(), art_cols, art_rows, lines));
                    }
                }
                if let Some((p, _, _, lines)) = &state.art_cache {
                    if p == cover_path {
                        frame.render_widget(Paragraph::new(lines.clone()), art_rect);
                    }
                }
            } else {
                let cache_hit = state
                    .native_art_cache
                    .as_ref()
                    .map(|(p, _)| p == cover_path)
                    .unwrap_or(false);
                if !cache_hit {
                    if let Some(png) = art::encode_cover_png(cover_path) {
                        state.native_art_cache = Some((cover_path.clone(), png));
                    }
                }
            }
        }
        cols[1]
    } else {
        inner
    };

    let ext = track
        .path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("audio")
        .to_uppercase();
    let size_mb = track.file_size as f64 / (1024.0 * 1024.0);
    let sr = track
        .sample_rate_hz
        .map(|s| format!("{:.1} kHz", s as f64 / 1000.0))
        .unwrap_or_else(|| "—".to_string());
    let br = track
        .bitrate_kbps
        .map(|b| format!("{b} kbps"))
        .unwrap_or_else(|| "—".to_string());
    let ch = match track.channels {
        Some(1) => "mono",
        Some(2) => "stereo",
        Some(_) => "multi",
        None => "—",
    };
    let plays = state.history.play_count(&track.path);
    let rows = vec![
        ("title", track.title.clone()),
        ("artist", track.artist.clone().unwrap_or_else(|| "—".to_string())),
        ("album", track.album.clone().unwrap_or_else(|| "—".to_string())),
        ("genre", track.genre.clone().unwrap_or_else(|| "—".to_string())),
        ("format", format!("{ext} · {br} · {sr} · {ch}")),
        ("size", format!("{size_mb:.2} MB · {plays} plays")),
        ("path", track.path.to_string_lossy().into_owned()),
    ];
    let lines: Vec<Line> = rows
        .into_iter()
        .map(|(k, v)| {
            Line::from(vec![
                Span::styled(format!("{k:<8}"), Style::default().fg(state.theme.c_ink_muted())),
                Span::styled(
                    truncate_display_width(&v, meta_rect.width.saturating_sub(9) as usize),
                    Style::default().fg(state.theme.c_ink_primary()),
                ),
            ])
        })
        .collect();
    let meta_y = meta_rect.y + meta_rect.height.saturating_sub(lines.len() as u16) / 2;
    frame.render_widget(
        Paragraph::new(lines),
        Rect::new(
            meta_rect.x,
            meta_y,
            meta_rect.width,
            meta_rect.height.saturating_sub(meta_y.saturating_sub(meta_rect.y)),
        ),
    );
}

fn compute_lyrics_pane_width(state: &UiState, total_w: u16) -> u16 {
    let desired = if let Some(lyrics) = &state.lyrics {
        let mut widths: Vec<usize> = lyrics
            .lines
            .iter()
            .map(|l| display_width(l.text.trim()))
            .filter(|&w| w > 0)
            .collect();
        if widths.is_empty() {
            28
        } else {
            widths.sort_unstable();
            let p90_idx = (widths.len() * 9 / 10).min(widths.len() - 1);
            (widths[p90_idx] + 6).clamp(24, 44) as u16
        }
    } else {
        30
    };
    let max_pct = if state.show_queue { 32 } else { 38 };
    let cap = (total_w * max_pct / 100).max(20);
    desired.min(cap).max(20)
}

fn render_lyrics_pane(
    frame: &mut Frame,
    area: Rect,
    state: &mut UiState,
    player: &Player,
) {
    state.layout.lyrics_pane_rect = area;

    let title = match &state.lyrics {
        Some(l) if l.synced => format!(" lyrics · {} ", l.source),
        Some(l) => format!(" lyrics · {} ", l.source),
        None => " lyrics ".to_string(),
    };
    let raw_hint = if state.online_lyrics {
        format!(" {} · L hide ", state.lyrics_provider.label())
    } else {
        " local · :lyrics online ".to_string()
    };
    let bottom_hint = truncate_display_width(&raw_hint, area.width.saturating_sub(4) as usize);

    let outer = Block::default()
        .title(Span::styled(
            title,
            Style::default()
                .fg(state.theme.c_accent())
                .add_modifier(Modifier::ITALIC),
        ))
        .title_bottom(
            Line::from(Span::styled(
                bottom_hint,
                Style::default()
                    .fg(state.theme.c_ink_muted())
                    .add_modifier(Modifier::ITALIC),
            ))
            .alignment(Alignment::Right),
        )
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(state.theme.c_border()))
        .padding(Padding::horizontal(1));
    let inner = outer.inner(area);
    frame.render_widget(outer, area);

    if inner.width == 0 || inner.height == 0 {
        return;
    }

    if let Some(lyrics) = &state.lyrics {
        let active = lyrics.active_line_index(player.position());
        let vh = inner.height as usize;
        let lines = build_lyrics_display_lines(
            lyrics,
            active,
            inner.width as usize,
            vh,
            state.lyrics_scroll,
            &state.theme,
        );
        frame.render_widget(Paragraph::new(lines), inner);
    } else {
        let empty_msg = if state.lyrics_loading {
            format!("fetching lyrics ({})…", state.lyrics_provider.label())
        } else if state.online_lyrics {
            "no lyrics found · :lyrics fetch".to_string()
        } else {
            "no local lyrics · :lyrics online on".to_string()
        };
        let top_y = inner.y + inner.height.saturating_sub(2) / 2;
        let msg_rect = Rect::new(inner.x, top_y, inner.width, inner.height.saturating_sub(top_y - inner.y));
        frame.render_widget(
            Paragraph::new(empty_msg)
                .alignment(Alignment::Center)
                .wrap(Wrap { trim: true })
                .style(
                    Style::default()
                        .fg(if state.lyrics_loading {
                            state.theme.c_accent()
                        } else {
                            state.theme.c_ink_muted()
                        })
                        .add_modifier(Modifier::ITALIC),
                ),
            msg_rect,
        );
    }
}

fn render_equalizer_overlay(frame: &mut Frame, area: Rect, state: &mut UiState) {
    let popup_w = 52u16.min(area.width.saturating_sub(4));
    let popup_h = 13u16.min(area.height.saturating_sub(4));
    let x = area.x + (area.width.saturating_sub(popup_w)) / 2;
    let y = area.y + (area.height.saturating_sub(popup_h)) / 2;
    let rect = Rect::new(x, y, popup_w, popup_h);
    state.layout.overlay_rect = rect;
    frame.render_widget(Clear, rect);

    let preset_name = EQ_PRESETS
        .get(state.eq_preset_idx)
        .map(|(n, _)| *n)
        .unwrap_or("Custom");
    let outer = Block::default()
        .title(Span::styled(
            format!(" equalizer · {preset_name} "),
            Style::default()
                .fg(state.theme.c_accent())
                .add_modifier(Modifier::ITALIC),
        ))
        .title_bottom(
            Line::from(Span::styled(
                " ↑/↓ band · ←/→ gain · p preset · 0 flat ",
                Style::default()
                    .fg(state.theme.c_ink_muted())
                    .add_modifier(Modifier::ITALIC),
            ))
            .alignment(Alignment::Center),
        )
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(state.theme.c_accent()))
        .padding(Padding::horizontal(2));
    let inner = outer.inner(rect);
    frame.render_widget(outer, rect);

    if inner.height < 1 || inner.width < 16 {
        return;
    }

    const SLIDER_W: usize = 25; // exact 1 column per dB for -12..=+12
    const CENTER: usize = 12;
    let label_w: usize = 9; // "▸ " (2) + freq (7)
    let value_w: usize = 8; // "  +0 dB" (7-8)
    let content_w = (label_w + SLIDER_W + value_w) as u16;
    let x_off = inner.width.saturating_sub(content_w) / 2;
    let y_off = inner.height.saturating_sub(EQ_FREQS.len() as u16) / 2;
    let slider_w = SLIDER_W
        .min(inner.width.saturating_sub((label_w + value_w) as u16) as usize)
        .max(1);

    let mut lines = Vec::with_capacity(EQ_FREQS.len());
    for (i, freq) in EQ_FREQS.iter().enumerate() {
        let gain = state.eq_bands[i].clamp(-12, 12);
        let selected = i == state.eq_selected_band;
        let row_y = inner.y + y_off + i as u16;
        let slider_x = inner.x + x_off + label_w as u16;
        if row_y < inner.y + inner.height {
            state.layout.eq_slider_rects[i] = Rect::new(slider_x, row_y, slider_w as u16, 1);
        }

        let pos = if slider_w == SLIDER_W {
            (gain + 12) as usize
        } else {
            (((gain + 12) as usize) * slider_w.saturating_sub(1)) / 24
        };
        let center = if slider_w == SLIDER_W {
            CENTER
        } else {
            slider_w / 2
        };

        let active_style = Style::default().fg(if selected {
            state.theme.c_accent()
        } else {
            state.theme.c_secondary()
        });
        let knob_style = if selected {
            Style::default()
                .fg(state.theme.c_accent())
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(state.theme.c_ink_primary())
        };
        let track_style = Style::default().fg(state.theme.c_border());
        let center_style = Style::default().fg(state.theme.c_ink_muted());

        let fg = if selected {
            state.theme.c_accent()
        } else {
            state.theme.c_ink_primary()
        };
        let mut spans = vec![
            Span::styled(
                if selected { "▸ " } else { "  " },
                Style::default().fg(state.theme.c_accent()),
            ),
            Span::styled(format!("{freq:<7}"), Style::default().fg(fg)),
        ];

        let lo = pos.min(center);
        let hi = pos.max(center);
        for p in 0..slider_w {
            if p == pos {
                spans.push(Span::styled("●", knob_style));
            } else if p >= lo && p <= hi {
                spans.push(Span::styled("━", active_style));
            } else if p == center {
                spans.push(Span::styled("┼", center_style));
            } else {
                spans.push(Span::styled("─", track_style));
            }
        }

        spans.push(Span::styled(
            format!("  {gain:+3} dB"),
            Style::default().fg(if selected {
                state.theme.c_ink_primary()
            } else {
                state.theme.c_ink_muted()
            }),
        ));
        lines.push(Line::from(spans));
    }

    frame.render_widget(
        Paragraph::new(lines),
        Rect::new(
            inner.x + x_off,
            inner.y + y_off,
            inner.width.saturating_sub(x_off),
            inner.height.saturating_sub(y_off),
        ),
    );
}

fn render_audio_devices_overlay(frame: &mut Frame, area: Rect, state: &mut UiState) {
    let popup_w = 60u16.min(area.width.saturating_sub(4));
    let popup_h = 16u16.min(area.height.saturating_sub(4));
    let x = area.x + (area.width.saturating_sub(popup_w)) / 2;
    let y = area.y + (area.height.saturating_sub(popup_h)) / 2;
    let rect = Rect::new(x, y, popup_w, popup_h);
    state.layout.overlay_rect = rect;
    frame.render_widget(Clear, rect);

    let outer = Block::default()
        .title(Span::styled(
            " audio output ",
            Style::default()
                .fg(state.theme.c_accent())
                .add_modifier(Modifier::ITALIC),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(state.theme.c_accent()))
        .padding(Padding::horizontal(1));
    let inner = outer.inner(rect);
    frame.render_widget(outer, rect);

    let items: Vec<ListItem> = state
        .audio_devices
        .iter()
        .map(|d| {
            let active = d.name == state.current_audio_device;
            ListItem::new(Line::from(vec![
                Span::styled(
                    if active { "▸ " } else { "  " },
                    Style::default().fg(state.theme.c_accent()),
                ),
                Span::styled(
                    truncate_display_width(&d.description, inner.width.saturating_sub(4) as usize),
                    Style::default().fg(if active {
                        state.theme.c_accent()
                    } else {
                        state.theme.c_ink_primary()
                    }),
                ),
            ]))
        })
        .collect();
    state.layout.overlay_list_inner = inner;
    let list = List::new(items).highlight_style(
        Style::default()
            .bg(state.theme.c_selected_bg())
            .add_modifier(Modifier::BOLD),
    );
    frame.render_stateful_widget(list, inner, &mut state.audio_device_state);
}

fn render_tag_editor_overlay(frame: &mut Frame, area: Rect, state: &mut UiState) {
    let popup_w = 58u16.min(area.width.saturating_sub(4));
    let popup_h = 13u16.min(area.height.saturating_sub(4));
    let x = area.x + (area.width.saturating_sub(popup_w)) / 2;
    let y = area.y + (area.height.saturating_sub(popup_h)) / 2;
    let rect = Rect::new(x, y, popup_w, popup_h);
    state.layout.overlay_rect = rect;
    frame.render_widget(Clear, rect);

    let outer = Block::default()
        .title(Span::styled(
            " edit tags ",
            Style::default()
                .fg(state.theme.c_accent())
                .add_modifier(Modifier::ITALIC),
        ))
        .title_bottom(
            Line::from(Span::styled(
                " tab next · enter save · esc cancel ",
                Style::default()
                    .fg(state.theme.c_ink_muted())
                    .add_modifier(Modifier::ITALIC),
            ))
            .alignment(Alignment::Center),
        )
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(state.theme.c_accent()))
        .padding(Padding::horizontal(2));
    let inner = outer.inner(rect);
    frame.render_widget(outer, rect);

    let val_budget = inner.width.saturating_sub(12) as usize;
    let lines: Vec<Line> = TAG_FIELD_LABELS
        .iter()
        .enumerate()
        .map(|(i, label)| {
            let focused = i == state.tag_edit_focus;
            let raw = state.tag_edit_fields[i].as_str();
            let shown = if focused {
                let avail = val_budget.saturating_sub(1);
                if display_width(raw) <= avail {
                    format!("{raw}_")
                } else {
                    let mut rev_out = String::new();
                    let mut used = 0usize;
                    let limit = avail.saturating_sub(1);
                    for ch in raw.chars().rev() {
                        let mut buf = [0u8; 4];
                        let cw = display_width(ch.encode_utf8(&mut buf));
                        if used + cw > limit {
                            break;
                        }
                        rev_out.push(ch);
                        used += cw;
                    }
                    let tail: String = rev_out.chars().rev().collect();
                    format!("…{tail}_")
                }
            } else {
                truncate_display_width(raw, val_budget)
            };
            Line::from(vec![
                Span::styled(
                    if focused { "▸ " } else { "  " },
                    Style::default().fg(state.theme.c_accent()),
                ),
                Span::styled(
                    format!("{label:<9}"),
                    Style::default().fg(state.theme.c_ink_muted()),
                ),
                Span::styled(
                    shown,
                    Style::default().fg(if focused {
                        state.theme.c_ink_primary()
                    } else {
                        state.theme.c_secondary()
                    }),
                ),
            ])
        })
        .collect();
    let y_off = inner.height.saturating_sub(lines.len() as u16) / 2;
    frame.render_widget(
        Paragraph::new(lines),
        Rect::new(inner.x, inner.y + y_off, inner.width, inner.height.saturating_sub(y_off)),
    );
}

fn render_command_palette_overlay(frame: &mut Frame, area: Rect, state: &mut UiState) {
    let popup_w = 64u16.min(area.width.saturating_sub(4));
    let popup_h = 18u16.min(area.height.saturating_sub(4));
    let x = area.x + (area.width.saturating_sub(popup_w)) / 2;
    let y = area.y + (area.height.saturating_sub(popup_h)) / 2;
    let rect = Rect::new(x, y, popup_w, popup_h);
    state.layout.overlay_rect = rect;
    frame.render_widget(Clear, rect);

    let outer = Block::default()
        .title(Span::styled(
            " commands ",
            Style::default()
                .fg(state.theme.c_accent())
                .add_modifier(Modifier::ITALIC),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(state.theme.c_accent()))
        .padding(Padding::horizontal(1));
    let inner = outer.inner(rect);
    frame.render_widget(outer, rect);

    if inner.height < 4 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(1),
        ])
        .split(inner);

    let input_line = if state.palette_query.is_empty() {
        Line::from(vec![
            Span::styled(": ", Style::default().fg(state.theme.c_accent())),
            Span::styled(
                "type a command, theme, EQ preset, or playlist…",
                Style::default()
                    .fg(state.theme.c_ink_muted())
                    .add_modifier(Modifier::ITALIC),
            ),
        ])
    } else {
        Line::from(vec![
            Span::styled(": ", Style::default().fg(state.theme.c_accent())),
            Span::styled(
                format!("{}_", state.palette_query),
                Style::default().fg(state.theme.c_ink_primary()),
            ),
        ])
    };
    frame.render_widget(Paragraph::new(input_line), chunks[0]);
    frame.render_widget(
        Paragraph::new("─".repeat(chunks[1].width as usize))
            .style(Style::default().fg(state.theme.c_border())),
        chunks[1],
    );

    let w = chunks[2].width as usize;
    let items: Vec<ListItem> = if state.palette_filtered.is_empty() {
        vec![ListItem::new(Line::from(Span::styled(
            "  no matching commands",
            Style::default()
                .fg(state.theme.c_ink_muted())
                .add_modifier(Modifier::ITALIC),
        )))]
    } else {
        state
            .palette_filtered
            .iter()
            .filter_map(|&idx| state.palette_items.get(idx))
            .map(|item| {
                let hw = display_width(&item.hint);
                let lw = w.saturating_sub(hw + 4);
                ListItem::new(Line::from(vec![
                    Span::raw("  "),
                    Span::styled(
                        pad_to_display_width(&item.label, lw),
                        Style::default().fg(state.theme.c_ink_primary()),
                    ),
                    Span::styled(
                        format!(" {}", item.hint),
                        Style::default()
                            .fg(state.theme.c_ink_muted())
                            .add_modifier(Modifier::ITALIC),
                    ),
                ]))
            })
            .collect()
    };

    state.layout.overlay_list_inner = chunks[2];
    let list = List::new(items).highlight_style(
        Style::default()
            .bg(state.theme.c_selected_bg())
            .add_modifier(Modifier::BOLD),
    );
    frame.render_stateful_widget(list, chunks[2], &mut state.palette_state);
}

fn render_reset_confirm_overlay(frame: &mut Frame, area: Rect, state: &mut UiState) {
    let w = 64u16.min(area.width.saturating_sub(2));
    let h = 10u16.min(area.height.saturating_sub(2));
    if w < 24 || h < 7 {
        return;
    }
    let modal = Rect::new(
        area.x + (area.width.saturating_sub(w)) / 2,
        area.y + (area.height.saturating_sub(h)) / 2,
        w,
        h,
    );
    state.layout.overlay_rect = modal;
    frame.render_widget(Clear, modal);

    let step = state.reset_confirm_step;
    let (title, border_color, lines) = if step < 2 {
        (
            " reset reverie · step 1/2 ",
            state.theme.c_border(),
            vec![
                Line::from(""),
                Line::from(Span::styled(
                    "Reset player and delete all cache, config & data?",
                    Style::default()
                        .fg(state.theme.c_ink_primary())
                        .add_modifier(Modifier::BOLD),
                )),
                Line::from(Span::styled(
                    "Clears index, covers, themes & playlists.",
                    Style::default().fg(state.theme.c_ink_muted()),
                )),
                Line::from(Span::styled(
                    "(Your music files are never touched.)",
                    Style::default()
                        .fg(state.theme.c_ink_muted())
                        .add_modifier(Modifier::ITALIC),
                )),
                Line::from(""),
                Line::from(vec![
                    Span::styled("y / Enter", Style::default().fg(state.theme.c_accent())),
                    Span::styled(" continue   ·   ", Style::default().fg(state.theme.c_ink_muted())),
                    Span::styled("n / Esc", Style::default().fg(state.theme.c_ink_primary())),
                    Span::styled(" cancel", Style::default().fg(state.theme.c_ink_muted())),
                ]),
            ],
        )
    } else {
        (
            " confirm reset · step 2/2 ",
            state.theme.c_accent(),
            vec![
                Line::from(""),
                Line::from(Span::styled(
                    "Are you sure? This cannot be undone.",
                    Style::default()
                        .fg(state.theme.c_accent())
                        .add_modifier(Modifier::BOLD),
                )),
                Line::from(Span::styled(
                    "All reverie caches, settings & playlists will be deleted.",
                    Style::default().fg(state.theme.c_ink_primary()),
                )),
                Line::from(""),
                Line::from(""),
                Line::from(vec![
                    Span::styled(
                        "y / Enter",
                        Style::default()
                            .fg(state.theme.c_accent())
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(" YES, RESET NOW   ·   ", Style::default().fg(state.theme.c_ink_muted())),
                    Span::styled("n / Esc", Style::default().fg(state.theme.c_ink_primary())),
                    Span::styled(" cancel", Style::default().fg(state.theme.c_ink_muted())),
                ]),
            ],
        )
    };

    let block = Block::default()
        .title(Span::styled(
            title,
            Style::default()
                .fg(border_color)
                .add_modifier(Modifier::ITALIC),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border_color));
    let inner = block.inner(modal);
    frame.render_widget(block, modal);
    frame.render_widget(
        Paragraph::new(lines)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true }),
        inner,
    );
}

fn render_command_line_bar(frame: &mut Frame, area: Rect, state: &mut UiState) {
    if area.height < 3 || area.width < 12 {
        return;
    }
    // Neovim (noice.nvim) floating top-center command bar.
    let popup_w = 60u16.min(area.width.saturating_sub(4));
    let x = area.x + (area.width.saturating_sub(popup_w)) / 2;
    let y = area.y + 2u16.min(area.height.saturating_sub(3));
    let bar_rect = Rect::new(x, y, popup_w, 3);

    frame.render_widget(Clear, bar_rect);
    let bar_block = Block::default()
        .title(Span::styled(
            " command ",
            Style::default()
                .fg(state.theme.c_accent())
                .add_modifier(Modifier::ITALIC),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(state.theme.c_accent()))
        .padding(Padding::horizontal(1));
    let bar_inner = bar_block.inner(bar_rect);
    frame.render_widget(bar_block, bar_rect);

    let ghost = if !state.cmd_input.is_empty() {
        let lower_in = state.cmd_input.to_lowercase();
        let input_chars = state.cmd_input.chars().count();
        state
            .cmd_suggestions
            .first()
            .and_then(|s| {
                let cmd_lower = s.command.to_lowercase();
                let cmd_chars = s.command.chars().count();
                if cmd_lower.starts_with(&lower_in) && cmd_chars > input_chars {
                    Some(s.command.chars().skip(input_chars).collect::<String>())
                } else {
                    None
                }
            })
            .unwrap_or_default()
    } else {
        String::new()
    };

    let bar_line = Line::from(vec![
        Span::styled(
            ": ",
            Style::default()
                .fg(state.theme.c_accent())
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            state.cmd_input.clone(),
            Style::default().fg(state.theme.c_ink_primary()),
        ),
        Span::styled("_", Style::default().fg(state.theme.c_accent())),
        Span::styled(
            ghost,
            Style::default()
                .fg(state.theme.c_ink_muted())
                .add_modifier(Modifier::ITALIC),
        ),
    ]);
    frame.render_widget(Paragraph::new(bar_line), bar_inner);

    // Wildmenu drops down cleanly right below the top-center bar.
    let avail_below = (area.y + area.height).saturating_sub(bar_rect.y + bar_rect.height + 1);
    let show_menu = !state.cmd_suggestions.is_empty()
        && (!state.cmd_input.is_empty() || state.cmd_selected.is_some())
        && avail_below >= 3;

    if show_menu {
        let menu_rows = state
            .cmd_suggestions
            .len()
            .min(6)
            .min(avail_below.saturating_sub(2) as usize) as u16;
        let menu_h = menu_rows + 2;
        let menu_y = bar_rect.y + bar_rect.height;
        let menu_rect = Rect::new(x, menu_y, popup_w, menu_h);
        frame.render_widget(Clear, menu_rect);
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(state.theme.c_border()))
            .padding(Padding::horizontal(1));
        let inner = block.inner(menu_rect);
        frame.render_widget(block, menu_rect);

        let w = inner.width as usize;
        let sel = state.cmd_selected;
        let visible = menu_rows as usize;
        let scroll_start = sel
            .map(|s| s.saturating_sub(visible.saturating_sub(1)))
            .unwrap_or(0);
        state.cmd_menu_offset = scroll_start;
        let mut lines = Vec::with_capacity(visible);
        for (i, s) in state
            .cmd_suggestions
            .iter()
            .enumerate()
            .skip(scroll_start)
            .take(visible)
        {
            let is_sel = sel == Some(i);
            let dw = display_width(&s.desc);
            let cw = w.saturating_sub(dw + 3);
            let line = Line::from(vec![
                Span::styled(
                    pad_to_display_width(&format!(":{}", s.command), cw),
                    Style::default()
                        .fg(if is_sel {
                            state.theme.c_accent()
                        } else {
                            state.theme.c_ink_primary()
                        })
                        .add_modifier(if is_sel {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ),
                Span::raw("  "),
                Span::styled(
                    s.desc.clone(),
                    Style::default()
                        .fg(state.theme.c_ink_muted())
                        .add_modifier(Modifier::ITALIC),
                ),
            ])
            .style(if is_sel {
                Style::default().bg(state.theme.c_selected_bg())
            } else {
                Style::default()
            });
            lines.push(line);
        }
        frame.render_widget(Paragraph::new(lines), inner);
        state.layout.overlay_list_inner = inner;
        state.layout.overlay_rect = Rect::new(x, y, popup_w, bar_rect.height + menu_h);
    } else {
        state.layout.overlay_list_inner = Rect::default();
        state.layout.overlay_rect = bar_rect;
        state.cmd_menu_offset = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Track;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn sample_library() -> Library {
        let mut lib = Library::default();
        lib.add_track(Track {
            path: PathBuf::from("/music/dawn.flac"),
            title: "Dawn".to_string(),
            artist: Some("Nujabes".to_string()),
            album: Some("Modal Soul".to_string()),
            album_artist: None,
            genre: None,
            track_number: Some(1),
            duration_ms: 215_000,
            mtime_secs: 0,
            file_size: 0,
            cover_art_path: None,
            bitrate_kbps: None,
            sample_rate_hz: None,
            channels: None,
        });
        lib.add_track(Track {
            path: PathBuf::from("/music/rain.mp3"),
            title: "Rainy Day".to_string(),
            artist: None,
            album: None,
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
        });
        lib
    }

    #[test]
    fn ansi_logo_strips_sgr_codes_and_preserves_colors() {
        for &raw in WORDMARK_ANSI {
            let line = parse_ansi_logo_line(raw, &Theme::default());
            assert!(!line.spans.is_empty());
            let joined: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
            assert!(!joined.contains("[0;"));
            assert!(!joined.contains("[0m"));
        }
    }

    #[test]
    fn ui_state_filters_and_clamps_selection() {
        let lib = sample_library();
        let mut state = UiState::new(lib.len(), lib.len());
        assert_eq!(state.filtered_library, vec![0, 1]);

        state.search_query = "rain".to_string();
        state.update_filter(&lib);
        assert_eq!(state.filtered_library, vec![1]);
        assert_eq!(state.selected_library_track_index(), Some(1));

        state.search_query = "nomatch".to_string();
        state.update_filter(&lib);
        assert!(state.filtered_library.is_empty());
        assert_eq!(state.selected_library_track_index(), None);
    }

    #[test]
    fn status_message_holds_fades_and_expires() {
        let mut state = UiState::new(0, 0);
        state.status_message = Some(("viz 60 fps".to_string(), Instant::now()));
        assert_eq!(state.status_display(), Some(("viz 60 fps", state.theme.c_accent())));
        assert!(!state.tick_status());

        state.status_message = Some((
            "viz 60 fps".to_string(),
            Instant::now() - Duration::from_millis(5500),
        ));
        let faded = state.status_display();
        assert!(faded.is_some());
        assert_ne!(faded.map(|(_, c)| c), Some(state.theme.c_accent()));
        assert!(state.tick_status());

        state.status_message = Some((
            "viz 60 fps".to_string(),
            Instant::now() - Duration::from_millis(6300),
        ));
        assert_eq!(state.status_display(), None);
        assert!(state.tick_status());
        assert!(state.status_message.is_none());
    }

    #[test]
    fn browser_fuzzy_filter_works_and_hides_parent_when_searching() {
        let mut state = UiState::new(0, 0);
        state.browser_entries = vec![
            BrowserEntry {
                name: "open this folder".to_string(),
                path: PathBuf::from("/home"),
                kind: BrowserEntryKind::OpenCurrent,
                track_count: None,
            },
            BrowserEntry {
                name: "..".to_string(),
                path: PathBuf::from("/"),
                kind: BrowserEntryKind::Parent,
                track_count: None,
            },
            BrowserEntry {
                name: "Music".to_string(),
                path: PathBuf::from("/home/Music"),
                kind: BrowserEntryKind::SubDir,
                track_count: Some(12),
            },
            BrowserEntry {
                name: "Downloads".to_string(),
                path: PathBuf::from("/home/Downloads"),
                kind: BrowserEntryKind::SubDir,
                track_count: None,
            },
        ];
        state.update_browser_filter();
        assert_eq!(state.browser_filtered.len(), 4);

        state.browser_query = "mus".to_string();
        state.update_browser_filter();
        assert_eq!(
            state.selected_browser_entry().map(|e| e.name.as_str()),
            Some("Music")
        );
    }

    #[test]
    fn scroll_keeps_selection_inside_viewport() {
        let mut state = UiState::new(30, 0);
        state.layout.library_list_inner = Rect::new(0, 0, 40, 10);
        state.library_state.select(Some(0));

        state.scroll_library(5);
        assert_eq!(state.library_state.offset(), 5);
        assert_eq!(state.library_state.selected(), Some(5));

        state.scroll_library(-2);
        assert_eq!(state.library_state.offset(), 3);
        assert_eq!(state.library_state.selected(), Some(5));
    }

    #[test]
    fn render_smoke_all_screens_and_overlays() -> anyhow::Result<()> {
        let lib = sample_library();
        let mut player = Player::new()?;
        for p in lib.paths() {
            player.queue_mut().add(p);
        }
        let mut state = UiState::new(lib.len(), player.queue().len());
        state.home_items = vec![HomeItem::Browse, HomeItem::Playlists, HomeItem::Quit];
        state.source_label = "music".to_string();

        state.viz_bars = vec![0.1, 0.5, 0.9, 0.3, 0.7, 0.2];
        for (w, h, screen, show_q, show_v, mode) in [
            (100, 30, Screen::Home, false, false, InputMode::Normal),
            (40, 14, Screen::Home, false, false, InputMode::Normal),
            (100, 30, Screen::Player, false, false, InputMode::Normal),
            (100, 30, Screen::Player, false, true, InputMode::Normal),
            (100, 30, Screen::Player, true, true, InputMode::Normal),
            (60, 18, Screen::Player, true, false, InputMode::Normal),
            (90, 24, Screen::Player, false, false, InputMode::Search),
            (90, 24, Screen::Player, false, false, InputMode::Help),
            (90, 24, Screen::Player, false, false, InputMode::Playlists),
            (90, 24, Screen::Home, false, false, InputMode::Browse),
            (90, 24, Screen::Home, false, false, InputMode::BrowseSearch),
            (90, 24, Screen::Home, false, false, InputMode::Themes),
            (90, 24, Screen::Home, false, false, InputMode::ThemeCustom),
            (90, 24, Screen::Player, false, false, InputMode::TrackInfo),
            (90, 24, Screen::Player, false, false, InputMode::Equalizer),
            (90, 24, Screen::Player, false, false, InputMode::AudioDevices),
            (90, 24, Screen::Player, false, false, InputMode::TagEdit),
            (90, 24, Screen::Player, false, false, InputMode::CommandPalette),
            (90, 24, Screen::Player, false, false, InputMode::CommandLine),
            (90, 24, Screen::Player, false, false, InputMode::ResetConfirm),
        ] {
            state.screen = screen;
            state.show_queue = show_q;
            state.show_visualizer = show_v;
            state.mode = mode;
            let backend = TestBackend::new(w, h);
            let mut terminal = Terminal::new(backend)?;
            terminal.draw(|f| render(f, &mut state, &player, &lib))?;
            if matches!(mode, InputMode::Browse | InputMode::BrowseSearch) {
                assert!(state.layout.overlay_rect.width > 0);
                assert!(state.layout.overlay_list_inner.height > 0);
                assert!(state.layout.overlay_search_bar.width > 0);
            } else if mode == InputMode::Playlists {
                assert!(state.layout.overlay_rect.width > 0);
                assert!(state.layout.overlay_list_inner.height > 0);
            }
        }
        Ok(())
    }

    #[test]
    fn wrap_text_lines_and_highlight_spans_work() {
        let wrapped = wrap_text_lines("That is the way everyday goes", 12);
        assert!(wrapped.len() >= 3);
        for line in &wrapped {
            assert!(display_width(line) <= 12);
        }

        let base = Style::default().fg(Color::White);
        let hit = Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD);
        let spans = highlight_padded_spans("Pink + White", 15, "pink", base, hit);
        assert!(spans.iter().any(|s| s.style == hit && s.content.as_ref() == "Pink"));
        let joined: String = spans.iter().map(|s| s.content.as_ref()).collect();
        assert_eq!(display_width(&joined), 15);
    }

    #[test]
    fn highlight_padded_spans_handles_multichar_lowercase() {
        let base = Style::default().fg(Color::White);
        let hit = Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD);
        let spans = highlight_padded_spans("İstanbul Night", 16, "night", base, hit);
        assert!(spans.iter().any(|s| s.style == hit && s.content.as_ref() == "Night"));
        let joined: String = spans.iter().map(|s| s.content.as_ref()).collect();
        assert_eq!(display_width(&joined), 16);
        assert!(joined.starts_with("İstanbul Night"));
    }
}
