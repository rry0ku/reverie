//! Terminal album art renderer with native Kitty / iTerm2 image protocol support
//! and half-block (`▀`) fallback via `ffmpeg`.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

/// Supported terminal graphics protocol for album art.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageProtocol {
    Kitty,
    ITerm2,
    HalfBlock,
}

/// Detects the best image rendering protocol supported by the current terminal.
pub fn detect_protocol() -> ImageProtocol {
    if std::env::var_os("KITTY_WINDOW_ID")
        .filter(|v| !v.is_empty())
        .is_some()
    {
        return ImageProtocol::Kitty;
    }

    let term = std::env::var("TERM")
        .unwrap_or_default()
        .to_lowercase();
    let term_program = std::env::var("TERM_PROGRAM")
        .unwrap_or_default()
        .to_lowercase();
    let lc_terminal = std::env::var("LC_TERMINAL")
        .unwrap_or_default()
        .to_lowercase();

    if term.contains("kitty")
        || term.contains("ghostty")
        || term_program.contains("kitty")
        || term_program.contains("ghostty")
        || term_program.contains("wezterm")
        || term_program.contains("konsole")
    {
        return ImageProtocol::Kitty;
    }

    if term_program.contains("iterm")
        || term_program.contains("tabby")
        || term_program.contains("hyper")
        || term_program.contains("rio")
        || lc_terminal.contains("iterm2")
    {
        return ImageProtocol::ITerm2;
    }

    ImageProtocol::HalfBlock
}

/// Encodes raw bytes using standard RFC 4648 base64 (zero external crates).
pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = chunk.get(1).copied().unwrap_or(0) as usize;
        let b2 = chunk.get(2).copied().unwrap_or(0) as usize;
        out.push(TABLE[b0 >> 2] as char);
        out.push(TABLE[((b0 & 0x03) << 4) | (b1 >> 4)] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((b1 & 0x0f) << 2) | (b2 >> 6)] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[b2 & 0x3f] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Converts a cover image file into crisp 360×360 PNG bytes for native terminal display.
pub fn encode_cover_png(path: &Path) -> Option<Vec<u8>> {
    if !path.is_file() {
        return None;
    }
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args([
            "-vf",
            "scale=360:360:force_original_aspect_ratio=increase,crop=360:360",
            "-f",
            "image2pipe",
            "-vcodec",
            "png",
            "-",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok();

    if let Some(output) = out {
        if output.status.success() && !output.stdout.is_empty() {
            return Some(output.stdout);
        }
    }

    // Fallback: if the cached file is already a PNG, pass it directly.
    if path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("png"))
        .unwrap_or(false)
    {
        return std::fs::read(path).ok().filter(|b| !b.is_empty());
    }
    None
}

/// Writes Kitty Graphics Protocol escape sequences for `png_bytes` fitted into `rect`.
fn write_kitty_image(writer: &mut impl Write, png_bytes: &[u8], rect: Rect) -> std::io::Result<()> {
    let encoded = base64_encode(png_bytes);
    let bytes = encoded.as_bytes();
    let chunks: Vec<&[u8]> = bytes.chunks(4096).collect();
    if chunks.is_empty() {
        return Ok(());
    }
    for (idx, chunk) in chunks.iter().enumerate() {
        let more = if idx + 1 < chunks.len() { 1 } else { 0 };
        if idx == 0 {
            write!(
                writer,
                "\x1b_Ga=T,f=100,i=1,c={},r={},q=2,m={more};",
                rect.width, rect.height
            )?;
        } else {
            write!(writer, "\x1b_Gm={more};")?;
        }
        writer.write_all(chunk)?;
        write!(writer, "\x1b\\")?;
    }
    Ok(())
}

/// Draws a native full-resolution image into `rect` using the detected terminal protocol.
pub fn draw_native_image(
    writer: &mut impl Write,
    protocol: ImageProtocol,
    png_bytes: &[u8],
    rect: Rect,
) -> std::io::Result<()> {
    if rect.width == 0 || rect.height == 0 || png_bytes.is_empty() {
        return Ok(());
    }
    write!(writer, "\x1b[s\x1b[{};{}H", rect.y + 1, rect.x + 1)?;
    match protocol {
        ImageProtocol::Kitty => write_kitty_image(writer, png_bytes, rect)?,
        ImageProtocol::ITerm2 => {
            let encoded = base64_encode(png_bytes);
            write!(
                writer,
                "\x1b]1337;File=inline=1;width={};height={};preserveAspectRatio=1:{encoded}\x07",
                rect.width, rect.height
            )?;
        }
        ImageProtocol::HalfBlock => {}
    }
    write!(writer, "\x1b[u")?;
    writer.flush()
}

/// Deletes any previously placed native image (no-op for iTerm2/HalfBlock).
pub fn clear_native_image(writer: &mut impl Write, protocol: ImageProtocol) -> std::io::Result<()> {
    if protocol == ImageProtocol::Kitty {
        write!(writer, "\x1b_Ga=d,d=i,i=1,q=2\x1b\\")?;
        writer.flush()?;
    }
    Ok(())
}

/// Renders an image file at `path` into `rows` lines of `cols` half-block (`▀`) characters.
///
/// Fallback for terminals that do not support Kitty or iTerm2 image protocols.
pub fn render_cover_art_lines(path: &Path, cols: u16, rows: u16) -> Option<Vec<Line<'static>>> {
    if cols == 0 || rows == 0 || !path.is_file() {
        return None;
    }
    let px_w = cols as usize;
    let px_h = (rows as usize) * 2;
    let scale_filter = format!(
        "scale={px_w}:{px_h}:force_original_aspect_ratio=increase,crop={px_w}:{px_h}"
    );

    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-vf", &scale_filter, "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;

    if !out.status.success() {
        return None;
    }
    let expected = px_w * px_h * 3;
    if out.stdout.len() < expected {
        return None;
    }

    let data = &out.stdout[..expected];
    let stride = px_w * 3;
    let mut lines = Vec::with_capacity(rows as usize);

    for r in 0..rows as usize {
        let top_row = (r * 2) * stride;
        let bot_row = (r * 2 + 1) * stride;
        let mut spans = Vec::with_capacity(px_w);
        for c in 0..px_w {
            let ti = top_row + c * 3;
            let bi = bot_row + c * 3;
            let fg = Color::Rgb(data[ti], data[ti + 1], data[ti + 2]);
            let bg = Color::Rgb(data[bi], data[bi + 1], data[bi + 2]);
            spans.push(Span::styled("▀", Style::default().fg(fg).bg(bg)));
        }
        lines.push(Line::from(spans));
    }
    Some(lines)
}

