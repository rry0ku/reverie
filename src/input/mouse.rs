//! Mouse event handling, double-click detection, hover tracking, and drag state.

use std::time::{Duration, Instant};

use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use crate::input::InputMode;
use crate::ui::{ControlId, HoverTarget, LayoutRects};

const DOUBLE_CLICK_WINDOW: Duration = Duration::from_millis(400);
const SCROLL_STEP: isize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClickTarget {
    LibraryRow(usize),
    QueueRow(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum DragState {
    #[default]
    None,
    ProgressBar,
    VolumeBar,
    QueueItem {
        current_index: usize,
    },
}

/// High-level user actions produced by mouse input.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MouseAction {
    SelectLibrary(usize),
    PlayLibrary(usize),
    SelectQueue(usize),
    PlayQueue(usize),
    ReorderQueue { from: usize, to: usize },
    SeekRatio(f64),
    SetVolumeRatio(f64),
    ScrollLibrary(isize),
    ScrollQueue(isize),
    ClickControl(ControlId),
    HoverChanged(Option<HoverTarget>),
    DismissOverlay,
    None,
}

/// Stateful tracker for mouse dragging and double-click detection.
#[derive(Debug, Default)]
pub struct MouseState {
    drag: DragState,
    last_click: Option<(ClickTarget, Instant)>,
}

impl MouseState {
    pub fn dragging_queue_index(&self) -> Option<usize> {
        match self.drag {
            DragState::QueueItem { current_index } => Some(current_index),
            _ => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn handle_mouse_event(
        &mut self,
        event: MouseEvent,
        layout: &LayoutRects,
        library_offset: usize,
        library_len: usize,
        queue_offset: usize,
        queue_len: usize,
        mode: InputMode,
        current_hover: Option<HoverTarget>,
        now: Instant,
    ) -> MouseAction {
        let col = event.column;
        let row = event.row;

        match event.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                if matches!(
                    mode,
                    InputMode::Help
                        | InputMode::Playlists
                        | InputMode::PlaylistCreate
                        | InputMode::Browse
                        | InputMode::BrowseSearch
                        | InputMode::Themes
                        | InputMode::ThemeCustom
                        | InputMode::ThemeHexEdit
                        | InputMode::TrackInfo
                        | InputMode::Lyrics
                        | InputMode::Equalizer
                        | InputMode::AudioDevices
                        | InputMode::TagEdit
                        | InputMode::CommandPalette
                        | InputMode::CommandLine
                        | InputMode::ResetConfirm
                ) {
                    self.drag = DragState::None;
                    return MouseAction::DismissOverlay;
                }

                if let Some(ctrl) = hit_control(col, row, layout) {
                    self.drag = DragState::None;
                    return MouseAction::ClickControl(ctrl);
                }

                if contains(layout.progress_bar, col, row) {
                    self.drag = DragState::ProgressBar;
                    return MouseAction::SeekRatio(clamped_ratio(col, layout.progress_bar));
                }

                if contains(layout.volume_bar, col, row) {
                    self.drag = DragState::VolumeBar;
                    return MouseAction::SetVolumeRatio(clamped_ratio(col, layout.volume_bar));
                }

                if contains(layout.library_list_inner, col, row) {
                    let idx = library_offset + (row - layout.library_list_inner.y) as usize;
                    if idx < library_len {
                        let target = ClickTarget::LibraryRow(idx);
                        let is_double = self.register_click(target, now);
                        self.drag = DragState::None;
                        return if is_double {
                            MouseAction::PlayLibrary(idx)
                        } else {
                            MouseAction::SelectLibrary(idx)
                        };
                    }
                }

                if contains(layout.queue_list_inner, col, row) {
                    let idx = queue_offset + (row - layout.queue_list_inner.y) as usize;
                    if idx < queue_len {
                        let target = ClickTarget::QueueRow(idx);
                        let is_double = self.register_click(target, now);
                        if is_double {
                            self.drag = DragState::None;
                            return MouseAction::PlayQueue(idx);
                        }
                        self.drag = DragState::QueueItem { current_index: idx };
                        return MouseAction::SelectQueue(idx);
                    }
                }

                self.drag = DragState::None;
                MouseAction::None
            }
            MouseEventKind::Drag(MouseButton::Left) => match self.drag {
                DragState::ProgressBar => {
                    MouseAction::SeekRatio(clamped_ratio(col, layout.progress_bar))
                }
                DragState::VolumeBar => {
                    MouseAction::SetVolumeRatio(clamped_ratio(col, layout.volume_bar))
                }
                DragState::QueueItem { current_index } => {
                    if queue_len == 0 || layout.queue_list_inner.height == 0 {
                        return MouseAction::None;
                    }
                    let rel = if row < layout.queue_list_inner.y {
                        0
                    } else if row >= layout.queue_list_inner.y + layout.queue_list_inner.height {
                        layout.queue_list_inner.height.saturating_sub(1) as usize
                    } else {
                        (row - layout.queue_list_inner.y) as usize
                    };
                    let target = (queue_offset + rel).min(queue_len - 1);
                    if target != current_index {
                        let from = current_index;
                        self.drag = DragState::QueueItem {
                            current_index: target,
                        };
                        MouseAction::ReorderQueue { from, to: target }
                    } else {
                        MouseAction::None
                    }
                }
                DragState::None => MouseAction::None,
            },
            MouseEventKind::Up(MouseButton::Left) => {
                self.drag = DragState::None;
                MouseAction::None
            }
            MouseEventKind::ScrollUp => {
                if contains(layout.library_list_inner, col, row) {
                    MouseAction::ScrollLibrary(-SCROLL_STEP)
                } else if contains(layout.queue_list_inner, col, row) {
                    MouseAction::ScrollQueue(-SCROLL_STEP)
                } else {
                    MouseAction::None
                }
            }
            MouseEventKind::ScrollDown => {
                if contains(layout.library_list_inner, col, row) {
                    MouseAction::ScrollLibrary(SCROLL_STEP)
                } else if contains(layout.queue_list_inner, col, row) {
                    MouseAction::ScrollQueue(SCROLL_STEP)
                } else {
                    MouseAction::None
                }
            }
            MouseEventKind::Moved => {
                let next_hover = if matches!(
                    mode,
                    InputMode::Help
                        | InputMode::Playlists
                        | InputMode::PlaylistCreate
                        | InputMode::Browse
                        | InputMode::BrowseSearch
                        | InputMode::Themes
                        | InputMode::ThemeCustom
                        | InputMode::ThemeHexEdit
                        | InputMode::TrackInfo
                        | InputMode::Lyrics
                        | InputMode::Equalizer
                        | InputMode::AudioDevices
                        | InputMode::TagEdit
                        | InputMode::CommandPalette
                        | InputMode::CommandLine
                        | InputMode::ResetConfirm
                ) {
                    None
                } else {
                    compute_hover(col, row, layout, library_offset, library_len, queue_offset, queue_len)
                };
                if next_hover != current_hover {
                    MouseAction::HoverChanged(next_hover)
                } else {
                    MouseAction::None
                }
            }
            _ => MouseAction::None,
        }
    }

    fn register_click(&mut self, target: ClickTarget, now: Instant) -> bool {
        if let Some((prev_target, prev_time)) = self.last_click {
            if prev_target == target && now.duration_since(prev_time) <= DOUBLE_CLICK_WINDOW {
                self.last_click = None;
                return true;
            }
        }
        self.last_click = Some((target, now));
        false
    }
}

fn contains(rect: Rect, col: u16, row: u16) -> bool {
    rect.width > 0
        && rect.height > 0
        && col >= rect.x
        && col < rect.x + rect.width
        && row >= rect.y
        && row < rect.y + rect.height
}

fn clamped_ratio(col: u16, rect: Rect) -> f64 {
    if rect.width <= 1 {
        return 0.0;
    }
    let rel = col.saturating_sub(rect.x).min(rect.width - 1) as f64;
    if col < rect.x {
        return 0.0;
    }
    (rel / (rect.width - 1) as f64).clamp(0.0, 1.0)
}

fn hit_control(col: u16, row: u16, layout: &LayoutRects) -> Option<ControlId> {
    if contains(layout.btn_prev, col, row) {
        Some(ControlId::Prev)
    } else if contains(layout.btn_play_pause, col, row) {
        Some(ControlId::PlayPause)
    } else if contains(layout.btn_next, col, row) {
        Some(ControlId::Next)
    } else if contains(layout.btn_shuffle, col, row) {
        Some(ControlId::Shuffle)
    } else if contains(layout.btn_repeat, col, row) {
        Some(ControlId::Repeat)
    } else {
        None
    }
}

fn compute_hover(
    col: u16,
    row: u16,
    layout: &LayoutRects,
    library_offset: usize,
    library_len: usize,
    queue_offset: usize,
    queue_len: usize,
) -> Option<HoverTarget> {
    if let Some(ctrl) = hit_control(col, row, layout) {
        return Some(HoverTarget::Control(ctrl));
    }
    if contains(layout.progress_bar, col, row) {
        return Some(HoverTarget::ProgressBar);
    }
    if contains(layout.volume_bar, col, row) {
        return Some(HoverTarget::VolumeBar);
    }
    if contains(layout.library_list_inner, col, row) {
        let idx = library_offset + (row - layout.library_list_inner.y) as usize;
        if idx < library_len {
            return Some(HoverTarget::LibraryRow(idx));
        }
    }
    if contains(layout.queue_list_inner, col, row) {
        let idx = queue_offset + (row - layout.queue_list_inner.y) as usize;
        if idx < queue_len {
            return Some(HoverTarget::QueueRow(idx));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyModifiers;

    fn sample_layout() -> LayoutRects {
        LayoutRects {
            header_home: Rect::default(),
            header_viz: Rect::default(),
            header_queue: Rect::default(),
            header_theme: Rect::default(),
            header_help: Rect::default(),
            overlay_rect: Rect::default(),
            overlay_list_inner: Rect::default(),
            overlay_search_bar: Rect::default(),
            art_rect: Rect::default(),
            eq_slider_rects: [Rect::default(); 5],
            library_list_inner: Rect::new(1, 1, 40, 10),
            queue_list_inner: Rect::new(43, 1, 30, 10),
            lyrics_pane_rect: Rect::default(),
            progress_bar: Rect::new(7, 13, 61, 1),
            volume_bar: Rect::new(60, 12, 9, 1),
            btn_prev: Rect::new(30, 12, 3, 1),
            btn_play_pause: Rect::new(34, 12, 3, 1),
            btn_next: Rect::new(38, 12, 3, 1),
            btn_shuffle: Rect::new(42, 12, 3, 1),
            btn_repeat: Rect::new(46, 12, 5, 1),
        }
    }

    fn ev(kind: MouseEventKind, col: u16, row: u16) -> MouseEvent {
        MouseEvent {
            kind,
            column: col,
            row,
            modifiers: KeyModifiers::NONE,
        }
    }

    #[test]
    fn click_and_double_click_in_library_and_queue() {
        let layout = sample_layout();
        let mut ms = MouseState::default();
        let t0 = Instant::now();

        let a1 = ms.handle_mouse_event(
            ev(MouseEventKind::Down(MouseButton::Left), 5, 3),
            &layout,
            0,
            10,
            0,
            10,
            InputMode::Normal,
            None,
            t0,
        );
        assert_eq!(a1, MouseAction::SelectLibrary(2));

        let a2 = ms.handle_mouse_event(
            ev(MouseEventKind::Down(MouseButton::Left), 5, 3),
            &layout,
            0,
            10,
            0,
            10,
            InputMode::Normal,
            None,
            t0 + Duration::from_millis(150),
        );
        assert_eq!(a2, MouseAction::PlayLibrary(2));

        let q1 = ms.handle_mouse_event(
            ev(MouseEventKind::Down(MouseButton::Left), 45, 2),
            &layout,
            0,
            10,
            0,
            10,
            InputMode::Normal,
            None,
            t0 + Duration::from_millis(500),
        );
        assert_eq!(q1, MouseAction::SelectQueue(1));
        assert_eq!(ms.dragging_queue_index(), Some(1));

        let q2 = ms.handle_mouse_event(
            ev(MouseEventKind::Down(MouseButton::Left), 45, 2),
            &layout,
            0,
            10,
            0,
            10,
            InputMode::Normal,
            None,
            t0 + Duration::from_millis(650),
        );
        assert_eq!(q2, MouseAction::PlayQueue(1));
        assert_eq!(ms.dragging_queue_index(), None);
    }

    #[test]
    fn clicks_all_five_controls() {
        let layout = sample_layout();
        let mut ms = MouseState::default();
        let now = Instant::now();
        for (col, expected) in [
            (31, ControlId::Prev),
            (35, ControlId::PlayPause),
            (39, ControlId::Next),
            (43, ControlId::Shuffle),
            (47, ControlId::Repeat),
        ] {
            let act = ms.handle_mouse_event(
                ev(MouseEventKind::Down(MouseButton::Left), col, 12),
                &layout,
                0,
                5,
                0,
                5,
                InputMode::Normal,
                None,
                now,
            );
            assert_eq!(act, MouseAction::ClickControl(expected));
        }
    }

    #[test]
    fn drag_progress_volume_and_queue_reorder() {
        let layout = sample_layout();
        let mut ms = MouseState::default();
        let now = Instant::now();

        let seek = ms.handle_mouse_event(
            ev(MouseEventKind::Down(MouseButton::Left), 37, 13),
            &layout,
            0,
            5,
            0,
            5,
            InputMode::Normal,
            None,
            now,
        );
        assert_eq!(seek, MouseAction::SeekRatio(0.5));

        let seek_drag = ms.handle_mouse_event(
            ev(MouseEventKind::Drag(MouseButton::Left), 0, 13),
            &layout,
            0,
            5,
            0,
            5,
            InputMode::Normal,
            None,
            now,
        );
        assert_eq!(seek_drag, MouseAction::SeekRatio(0.0));

        let vol = ms.handle_mouse_event(
            ev(MouseEventKind::Down(MouseButton::Left), 68, 12),
            &layout,
            0,
            5,
            0,
            5,
            InputMode::Normal,
            None,
            now,
        );
        assert_eq!(vol, MouseAction::SetVolumeRatio(1.0));

        // Drag queue row 0 down to row 3.
        let _ = ms.handle_mouse_event(
            ev(MouseEventKind::Down(MouseButton::Left), 45, 1),
            &layout,
            0,
            5,
            0,
            5,
            InputMode::Normal,
            None,
            now + Duration::from_secs(1),
        );
        let reorder = ms.handle_mouse_event(
            ev(MouseEventKind::Drag(MouseButton::Left), 45, 4),
            &layout,
            0,
            5,
            0,
            5,
            InputMode::Normal,
            None,
            now + Duration::from_secs(1),
        );
        assert_eq!(reorder, MouseAction::ReorderQueue { from: 0, to: 3 });

        let _ = ms.handle_mouse_event(
            ev(MouseEventKind::Up(MouseButton::Left), 45, 4),
            &layout,
            0,
            5,
            0,
            5,
            InputMode::Normal,
            None,
            now + Duration::from_secs(1),
        );
        assert_eq!(ms.dragging_queue_index(), None);
    }

    #[test]
    fn scroll_and_hover_dedup() {
        let layout = sample_layout();
        let mut ms = MouseState::default();
        let now = Instant::now();

        assert_eq!(
            ms.handle_mouse_event(
                ev(MouseEventKind::ScrollDown, 5, 2),
                &layout,
                0,
                10,
                0,
                10,
                InputMode::Normal,
                None,
                now,
            ),
            MouseAction::ScrollLibrary(3)
        );
        assert_eq!(
            ms.handle_mouse_event(
                ev(MouseEventKind::ScrollUp, 50, 2),
                &layout,
                0,
                10,
                0,
                10,
                InputMode::Normal,
                None,
                now,
            ),
            MouseAction::ScrollQueue(-3)
        );

        let h1 = ms.handle_mouse_event(
            ev(MouseEventKind::Moved, 5, 2),
            &layout,
            0,
            10,
            0,
            10,
            InputMode::Normal,
            None,
            now,
        );
        assert_eq!(h1, MouseAction::HoverChanged(Some(HoverTarget::LibraryRow(1))));

        // Same row produces no redundant redraw action.
        let h2 = ms.handle_mouse_event(
            ev(MouseEventKind::Moved, 8, 2),
            &layout,
            0,
            10,
            0,
            10,
            InputMode::Normal,
            Some(HoverTarget::LibraryRow(1)),
            now,
        );
        assert_eq!(h2, MouseAction::None);
    }
}
