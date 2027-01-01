//! Colors and text styles shared by every view.

use crate::data::{self, Kind, Marks, Rgb, Styled, Tone};
use crate::level::{GoalKind, MASTERED};
use crate::semantic::PER_MOD_MAX;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

/// The game's highlight for a stat that beats the standard building.
pub(super) const ORANGE: Color = rgb(data::ORANGE);

pub(super) const fn rgb(color: Rgb) -> Color {
    Color::Rgb(color.0, color.1, color.2)
}

/// Faint text in the terminal's own color: readable on light and dark
/// themes alike, which a fixed gray is not.
pub(super) fn dim() -> Style {
    Style::new().add_modifier(Modifier::DIM)
}

/// A pane of the browser: its border steps back, what is written on it does not.
pub(super) fn pane() -> Block<'static> {
    Block::bordered().border_style(dim()).title_style(Style::new().remove_modifier(Modifier::DIM))
}

/// The face of a button. Fixed colors, so the buttons read the same on a
/// light or dark terminal.
pub(super) fn button() -> Style {
    Style::new().fg(Color::Rgb(15, 23, 42)).bg(Color::Rgb(203, 213, 225))
}

/// The style of a row: reversed when the cursor is on it.
pub(super) fn cursor(on: bool) -> Style {
    if on { Style::new().add_modifier(Modifier::REVERSED) } else { Style::new() }
}

/// Something that went wrong, or is worse than it might be.
pub(super) fn error() -> Style {
    Style::new().fg(Color::Red)
}

/// The face of an arrow that says there is more to scroll to.
pub(super) fn arrow() -> Style {
    Style::new()
        .bg(Color::DarkGray)
        .fg(Color::White)
        .remove_modifier(Modifier::DIM)
        .add_modifier(Modifier::BOLD)
}

/// Arrows in the middle of the top and bottom rows of `edge`, for what is
/// scrolled off above and below: neither when there is nothing more that way.
pub(super) fn scroll_marks(f: &mut Frame, edge: Rect, up: bool, down: bool) {
    marks_on(f, edge, up, down, arrow());
}

/// The same on the frame of a modal, in the frame's own color.
pub(super) fn modal_marks(f: &mut Frame, edge: Rect, up: bool, down: bool) {
    let face = Style::new().bg(TEAL).fg(Color::Rgb(15, 23, 42)).remove_modifier(Modifier::DIM);
    marks_on(f, edge, up, down, face.add_modifier(Modifier::BOLD));
}

fn marks_on(f: &mut Frame, edge: Rect, up: bool, down: bool, face: Style) {
    let x = edge.x + edge.width.saturating_sub(3) / 2;
    let mut mark = |show: bool, y: u16, text: &'static str| {
        let at = Rect::new(x, y, 3, 1).intersection(f.area());
        if show && edge.height >= 2 {
            f.render_widget(Paragraph::new(text).style(face), at);
        }
    };
    mark(up, edge.y, " \u{25b2} ");
    mark(down, edge.bottom().saturating_sub(1), " \u{25bc} ");
}

/// The rows just outside `inner`, above and below: where its arrows go.
pub(super) fn around(inner: Rect) -> Rect {
    Rect { y: inner.y.saturating_sub(1), height: inner.height + 2, ..inner }
}

pub(super) fn accent() -> Style {
    Style::new().fg(Color::Yellow)
}

/// The border of a modal and of the text box being typed in: a teal that reads on dark and
/// light terminals alike, and that nothing else uses.
pub(super) fn typing() -> Style {
    Style::new().fg(TEAL)
}

const TEAL: Color = Color::Rgb(20, 184, 166);

/// The game's color for its mastery star.
pub(super) const MASTERY: Color = Color::Rgb(135, 117, 231);

/// What the save says about a word, as the three cells of the list's marks
/// column: a heart for a favorite, a dot for unlocked (a small one for merely
/// known) and the game's star for mastered (an empty one for partly). With
/// `tones` off (grayed-out rows) uncolored.
pub(super) fn marks(m: Marks, tones: bool) -> Line<'static> {
    let tone = |color: Color| if tones { Style::new().fg(color) } else { Style::new() };
    let progress = match (m.unlocked, m.known) {
        (true, _) => "\u{25cf}",
        (false, true) => "\u{00b7}",
        (false, false) => " ",
    };
    let mastery = match m.mastery {
        0 => " ",
        MASTERED => "\u{2b51}",
        _ => "\u{2b52}",
    };
    Line::from(vec![
        Span::styled(if m.favorite { "\u{2665}" } else { " " }, tone(Color::Magenta)),
        Span::styled(progress, tone(Color::Green)),
        Span::styled(mastery, tone(MASTERY)),
    ])
}

