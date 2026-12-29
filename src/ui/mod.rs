//! Minimal, nostalgic ratatui interface.

pub mod terminal;

use std::path::Path;

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Borders, Clear, LineGauge, List, ListItem, ListState, Paragraph,
};

use crate::config::playlists::PlaylistFile;
use crate::input::InputMode;
use crate::library::{Library, fuzzy_search_tracks};
use crate::player::{PlaybackStatus, Player, RepeatMode};

pub use terminal::TerminalGuard;

// Muted, nostalgic palette (keeps terminal background via Color::Reset).
const FG_PRIMARY: Color = Color::Rgb(218, 214, 204);
const FG_MUTED: Color = Color::Rgb(138, 134, 126);
const ACCENT: Color = Color::Rgb(198, 159, 108);
const ACTIVE_BADGE: Color = Color::Rgb(143, 173, 136);
const BORDER_DIM: Color = Color::Rgb(84, 82, 78);
const ROW_SELECTED_BG: Color = Color::Rgb(48, 46, 43);
const ROW_HOVER_BG: Color = Color::Rgb(36, 35, 33);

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
    pub library_list_inner: Rect,
    pub queue_list_inner: Rect,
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
    pub focus: FocusPane,
    pub mode: InputMode,
    pub library_state: ListState,
    pub queue_state: ListState,
    pub search_query: String,
    pub filtered_library: Vec<usize>,
    pub playlists: Vec<PlaylistFile>,
    pub playlist_state: ListState,
    pub playlist_name_input: String,
    pub active_playlist: Option<String>,
    pub status_message: Option<String>,
    pub layout: LayoutRects,
    pub hovered: Option<HoverTarget>,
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
        Self {
            focus: FocusPane::Library,
            mode: InputMode::Normal,
            library_state,
            queue_state,
            search_query: String::new(),
            filtered_library: (0..library_len).collect(),
            playlists: Vec::new(),
            playlist_state: ListState::default(),
            playlist_name_input: String::new(),
            active_playlist: None,
            status_message: None,
            layout: LayoutRects::default(),
            hovered: None,
            dragging_queue_index: None,
            dirty: true,
        }
    }

    pub fn update_filter(&mut self, library: &Library) {
        self.filtered_library = fuzzy_search_tracks(&self.search_query, library.tracks());
        clamp_list_state(&mut self.library_state, self.filtered_library.len());
    }

    pub fn move_playlist_selection(&mut self, delta: isize) {
        move_list_state(&mut self.playlist_state, self.playlists.len(), delta);
    }

    pub fn clamp_playlist_selection(&mut self) {
        clamp_list_state(&mut self.playlist_state, self.playlists.len());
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
    let next = (current + delta).clamp(0, (len - 1) as isize) as usize;
    state.select(Some(next));
}

fn scroll_list_offset(state: &mut ListState, len: usize, view_height: usize, delta: isize) {
    if len == 0 || view_height == 0 {
        return;
    }
    let max_offset = len.saturating_sub(view_height);
    let next = (state.offset() as isize + delta).clamp(0, max_offset as isize) as usize;
    *state.offset_mut() = next;
}

pub fn format_time(secs: f64) -> String {
    let total = secs.max(0.0) as u64;
    let m = total / 60;
    let s = total % 60;
    format!("{m:02}:{s:02}")
}

