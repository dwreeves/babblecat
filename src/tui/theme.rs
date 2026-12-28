//! Colors and text styles shared by every view.

use crate::data::{self, Kind, Marks, Rgb, Styled, Tone};
use crate::level::{Goal, GoalKind, MASTERED};
use crate::semantic::PER_MOD_MAX;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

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

pub(super) fn accent() -> Style {
    Style::new().fg(Color::Yellow)
}

/// The border of a modal and of the text box being typed in: a teal that reads on dark and
/// light terminals alike, and that nothing else uses.
pub(super) fn typing() -> Style {
    Style::new().fg(Color::Rgb(20, 184, 166))
}

/// The game's color for its mastery star.
const MASTERY: Color = Color::Rgb(135, 117, 231);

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

/// The same in words, for the Details pane; `None` when the save says nothing.
pub(super) fn marks_line(m: Marks) -> Option<Line<'static>> {
    let mut parts: Vec<Span> = Vec::new();
    if m.favorite {
        parts.push(Span::styled("\u{2665} favorite", Style::new().fg(Color::Magenta)));
    }
    if m.unlocked {
        parts.push(Span::styled("\u{25cf} unlocked", Style::new().fg(Color::Green)));
    } else if m.known {
        parts.push(Span::styled("\u{00b7} known", Style::new().fg(Color::Green)));
    }
    let mastery = match m.mastery {
        0 => None,
        MASTERED => Some("\u{2b51} mastered"),
        _ => Some("\u{2b52} partially mastered"),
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

/// A mastery goal as a tick box, its level and what the level asks for.
/// `None` for a goal the game has no level for.
pub(super) fn goal_line(goal: &Goal, done: bool) -> Option<Line<'static>> {
    let level = goal.level.clone()?;
    let ask = match goal.kind {
        GoalKind::Solo => "alone".to_string(),
        GoalKind::Score(target) => format!("score {target}+"),
        GoalKind::Major => "major quest".to_string(),
    };
    let tone = if done { Style::new().fg(MASTERY) } else { Style::new() };
    Some(Line::from(vec![
        Span::styled(if done { "[\u{2713}] " } else { "[ ] " }, tone),
        Span::styled(level, tone),
        Span::styled(format!("  {ask}"), dim()),
    ]))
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
            Tone::Worse => Style::new().fg(Color::Red),
            Tone::Good => Style::new().fg(Color::Green),
        };
        Span::styled(piece.text.clone(), style)
    });
    Line::from(spans.collect::<Vec<_>>())
}
