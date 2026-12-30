//! Keyboard and mouse input mapping for normal, search, and help modes.

pub mod ex;
pub mod mouse;

use std::collections::HashMap;

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

pub use ex::{ExCommand, ExSuggestion, SleepArg, ex_completions, parse_ex_command};
pub use mouse::{MouseAction, MouseState};

/// Active input mode controlling how keystrokes are interpreted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InputMode {
    #[default]
    Normal,
    Search,
    Help,
    Playlists,
    PlaylistCreate,
    Browse,
    BrowseSearch,
    Themes,
    ThemeCustom,
    ThemeHexEdit,
    TrackInfo,
    Lyrics,
    Equalizer,
    AudioDevices,
    TagEdit,
    CommandPalette,
    CommandLine,
    ResetConfirm,
}

/// High-level user actions produced by keyboard input.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    Quit,
    MoveUp,
    MoveDown,
    PageUp,
    PageDown,
    GoTop,
    GoBottom,
    SeekBackward(f64),
    SeekForward(f64),
    PlaySelected,
    TogglePause,
    Stop,
    NextTrack,
    PrevTrack,
    VolumeUp,
    VolumeDown,
    RateUp,
    RateDown,
    ToggleShuffle,
    CycleRepeat,
    SwitchPane,
    AddToQueue,
    RemoveFromQueue,
    MoveQueueUp,
    MoveQueueDown,
    OpenSearch,
    CloseOverlay,
    SearchChar(char),
    SearchBackspace,
    SearchConfirm,
    OpenPlaylists,
    PlaylistLoad,
    PlaylistNew,
    PlaylistOverwrite,
    PlaylistDelete,
    PlaylistNameChar(char),
    PlaylistNameBackspace,
    PlaylistNameConfirm,
    OpenBrowser,
    GoHome,
    ToggleQueue,
    ToggleVisualizer,
    CycleVisualizerFps,
    BrowserEnter,
    BrowserUpDir,
    BrowserSelectCurrentDir,
    BrowseSearchOpen,
    BrowseSearchChar(char),
    BrowseSearchBackspace,
    BrowseSearchConfirm,
    OpenThemes,
    ThemeApply,
    ThemePrevCategory,
    ThemeNextCategory,
    ThemeCustomize,
    ThemeHueLeft,
    ThemeHueRight,
    ThemeDarken,
    ThemeBrighten,
    ThemeEditHex,
    ThemeHexChar(char),
    ThemeHexBackspace,
    ThemeHexConfirm,
    SetLibraryView(u8),
    CycleSort,
    ToggleFavorite,
    OpenTagEditor,
    OpenTrackInfo,
    ToggleLyrics,
    ToggleLyricsWithVisualizer,
    ToggleOnlineLyrics,
    CycleLyricsProvider,
    RefetchLyrics,
    ToggleMute,
    PlayNext,
    ClearQueue,
    CycleAbLoop,
    CycleSleepTimer,
    CycleCrossfade,
    OpenEqualizer,
    CycleReplayGain,
    OpenAudioDevices,
    ToggleNotifications,
    RescanLibrary,
    CategoryBack,
    PlaylistExportM3u,
    PlaylistImportM3u,
    EqPrevBand,
    EqNextBand,
    EqGainUp,
    EqGainDown,
    EqCyclePreset,
    EqReset,
    AudioDeviceSelect,
    TagNextField,
    TagPrevField,
    TagChar(char),
    TagBackspace,
    TagSave,
    ToggleZen,
    ToggleChameleon,
    OpenCommandPalette,
    PaletteChar(char),
    PaletteBackspace,
    PaletteConfirm,
    OpenCommandLine,
    CmdChar(char),
    CmdBackspace,
    CmdTab,
    CmdBackTab,
    CmdHistoryUp,
    CmdHistoryDown,
    CmdSubmit,
    OpenResetConfirm,
    ConfirmReset,
    ToggleHelp,
    None,
}

fn key_event_to_config_string(key: KeyEvent) -> Option<String> {
    let KeyCode::Char(c) = key.code else {
        return None;
    };
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        Some(format!("Ctrl+{c}"))
    } else if key.modifiers.contains(KeyModifiers::ALT) {
        Some(format!("Alt+{c}"))
    } else {
        Some(c.to_string())
    }
}