fn truncate_to_width(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    if max_chars == 1 {
        return "…".to_string();
    }
    let mut out: String = text.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

fn track_label_for_path(library: &Library, path: &Path) -> String {
    if let Some(track) = library.get_by_path(path) {
        return track.format_label();
    }
    path.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("unknown")
        .to_string()
}

fn pane_border_style(focused: bool) -> Style {
    if focused {
        Style::default().fg(ACCENT)
    } else {
        Style::default().fg(BORDER_DIM)
    }
}

fn inner_rect(rect: Rect) -> Rect {
    Rect::new(
        rect.x.saturating_add(1),
        rect.y.saturating_add(1),
        rect.width.saturating_sub(2),
        rect.height.saturating_sub(2),
    )
}

/// Renders the entire `reverie` TUI frame and updates `state.layout`.
pub fn render(frame: &mut Frame, state: &mut UiState, player: &Player, library: &Library) {
    let area = frame.area();
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(5), Constraint::Length(5)])
        .split(area);

    let panes = if area.width >= 76 {
        Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(58), Constraint::Percentage(42)])
            .split(vertical[0])
    } else {
        Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
            .split(vertical[0])
    };

    render_library_pane(frame, panes[0], state, player, library);
    render_queue_pane(frame, panes[1], state, player, library);
    render_now_playing_bar(frame, vertical[1], state, player, library);

    if state.mode == InputMode::Help {
        render_help_overlay(frame, area);
    } else if matches!(state.mode, InputMode::Playlists | InputMode::PlaylistCreate) {
        render_playlists_overlay(frame, area, state);
    }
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
            Style::default().fg(ACCENT)
        } else {
            Style::default().fg(BORDER_DIM)
        };
        let cursor = if state.mode == InputMode::Search { "_" } else { "" };
        let search_box = Paragraph::new(Line::from(vec![
            Span::styled("/ ", Style::default().fg(ACCENT)),
            Span::styled(
                format!("{}{cursor}", state.search_query),
                Style::default().fg(FG_PRIMARY),
            ),
        ]))
        .block(
            Block::default()
                .title(Span::styled(" Search ", Style::default().fg(FG_MUTED)))
                .borders(Borders::ALL)
                .border_type(BorderType::Plain)
                .border_style(search_border),
        );
        frame.render_widget(search_box, chunks[0]);
        chunks[1]
    } else {
        area
    };

    state.layout.library_list_inner = inner_rect(list_area);

    let current_path = player.queue().current_path();
    let inner_width = list_area.width.saturating_sub(2) as usize;
    let hovered = state.hovered;

    let items: Vec<ListItem> = state
        .filtered_library
        .iter()
        .enumerate()
        .filter_map(|(row_idx, &lib_idx)| library.tracks().get(lib_idx).map(|t| (row_idx, t)))
        .map(|(row_idx, track)| {
            let is_playing = current_path == Some(track.path.as_path());
            let is_hovered = hovered == Some(HoverTarget::LibraryRow(row_idx));
            let marker = if is_playing { "▸ " } else { "  " };
            let dur = if track.duration_ms > 0 {
                format_time(track.duration_secs())
            } else {
                String::new()
            };
            let dur_len = dur.len();
            let avail_label = inner_width
                .saturating_sub(2)
                .saturating_sub(if dur_len > 0 { dur_len + 1 } else { 0 });
            let label = truncate_to_width(&track.format_label(), avail_label);
            let pad = inner_width
                .saturating_sub(2)
                .saturating_sub(label.chars().count())
                .saturating_sub(dur_len);

            let fg = if is_playing { ACCENT } else { FG_PRIMARY };
            let mut item = ListItem::new(Line::from(vec![
                Span::styled(marker, Style::default().fg(ACCENT)),
                Span::styled(label, Style::default().fg(fg)),
                Span::raw(" ".repeat(pad)),
                Span::styled(dur, Style::default().fg(FG_MUTED)),
            ]));
            if is_hovered {
                item = item.style(Style::default().bg(ROW_HOVER_BG));
            }
            item
        })
        .collect();

    let title = format!(" Library ({}) ", state.filtered_library.len());
    let focused = state.focus == FocusPane::Library;
    let list = List::new(items)
        .block(
            Block::default()
                .title(Span::styled(
                    title,
                    Style::default().fg(if focused { ACCENT } else { FG_MUTED }),
                ))
                .borders(Borders::ALL)
                .border_type(BorderType::Plain)
                .border_style(pane_border_style(focused)),
        )
        .highlight_style(
            Style::default()
                .bg(ROW_SELECTED_BG)
                .add_modifier(Modifier::BOLD),
        );

    frame.render_stateful_widget(list, list_area, &mut state.library_state);
}

fn render_queue_pane(
    frame: &mut Frame,
    area: Rect,
    state: &mut UiState,
    player: &Player,
    library: &Library,
) {
    state.layout.queue_list_inner = inner_rect(area);

    let current_idx = player.queue().current_index();
    let inner_width = area.width.saturating_sub(2) as usize;
    let hovered = state.hovered;
    let dragging = state.dragging_queue_index;

    let items: Vec<ListItem> = player
        .queue()
        .items()
        .iter()
        .enumerate()
        .map(|(idx, path)| {
            let is_playing = current_idx == Some(idx);
            let is_hovered = hovered == Some(HoverTarget::QueueRow(idx));
            let is_dragging = dragging == Some(idx);
            let marker = if is_dragging {
                "≡ "
            } else if is_playing {
                "▸ "
            } else {
                "  "
            };
            let label = truncate_to_width(
                &track_label_for_path(library, path),
                inner_width.saturating_sub(2),
            );
            let fg = if is_playing || is_dragging {
                ACCENT
            } else {
                FG_PRIMARY
            };
            let mut item = ListItem::new(Line::from(vec![
                Span::styled(marker, Style::default().fg(ACCENT)),
                Span::styled(label, Style::default().fg(fg)),
            ]));
            if is_dragging {
                item = item.style(Style::default().bg(ROW_SELECTED_BG).add_modifier(Modifier::BOLD));
            } else if is_hovered {
                item = item.style(Style::default().bg(ROW_HOVER_BG));
            }
            item
        })
        .collect();

    let title = format!(" Queue ({}) ", player.queue().len());
    let focused = state.focus == FocusPane::Queue;
    let list = List::new(items)
        .block(
            Block::default()
                .title(Span::styled(
                    title,
                    Style::default().fg(if focused { ACCENT } else { FG_MUTED }),
                ))
                .borders(Borders::ALL)
                .border_type(BorderType::Plain)
                .border_style(pane_border_style(focused)),
        )
        .highlight_style(
            Style::default()
                .bg(ROW_SELECTED_BG)
                .add_modifier(Modifier::BOLD),
        );

    frame.render_stateful_widget(list, area, &mut state.queue_state);
}

