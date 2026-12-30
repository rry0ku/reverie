//! Playback queue with shuffle, repeat modes, and gapless lookahead.

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Repeat behavior for queue progression.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RepeatMode {
    #[default]
    Off,
    One,
    All,
}

impl RepeatMode {
    /// Cycles through `Off -> All -> One -> Off`.
    pub fn cycle(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }
}

impl fmt::Display for RepeatMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Off => write!(f, "off"),
            Self::One => write!(f, "one"),
            Self::All => write!(f, "all"),
        }
    }
}

/// Ordered playback queue supporting shuffle, repeat modes, add/remove, and reorder.
#[derive(Debug, Clone)]
pub struct Queue {
    items: Vec<PathBuf>,
    current: Option<usize>,
    repeat: RepeatMode,
    shuffle: bool,
    shuffle_order: Vec<usize>,
    shuffle_pos: Option<usize>,
    rng_state: u64,
}

impl Default for Queue {
    fn default() -> Self {
        Self::new()
    }
}

impl Queue {
    /// Creates an empty queue seeded from system time.
    pub fn new() -> Self {
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9e37_79b9_7f4a_7c15);
        Self::with_seed(seed)
    }

    /// Creates an empty queue with an explicit RNG seed (useful for deterministic tests).
    pub fn with_seed(seed: u64) -> Self {
        let rng_state = if seed == 0 {
            0x9e37_79b9_7f4a_7c15
        } else {
            seed
        };
        Self {
            items: Vec::new(),
            current: None,
            repeat: RepeatMode::Off,
            shuffle: false,
            shuffle_order: Vec::new(),
            shuffle_pos: None,
            rng_state,
        }
    }

    /// Creates a queue initialized with `paths`, selecting index 0 if non-empty.
    #[allow(dead_code)]
    pub fn from_paths(paths: Vec<PathBuf>) -> Self {
        let mut queue = Self::new();
        let has_items = !paths.is_empty();
        queue.items = paths;
        if has_items {
            queue.current = Some(0);
        }
        queue
    }

    pub fn items(&self) -> &[PathBuf] {
        &self.items
    }

    #[allow(dead_code)]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn current_index(&self) -> Option<usize> {
        self.current
    }

    pub fn current_path(&self) -> Option<&Path> {
        self.current
            .and_then(|idx| self.items.get(idx))
            .map(PathBuf::as_path)
    }

    pub fn repeat(&self) -> RepeatMode {
        self.repeat
    }

    #[allow(dead_code)]
    pub fn set_repeat(&mut self, mode: RepeatMode) {
        self.repeat = mode;
    }

    pub fn cycle_repeat(&mut self) -> RepeatMode {
        self.repeat = self.repeat.cycle();
        self.repeat
    }

    pub fn shuffle(&self) -> bool {
        self.shuffle
    }

    pub fn set_shuffle(&mut self, enabled: bool) {
        if self.shuffle == enabled {
            return;
        }
        self.shuffle = enabled;
        if enabled {
            self.rebuild_shuffle_order(true);
        } else {
            self.shuffle_order.clear();
            self.shuffle_pos = None;
        }
    }

    pub fn toggle_shuffle(&mut self) -> bool {
        self.set_shuffle(!self.shuffle);
        self.shuffle
    }

    /// Appends a track to the queue.
    pub fn add(&mut self, path: PathBuf) {
        let new_idx = self.items.len();
        self.items.push(path);

        if self.current.is_none() {
            self.current = Some(new_idx);
        }

        if self.shuffle {
            let insert_at = match self.shuffle_pos {
                Some(pos) if pos + 1 < self.shuffle_order.len() => {
                    let span = self.shuffle_order.len() - (pos + 1);
                    pos + 1 + self.next_rand_range(span + 1)
                }
                Some(pos) => (pos + 1).min(self.shuffle_order.len()),
                None => 0,
            };
            self.shuffle_order.insert(insert_at, new_idx);
            if self.shuffle_pos.is_none() {
                self.shuffle_pos = Some(0);
            }
        }
    }

    /// Inserts a track at `index` (clamped to `len()`), adjusting current and shuffle state.
    pub fn insert(&mut self, index: usize, path: PathBuf) -> usize {
        let idx = index.min(self.items.len());
        self.items.insert(idx, path);

        self.current = match self.current {
            None => Some(idx),
            Some(curr) if curr >= idx => Some(curr + 1),
            Some(curr) => Some(curr),
        };

        if self.shuffle {
            for slot in &mut self.shuffle_order {
                if *slot >= idx {
                    *slot += 1;
                }
            }
            let insert_at = match self.shuffle_pos {
                Some(pos) => (pos + 1).min(self.shuffle_order.len()),
                None => 0,
            };
            self.shuffle_order.insert(insert_at, idx);
            if self.shuffle_pos.is_none() {
                self.shuffle_pos = Some(0);
            }
        }
        idx
    }

    /// Returns `true` if a manual `next_track(false)` call can advance.
    pub fn can_go_next_manual(&self) -> bool {
        if self.items.is_empty() {
            return false;
        }
        if self.repeat == RepeatMode::All {
            return true;
        }
        if self.shuffle {
            return self
                .shuffle_pos
                .map(|p| p + 1 < self.shuffle_order.len())
                .unwrap_or(!self.shuffle_order.is_empty());
        }
        self.current
            .map(|c| c + 1 < self.items.len())
            .unwrap_or(true)
    }

    /// Removes the item at `index`, adjusting current pointer and shuffle state.
    pub fn remove(&mut self, index: usize) -> Option<PathBuf> {
        if index >= self.items.len() {
            return None;
        }
        let removed = self.items.remove(index);

        if self.items.is_empty() {
            self.current = None;
            self.shuffle_order.clear();
            self.shuffle_pos = None;
            return Some(removed);
        }

        self.current = self.current.map(|curr| {
            if index < curr {
                curr - 1
            } else if index == curr {
                curr.min(self.items.len() - 1)
            } else {
                curr
            }
        });

        if self.shuffle {
            let removed_shuffle_pos = self.shuffle_order.iter().position(|&idx| idx == index);
            self.shuffle_order.retain(|&idx| idx != index);
            for slot in &mut self.shuffle_order {
                if *slot > index {
                    *slot -= 1;
                }
            }
            if let Some(rem_pos) = removed_shuffle_pos {
                if self.shuffle_pos == Some(rem_pos) {
                    // Advance to the next shuffled slot (clamped to the end).
                    if self.shuffle_order.is_empty() {
                        self.shuffle_pos = None;
                        self.current = None;
                    } else {
                        let new_spos = rem_pos.min(self.shuffle_order.len() - 1);
                        self.shuffle_pos = Some(new_spos);
                        self.current = self.shuffle_order.get(new_spos).copied();
                    }
                } else if let Some(spos) = self.shuffle_pos {
                    if rem_pos < spos {
                        self.shuffle_pos = Some(spos - 1);
                    }
                }
            }
        }

        Some(removed)
    }

    /// Moves the item at `from` to index `to`, preserving the current track identity.
    pub fn reorder(&mut self, from: usize, to: usize) -> bool {
        let len = self.items.len();
        if from >= len || to >= len {
            return false;
        }
        if from == to {
            return true;
        }

        let item = self.items.remove(from);
        self.items.insert(to, item);

        let remap = |idx: usize| -> usize {
            if idx == from {
                to
            } else if from < to && idx > from && idx <= to {
                idx - 1
            } else if to < from && idx >= to && idx < from {
                idx + 1
            } else {
                idx
            }
        };

        self.current = self.current.map(remap);
        if self.shuffle {
            for slot in &mut self.shuffle_order {
                *slot = remap(*slot);
            }
        }

        true
    }

    #[allow(dead_code)]
    pub fn clear(&mut self) {
        self.items.clear();
        self.current = None;
        self.shuffle_order.clear();
        self.shuffle_pos = None;
    }

    /// Selects `index` as the current track and updates shuffle position if active.
    pub fn select(&mut self, index: usize) -> Option<&Path> {
        if index >= self.items.len() {
            return None;
        }
        self.current = Some(index);
        if self.shuffle {
            self.shuffle_pos = self.shuffle_order.iter().position(|&idx| idx == index);
        }
        self.current_path()
    }

    /// Returns the track that would play next on automatic advance, without mutating state.
    pub fn peek_next(&self) -> Option<&Path> {
        if self.items.is_empty() {
            return None;
        }
        if self.repeat == RepeatMode::One {
            return self.current_path();
        }
        let next_idx = self.peek_next_index()?;
        self.items.get(next_idx).map(PathBuf::as_path)
    }

    /// Advances to the next track.
    ///
    /// When `auto_advance` is `true` and `repeat == RepeatMode::One`, returns the current track.
    pub fn next_track(&mut self, auto_advance: bool) -> Option<&Path> {
        if self.items.is_empty() {
            return None;
        }
        if auto_advance && self.repeat == RepeatMode::One {
            if self.current.is_none() {
                self.current = Some(0);
            }
            return self.current_path();
        }

        if self.shuffle {
            let next_pos = match self.shuffle_pos {
                Some(pos) if pos + 1 < self.shuffle_order.len() => Some(pos + 1),
                Some(_) if self.repeat == RepeatMode::All => {
                    // Pin the track already advertised by peek_next() at position 0.
                    let next_item = self.shuffle_order.first().copied();
                    self.current = next_item;
                    self.rebuild_shuffle_order(true);
                    return self.current_path();
                }
                None if !self.shuffle_order.is_empty() => Some(0),
                _ => None,
            };
            let pos = next_pos?;
            self.shuffle_pos = Some(pos);
            self.current = self.shuffle_order.get(pos).copied();
            return self.current_path();
        }

        let next_idx = match self.current {
            Some(curr) if curr + 1 < self.items.len() => Some(curr + 1),
            Some(_) if self.repeat == RepeatMode::All => Some(0),
            None => Some(0),
            _ => None,
        };
        let idx = next_idx?;
        self.current = Some(idx);
        self.current_path()
    }

    /// Moves to the previous track.
    ///
    /// Wraps to the end when `repeat == RepeatMode::All`; otherwise clamps to the start.
    pub fn prev_track(&mut self) -> Option<&Path> {
        if self.items.is_empty() {
            return None;
        }

        if self.shuffle {
            let prev_pos = match self.shuffle_pos {
                Some(pos) if pos > 0 => pos - 1,
                Some(_) if self.repeat == RepeatMode::All => {
                    self.shuffle_order.len().saturating_sub(1)
                }
                _ => 0,
            };
            self.shuffle_pos = Some(prev_pos);
            self.current = self.shuffle_order.get(prev_pos).copied();
            return self.current_path();
        }

        let prev_idx = match self.current {
            Some(curr) if curr > 0 => curr - 1,
            Some(_) if self.repeat == RepeatMode::All => self.items.len() - 1,
            _ => 0,
        };
        self.current = Some(prev_idx);
        self.current_path()
    }

    fn peek_next_index(&self) -> Option<usize> {
        if self.items.is_empty() {
            return None;
        }
        if self.shuffle {
            return match self.shuffle_pos {
                Some(pos) if pos + 1 < self.shuffle_order.len() => {
                    self.shuffle_order.get(pos + 1).copied()
                }
                Some(_) if self.repeat == RepeatMode::All => self.shuffle_order.first().copied(),
                None => self.shuffle_order.first().copied(),
                _ => None,
            };
        }
        match self.current {
            Some(curr) if curr + 1 < self.items.len() => Some(curr + 1),
            Some(_) if self.repeat == RepeatMode::All => Some(0),
            None => Some(0),
            _ => None,
        }
    }

    fn rebuild_shuffle_order(&mut self, pin_current_first: bool) {
        self.shuffle_order = (0..self.items.len()).collect();
        if self.shuffle_order.is_empty() {
            self.shuffle_pos = None;
            return;
        }

        // Fisher-Yates shuffle using xorshift64.
        for i in (1..self.shuffle_order.len()).rev() {
            let j = self.next_rand_range(i + 1);
            self.shuffle_order.swap(i, j);
        }

        if pin_current_first {
            if let Some(curr) = self.current {
                if let Some(pos) = self.shuffle_order.iter().position(|&idx| idx == curr) {
                    self.shuffle_order.swap(0, pos);
                }
            }
        }
        self.shuffle_pos = Some(0);
    }

    fn next_rand_u64(&mut self) -> u64 {
        let mut x = self.rng_state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng_state = x;
        x
    }

    fn next_rand_range(&mut self, upper: usize) -> usize {
        if upper <= 1 {
            return 0;
        }
        (self.next_rand_u64() % upper as u64) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_queue(seed: u64) -> Queue {
        let mut q = Queue::with_seed(seed);
        for name in ["a.mp3", "b.mp3", "c.mp3", "d.mp3"] {
            q.add(PathBuf::from(name));
        }
        q.select(0);
        q
    }

    #[test]
    fn linear_next_prev_repeat_off() {
        let mut q = sample_queue(42);
        assert_eq!(q.current_path(), Some(Path::new("a.mp3")));
        assert_eq!(q.peek_next(), Some(Path::new("b.mp3")));

        assert_eq!(q.next_track(true), Some(Path::new("b.mp3")));
        assert_eq!(q.next_track(true), Some(Path::new("c.mp3")));
        assert_eq!(q.next_track(true), Some(Path::new("d.mp3")));
        assert_eq!(q.peek_next(), None);
        assert_eq!(q.next_track(true), None);

        assert_eq!(q.prev_track(), Some(Path::new("c.mp3")));
        assert_eq!(q.prev_track(), Some(Path::new("b.mp3")));
        assert_eq!(q.prev_track(), Some(Path::new("a.mp3")));
        assert_eq!(q.prev_track(), Some(Path::new("a.mp3")));
    }

    #[test]
    fn repeat_one_behavior() {
        let mut q = sample_queue(42);
        q.set_repeat(RepeatMode::One);
        assert_eq!(q.peek_next(), Some(Path::new("a.mp3")));
        assert_eq!(q.next_track(true), Some(Path::new("a.mp3")));
        // Manual next advances past the current track.
        assert_eq!(q.next_track(false), Some(Path::new("b.mp3")));
        assert_eq!(q.peek_next(), Some(Path::new("b.mp3")));
    }

    #[test]
    fn repeat_all_wraps_both_directions() {
        let mut q = sample_queue(42);
        q.set_repeat(RepeatMode::All);
        assert_eq!(q.prev_track(), Some(Path::new("d.mp3")));
        assert_eq!(q.peek_next(), Some(Path::new("a.mp3")));
        assert_eq!(q.next_track(true), Some(Path::new("a.mp3")));
    }

    #[test]
    fn remove_adjusts_current_correctly() {
        let mut q = sample_queue(7);
        q.select(2); // c.mp3
        assert_eq!(q.remove(0), Some(PathBuf::from("a.mp3")));
        assert_eq!(q.current_index(), Some(1));
        assert_eq!(q.current_path(), Some(Path::new("c.mp3")));

        assert_eq!(q.remove(1), Some(PathBuf::from("c.mp3")));
        assert_eq!(q.current_index(), Some(1));
        assert_eq!(q.current_path(), Some(Path::new("d.mp3")));

        assert_eq!(q.remove(1), Some(PathBuf::from("d.mp3")));
        assert_eq!(q.current_index(), Some(0));
        assert_eq!(q.current_path(), Some(Path::new("b.mp3")));

        assert_eq!(q.remove(0), Some(PathBuf::from("b.mp3")));
        assert_eq!(q.current_index(), None);
        assert_eq!(q.current_path(), None);
    }

    #[test]
    fn reorder_preserves_current_track_identity() {
        let mut q = sample_queue(9);
        q.select(1); // b.mp3
        assert!(q.reorder(1, 3));
        assert_eq!(q.current_index(), Some(3));
        assert_eq!(q.current_path(), Some(Path::new("b.mp3")));

        assert!(q.reorder(0, 3));
        assert_eq!(q.current_index(), Some(2));
        assert_eq!(q.current_path(), Some(Path::new("b.mp3")));

        assert!(!q.reorder(0, 10));
    }

    #[test]
    fn shuffle_keeps_current_first_and_visits_all() {
        let mut q = sample_queue(12345);
        q.select(2); // c.mp3
        q.set_shuffle(true);
        assert_eq!(q.current_path(), Some(Path::new("c.mp3")));

        let mut seen = vec![PathBuf::from("c.mp3")];
        while let Some(next) = q.next_track(true) {
            seen.push(next.to_path_buf());
        }
        assert_eq!(seen.len(), 4);
        seen.sort();
        assert_eq!(
            seen,
            vec![
                PathBuf::from("a.mp3"),
                PathBuf::from("b.mp3"),
                PathBuf::from("c.mp3"),
                PathBuf::from("d.mp3"),
            ]
        );
    }

    #[test]
    fn shuffle_handles_remove_and_reorder() {
        let mut q = sample_queue(99);
        q.select(0);
        q.set_shuffle(true);
        assert!(q.reorder(0, 2));
        assert_eq!(q.current_path(), Some(Path::new("a.mp3")));
        assert!(q.remove(1).is_some());
        assert_eq!(q.shuffle_order.len(), q.len());
    }

    #[test]
    fn shuffle_repeat_all_peek_matches_next_track() {
        let mut q = sample_queue(2025);
        q.set_repeat(RepeatMode::All);
        q.set_shuffle(true);
        for _ in 0..10 {
            let peeked = q.peek_next().map(Path::to_path_buf);
            let actual = q.next_track(true).map(Path::to_path_buf);
            assert_eq!(peeked, actual);
        }
    }

    #[test]
    fn insert_adjusts_current_and_shuffle_order() {
        let mut q = sample_queue(11);
        q.select(1); // b.mp3
        q.set_shuffle(true);
        let inserted = q.insert(0, PathBuf::from("new.mp3"));
        assert_eq!(inserted, 0);
        assert_eq!(q.current_index(), Some(2)); // b.mp3 shifted from 1 -> 2
        assert_eq!(q.current_path(), Some(Path::new("b.mp3")));
        assert_eq!(q.shuffle_order.len(), q.len());
        assert_eq!(q.shuffle_order[q.shuffle_pos.unwrap_or(0)], 2);
    }

    #[test]
    fn remove_current_in_shuffle_advances_to_next_shuffled_slot() {
        let mut q = sample_queue(31);
        q.select(0);
        q.set_shuffle(true);
        let expected_next = q.peek_next().map(Path::to_path_buf);
        let removed_idx = q.current_index().unwrap_or(0);
        assert!(q.remove(removed_idx).is_some());
        assert_eq!(q.current_path().map(Path::to_path_buf), expected_next);
        assert_eq!(q.shuffle_order.len(), q.len());
    }
}
