//! Screens as SVG pictures, for the README. Only the tests draw them.

use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};
use std::fmt::Write;

/// The size of a character cell, in pixels.
const CELL: (f32, f32) = (8.4, 18.0);
const FOREGROUND: &str = "#d4d4d8";
const BACKGROUND: &str = "#0f1117";

fn hex(color: Color, default: &str) -> String {
    match color {
        Color::Rgb(r, g, b) => return format!("#{r:02x}{g:02x}{b:02x}"),
        Color::Black => "#1f2937",
        Color::Red | Color::LightRed => "#f87171",
        Color::Green | Color::LightGreen => "#4ade80",
        Color::Yellow | Color::LightYellow => "#facc15",
        Color::Blue | Color::LightBlue => "#60a5fa",
        Color::Magenta | Color::LightMagenta => "#e879f9",
        Color::Cyan | Color::LightCyan => "#22d3ee",
        Color::Gray => "#9ca3af",
        Color::DarkGray => "#6b7280",
        Color::White => "#f9fafb",
        _ => default,
    }
    .to_string()
}

/// The arms of a box-drawing character: left, right, up, down.
fn arms(symbol: &str) -> Option<[bool; 4]> {
    Some(match symbol {
        "\u{2500}" => [true, true, false, false],
        "\u{2502}" => [false, false, true, true],
        "\u{250c}" => [false, true, false, true],
        "\u{2510}" => [true, false, false, true],
        "\u{2514}" => [false, true, true, false],
        "\u{2518}" => [true, false, true, false],
        "\u{251c}" => [false, true, true, true],
        "\u{2524}" => [true, false, true, true],
        "\u{252c}" => [true, true, false, true],
        "\u{2534}" => [true, true, true, false],
        "\u{253c}" => [true, true, true, true],
        _ => return None,
    })
}

/// The part of its cell a block character fills (top and height, as
/// fractions) and how solidly.
fn block(symbol: &str) -> Option<(f32, f32, f32)> {
    Some(match symbol {
        "\u{2588}" => (0.0, 1.0, 1.0),
        "\u{2593}" => (0.0, 1.0, 0.6),
        "\u{2592}" => (0.0, 1.0, 0.4),
        "\u{2591}" => (0.0, 1.0, 0.2),
        "\u{2580}" => (0.0, 0.5, 1.0),
        "\u{2584}" => (0.5, 0.5, 1.0),
        _ => return None,
    })
}

fn escaped(symbol: &str) -> &str {
    match symbol {
        "<" => "&lt;",
        ">" => "&gt;",
        "&" => "&amp;",
        other => other,
    }
}

/// The screen as an SVG picture: every cell where the terminal would put it,
/// with lines and blocks drawn as shapes so that they join up in any font.
pub(super) fn picture(buffer: &Buffer) -> String {
    let (w, h) = CELL;
    let area = buffer.area;
    let (width, height) = (f32::from(area.width) * w, f32::from(area.height) * h);
    let mut out = String::new();
    // Writing to a String cannot fail.
    let _ = writeln!(
        out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width:.0} {height:.0}" font-family="ui-monospace,SFMono-Regular,Menlo,Consolas,'DejaVu Sans Mono',monospace" font-size="14">"#
    );
    let _ = writeln!(out, r#"<rect width="100%" height="100%" rx="6" fill="{BACKGROUND}"/>"#);
    for row in 0..area.height {
        for column in 0..area.width {
            let Some(cell) = buffer.cell((column, row)) else { continue };
            let (x, y) = (f32::from(column) * w, f32::from(row) * h);
            let reversed = cell.modifier.contains(Modifier::REVERSED);
            let (mut fg, mut bg) = (hex(cell.fg, FOREGROUND), hex(cell.bg, BACKGROUND));
            if reversed {
                std::mem::swap(&mut fg, &mut bg);
            }
            if bg != BACKGROUND {
                // A hair wider than the cell, so that neighbors leave no seam.
                let _ = writeln!(
                    out,
                    r#"<rect x="{x:.1}" y="{y:.1}" width="{:.1}" height="{h}" fill="{bg}"/>"#,
                    w + 0.3
                );
            }
            let symbol = cell.symbol();
            if symbol.trim().is_empty() {
                continue;
            }
            let faint = if cell.modifier.contains(Modifier::DIM) { r#" opacity="0.55""# } else { "" };
            if let Some([left, right, up, down]) = arms(symbol) {
                let (cx, cy) = (x + w / 2.0, y + h / 2.0);
                let mut path = String::new();
                for (on, to) in [(left, (x, cy)), (right, (x + w, cy)), (up, (cx, y)), (down, (cx, y + h))] {
                    if on {
                        let _ = write!(path, "M{cx:.1} {cy:.1}L{:.1} {:.1}", to.0, to.1);
                    }
                }
                let _ = writeln!(out, r#"<path d="{path}" stroke="{fg}" fill="none"{faint}/>"#);
            } else if let Some((top, tall, solid)) = block(symbol) {
                let _ = writeln!(
                    out,
                    r#"<rect x="{x:.1}" y="{:.1}" width="{:.1}" height="{:.1}" fill="{fg}" opacity="{solid}"/>"#,
                    y + top * h,
                    w + 0.3,
                    tall * h + 0.3
                );
            } else {
                let bold = if cell.modifier.contains(Modifier::BOLD) { r#" font-weight="bold""# } else { "" };
                let struck = cell.modifier.contains(Modifier::CROSSED_OUT);
                let bold = if struck {
                    format!(r#"{bold} text-decoration="line-through""#)
                } else {
                    bold.to_string()
                };
                let _ = writeln!(
                    out,
                    r#"<text x="{x:.1}" y="{:.1}" fill="{fg}"{bold}{faint}>{}</text>"#,
                    y + h * 0.72,
                    escaped(symbol)
                );
            }
        }
    }
    out.push_str("</svg>\n");
    out
}