fn control_style(hovered: bool, active: bool) -> Style {
    let fg = if hovered || active { ACCENT } else { FG_MUTED };
    let mut style = Style::default().fg(fg);
    if hovered {
        style = style.bg(ROW_SELECTED_BG).add_modifier(Modifier::BOLD);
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
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Plain)
        .border_style(Style::default().fg(BORDER_DIM));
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
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .split(inner);

    let icon = match player.status() {
        PlaybackStatus::Playing => "▶",
        PlaybackStatus::Paused => "⏸",
        PlaybackStatus::Stopped => "■",
    };

    let track_info = match player.queue().current_path() {
        Some(path) => {
            if let Some(track) = library.get_by_path(path) {
                let mut text = track.format_label();
                if let Some(album) = &track.album {
                    text.push_str("  ·  ");
                    text.push_str(album);
                }
                text
            } else {
                track_label_for_path(library, path)
            }
        }
        None => "No track".to_string(),
    };

    // Build clickable right-side controls and volume bar.
    let pp_label = if player.status() == PlaybackStatus::Playing {
        "[⏸]"
    } else {
        "[▶]"
    };
    let prev_label = "[«]";
    let next_label = "[»]";
    let shf_label = "SHF";
    let rpt_label = match player.queue().repeat() {
        RepeatMode::Off => "RPT",
        RepeatMode::One => "RPT:1",
        RepeatMode::All => "RPT:all",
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
    let controls_width = prev_label.chars().count()
        + 1
        + pp_label.chars().count()
        + 1
        + next_label.chars().count()
        + 2
        + shf_label.chars().count()
        + 1
        + rpt_label.chars().count()
        + if show_vol_bar {
            2 + vol_bar_len + vol_pct_text.chars().count()
        } else {
            0
        };

    let controls_x = inner.x + inner.width.saturating_sub(controls_width as u16);
    let mut cx = controls_x;
    let cy = rows[0].y;

    let place_btn = |cx: &mut u16, text: &str| -> Rect {
        let w = text.chars().count() as u16;
        let r = Rect::new(*cx, cy, w, 1);
        *cx += w;
        r
    };

    if inner.width >= 36 {
        state.layout.btn_prev = place_btn(&mut cx, prev_label);
        cx += 1;
        state.layout.btn_play_pause = place_btn(&mut cx, pp_label);
        cx += 1;
        state.layout.btn_next = place_btn(&mut cx, next_label);
        cx += 2;
        state.layout.btn_shuffle = place_btn(&mut cx, shf_label);
        cx += 1;
        state.layout.btn_repeat = place_btn(&mut cx, rpt_label);
        if show_vol_bar {
            cx += 2;
            state.layout.volume_bar = Rect::new(cx, cy, vol_bar_len as u16, 1);
        }
    }

    let left_budget = if inner.width >= 36 {
        (inner.width as usize).saturating_sub(controls_width + 4)
    } else {
        (inner.width as usize).saturating_sub(2)
    };
    let left_text = truncate_to_width(&track_info, left_budget);
    let gap = if inner.width >= 36 {
        (inner.width as usize)
            .saturating_sub(2)
            .saturating_sub(left_text.chars().count())
            .saturating_sub(controls_width)
    } else {
        0
    };

    let hovered = state.hovered;
    let mut top_spans = vec![
        Span::styled(format!("{icon} "), Style::default().fg(ACCENT)),
        Span::styled(left_text, Style::default().fg(FG_PRIMARY)),
        Span::raw(" ".repeat(gap)),
    ];

    if inner.width >= 36 {
        top_spans.push(Span::styled(
            prev_label,
            control_style(hovered == Some(HoverTarget::Control(ControlId::Prev)), false),
        ));
        top_spans.push(Span::raw(" "));
        top_spans.push(Span::styled(
            pp_label,
            control_style(
                hovered == Some(HoverTarget::Control(ControlId::PlayPause)),
                player.status() == PlaybackStatus::Playing,
            ),
        ));
        top_spans.push(Span::raw(" "));
        top_spans.push(Span::styled(
            next_label,
            control_style(hovered == Some(HoverTarget::Control(ControlId::Next)), false),
        ));
        top_spans.push(Span::raw("  "));
        top_spans.push(Span::styled(
            shf_label,
            control_style(
                hovered == Some(HoverTarget::Control(ControlId::Shuffle)),
                player.queue().shuffle(),
            ),
        ));
        top_spans.push(Span::raw(" "));
        top_spans.push(Span::styled(
            rpt_label,
            control_style(
                hovered == Some(HoverTarget::Control(ControlId::Repeat)),
                player.queue().repeat() != RepeatMode::Off,
            ),
        ));
        if show_vol_bar {
            let vol_hovered = hovered == Some(HoverTarget::VolumeBar);
            top_spans.push(Span::raw("  "));
            top_spans.push(Span::styled(
                vol_bar_text,
                Style::default()
                    .fg(if vol_hovered { ACCENT } else { ACTIVE_BADGE })
                    .bg(if vol_hovered {
                        ROW_SELECTED_BG
                    } else {
                        Color::Reset
                    }),
            ));
            top_spans.push(Span::styled(vol_pct_text, Style::default().fg(FG_MUTED)));
        }
    }

    frame.render_widget(Paragraph::new(Line::from(top_spans)), rows[0]);

    // Progress line.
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
            Paragraph::new(format_time(pos)).style(Style::default().fg(FG_MUTED)),
            prog_cols[0],
        );
        let prog_hovered = hovered == Some(HoverTarget::ProgressBar);
        let gauge = LineGauge::default()
            .filled_style(
                Style::default()
                    .fg(ACCENT)
                    .add_modifier(if prog_hovered {
                        Modifier::BOLD
                    } else {
                        Modifier::empty()
                    }),
            )
            .unfilled_style(Style::default().fg(if prog_hovered {
                FG_MUTED
            } else {
                BORDER_DIM
            }))
            .ratio(ratio)
            .label("");
        frame.render_widget(gauge, prog_cols[1]);
        frame.render_widget(
            Paragraph::new(format_time(dur))
                .alignment(Alignment::Right)
                .style(Style::default().fg(FG_MUTED)),
            prog_cols[2],
        );
    }

    // Hints / transient message line.
    if inner.height >= 3 {
        let footer = match &state.status_message {
            Some(msg) => Line::from(Span::styled(msg.as_str(), Style::default().fg(ACCENT))),
            None => Line::from(Span::styled(
                "Space:play  h/l:seek  n/p:track  +/-:vol  s:shf  r:rpt  /:search  Tab:pane  ?:help  q:quit",
                Style::default().fg(FG_MUTED),
            )),
        };
        frame.render_widget(Paragraph::new(footer), rows[2]);
    }
}

