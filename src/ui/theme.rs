//! Customizable color themes with 24 curated presets, RGB/HSL nudging, hex editing, and persistence.

use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use ratatui::style::Color;
use serde::{Deserialize, Serialize};

pub const THEME_SLOTS: &[&str] = &[
    "primary text",
    "soft text",
    "muted text",
    "accent",
    "secondary",
    "tertiary",
    "border",
    "selected bg",
    "hover bg",
];

/// Complete customizable color palette for `reverie`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Theme {
    pub name: String,
    pub ink_primary: (u8, u8, u8),
    pub ink_soft: (u8, u8, u8),
    pub ink_muted: (u8, u8, u8),
    pub accent: (u8, u8, u8),
    pub secondary: (u8, u8, u8),
    pub tertiary: (u8, u8, u8),
    pub border: (u8, u8, u8),
    pub selected_bg: (u8, u8, u8),
    pub hover_bg: (u8, u8, u8),
}

impl Default for Theme {
    fn default() -> Self {
        Self::glacier()
    }
}

impl Theme {
    pub fn glacier() -> Self {
        Self {
            name: "Glacier".into(),
            ink_primary: (220, 232, 244),
            ink_soft: (162, 182, 204),
            ink_muted: (106, 124, 145),
            accent: (125, 196, 238),
            secondary: (154, 180, 232),
            tertiary: (118, 212, 218),
            border: (58, 74, 92),
            selected_bg: (30, 44, 60),
            hover_bg: (22, 33, 46),
        }
    }

