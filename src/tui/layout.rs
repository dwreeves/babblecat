//! Geometry helpers: centering, scroll windows and wrapping text around an icon.

use super::Action;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};

pub(super) fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let (w, h) = (w.min(area.width), h.min(area.height));
    Rect::new(area.x + (area.width - w) / 2, area.y + (area.height - h) / 2, w, h)
}

/// Moves a cursor by `delta` rows, staying inside a list of `len`.
pub(super) fn stepped(cursor: usize, delta: isize, len: usize) -> usize {
    cursor.saturating_add_signed(delta).min(len.saturating_sub(1))
}

/// Where a cursor at `at` of `len` goes by pages of `per`: a page back or
/// forward to the same place on it, or (`far`) to the first page or the last.
pub(super) fn paged(at: usize, len: usize, per: usize, forward: bool, far: bool) -> usize {
    let (per, last) = (per.max(1), len.saturating_sub(1));
    match (far, forward) {
        (true, false) => at % per,
        (true, true) => (last / per * per + at % per).min(last),
        (false, false) => at.checked_sub(per).unwrap_or(at),
        (false, true) if at / per < last / per => (at + per).min(last),
        (false, true) => at,
    }
}

/// A length in terminal cells. Anything too long for the screen is cut off there anyway.
pub(super) fn cells(len: usize) -> u16 {
    u16::try_from(len).unwrap_or(u16::MAX)
}

/// Keeps `cursor` inside a window of `page` rows starting at `offset`.
pub(super) fn scrolled(offset: usize, cursor: usize, page: usize) -> usize {
    if cursor < offset {
        cursor
    } else if cursor >= offset + page {
        cursor + 1 - page
    } else {
        offset
    }
}

/// Wraps text around a block in the top-right corner: the first `rows`
/// screen rows are `narrow` columns wide, the rest `full`.
pub(super) fn wrap_around(
    lines: Vec<Line<'static>>,
    narrow: usize,
    rows: usize,
    full: usize,
) -> Vec<Line<'static>> {
    Linked { lines, links: Vec::new() }.wrap(narrow, rows, full).lines
}

/// A place in a text that a click acts on: `width` cells from column `x` of a line.
#[derive(Clone, Copy)]
struct Link {
    line: usize,
    x: u16,
    width: u16,
    action: Action,
}

/// Text some places of which are links.
#[derive(Default)]
pub(super) struct Linked {
    pub(super) lines: Vec<Line<'static>>,
    links: Vec<Link>,
}

impl From<Vec<Line<'static>>> for Linked {
    fn from(lines: Vec<Line<'static>>) -> Linked {
        Linked { lines, links: Vec::new() }
    }
}

impl Linked {
    pub(super) fn push(&mut self, line: Line<'static>) {
        self.lines.push(line);
    }

    /// Makes `width` cells from column `x` of the last line a link.
    pub(super) fn link(&mut self, x: u16, width: usize, action: Action) {
        let line = self.lines.len().saturating_sub(1);
        self.links.push(Link { line, x, width: cells(width), action });
    }

    /// Wraps the text as `wrap_around` does. A link stays with the first row
    /// of its line: links are near the start of theirs.
    pub(super) fn wrap(self, narrow: usize, rows: usize, full: usize) -> Linked {
        let mut out: Vec<Line<'static>> = Vec::new();
        let mut starts = Vec::with_capacity(self.lines.len());
        for line in self.lines {
            starts.push(out.len());
            let mut row: Vec<Span<'static>> = Vec::new();
            let mut used = 0;
            for span in line.spans {
                for piece in span.content.split_inclusive(' ') {
                    let limit = if out.len() < rows { narrow } else { full };
                    if used > 0 && used + piece.trim_end().chars().count() > limit {
                        out.push(Line::from(std::mem::take(&mut row)));
                        used = 0;
                    }
                    used += piece.chars().count();
                    row.push(Span::styled(piece.to_string(), span.style));
                }
            }
            out.push(Line::from(row));
        }
        let moved = |link: Link| Link { line: starts.get(link.line).copied().unwrap_or(link.line), ..link };
        Linked { lines: out, links: self.links.into_iter().map(moved).collect() }
    }

    /// Where the links are on screen when the text is drawn in `inner` from its row `skip`.
    pub(super) fn hits(&self, inner: Rect, skip: usize) -> Vec<(Rect, Action)> {
        let place = |link: &Link| {
            let down = link.line.checked_sub(skip).and_then(|down| u16::try_from(down).ok())?;
            let at = Rect::new(inner.x.saturating_add(link.x), inner.y.checked_add(down)?, link.width, 1);
            Some((at.intersection(inner), link.action))
        };
        self.links.iter().filter_map(place).collect()
    }
}

/// A tall page seen through a shorter area: the page's rows from `skip` on.
#[derive(Clone, Copy)]
pub(super) struct Window {
    pub(super) area: Rect,
    pub(super) skip: u16,
}

impl Window {
    /// Where row `y` of the page is on screen, if it is in view.
    pub(super) fn row(self, y: u16) -> Option<Rect> {
        let down = y.checked_sub(self.skip).filter(|&down| down < self.area.height)?;
        Some(Rect::new(self.area.x, self.area.y + down, self.area.width, 1))
    }
}