fn render_help_overlay(frame: &mut Frame, area: Rect) {
    let popup_w = 52u16.min(area.width.saturating_sub(4));
    let popup_h = 18u16.min(area.height.saturating_sub(4));
    let x = area.x + (area.width.saturating_sub(popup_w)) / 2;
    let y = area.y + (area.height.saturating_sub(popup_h)) / 2;
    let rect = Rect::new(x, y, popup_w, popup_h);

    frame.render_widget(Clear, rect);

    let bindings = [
        ("j / k, ↑ / ↓", "Move selection"),
        ("g / G", "Jump to top / bottom"),
        ("Tab", "Switch Library / Queue"),
        ("Enter / 2xClick", "Play selected track"),
        ("Space", "Play / pause"),
        ("x", "Stop playback"),
        ("h / l, ← / →", "Seek -5s / +5s"),
        ("n / p, > / <", "Next / previous track"),
        ("+ / -", "Volume up / down"),
        ("[ / ]", "Playback rate down / up"),
        ("s / r", "Toggle shuffle / cycle repeat"),
        ("a / d", "Add to queue / remove from queue"),
        ("J / K, Drag", "Reorder queue items"),
        ("/", "Fuzzy search library"),
        ("P", "Playlists (save/load/del)"),
        ("Esc", "Close search / overlay"),
        ("? / q", "Toggle help / quit"),
    ];

    let lines: Vec<Line> = bindings
        .iter()
        .map(|(k, desc)| {
            Line::from(vec![
                Span::styled(format!("  {k:<16}"), Style::default().fg(ACCENT)),
                Span::styled(*desc, Style::default().fg(FG_PRIMARY)),
            ])
        })
        .collect();

    let popup = Paragraph::new(lines).block(
        Block::default()
            .title(Span::styled(" Keys ", Style::default().fg(ACCENT)))
            .borders(Borders::ALL)
            .border_type(BorderType::Plain)
            .border_style(Style::default().fg(ACCENT)),
    );
    frame.render_widget(popup, rect);
}

