//! Keyboard and mouse input mapping for normal, search, and help modes.

pub mod mouse;

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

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
    ToggleHelp,
    None,
}

/// Maps a crossterm [`KeyEvent`] into an [`Action`] according to the active [`InputMode`].
pub fn map_key_event(key: KeyEvent, mode: InputMode) -> Action {
    if key.kind != KeyEventKind::Press {
        return Action::None;
    }

    if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('c')) {
        return Action::Quit;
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
            _ => Action::None,
        },
        InputMode::Playlists => match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('P') => Action::CloseOverlay,
            KeyCode::Char('j') | KeyCode::Down => Action::MoveDown,
            KeyCode::Char('k') | KeyCode::Up => Action::MoveUp,
            KeyCode::Enter => Action::PlaylistLoad,
            KeyCode::Char('c') | KeyCode::Char('n') => Action::PlaylistNew,
            KeyCode::Char('w') | KeyCode::Char('s') => Action::PlaylistOverwrite,
            KeyCode::Char('d') | KeyCode::Delete => Action::PlaylistDelete,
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
            KeyCode::Char(' ') => Action::TogglePause,
            KeyCode::Char('x') => Action::Stop,
            KeyCode::Char('n') | KeyCode::Char('>') => Action::NextTrack,
            KeyCode::Char('p') | KeyCode::Char('<') => Action::PrevTrack,
            KeyCode::Char('+') | KeyCode::Char('=') => Action::VolumeUp,
            KeyCode::Char('-') => Action::VolumeDown,
            KeyCode::Char(']') => Action::RateUp,
            KeyCode::Char('[') => Action::RateDown,
            KeyCode::Char('s') => Action::ToggleShuffle,
            KeyCode::Char('r') => Action::CycleRepeat,
            KeyCode::Tab => Action::SwitchPane,
            KeyCode::Char('a') => Action::AddToQueue,
            KeyCode::Char('d') | KeyCode::Delete => Action::RemoveFromQueue,
            KeyCode::Char('K') => Action::MoveQueueUp,
            KeyCode::Char('J') => Action::MoveQueueDown,
            KeyCode::Char('/') => Action::OpenSearch,
            KeyCode::Char('P') => Action::OpenPlaylists,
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
    }
}