fn parse_action_name(name: &str) -> Option<Action> {
    match name.trim().to_lowercase().as_str() {
        "play_pause" | "toggle_pause" => Some(Action::TogglePause),
        "stop" => Some(Action::Stop),
        "next" => Some(Action::NextTrack),
        "prev" | "previous" => Some(Action::PrevTrack),
        "shuffle" | "toggle_shuffle" => Some(Action::ToggleShuffle),
        "repeat" | "cycle_repeat" => Some(Action::CycleRepeat),
        "mute" | "toggle_mute" => Some(Action::ToggleMute),
        "favorite" | "toggle_favorite" => Some(Action::ToggleFavorite),
        "lyrics" | "toggle_lyrics" => Some(Action::ToggleLyrics),
        "info" | "track_info" => Some(Action::OpenTrackInfo),
        "equalizer" | "eq" => Some(Action::OpenEqualizer),
        "audio_devices" | "devices" => Some(Action::OpenAudioDevices),
        "sleep_timer" | "sleep" => Some(Action::CycleSleepTimer),
        "crossfade" => Some(Action::CycleCrossfade),
        "replaygain" => Some(Action::CycleReplayGain),
        "ab_loop" => Some(Action::CycleAbLoop),
        "sort" | "cycle_sort" => Some(Action::CycleSort),
        "rescan" => Some(Action::RescanLibrary),
        "notifications" => Some(Action::ToggleNotifications),
        "visualizer" => Some(Action::ToggleVisualizer),
        "queue" | "toggle_queue" => Some(Action::ToggleQueue),
        "clear_queue" => Some(Action::ClearQueue),
        "play_next" => Some(Action::PlayNext),
        "tag_edit" => Some(Action::OpenTagEditor),
        "themes" => Some(Action::OpenThemes),
        "playlists" => Some(Action::OpenPlaylists),
        "search" => Some(Action::OpenSearch),
        "home" => Some(Action::GoHome),
        "help" => Some(Action::ToggleHelp),
        "zen" => Some(Action::ToggleZen),
        "chameleon" => Some(Action::ToggleChameleon),
        "palette" | "command_palette" => Some(Action::OpenCommandPalette),
        "quit" => Some(Action::Quit),
        _ => None,
    }
}

/// Maps a crossterm [`KeyEvent`] into an [`Action`] according to the active [`InputMode`].
#[allow(dead_code)]
pub fn map_key_event(key: KeyEvent, mode: InputMode) -> Action {
    let empty = HashMap::new();
    map_key_event_with_overrides(key, mode, &empty)
}