fn render_playlists_overlay(frame: &mut Frame, area: Rect, state: &mut UiState) {
    let popup_w = 54u16.min(area.width.saturating_sub(4));
    let popup_h = 16u16.min(area.height.saturating_sub(4));
    let x = area.x + (area.width.saturating_sub(popup_w)) / 2;
    let y = area.y + (area.height.saturating_sub(popup_h)) / 2;
    let rect = Rect::new(x, y, popup_w, popup_h);

    frame.render_widget(Clear, rect);

    let outer = Block::default()
        .title(Span::styled(" Playlists ", Style::default().fg(ACCENT)))
        .borders(Borders::ALL)
        .border_type(BorderType::Plain)
        .border_style(Style::default().fg(ACCENT));
    let inner = outer.inner(rect);
    frame.render_widget(outer, rect);

    if inner.height < 3 {
        return;
    }

    let creating = state.mode == InputMode::PlaylistCreate;
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints(if creating {
            vec![Constraint::Min(1), Constraint::Length(1), Constraint::Length(1)]
        } else {
            vec![Constraint::Min(1), Constraint::Length(1)]
        })
        .split(inner);

    let items: Vec<ListItem> = if state.playlists.is_empty() {
        vec![ListItem::new(Line::from(Span::styled(
            "  (no saved playlists)",
            Style::default().fg(FG_MUTED),
        )))]
    } else {
        state
            .playlists
            .iter()
            .map(|pl| {
                let is_active = state.active_playlist.as_deref() == Some(pl.name.as_str());
                let marker = if is_active { "▸ " } else { "  " };
                let count = format!("{} track{}", pl.tracks.len(), if pl.tracks.len() == 1 { "" } else { "s" });
                let fg = if is_active { ACCENT } else { FG_PRIMARY };
                ListItem::new(Line::from(vec![
                    Span::styled(marker, Style::default().fg(ACCENT)),
                    Span::styled(&pl.name, Style::default().fg(fg)),
                    Span::styled(format!("  ({count})"), Style::default().fg(FG_MUTED)),
                ]))
            })
            .collect()
    };

    let list = List::new(items).highlight_style(
        Style::default()
            .bg(ROW_SELECTED_BG)
            .add_modifier(Modifier::BOLD),
    );
    frame.render_stateful_widget(list, chunks[0], &mut state.playlist_state);

    if creating {
        let prompt = Paragraph::new(Line::from(vec![
            Span::styled(" New: ", Style::default().fg(ACCENT)),
            Span::styled(format!("{}_", state.playlist_name_input), Style::default().fg(FG_PRIMARY)),
        ]));
        frame.render_widget(prompt, chunks[1]);
        let hint = Paragraph::new(Line::from(Span::styled(
            " Enter:save  Esc:cancel",
            Style::default().fg(FG_MUTED),
        )));
        frame.render_widget(hint, chunks[2]);
    } else {
        let hint = Paragraph::new(Line::from(Span::styled(
            " Enter:load  c:new  w:save  d:del  Esc:close",
            Style::default().fg(FG_MUTED),
        )));
        frame.render_widget(hint, chunks[1]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Track;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use std::path::PathBuf;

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
        });
        lib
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
    fn render_smoke_wide_narrow_search_and_help() -> anyhow::Result<()> {
        let lib = sample_library();
        let mut player = Player::new()?;
        for p in lib.paths() {
            player.queue_mut().add(p);
        }
        let mut state = UiState::new(lib.len(), player.queue().len());

        for (w, h, mode) in [
            (100, 30, InputMode::Normal),
            (60, 18, InputMode::Normal),
            (90, 24, InputMode::Search),
            (90, 24, InputMode::Help),
        ] {
            state.mode = mode;
            if mode == InputMode::Search {
                state.search_query = "dawn".to_string();
                state.update_filter(&lib);
            } else {
                state.search_query.clear();
                state.update_filter(&lib);
            }
            let backend = TestBackend::new(w, h);
            let mut terminal = Terminal::new(backend)?;
            terminal.draw(|f| render(f, &mut state, &player, &lib))?;
        }
        Ok(())
    }
}
