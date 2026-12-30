//! Geometry helpers: centering, scroll windows and wrapping text around an icon.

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
    let mut out: Vec<Line<'static>> = Vec::new();
    for line in lines {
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
    out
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