/// Maps a [`KeyEvent`] with optional normal-mode keybinding overrides from `config.json`.
pub fn map_key_event_with_overrides(
    key: KeyEvent,
    mode: InputMode,
    overrides: &HashMap<String, String>,
) -> Action {
    if key.kind != KeyEventKind::Press {
        return Action::None;
    }

    if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('c')) {
        return Action::Quit;
    }
    if key.modifiers.contains(KeyModifiers::CONTROL)
        && matches!(key.code, KeyCode::Char('p'))
        && mode != InputMode::CommandPalette
        && mode != InputMode::ResetConfirm
    {
        return Action::OpenCommandPalette;
    }

    if mode == InputMode::Normal && !overrides.is_empty() {
        if let Some(key_str) = key_event_to_config_string(key) {
            if let Some(action_name) = overrides.get(&key_str) {
                if let Some(action) = parse_action_name(action_name) {
                    return action;
                }
            }
        }
    }

    match mode {
        InputMode::Search => match key.code {
            KeyCode::Esc => Action::CloseOverlay,
            KeyCode::Enter => Action::SearchConfirm,
            KeyCode::Backspace => Action::SearchBackspace,
            KeyCode::Up => Action::MoveUp,
            KeyCode::Down => Action::MoveDown,
            KeyCode::Char(c)
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                Action::SearchChar(c)
            }
            _ => Action::None,
        },
        InputMode::Help => match key.code {
            KeyCode::Esc | KeyCode::Char('?') | KeyCode::Char('q') | KeyCode::Enter => {
                Action::CloseOverlay
            }
            KeyCode::Char('j') | KeyCode::Down => Action::MoveDown,
            KeyCode::Char('k') | KeyCode::Up => Action::MoveUp,
            KeyCode::PageDown => Action::PageDown,
            KeyCode::PageUp => Action::PageUp,
            _ => Action::None,
        },
        InputMode::Playlists => match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('P') => Action::CloseOverlay,
            KeyCode::Char('j') | KeyCode::Down => Action::MoveDown,
            KeyCode::Char('k') | KeyCode::Up => Action::MoveUp,
            KeyCode::PageDown => Action::PageDown,
            KeyCode::PageUp => Action::PageUp,
            KeyCode::Char('g') | KeyCode::Home => Action::GoTop,
            KeyCode::Char('G') | KeyCode::End => Action::GoBottom,
            KeyCode::Enter => Action::PlaylistLoad,
            KeyCode::Char('c') | KeyCode::Char('n') => Action::PlaylistNew,
            KeyCode::Char('w') | KeyCode::Char('s') => Action::PlaylistOverwrite,
            KeyCode::Char('d') | KeyCode::Delete => Action::PlaylistDelete,
            KeyCode::Char('e') => Action::PlaylistExportM3u,
            KeyCode::Char('i') => Action::PlaylistImportM3u,
            _ => Action::None,
        },
        InputMode::PlaylistCreate => match key.code {
            KeyCode::Esc => Action::CloseOverlay,
            KeyCode::Enter => Action::PlaylistNameConfirm,
            KeyCode::Backspace => Action::PlaylistNameBackspace,
            KeyCode::Char(c)
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                Action::PlaylistNameChar(c)
            }
            _ => Action::None,
        },
        InputMode::Browse => match key.code {
            KeyCode::Esc | KeyCode::Char('q') => Action::CloseOverlay,
            KeyCode::Char('/') => Action::BrowseSearchOpen,
            KeyCode::Char('j') | KeyCode::Down => Action::MoveDown,
            KeyCode::Char('k') | KeyCode::Up => Action::MoveUp,
            KeyCode::PageDown => Action::PageDown,
            KeyCode::PageUp => Action::PageUp,
            KeyCode::Char('g') | KeyCode::Home => Action::GoTop,
            KeyCode::Char('G') | KeyCode::End => Action::GoBottom,
            KeyCode::Enter | KeyCode::Char('l') | KeyCode::Right => Action::BrowserEnter,
            KeyCode::Backspace | KeyCode::Char('h') | KeyCode::Left => Action::BrowserUpDir,
            KeyCode::Char(' ') | KeyCode::Char('o') => Action::BrowserSelectCurrentDir,
            _ => Action::None,
        },
        InputMode::BrowseSearch => match key.code {
            KeyCode::Esc => Action::CloseOverlay,
            KeyCode::Enter => Action::BrowseSearchConfirm,
            KeyCode::Backspace => Action::BrowseSearchBackspace,
            KeyCode::Up => Action::MoveUp,
            KeyCode::Down => Action::MoveDown,
            KeyCode::Char(c)
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                Action::BrowseSearchChar(c)
            }
            _ => Action::None,
        },
        InputMode::Themes => match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('t') => Action::CloseOverlay,
            KeyCode::Char('j') | KeyCode::Down => Action::MoveDown,
            KeyCode::Char('k') | KeyCode::Up => Action::MoveUp,
            KeyCode::PageDown => Action::PageDown,
            KeyCode::PageUp => Action::PageUp,
            KeyCode::Char('g') | KeyCode::Home => Action::GoTop,
            KeyCode::Char('G') | KeyCode::End => Action::GoBottom,
            KeyCode::Left | KeyCode::Char('h') | KeyCode::BackTab => Action::ThemePrevCategory,
            KeyCode::Right | KeyCode::Char('l') | KeyCode::Tab => Action::ThemeNextCategory,
            KeyCode::Enter => Action::ThemeApply,
            KeyCode::Char('c') => Action::ThemeCustomize,
            _ => Action::None,
        },
        InputMode::ThemeCustom => match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('t') => Action::CloseOverlay,
            KeyCode::Char('j') | KeyCode::Down => Action::MoveDown,
            KeyCode::Char('k') | KeyCode::Up => Action::MoveUp,
            KeyCode::Char('h') | KeyCode::Left => Action::ThemeHueLeft,
            KeyCode::Char('l') | KeyCode::Right => Action::ThemeHueRight,
            KeyCode::Char('-') => Action::ThemeDarken,
            KeyCode::Char('+') | KeyCode::Char('=') => Action::ThemeBrighten,
            KeyCode::Enter => Action::ThemeEditHex,
            _ => Action::None,
        },
        InputMode::ThemeHexEdit => match key.code {
            KeyCode::Esc => Action::CloseOverlay,
            KeyCode::Enter => Action::ThemeHexConfirm,
            KeyCode::Backspace => Action::ThemeHexBackspace,
            KeyCode::Char(c)
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                Action::ThemeHexChar(c)
            }
            _ => Action::None,
        },
        InputMode::TrackInfo => match key.code {
            KeyCode::Esc | KeyCode::Char('i') | KeyCode::Char('q') | KeyCode::Enter => {
                Action::CloseOverlay
            }
            KeyCode::Char('E') => Action::OpenTagEditor,
            _ => Action::None,
        },
        InputMode::Lyrics => match key.code {
            KeyCode::Esc | KeyCode::Char('L') | KeyCode::Char('q') => Action::CloseOverlay,
            KeyCode::Char('j') | KeyCode::Down => Action::MoveDown,
            KeyCode::Char('k') | KeyCode::Up => Action::MoveUp,
            KeyCode::Char('o') => Action::ToggleOnlineLyrics,
            KeyCode::Char('p') => Action::CycleLyricsProvider,
            KeyCode::Char('r') => Action::RefetchLyrics,
            KeyCode::Char('v') => Action::ToggleVisualizer,
            KeyCode::PageDown => Action::PageDown,
            KeyCode::PageUp => Action::PageUp,
            _ => Action::None,
        },
        InputMode::Equalizer => match key.code {
            KeyCode::Esc | KeyCode::Char('e') | KeyCode::Char('q') => Action::CloseOverlay,
            KeyCode::Char('k') | KeyCode::Up => Action::EqPrevBand,
            KeyCode::Char('j') | KeyCode::Down => Action::EqNextBand,
            KeyCode::Char('h') | KeyCode::Left | KeyCode::Char('-') => Action::EqGainDown,
            KeyCode::Char('l') | KeyCode::Right | KeyCode::Char('+') | KeyCode::Char('=') => {
                Action::EqGainUp
            }
            KeyCode::Char('p') | KeyCode::Tab => Action::EqCyclePreset,
            KeyCode::Char('0') | KeyCode::Char('r') => Action::EqReset,
            _ => Action::None,
        },
        InputMode::AudioDevices => match key.code {
            KeyCode::Esc | KeyCode::Char('D') | KeyCode::Char('q') => Action::CloseOverlay,
            KeyCode::Char('j') | KeyCode::Down => Action::MoveDown,
            KeyCode::Char('k') | KeyCode::Up => Action::MoveUp,
            KeyCode::Enter => Action::AudioDeviceSelect,
            _ => Action::None,
        },
        InputMode::TagEdit => match key.code {
            KeyCode::Esc => Action::CloseOverlay,
            KeyCode::Tab | KeyCode::Down => Action::TagNextField,
            KeyCode::BackTab | KeyCode::Up => Action::TagPrevField,
            KeyCode::Enter => Action::TagSave,
            KeyCode::Backspace => Action::TagBackspace,
            KeyCode::Char(c)
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                Action::TagChar(c)
            }
            _ => Action::None,
        },
        InputMode::ResetConfirm => match key.code {
            KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => Action::ConfirmReset,
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc | KeyCode::Char('q') => {
                Action::CloseOverlay
            }
            _ => Action::None,
        },
        InputMode::CommandPalette => match key.code {
            KeyCode::Esc => Action::CloseOverlay,
            KeyCode::Enter => Action::PaletteConfirm,
            KeyCode::Backspace => Action::PaletteBackspace,
            KeyCode::Up => Action::MoveUp,
            KeyCode::Down => Action::MoveDown,
            KeyCode::Char('k') if key.modifiers.contains(KeyModifiers::CONTROL) => Action::MoveUp,
            KeyCode::Char('j') if key.modifiers.contains(KeyModifiers::CONTROL) => Action::MoveDown,
            KeyCode::Char(c)
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                Action::PaletteChar(c)
            }
            _ => Action::None,
        },
        InputMode::CommandLine => match key.code {
            KeyCode::Esc => Action::CloseOverlay,
            KeyCode::Enter => Action::CmdSubmit,
            KeyCode::Backspace => Action::CmdBackspace,
            KeyCode::Tab => Action::CmdTab,
            KeyCode::BackTab => Action::CmdBackTab,
            KeyCode::Up => Action::CmdHistoryUp,
            KeyCode::Down => Action::CmdHistoryDown,
            KeyCode::Char(c)
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                Action::CmdChar(c)
            }
            _ => Action::None,
        },
        InputMode::Normal => match key.code {
            KeyCode::Char('q') => Action::Quit,
            KeyCode::Char('j') | KeyCode::Down => Action::MoveDown,
            KeyCode::Char('k') | KeyCode::Up => Action::MoveUp,
            KeyCode::PageDown => Action::PageDown,
            KeyCode::PageUp => Action::PageUp,
            KeyCode::Char('g') | KeyCode::Home => Action::GoTop,
            KeyCode::Char('G') | KeyCode::End => Action::GoBottom,
            KeyCode::Char('h') | KeyCode::Left => Action::SeekBackward(5.0),
            KeyCode::Char('l') | KeyCode::Right => Action::SeekForward(5.0),
            KeyCode::Enter => Action::PlaySelected,
            KeyCode::Backspace => Action::CategoryBack,
            KeyCode::Char(' ') => Action::TogglePause,
            KeyCode::Char('x') => Action::Stop,
            KeyCode::Char('n') | KeyCode::Char('>') => Action::NextTrack,
            KeyCode::Char('p') | KeyCode::Char('<') => Action::PrevTrack,
            KeyCode::Char('+') | KeyCode::Char('=') => Action::VolumeUp,
            KeyCode::Char('-') => Action::VolumeDown,
            KeyCode::Char('m') => Action::ToggleMute,
            KeyCode::Char(']') => Action::RateUp,
            KeyCode::Char('[') => Action::RateDown,
            KeyCode::Char('s') => Action::ToggleShuffle,
            KeyCode::Char('r') => Action::CycleRepeat,
            KeyCode::Tab => Action::SwitchPane,
            KeyCode::Char('a') => Action::AddToQueue,
            KeyCode::Char('A') => Action::PlayNext,
            KeyCode::Char('C') => Action::ClearQueue,
            KeyCode::Char('d') | KeyCode::Delete => Action::RemoveFromQueue,
            KeyCode::Char('K') => Action::MoveQueueUp,
            KeyCode::Char('J') => Action::MoveQueueDown,
            KeyCode::Char('1') => Action::SetLibraryView(0),
            KeyCode::Char('2') => Action::SetLibraryView(1),
            KeyCode::Char('3') => Action::SetLibraryView(2),
            KeyCode::Char('4') => Action::SetLibraryView(3),
            KeyCode::Char('5') => Action::SetLibraryView(4),
            KeyCode::Char('6') => Action::SetLibraryView(5),
            KeyCode::Char('S') => Action::CycleSort,
            KeyCode::Char('f') => Action::ToggleFavorite,
            KeyCode::Char('i') => Action::OpenTrackInfo,
            KeyCode::Char('L') => Action::ToggleLyrics,
            KeyCode::Char('E') => Action::OpenTagEditor,
            KeyCode::Char('e') => Action::OpenEqualizer,
            KeyCode::Char('D') => Action::OpenAudioDevices,
            KeyCode::Char('b') => Action::CycleAbLoop,
            KeyCode::Char('T') => Action::CycleSleepTimer,
            KeyCode::Char('F') => Action::CycleCrossfade,
            KeyCode::Char('y') => Action::CycleReplayGain,
            KeyCode::Char('N') => Action::ToggleNotifications,
            KeyCode::Char('R') => Action::RescanLibrary,
            KeyCode::Char('/') => Action::OpenSearch,
            KeyCode::Char('P') => Action::OpenPlaylists,
            KeyCode::Char('o') => Action::OpenBrowser,
            KeyCode::Char('H') => Action::GoHome,
            KeyCode::Char('Q') => Action::ToggleQueue,
            KeyCode::Char('v') => Action::ToggleVisualizer,
            KeyCode::Char('V') => Action::CycleVisualizerFps,
            KeyCode::Char('z') => Action::ToggleZen,
            KeyCode::Char('M') => Action::ToggleChameleon,
            KeyCode::Char(':') => Action::OpenCommandLine,
            KeyCode::Char('t') => Action::OpenThemes,
            KeyCode::Esc => Action::CloseOverlay,
            KeyCode::Char('?') => Action::ToggleHelp,
            _ => Action::None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn normal_mode_bindings() {
        assert_eq!(map_key_event(key(KeyCode::Char('j')), InputMode::Normal), Action::MoveDown);
        assert_eq!(map_key_event(key(KeyCode::Down), InputMode::Normal), Action::MoveDown);
        assert_eq!(map_key_event(key(KeyCode::Char('k')), InputMode::Normal), Action::MoveUp);
        assert_eq!(map_key_event(key(KeyCode::Up), InputMode::Normal), Action::MoveUp);
        assert_eq!(map_key_event(key(KeyCode::Char('h')), InputMode::Normal), Action::SeekBackward(5.0));
        assert_eq!(map_key_event(key(KeyCode::Left), InputMode::Normal), Action::SeekBackward(5.0));
        assert_eq!(map_key_event(key(KeyCode::Char('l')), InputMode::Normal), Action::SeekForward(5.0));
        assert_eq!(map_key_event(key(KeyCode::Right), InputMode::Normal), Action::SeekForward(5.0));
        assert_eq!(map_key_event(key(KeyCode::Enter), InputMode::Normal), Action::PlaySelected);
        assert_eq!(map_key_event(key(KeyCode::Char(' ')), InputMode::Normal), Action::TogglePause);
        assert_eq!(map_key_event(key(KeyCode::Char('/')), InputMode::Normal), Action::OpenSearch);
        assert_eq!(map_key_event(key(KeyCode::Esc), InputMode::Normal), Action::CloseOverlay);
        assert_eq!(map_key_event(key(KeyCode::Char('q')), InputMode::Normal), Action::Quit);
        assert_eq!(map_key_event(key(KeyCode::Char('?')), InputMode::Normal), Action::ToggleHelp);
        assert_eq!(map_key_event(key(KeyCode::Char('n')), InputMode::Normal), Action::NextTrack);
        assert_eq!(map_key_event(key(KeyCode::Char('p')), InputMode::Normal), Action::PrevTrack);
        assert_eq!(map_key_event(key(KeyCode::Char('+')), InputMode::Normal), Action::VolumeUp);
        assert_eq!(map_key_event(key(KeyCode::Char('-')), InputMode::Normal), Action::VolumeDown);
        assert_eq!(map_key_event(key(KeyCode::Char('s')), InputMode::Normal), Action::ToggleShuffle);
        assert_eq!(map_key_event(key(KeyCode::Char('r')), InputMode::Normal), Action::CycleRepeat);
        assert_eq!(map_key_event(key(KeyCode::Tab), InputMode::Normal), Action::SwitchPane);
    }

    #[test]
    fn search_mode_captures_letters_and_space_as_text() {
        assert_eq!(
            map_key_event(key(KeyCode::Char('q')), InputMode::Search),
            Action::SearchChar('q')
        );
        assert_eq!(
            map_key_event(key(KeyCode::Char(' ')), InputMode::Search),
            Action::SearchChar(' ')
        );
        assert_eq!(
            map_key_event(key(KeyCode::Char('/')), InputMode::Search),
            Action::SearchChar('/')
        );
        assert_eq!(
            map_key_event(key(KeyCode::Backspace), InputMode::Search),
            Action::SearchBackspace
        );
        assert_eq!(
            map_key_event(key(KeyCode::Esc), InputMode::Search),
            Action::CloseOverlay
        );
        assert_eq!(
            map_key_event(key(KeyCode::Enter), InputMode::Search),
            Action::SearchConfirm
        );
    }

    #[test]
    fn help_mode_closes_on_esc_and_question_mark() {
        assert_eq!(map_key_event(key(KeyCode::Esc), InputMode::Help), Action::CloseOverlay);
        assert_eq!(map_key_event(key(KeyCode::Char('?')), InputMode::Help), Action::CloseOverlay);
    }

    #[test]
    fn playlist_modes_map_keys_correctly() {
        assert_eq!(
            map_key_event(key(KeyCode::Char('P')), InputMode::Normal),
            Action::OpenPlaylists
        );
        assert_eq!(
            map_key_event(key(KeyCode::Char('c')), InputMode::Playlists),
            Action::PlaylistNew
        );
        assert_eq!(
            map_key_event(key(KeyCode::Char('q')), InputMode::PlaylistCreate),
            Action::PlaylistNameChar('q')
        );
        assert_eq!(
            map_key_event(key(KeyCode::Enter), InputMode::PlaylistCreate),
            Action::PlaylistNameConfirm
        );
        assert_eq!(
            map_key_event(key(KeyCode::Char('Q')), InputMode::Normal),
            Action::ToggleQueue
        );
        assert_eq!(
            map_key_event(key(KeyCode::Char('v')), InputMode::Normal),
            Action::ToggleVisualizer
        );
        assert_eq!(
            map_key_event(key(KeyCode::Char('V')), InputMode::Normal),
            Action::CycleVisualizerFps
        );
        assert_eq!(
            map_key_event(key(KeyCode::Char('t')), InputMode::Normal),
            Action::OpenThemes
        );
        assert_eq!(
            map_key_event(key(KeyCode::Char('c')), InputMode::Themes),
            Action::ThemeCustomize
        );
        assert_eq!(
            map_key_event(key(KeyCode::Char('h')), InputMode::ThemeCustom),
            Action::ThemeHueLeft
        );
        assert_eq!(
            map_key_event(key(KeyCode::Char('/')), InputMode::Browse),
            Action::BrowseSearchOpen
        );
        assert_eq!(
            map_key_event(key(KeyCode::Char('q')), InputMode::BrowseSearch),
            Action::BrowseSearchChar('q')
        );
        assert_eq!(
            map_key_event(key(KeyCode::Enter), InputMode::BrowseSearch),
            Action::BrowseSearchConfirm
        );
    }

    #[test]
    fn custom_keybinding_overrides_and_new_modes() {
        let mut overrides = HashMap::new();
        overrides.insert("z".to_string(), "toggle_mute".to_string());
        assert_eq!(
            map_key_event_with_overrides(key(KeyCode::Char('z')), InputMode::Normal, &overrides),
            Action::ToggleMute
        );
        assert_eq!(
            map_key_event(key(KeyCode::Char('m')), InputMode::Normal),
            Action::ToggleMute
        );
        assert_eq!(
            map_key_event(key(KeyCode::Char('L')), InputMode::Normal),
            Action::ToggleLyrics
        );
        assert_eq!(
            map_key_event(key(KeyCode::Char('e')), InputMode::Normal),
            Action::OpenEqualizer
        );
        assert_eq!(
            map_key_event(key(KeyCode::Char('p')), InputMode::Equalizer),
            Action::EqCyclePreset
        );
        assert_eq!(
            map_key_event(key(KeyCode::Up), InputMode::Equalizer),
            Action::EqPrevBand
        );
        assert_eq!(
            map_key_event(key(KeyCode::Down), InputMode::Equalizer),
            Action::EqNextBand
        );
        assert_eq!(
            map_key_event(key(KeyCode::Left), InputMode::Equalizer),
            Action::EqGainDown
        );
        assert_eq!(
            map_key_event(key(KeyCode::Right), InputMode::Equalizer),
            Action::EqGainUp
        );
    }

    #[test]
    fn reset_confirm_maps_yes_and_no_keys() {
        assert_eq!(
            map_key_event(key(KeyCode::Char('y')), InputMode::ResetConfirm),
            Action::ConfirmReset
        );
        assert_eq!(
            map_key_event(key(KeyCode::Enter), InputMode::ResetConfirm),
            Action::ConfirmReset
        );
        assert_eq!(
            map_key_event(key(KeyCode::Char('n')), InputMode::ResetConfirm),
            Action::CloseOverlay
        );
        assert_eq!(
            map_key_event(key(KeyCode::Esc), InputMode::ResetConfirm),
            Action::CloseOverlay
        );
    }
}
