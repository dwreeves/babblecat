//! Words as tiles, the way the game lays a loadout out: each in a box, a
//! building's letter in it and its name along the bottom. The grid view of
//! the loadout and of the used words.

use super::glyph::glyph_small;
use super::layout::cells;
use super::theme::{self, dim, kind_color};
use super::{Action, App};
use crate::data::{Unit, UnitId};
use ratatui::Frame;
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use std::collections::HashSet;

/// A tile's box: wide enough for the longest name the game has, and tall
/// enough for a letter's four rows over the name.
pub(super) const TILE: u16 = 20;
pub(super) const TILE_ROWS: u16 = 7;
/// The space between two tiles.
const GAP: u16 = 1;
/// The room an arrow takes at either side of a page of tiles: itself and a space.
const ARROW: u16 = 4;
/// The most tiles a page has across, and down.
const ACROSS_MOST: u16 = 4;
pub(super) const DOWN_MOST: u16 = 5;

/// How many tiles a page holds, for the room there is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Fit {
    pub(super) across: usize,
    pub(super) down: usize,
    /// There are more tiles than a page holds: arrows either side turn the pages.
    pub(super) paged: bool,
}

impl Fit {
    /// The page for `count` tiles in a room of that size.
    pub(super) fn of(width: u16, height: u16, count: usize) -> Fit {
        let down = usize::from((height / TILE_ROWS).clamp(1, DOWN_MOST));
        let across = |width: u16| usize::from(((width + GAP) / (TILE + GAP)).clamp(1, ACROSS_MOST));
        let whole = across(width);
        if count <= whole * down {
            return Fit { across: whole, down, paged: false };
        }
        Fit { across: across(width.saturating_sub(2 * ARROW)), down, paged: true }
    }

    /// The tiles of a page.
    pub(super) fn page(self) -> usize {
        self.across * self.down
    }
}

/// The width of `across` tiles side by side, with the arrows that turn their pages if there are any.
pub(super) fn width_of(across: u16, paged: bool) -> u16 {
    across * (TILE + GAP) + if paged { 2 * ARROW } else { 0 }
}

/// The four rows of a tile: a building's letter, or for a modifier a dot in the middle of its room.
fn face(unit: &Unit) -> Vec<Line<'static>> {
    if unit.kind().is_building() {
        return glyph_small(unit);
    }
    let dot = Style::new().fg(kind_color(unit.kind()));
    ["        ", "  \u{2584}\u{2588}\u{2588}\u{2584}  ", "  \u{2580}\u{2588}\u{2588}\u{2580}  ", "        "]
        .map(|row| Line::from(Span::styled(row, dot)))
        .into()
}

/// Words as tiles, in pages: a page fills left to right, then top to bottom,
/// and the page shown is the one the selected tile is on.
pub(super) struct Tiles<'a> {
    pub(super) ids: &'a [UnitId],
    /// How many tiles there are in all: those past the words are empty boxes.
    pub(super) slots: usize,
    pub(super) selected: usize,
    /// The buildings the level won't let start, struck out.
    pub(super) barred: Option<&'a HashSet<UnitId>>,
}

impl Tiles<'_> {
    /// One tile: its box, brighter when it is the selected one, and what is in it.
    fn tile(&self, app: &App, f: &mut Frame, at: Rect, n: usize) {
        let on = n == self.selected;
        let block = Block::bordered().border_style(if on { Style::new() } else { dim() });
        let inner = block.inner(at);
        f.render_widget(block, at);
        let Some(&id) = self.ids.get(n) else { return };
        let unit = app.unit(id);
        let letter = Rect { height: inner.height.saturating_sub(1).min(4), ..inner };
        f.render_widget(Paragraph::new(face(unit)).alignment(Alignment::Center), letter);
        let barred = self.barred.is_some_and(|barred| barred.contains(&id));
        let name = if barred { theme::barred() } else { Style::new() };
        let name = if on { name } else { name.add_modifier(Modifier::DIM) };
        let under = Rect { y: inner.bottom().saturating_sub(1), height: 1, ..inner }.intersection(inner);
        let word = Line::from(vec![Span::raw(" "), Span::styled(unit.word.to_uppercase(), name)]);
        f.render_widget(Paragraph::new(word), under);
    }

    /// An arrow three rows tall, halfway down a page `rows` tall.
    fn arrow(f: &mut Frame, x: u16, area: Rect, rows: u16, left: bool) -> Rect {
        let face = theme::arrow();
        let at = Rect::new(x, area.y + rows.saturating_sub(3) / 2, ARROW - 1, 3).intersection(area);
        let middle = if left { " \u{25c0} " } else { " \u{25b6} " };
        f.render_widget(
            Paragraph::new(vec![Line::from("   "), Line::from(middle), Line::from("   ")]).style(face),
            at,
        );
        at
    }

    /// Draws the page the selected tile is on. Says where each tile went, by
    /// index, with what a click there does: a tile opens its word, and an
    /// arrow moves to the tile a page that way. And says how the page was
    /// laid out, and which page of how many it is where there are several.
    pub(super) fn render(&self, app: &App, f: &mut Frame, area: Rect) -> Shown {
        let count = self.slots.max(self.ids.len());
        let fit = Fit::of(area.width, area.height, count);
        let step = TILE + GAP;
        let first = self.selected.min(count.saturating_sub(1)) / fit.page() * fit.page();
        let left = area.x + if fit.paged { ARROW } else { 0 };
        let mut shown = Vec::new();
        for (place, n) in (first..count).take(fit.page()).enumerate() {
            let x = left + cells(place % fit.across) * step;
            let y = area.y + cells(place / fit.across) * TILE_ROWS;
            let at = Rect::new(x, y, TILE, TILE_ROWS).intersection(area);
            self.tile(app, f, at, n);
            shown.push((n, at, Action::Tile(n)));
        }
        // A click on an arrow turns the page that way.
        let rows = cells(fit.down) * TILE_ROWS;
        if first > 0 {
            let to = first - fit.page();
            shown.push((to, Self::arrow(f, area.x, area, rows, true), Action::UsedRow(to)));
        }
        if first + fit.page() < count {
            let x = left + cells(fit.across) * step;
            let to = first + fit.page();
            shown.push((to, Self::arrow(f, x, area, rows, false), Action::UsedRow(to)));
        }
        let pages = count.div_ceil(fit.page());
        let page = (pages > 1).then(|| format!(" {}/{pages} ", first / fit.page() + 1));
        Shown { tiles: shown, fit, page }
    }
}

/// What `Tiles::render` drew.
pub(super) struct Shown {
    /// The tiles and the arrows: the tile each is for, where it is and what a click there does.
    pub(super) tiles: Vec<(usize, Rect, Action)>,
    pub(super) fit: Fit,
    /// "2/3", where there is more than one page.
    pub(super) page: Option<String>,
}

impl Shown {
    /// Writes which page it is at the right end of `row`.
    pub(super) fn count(&self, f: &mut Frame, row: Rect) {
        if let Some(page) = &self.page {
            f.render_widget(Paragraph::new(page.as_str()).style(dim()).alignment(Alignment::Right), row);
        }
    }
}