    /// Returns 24 curated built-in color schemes.
    pub fn presets() -> Vec<Self> {
        vec![
            Self::glacier(),
            Self {
                name: "Catppuccin Mocha".into(),
                ink_primary: (205, 214, 244),
                ink_soft: (166, 173, 200),
                ink_muted: (108, 112, 134),
                accent: (137, 180, 250),
                secondary: (203, 166, 247),
                tertiary: (148, 226, 213),
                border: (69, 71, 90),
                selected_bg: (49, 50, 68),
                hover_bg: (36, 39, 58),
            },
            Self {
                name: "Catppuccin Macchiato".into(),
                ink_primary: (202, 211, 245),
                ink_soft: (165, 173, 203),
                ink_muted: (110, 115, 141),
                accent: (138, 173, 244),
                secondary: (198, 160, 246),
                tertiary: (139, 213, 202),
                border: (73, 77, 100),
                selected_bg: (54, 58, 79),
                hover_bg: (42, 45, 62),
            },
            Self {
                name: "Catppuccin Frappé".into(),
                ink_primary: (198, 208, 245),
                ink_soft: (165, 173, 206),
                ink_muted: (115, 121, 148),
                accent: (140, 170, 238),
                secondary: (202, 158, 230),
                tertiary: (129, 200, 190),
                border: (81, 87, 109),
                selected_bg: (65, 69, 89),
                hover_bg: (52, 55, 72),
            },
            Self {
                name: "Tokyo Night".into(),
                ink_primary: (192, 202, 245),
                ink_soft: (169, 177, 214),
                ink_muted: (86, 95, 137),
                accent: (122, 162, 247),
                secondary: (187, 154, 247),
                tertiary: (125, 207, 255),
                border: (59, 66, 97),
                selected_bg: (40, 52, 87),
                hover_bg: (30, 39, 65),
            },
            Self {
                name: "Tokyo Night Storm".into(),
                ink_primary: (192, 202, 245),
                ink_soft: (169, 177, 214),
                ink_muted: (100, 110, 152),
                accent: (125, 207, 255),
                secondary: (187, 154, 247),
                tertiary: (115, 218, 202),
                border: (65, 72, 104),
                selected_bg: (46, 54, 82),
                hover_bg: (38, 45, 68),
            },
            Self {
                name: "Nord".into(),
                ink_primary: (229, 233, 240),
                ink_soft: (216, 222, 233),
                ink_muted: (112, 126, 152),
                accent: (136, 192, 208),
                secondary: (129, 161, 193),
                tertiary: (163, 190, 140),
                border: (76, 86, 106),
                selected_bg: (59, 66, 82),
                hover_bg: (46, 52, 64),
            },
            Self {
                name: "Dracula".into(),
                ink_primary: (248, 248, 242),
                ink_soft: (196, 200, 220),
                ink_muted: (98, 114, 164),
                accent: (189, 147, 249),
                secondary: (255, 121, 198),
                tertiary: (139, 233, 253),
                border: (68, 71, 90),
                selected_bg: (54, 57, 74),
                hover_bg: (44, 46, 62),
            },
            Self {
                name: "Gruvbox Dark".into(),
                ink_primary: (235, 219, 178),
                ink_soft: (213, 196, 161),
                ink_muted: (146, 131, 116),
                accent: (250, 189, 47),
                secondary: (254, 128, 25),
                tertiary: (184, 187, 38),
                border: (80, 73, 69),
                selected_bg: (60, 56, 54),
                hover_bg: (48, 45, 43),
            },
            Self {
                name: "Rosé Pine".into(),
                ink_primary: (224, 222, 244),
                ink_soft: (144, 140, 170),
                ink_muted: (110, 106, 134),
                accent: (235, 188, 186),
                secondary: (196, 167, 231),
                tertiary: (156, 207, 216),
                border: (64, 61, 82),
                selected_bg: (38, 35, 58),
                hover_bg: (31, 29, 46),
            },
            Self {
                name: "Rosé Pine Moon".into(),
                ink_primary: (224, 222, 244),
                ink_soft: (144, 140, 170),
                ink_muted: (110, 106, 134),
                accent: (234, 154, 151),
                secondary: (196, 167, 231),
                tertiary: (62, 143, 176),
                border: (68, 65, 90),
                selected_bg: (42, 39, 63),
                hover_bg: (35, 33, 54),
            },
            Self {
                name: "Kanagawa".into(),
                ink_primary: (220, 215, 186),
                ink_soft: (180, 174, 148),
                ink_muted: (114, 113, 105),
                accent: (126, 156, 216),
                secondary: (149, 127, 184),
                tertiary: (118, 148, 106),
                border: (84, 84, 109),
                selected_bg: (45, 79, 103),
                hover_bg: (34, 50, 73),
            },
            Self {
                name: "Everforest".into(),
                ink_primary: (211, 198, 170),
                ink_soft: (167, 178, 154),
                ink_muted: (122, 132, 120),
                accent: (167, 192, 128),
                secondary: (131, 192, 146),
                tertiary: (219, 188, 127),
                border: (74, 86, 82),
                selected_bg: (52, 63, 68),
                hover_bg: (44, 53, 58),
            },
            Self {
                name: "One Dark".into(),
                ink_primary: (220, 223, 228),
                ink_soft: (171, 178, 191),
                ink_muted: (92, 99, 112),
                accent: (97, 175, 239),
                secondary: (198, 120, 221),
                tertiary: (152, 195, 121),
                border: (62, 68, 81),
                selected_bg: (44, 50, 60),
                hover_bg: (36, 41, 49),
            },
            Self {
                name: "Solarized Dark".into(),
                ink_primary: (238, 232, 213),
                ink_soft: (147, 161, 161),
                ink_muted: (101, 123, 131),
                accent: (38, 139, 210),
                secondary: (42, 161, 152),
                tertiary: (133, 153, 0),
                border: (46, 88, 99),
                selected_bg: (7, 54, 66),
                hover_bg: (4, 44, 54),
            },
            Self {
                name: "Monokai Pro".into(),
                ink_primary: (252, 252, 250),
                ink_soft: (193, 192, 192),
                ink_muted: (114, 112, 114),
                accent: (255, 216, 102),
                secondary: (255, 97, 136),
                tertiary: (169, 220, 118),
                border: (78, 76, 82),
                selected_bg: (58, 56, 62),
                hover_bg: (46, 44, 50),
            },
            Self {
                name: "Ayu Mirage".into(),
                ink_primary: (204, 202, 194),
                ink_soft: (154, 162, 174),
                ink_muted: (92, 103, 115),
                accent: (255, 204, 102),
                secondary: (115, 208, 255),
                tertiary: (186, 230, 126),
                border: (60, 69, 82),
                selected_bg: (40, 48, 60),
                hover_bg: (33, 40, 50),
            },
            Self {
                name: "Sakura".into(),
                ink_primary: (244, 228, 234),
                ink_soft: (206, 172, 186),
                ink_muted: (138, 108, 122),
                accent: (242, 162, 190),
                secondary: (222, 148, 212),
                tertiary: (174, 212, 198),
                border: (92, 68, 80),
                selected_bg: (56, 38, 48),
                hover_bg: (44, 30, 38),
            },
            Self {
                name: "Amber Tape".into(),
                ink_primary: (230, 224, 212),
                ink_soft: (176, 168, 154),
                ink_muted: (118, 113, 105),
                accent: (212, 166, 106),
                secondary: (186, 134, 134),
                tertiary: (146, 174, 140),
                border: (74, 71, 66),
                selected_bg: (46, 43, 39),
                hover_bg: (35, 33, 30),
            },
            Self {
                name: "Monochrome".into(),
                ink_primary: (236, 236, 236),
                ink_soft: (178, 178, 178),
                ink_muted: (110, 110, 110),
                accent: (220, 220, 220),
                secondary: (168, 168, 168),
                tertiary: (196, 196, 196),
                border: (68, 68, 68),
                selected_bg: (44, 44, 44),
                hover_bg: (34, 34, 34),
            },
            Self {
                name: "Midnight Violet".into(),
                ink_primary: (232, 224, 248),
                ink_soft: (178, 164, 210),
                ink_muted: (116, 102, 148),
                accent: (176, 138, 250),
                secondary: (226, 142, 214),
                tertiary: (132, 186, 246),
                border: (72, 58, 98),
                selected_bg: (44, 34, 66),
                hover_bg: (34, 26, 52),
            },
            Self {
                name: "Matcha".into(),
                ink_primary: (226, 234, 220),
                ink_soft: (172, 188, 164),
                ink_muted: (110, 126, 104),
                accent: (148, 204, 138),
                secondary: (186, 208, 134),
                tertiary: (126, 196, 178),
                border: (64, 78, 60),
                selected_bg: (38, 50, 36),
                hover_bg: (28, 38, 28),
            },
            Self {
                name: "Crimson Dusk".into(),
                ink_primary: (242, 226, 226),
                ink_soft: (196, 166, 166),
                ink_muted: (136, 104, 104),
                accent: (230, 108, 118),
                secondary: (234, 154, 124),
                tertiary: (206, 138, 168),
                border: (88, 58, 62),
                selected_bg: (56, 32, 36),
                hover_bg: (42, 24, 28),
            },
            Self {
                name: "Cyber Cyan".into(),
                ink_primary: (222, 246, 248),
                ink_soft: (152, 206, 214),
                ink_muted: (88, 136, 146),
                accent: (64, 228, 232),
                secondary: (98, 178, 248),
                tertiary: (116, 238, 186),
                border: (42, 86, 94),
                selected_bg: (22, 52, 60),
                hover_bg: (16, 38, 46),
            },
        ]
    }