/// Slots in a line: what each holds, or a dash for an empty one.
pub(super) fn slots(held: impl Iterator<Item = Option<Span<'static>>>) -> Vec<Span<'static>> {
    held.flat_map(|slot| match slot {
        Some(span) => [span, Span::raw("  ")],
        None => [Span::styled("-", dim()), Span::raw(" ")],
    })
    .collect()
}

/// The same in words, for the Details pane; `None` when the save says nothing.
pub(super) fn marks_line(m: Marks) -> Option<Line<'static>> {
    let mut parts: Vec<Span> = Vec::new();
    if m.favorite {
        parts.push(Span::styled("\u{2665} Favorite", Style::new().fg(Color::Magenta)));
    }
    if m.unlocked {
        parts.push(Span::styled("\u{25cf} Unlocked", Style::new().fg(Color::Green)));
    } else if m.known {
        parts.push(Span::styled("\u{00b7} Known", Style::new().fg(Color::Green)));
    }
    let mastery = match m.mastery {
        0 => None,
        MASTERED => Some("\u{2b51} Mastered"),
        _ => Some("\u{2b52} Partially mastered"),
    };
    parts.extend(mastery.map(|text| Span::styled(text, Style::new().fg(MASTERY))));
    if parts.is_empty() {
        return None;
    }
    let mut spans = Vec::new();
    for part in parts {
        if !spans.is_empty() {
            spans.push(Span::raw("  "));
        }
        spans.push(part);
    }
    Some(Line::from(spans))
}

/// Where a goal's name starts in its line: after the tick box.
pub(super) const GOAL_NAME: u16 = 4;

/// A mastery goal as a tick box, a name and what the goal asks for. The name
/// is the goal's level under the word it masters, and the word under the level.
pub(super) fn goal_line(name: String, kind: GoalKind, done: bool) -> Line<'static> {
    let ask = match kind {
        GoalKind::Solo => "alone".to_string(),
        GoalKind::Score(target) => format!("score {target}+"),
        GoalKind::Major => "major quest".to_string(),
    };
    let tone = if done { Style::new().fg(MASTERY) } else { Style::new() };
    Line::from(vec![
        Span::styled(if done { "[\u{2713}] " } else { "[ ] " }, tone),
        Span::styled(name, tone),
        Span::styled(format!("  {ask}"), dim()),
    ])
}

/// A loadout building the level won't let start: struck out. Not red, which
/// is the towers' own color.
pub(super) fn barred() -> Style {
    Style::new().add_modifier(Modifier::CROSSED_OUT | Modifier::DIM)
}

/// Marks a letter the rack lacks.
pub(super) fn lacking() -> Style {
    Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD)
}

/// Marks a setting that is off its default.
pub(super) fn changed() -> Style {
    Style::new().fg(ORANGE).add_modifier(Modifier::BOLD)
}

pub(super) fn kind_color(k: Kind) -> Color {
    match k {
        Kind::Tower => Color::LightRed,
        Kind::Harvester => Color::LightGreen,
        Kind::Action | Kind::Quality => Color::LightBlue,
        Kind::Other => Color::Gray,
    }
}

pub(super) fn pct(fraction: f32) -> String {
    format!("+{:.0}%", fraction * PER_MOD_MAX * 100.0)
}

/// Card text as a line; with `tones` off (grayed-out rows) it is left uncolored.
pub(super) fn styled(text: &Styled, tones: bool) -> Line<'static> {
    let spans = text.iter().map(|piece| {
        let style = match piece.tone {
            _ if !tones => Style::new(),
            Tone::Label => dim(),
            Tone::Plain => Style::new(),
            Tone::Buffed => changed(),
            Tone::Worse => error(),
            Tone::Good => Style::new().fg(Color::Green),
        };
        Span::styled(piece.text.clone(), style)
    });
    Line::from(spans.collect::<Vec<_>>())
}
