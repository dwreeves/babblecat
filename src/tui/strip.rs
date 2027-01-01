//! Rows of one line that scroll sideways: a row too long for its place is
//! cut off there, and the wheel turned sideways over it brings the rest in.

use super::layout::cells;
use super::{Action, App, Pane, theme};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

/// The rows there are: each keeps how far it is scrolled.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum StripId {
    Level,
    Quests,
    Status,
    Used,
    Loadout,
    Talents,
}

/// What a row shows: a line of text, parts of which a click acts on.
#[derive(Default)]
pub(super) struct Strip {
    spans: Vec<Span<'static>>,
    /// Each link's first column, its width and what it does.
    links: Vec<(u16, u16, Action)>,
}

impl From<Vec<Span<'static>>> for Strip {
    fn from(spans: Vec<Span<'static>>) -> Strip {
        Strip { spans, links: Vec::new() }
    }
}

impl Strip {
    pub(super) fn push(&mut self, span: impl Into<Span<'static>>) {
        self.spans.push(span.into());
    }

    /// Adds text that is one link.
    pub(super) fn link(&mut self, spans: impl IntoIterator<Item = Span<'static>>, action: Action) {
        let from = self.width();
        self.spans.extend(spans);
        self.links.push((from, self.width() - from, action));
    }

    /// Puts a space before it all.
    pub(super) fn indent(&mut self) {
        self.spans.insert(0, Span::raw(" "));
        for link in &mut self.links {
            link.0 += 1;
        }
    }

    pub(super) fn width(&self) -> u16 {
        cells(self.spans.iter().map(Span::width).sum())
    }
}

impl App {
    /// Draws a row in `area`, from as far along as it is scrolled. Cut off,
    /// it has an arrow at the end there is more at.
    pub(super) fn strip(&mut self, f: &mut Frame, area: Rect, id: StripId, strip: Strip) {
        let hidden = strip.width().saturating_sub(area.width);
        // No further than its end, which may have come nearer.
        let offset = self.strips.get(&id).copied().unwrap_or(0).min(hidden);
        self.strips.insert(id, offset);
        for &(from, width, action) in &strip.links {
            let (left, right) = (from.max(offset), (from + width).min(offset + area.width));
            if left < right {
                let at = Rect::new(area.x + left - offset, area.y, right - left, 1);
                self.hits.add(at.intersection(area), action);
            }
        }
        f.render_widget(Paragraph::new(Line::from(strip.spans)).scroll((0, offset)), area);
        if hidden == 0 || area.is_empty() {
            return;
        }
        self.scrolls.add(area, Pane::Strip(id));
        let mut arrow = |show: bool, x: u16, text: &'static str| {
            if show {
                f.render_widget(Paragraph::new(text).style(theme::arrow()), Rect::new(x, area.y, 1, 1));
            }
        };
        arrow(offset > 0, area.x, "\u{25c0}");
        arrow(offset < hidden, area.right() - 1, "\u{25b6}");
    }
}