    pub fn c_ink_primary(&self) -> Color {
        rgb(self.ink_primary)
    }

    pub fn c_ink_soft(&self) -> Color {
        rgb(self.ink_soft)
    }

    pub fn c_ink_muted(&self) -> Color {
        rgb(self.ink_muted)
    }

    pub fn c_accent(&self) -> Color {
        rgb(self.accent)
    }

    pub fn c_secondary(&self) -> Color {
        rgb(self.secondary)
    }

    pub fn c_tertiary(&self) -> Color {
        rgb(self.tertiary)
    }

    pub fn c_border(&self) -> Color {
        rgb(self.border)
    }

    pub fn c_selected_bg(&self) -> Color {
        rgb(self.selected_bg)
    }

    pub fn c_hover_bg(&self) -> Color {
        rgb(self.hover_bg)
    }

    pub fn slot_rgb(&self, idx: usize) -> (u8, u8, u8) {
        match idx {
            0 => self.ink_primary,
            1 => self.ink_soft,
            2 => self.ink_muted,
            3 => self.accent,
            4 => self.secondary,
            5 => self.tertiary,
            6 => self.border,
            7 => self.selected_bg,
            _ => self.hover_bg,
        }
    }

    pub fn set_slot_rgb(&mut self, idx: usize, color: (u8, u8, u8)) {
        match idx {
            0 => self.ink_primary = color,
            1 => self.ink_soft = color,
            2 => self.ink_muted = color,
            3 => self.accent = color,
            4 => self.secondary = color,
            5 => self.tertiary = color,
            6 => self.border = color,
            7 => self.selected_bg = color,
            _ => self.hover_bg = color,
        }
        self.name = "Custom".into();
    }