fn rgb_hue_deg(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d <= 1e-5 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-5);
    let h = if (max - rf).abs() <= 1e-5 {
        60.0 * ((gf - bf) / d).rem_euclid(6.0)
    } else if (max - gf).abs() <= 1e-5 {
        60.0 * ((bf - rf) / d + 2.0)
    } else {
        60.0 * ((rf - gf) / d + 4.0)
    };
    (h, s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
}

/// Dominant `(accent, secondary)` RGB color pair extracted from cover art.
pub type RgbPalette = ((u8, u8, u8), (u8, u8, u8));

/// Extracts dominant `(accent, secondary)` RGB colors from packed `rgb24` pixel bytes.
pub fn extract_palette_from_rgb24(rgb: &[u8]) -> Option<RgbPalette> {
    let mut weights = [0.0f32; 12];
    let mut r_sum = [0.0f32; 12];
    let mut g_sum = [0.0f32; 12];
    let mut b_sum = [0.0f32; 12];

    for px in rgb.chunks_exact(3) {
        let (r, g, b) = (px[0], px[1], px[2]);
        let (h, s, l) = rgb_hue_deg(r, g, b);
        if s < 0.16 || l < 0.12 || l > 0.88 {
            continue;
        }
        let bucket = ((h / 30.0).floor() as usize) % 12;
        let w = s * (1.0 - (2.0 * l - 1.0).abs());
        weights[bucket] += w;
        r_sum[bucket] += r as f32 * w;
        g_sum[bucket] += g as f32 * w;
        b_sum[bucket] += b as f32 * w;
    }

    let (best_idx, &best_w) = weights
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))?;
    if best_w <= 0.0 {
        return None;
    }

    let avg = |i: usize| -> (u8, u8, u8) {
        let w = weights[i].max(1e-5);
        (
            (r_sum[i] / w).round().clamp(0.0, 255.0) as u8,
            (g_sum[i] / w).round().clamp(0.0, 255.0) as u8,
            (b_sum[i] / w).round().clamp(0.0, 255.0) as u8,
        )
    };

    let accent = avg(best_idx);

    let mut second_idx: Option<usize> = None;
    let mut second_w = 0.0f32;
    for (i, &w) in weights.iter().enumerate() {
        let dist = ((i as isize - best_idx as isize).abs()).min(12 - (i as isize - best_idx as isize).abs());
        if dist >= 2 && w > second_w {
            second_w = w;
            second_idx = Some(i);
        }
    }

    let secondary = match second_idx {
        Some(i) if second_w > best_w * 0.15 => avg(i),
        _ => (
            ((accent.0 as f32 * 0.8 + 45.0).clamp(0.0, 255.0)) as u8,
            ((accent.1 as f32 * 0.85 + 25.0).clamp(0.0, 255.0)) as u8,
            ((accent.2 as f32 * 0.85 + 35.0).clamp(0.0, 255.0)) as u8,
        ),
    };

    Some((accent, secondary))
}

/// Samples a cover image down to 24×24 via `ffmpeg` and extracts dominant `(accent, secondary)` colors.
pub fn extract_palette_from_cover(path: &Path) -> Option<RgbPalette> {
    if !path.is_file() {
        return None;
    }
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-vf", "scale=24:24", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() || out.stdout.len() < 3 {
        return None;
    }
    extract_palette_from_rgb24(&out.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_encode_matches_rfc4648_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn kitty_escape_chunks_large_payload() -> std::io::Result<()> {
        let payload = vec![0x42u8; 4096]; // base64 is 5464 bytes -> 2 chunks
        let mut buf = Vec::new();
        write_kitty_image(&mut buf, &payload, Rect::new(2, 3, 20, 10))?;
        let text = String::from_utf8_lossy(&buf);
        assert!(text.starts_with("\x1b_Ga=T,f=100,i=1,c=20,r=10,q=2,m=1;"));
        assert!(text.contains("\x1b\\\x1b_Gm=0;"));
        assert!(text.ends_with("\x1b\\"));
        Ok(())
    }

    #[test]
    fn extract_palette_picks_dominant_and_distinct_secondary() {
        let mut rgb = Vec::new();
        for _ in 0..40 {
            rgb.extend_from_slice(&[220, 60, 80]); // dominant crimson
        }
        for _ in 0..20 {
            rgb.extend_from_slice(&[60, 170, 230]); // distinct cyan-blue
        }
        let palette = extract_palette_from_rgb24(&rgb);
        assert!(palette.is_some());
        if let Some((accent, secondary)) = palette {
            assert!(accent.0 > accent.2);
            assert!(secondary.2 > secondary.0);
        }
    }
}