    pub fn shift_slot_hue(&mut self, idx: usize, degrees: f32) {
        let (h, s, l) = rgb_to_hsl(self.slot_rgb(idx));
        let next_h = (h + degrees).rem_euclid(360.0);
        let next_s = if s < 0.08 { 0.45 } else { s };
        self.set_slot_rgb(idx, hsl_to_rgb(next_h, next_s, l));
    }

    pub fn shift_slot_lightness(&mut self, idx: usize, delta: f32) {
        let (h, s, l) = rgb_to_hsl(self.slot_rgb(idx));
        let next_l = (l + delta).clamp(0.05, 0.96);
        self.set_slot_rgb(idx, hsl_to_rgb(h, s, next_l));
    }

    /// Returns a readable dark-terminal theme tinted from cover-art `(accent, secondary)` colors.
    pub fn with_chameleon(&self, accent: (u8, u8, u8), secondary: (u8, u8, u8)) -> Self {
        let (ah, asat, alit) = rgb_to_hsl(accent);
        let (sh, ssat, slit) = rgb_to_hsl(secondary);
        let norm_accent = hsl_to_rgb(ah, asat.clamp(0.48, 0.80), alit.clamp(0.62, 0.76));
        let norm_secondary = hsl_to_rgb(sh, ssat.clamp(0.38, 0.70), slit.clamp(0.56, 0.70));
        let norm_tertiary = hsl_to_rgb((ah + 45.0).rem_euclid(360.0), asat.clamp(0.38, 0.65), 0.68);
        let border = hsl_to_rgb(ah, asat.clamp(0.16, 0.30), 0.30);
        let selected_bg = hsl_to_rgb(ah, asat.clamp(0.20, 0.36), 0.17);
        let hover_bg = hsl_to_rgb(ah, asat.clamp(0.16, 0.30), 0.13);

        Self {
            name: self.name.clone(),
            ink_primary: self.ink_primary,
            ink_soft: self.ink_soft,
            ink_muted: self.ink_muted,
            accent: norm_accent,
            secondary: norm_secondary,
            tertiary: norm_tertiary,
            border,
            selected_bg,
            hover_bg,
        }
    }

    /// Smoothly steps every color slot toward `target`. Returns `true` if any channel changed.
    pub fn lerp_toward(&mut self, target: &Theme, alpha: f32) -> bool {
        let a = alpha.clamp(0.05, 1.0);
        let mut changed = false;
        let mut lerp_rgb = |cur: &mut (u8, u8, u8), dst: (u8, u8, u8)| {
            let mut step = |c: &mut u8, d: u8| {
                if *c == d {
                    return;
                }
                let diff = d as f32 - *c as f32;
                let stepped = (*c as f32 + diff * a).round().clamp(0.0, 255.0) as u8;
                let next = if diff.abs() <= 1.2 || stepped == *c {
                    d
                } else {
                    stepped
                };
                if next != *c {
                    *c = next;
                    changed = true;
                }
            };
            step(&mut cur.0, dst.0);
            step(&mut cur.1, dst.1);
            step(&mut cur.2, dst.2);
        };
        lerp_rgb(&mut self.ink_primary, target.ink_primary);
        lerp_rgb(&mut self.ink_soft, target.ink_soft);
        lerp_rgb(&mut self.ink_muted, target.ink_muted);
        lerp_rgb(&mut self.accent, target.accent);
        lerp_rgb(&mut self.secondary, target.secondary);
        lerp_rgb(&mut self.tertiary, target.tertiary);
        lerp_rgb(&mut self.border, target.border);
        lerp_rgb(&mut self.selected_bg, target.selected_bg);
        lerp_rgb(&mut self.hover_bg, target.hover_bg);
        changed
    }

    pub fn load(path: &Path) -> Option<Self> {
        let raw = fs::read_to_string(path).ok()?;
        serde_json::from_str(&raw).ok()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).with_context(|| {
                format!("failed to create theme directory '{}'", parent.display())
            })?;
        }
        let json = serde_json::to_string_pretty(self).context("failed to serialize theme")?;
        let tmp_path = path.with_extension("json.tmp");
        fs::write(&tmp_path, json)
            .with_context(|| format!("failed to write temp theme '{}'", tmp_path.display()))?;
        fs::rename(&tmp_path, path)
            .with_context(|| format!("failed to finalize theme '{}'", path.display()))?;
        Ok(())
    }
}

fn rgb(c: (u8, u8, u8)) -> Color {
    Color::Rgb(c.0, c.1, c.2)
}

pub fn format_hex(c: (u8, u8, u8)) -> String {
    format!("#{:02X}{:02X}{:02X}", c.0, c.1, c.2)
}

pub fn parse_hex(input: &str) -> Option<(u8, u8, u8)> {
    let hex = input.trim().trim_start_matches('#');
    if hex.len() != 6 || !hex.is_ascii() {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some((r, g, b))
}

fn rgb_to_hsl(c: (u8, u8, u8)) -> (f32, f32, f32) {
    let r = c.0 as f32 / 255.0;
    let g = c.1 as f32 / 255.0;
    let b = c.2 as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let l = (max + min) * 0.5;
    if delta <= f32::EPSILON {
        return (0.0, 0.0, l);
    }
    let s = delta / (1.0 - (2.0 * l - 1.0).abs()).max(f32::EPSILON);
    let h = if (max - r).abs() <= f32::EPSILON {
        60.0 * (((g - b) / delta).rem_euclid(6.0))
    } else if (max - g).abs() <= f32::EPSILON {
        60.0 * ((b - r) / delta + 2.0)
    } else {
        60.0 * ((r - g) / delta + 4.0)
    };
    (h, s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (u8, u8, u8) {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = l - c * 0.5;
    let (r1, g1, b1) = match h.rem_euclid(360.0) {
        h if h < 60.0 => (c, x, 0.0),
        h if h < 120.0 => (x, c, 0.0),
        h if h < 180.0 => (0.0, c, x),
        h if h < 240.0 => (0.0, x, c),
        h if h < 300.0 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    (
        ((r1 + m).clamp(0.0, 1.0) * 255.0).round() as u8,
        ((g1 + m).clamp(0.0, 1.0) * 255.0).round() as u8,
        ((b1 + m).clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn all_24_presets_have_unique_names() {
        let presets = Theme::presets();
        assert_eq!(presets.len(), 24);
        let names: HashSet<&str> = presets.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names.len(), 24);
    }

    #[test]
    fn hex_parse_and_format_roundtrip() {
        let rgb = (125, 196, 238);
        assert_eq!(format_hex(rgb), "#7DC4EE");
        assert_eq!(parse_hex("#7DC4EE"), Some(rgb));
        assert_eq!(parse_hex("7dc4ee"), Some(rgb));
        assert_eq!(parse_hex("#123"), None);
        assert_eq!(parse_hex("zzzzzz"), None);
    }

    #[test]
    fn hue_and_lightness_shifts_update_slot_and_name() {
        let mut theme = Theme::default();
        let before = theme.slot_rgb(3);
        theme.shift_slot_hue(3, 60.0);
        assert_ne!(theme.slot_rgb(3), before);
        assert_eq!(theme.name, "Custom");
        let after_hue = theme.slot_rgb(3);
        theme.shift_slot_lightness(3, -0.1);
        assert_ne!(theme.slot_rgb(3), after_hue);
    }

    #[test]
    fn save_and_load_roundtrip() -> Result<()> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!("reverie_theme_{nanos}/theme.json"));
        let theme = Theme::presets()[1].clone();
        theme.save(&path)?;
        assert_eq!(Theme::load(&path), Some(theme));
        if let Some(dir) = path.parent() {
            let _ = fs::remove_dir_all(dir);
        }
        Ok(())
    }

    #[test]
    fn chameleon_keeps_readable_contrast_and_lerp_converges() {
        let base = Theme::default();
        let target = base.with_chameleon((10, 10, 10), (250, 0, 0));
        let (_, _, alit) = rgb_to_hsl(target.accent);
        assert!(alit >= 0.60 && alit <= 0.78);

        let mut cur = base.clone();
        for _ in 0..80 {
            if !cur.lerp_toward(&target, 0.22) {
                break;
            }
        }
        assert_eq!(cur.accent, target.accent);
        assert!(!cur.lerp_toward(&target, 0.22));
    }
}
