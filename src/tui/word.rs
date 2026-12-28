//! The modals a click on a word leads to.
//!
//! One shows a word (its details, and beside them its semantic bonuses and
//! the rack splits that use it) or a rack split. A click on a word or a
//! split in it turns it to that one, and it remembers where it has been, to
//! go back and forward. The other shows one of a word's tables on its own,
//! larger.

use super::draw::Button;
use super::partners::Partners;
use super::split::Beside;
use super::table::WordTable;
use super::theme::dim;
use super::{Action, App, Pane, Popup};
use crate::data::UnitId;
use crate::split::Split;
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

/// How many things the modal remembers having shown.
const HISTORY: usize = 100;

/// What the modal can show.
#[derive(Clone, PartialEq, Debug)]
pub(super) enum Shown {
    Word(UnitId),
    Rack(Split),
}

/// The tables of splits a click can come from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Rows {
    /// The box under Details.
    Side,
    /// The word modal's own.
    Word,
    /// The table open on its own.
    Table,
}

/// The tables that open on their own.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum TableKind {
    Bonuses,
    Splits,
}

pub(super) struct WordModal {
    /// What it has shown, oldest first, and which of them it shows now.
    history: Vec<Shown>,
    at: usize,
    /// The partners of the word shown; `None` without semantic data, or for a split.
    partners: Option<Partners>,
    /// The rack splits that use the word shown.
    splits: Option<Beside>,
    /// The first row shown of the details, of the bonuses and of the splits.
    pub(super) detail: usize,
    pub(super) bonuses: usize,
    pub(super) splits_offset: usize,
}

impl WordModal {
    fn shown(&self) -> Option<&Shown> {
        self.history.get(self.at)
    }

    /// Puts something new after what is showing, in place of anything that
    /// was ahead of it, and shows it.
    pub(super) fn remember(&mut self, item: Shown) {
        if self.shown() == Some(&item) {
            return;
        }
        self.history.truncate(self.at + 1);
        self.history.push(item);
        // The oldest go once there are too many.
        let extra = self.history.len().saturating_sub(HISTORY);
        self.history.drain(..extra);
        self.at = self.history.len().saturating_sub(1);
    }

    /// How many things it remembers, and which of them it shows.
    #[cfg(test)]
    pub(super) fn place(&self) -> (usize, usize) {
        (self.at, self.history.len())
    }

    /// The word shown, if it is a word.
    pub(super) fn unit(&self) -> Option<UnitId> {
        match self.shown() {
            Some(Shown::Word(id)) => Some(*id),
            _ => None,
        }
    }
}

pub(super) struct TableModal {
    kind: TableKind,
    unit: UnitId,
    partners: Option<Partners>,
    splits: Option<Beside>,
    /// The first row shown.
    pub(super) offset: usize,
}

impl App {
    /// The "↗" after a table's title, at column `x` of the top of `area`:
    /// opens the table on its own, larger.
    pub(super) fn larger(&mut self, x: u16, area: Rect, action: Action) -> Span<'static> {
        self.hits.add(Rect::new(x, area.y, 1, 1).intersection(area), action);
        Span::styled("\u{2197}", Style::new().add_modifier(Modifier::BOLD))
    }

    /// Opens the modal of a word, or turns the open one to it.
    pub(super) fn open_word(&mut self, unit: UnitId) {
        self.show(Shown::Word(unit));
    }

    /// The same for the split on row `n` of one of the tables of splits.
    pub(super) fn open_rack(&mut self, rows: Rows, n: usize) {
        let from = match rows {
            Rows::Side => self.split.beside.as_ref(),
            Rows::Word => self.word.as_ref().and_then(|word| word.splits.as_ref()),
            Rows::Table => self.table.as_ref().and_then(|table| table.splits.as_ref()),
        };
        if let Some(split) = from.and_then(|beside| beside.rows.get(n)).cloned() {
            self.show(Shown::Rack(split));
        }
    }

    /// Shows something new: it goes after what is showing, in place of
    /// anything that was ahead of it.
    fn show(&mut self, item: Shown) {
        let empty = WordModal {
            history: Vec::new(),
            at: 0,
            partners: None,
            splits: None,
            detail: 0,
            bonuses: 0,
            splits_offset: 0,
        };
        self.word.get_or_insert(empty).remember(item);
        self.back = None;
        self.popup = Some(Popup::Word);
        self.load_shown();
    }

    /// Back or forward through what the modal has shown.
    pub(super) fn history_step(&mut self, forward: bool) {
        let Some(word) = &mut self.word else { return };
        let to = if forward { word.at + 1 } else { word.at.wrapping_sub(1) };
        if to < word.history.len() {
            word.at = to;
            self.load_shown();
        }
    }

    /// Works out what goes beside the word now shown, from its top.
    fn load_shown(&mut self) {
        let unit = self.word.as_ref().and_then(WordModal::unit);
        let partners = unit.and_then(|unit| self.partners_of(unit));
        let splits = unit.map(|unit| self.splits_with(unit));
        if let Some(word) = &mut self.word {
            (word.partners, word.splits) = (partners, splits);
            (word.detail, word.bonuses, word.splits_offset) = (0, 0, 0);
        }
    }

    /// Opens one of a word's tables on its own. Closing it returns to the
    /// word's modal, if it was opened from there.
    pub(super) fn open_table(&mut self, kind: TableKind, unit: UnitId) {
        let partners = if kind == TableKind::Bonuses { self.partners_of(unit) } else { None };
        let splits = (kind == TableKind::Splits).then(|| self.splits_with(unit));
        self.table = Some(TableModal { kind, unit, partners, splits, offset: 0 });
        self.back = self.popup.filter(|popup| *popup == Popup::Word);
        self.popup = Some(Popup::Table);
    }

    /// True while a list of bonuses that is open waits for the semantic
    /// index, and the index is ready.
    pub(super) fn word_modal_stale(&self) -> bool {
        let waiting = |partners: &Option<Partners>| partners.as_ref().is_some_and(Partners::waiting);
        let open = match self.popup {
            Some(Popup::Word) => self.word.as_ref().is_some_and(|word| waiting(&word.partners)),
            Some(Popup::Table) => self.table.as_ref().is_some_and(|table| waiting(&table.partners)),
            _ => false,
        };
        open && self.index.thresholds().is_some()
    }

    pub(super) fn update_word_modal(&mut self) {
        if !self.word_modal_stale() {
            return;
        }
        if self.popup == Some(Popup::Table) {
            let Some(unit) = self.table.as_ref().map(|table| table.unit) else { return };
            let partners = self.partners_of(unit);
            if let Some(table) = &mut self.table {
                table.partners = partners;
            }
        } else {
            let Some(unit) = self.word.as_ref().and_then(WordModal::unit) else { return };
            let partners = self.partners_of(unit);
            if let Some(word) = &mut self.word {
                word.partners = partners;
            }
        }
    }

    /// Left and right go back and forward; the other arrows scroll the
    /// details; Enter closes, like Esc.
    pub(super) fn key_word(&mut self, code: KeyCode) {
        let Some(word) = &mut self.word else { return };
        // Clamped when drawn.
        match code {
            KeyCode::Up => word.detail = word.detail.saturating_sub(1),
            KeyCode::Down => word.detail = word.detail.saturating_add(1),
            KeyCode::PageUp => word.detail = word.detail.saturating_sub(10),
            KeyCode::PageDown => word.detail = word.detail.saturating_add(10),
            KeyCode::Home => word.detail = 0,
            KeyCode::Left => self.perform(Action::History(false)),
            KeyCode::Right => self.perform(Action::History(true)),
            KeyCode::Enter => self.perform(Action::Close),
            _ => {}
        }
    }

    /// The arrows scroll the table; Enter closes, like Esc.
    pub(super) fn key_table(&mut self, code: KeyCode) {
        let Some(table) = &mut self.table else { return };
        // Clamped when drawn.
        match code {
            KeyCode::Up => table.offset = table.offset.saturating_sub(1),
            KeyCode::Down => table.offset = table.offset.saturating_add(1),
            KeyCode::PageUp => table.offset = table.offset.saturating_sub(10),
            KeyCode::PageDown => table.offset = table.offset.saturating_add(10),
            KeyCode::Home => table.offset = 0,
            KeyCode::End => table.offset = usize::MAX,
            KeyCode::Enter => self.perform(Action::Close),
            _ => {}
        }
    }

    pub(super) fn draw_word_modal(&mut self, f: &mut Frame) {
        let Some(word) = &self.word else { return };
        let Some(shown) = word.shown().cloned() else { return };
        let (detail, at, len) = (word.detail, word.at, word.history.len());
        let area = f.area();
        let title = match &shown {
            Shown::Word(unit) => format!(" {} ", self.unit(*unit).word.to_uppercase()),
            Shown::Rack(_) => " Rack split ".to_string(),
        };
        let inner = self.modal(f, title, area.width.saturating_sub(8), area.height.saturating_sub(4));
        let [body, buttons] = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);
        // A column in from the frame.
        let padded = |area: Rect| Rect { x: area.x + 1, width: area.width.saturating_sub(2), ..area };
        let (detail, more) = match shown {
            Shown::Word(unit) => {
                let [left, right] =
                    Layout::horizontal([Constraint::Percentage(70), Constraint::Percentage(30)]).areas(body);
                let [bonuses, splits] =
                    Layout::vertical([Constraint::Percentage(50), Constraint::Percentage(50)]).areas(right);
                self.scrolls.add(left, Pane::WordDetail);
                let drawn = self.draw_word(f, padded(left), unit, detail);
                let bonus_offset = self.draw_word_bonuses(f, bonuses, unit);
                let split_offset = self.draw_word_modal_splits(f, splits, unit);
                if let Some(word) = &mut self.word {
                    (word.bonuses, word.splits_offset) = (bonus_offset, split_offset);
                }
                drawn
            }
            Shown::Rack(split) => {
                self.scrolls.add(body, Pane::WordDetail);
                self.draw_split(f, padded(body), &split, detail)
            }
        };
        if let Some(word) = &mut self.word {
            word.detail = detail;
        }
        if more {
            let at = Rect::new(inner.x + 1, inner.bottom(), 17, 1).intersection(area);
            f.render_widget(Paragraph::new(" scroll for more "), at);
        }
        // Back and forward only where there is somewhere to go.
        let mut row = Vec::new();
        if at > 0 {
            row.push(Button::new("Back", "\u{2190}", Action::History(false)));
        }
        if at + 1 < len {
            row.push(Button::new("Forward", "\u{2192}", Action::History(true)));
        }
        row.push(Button::new("Close", "Esc", Action::Close));
        self.buttons(f, Rect::new(buttons.x + 1, buttons.y, buttons.width.saturating_sub(1), 1), &row);
    }

    /// A table's box: its name, then the "↗" that opens it larger.
    fn table_block(&mut self, area: Rect, name: &'static str, larger: Action) -> Block<'static> {
        let x = area.x.saturating_add(1).saturating_add(u16::try_from(name.len()).unwrap_or(0));
        let button = self.larger(x, area, larger);
        Block::bordered().title(Line::from(vec![Span::raw(name), button, Span::raw(" ")]))
    }

    /// The open word's partners; returns the first row shown.
    fn draw_word_bonuses(&mut self, f: &mut Frame, area: Rect, unit: UnitId) -> usize {
        self.scrolls.add(area, Pane::WordBonuses);
        let block = self.table_block(area, " Semantic Bonuses ", Action::Table(TableKind::Bonuses, unit));
        let inner = block.inner(area);
        f.render_widget(block, area);
        let Some(word) = &self.word else { return 0 };
        let (drawn, offset) = partner_table(self, f, inner, area, word.partners.as_ref(), word.bonuses);
        for (id, row) in drawn {
            self.hits.add(row, Action::Word(id));
        }
        offset
    }

    /// The rack splits that use the open word; returns the first row shown.
    fn draw_word_modal_splits(&mut self, f: &mut Frame, area: Rect, unit: UnitId) -> usize {
        self.scrolls.add(area, Pane::WordSplits);
        let block = self.table_block(area, " Rack splits ", Action::Table(TableKind::Splits, unit));
        let inner = block.inner(area);
        f.render_widget(block, area);
        let Some(found) = self.word.as_ref().and_then(|word| word.splits.as_ref()) else { return 0 };
        let rows = found.rows.clone();
        let counts = (found.total, found.cut);
        let offset = self.word.as_ref().map_or(0, |word| word.splits_offset);
        self.draw_split_rows(f, inner, area, &rows, counts, offset, Rows::Word, Some(unit))
    }

    /// Rows of splits in a box with its counts on the bottom edge. A row
    /// opens the split and each word its own modal, but for the word `own`.
    #[expect(clippy::too_many_arguments, reason = "one table drawn for two modals")]
    fn draw_split_rows(
        &mut self,
        f: &mut Frame,
        inner: Rect,
        area: Rect,
        rows: &[Split],
        (total, cut): (usize, bool),
        offset: usize,
        from: Rows,
        own: Option<UnitId>,
    ) -> usize {
        if rows.is_empty() {
            let message = if self.rack().is_none() { "Rack is empty." } else { "No splits." };
            f.render_widget(Paragraph::new(message).style(dim()), inner);
            return 0;
        }
        let counts = format!(" Total: {total}{} ", if cut { "  Search cut short" } else { "" });
        let edge = Rect::new(area.x + 1, area.bottom().saturating_sub(1), area.width.saturating_sub(2), 1);
        f.render_widget(Paragraph::new(counts), edge.intersection(area));
        let page = usize::from(inner.height.saturating_sub(1)).max(1);
        let offset = offset.min(rows.len().saturating_sub(page));
        let visible: Vec<(usize, Split)> = rows.iter().cloned().enumerate().skip(offset).take(page).collect();
        let drawn = self.split_table(f, inner, &visible, None);
        for (n, row) in drawn.rows {
            self.hits.add(row, Action::Rack(from, n));
        }
        for (id, at) in drawn.words {
            if Some(id) != own {
                self.hits.add(at, Action::Word(id));
            }
        }
        offset
    }

    pub(super) fn draw_table_modal(&mut self, f: &mut Frame) {
        let Some((kind, unit, offset)) = self.table.as_ref().map(|t| (t.kind, t.unit, t.offset)) else {
            return;
        };
        let area = f.area();
        let name = match kind {
            TableKind::Bonuses => "Semantic Bonuses",
            TableKind::Splits => "Rack splits",
        };
        let title = format!(" {} - {name} ", self.unit(unit).word.to_uppercase());
        let inner = self.modal(f, title, area.width.saturating_sub(8), area.height.saturating_sub(4));
        let [list, buttons] = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);
        self.scrolls.add(list, Pane::Table);
        // The counts go on the frame's bottom edge.
        let frame = Rect { y: inner.y.saturating_sub(1), height: inner.height.saturating_add(2), ..inner };
        let offset = match kind {
            TableKind::Bonuses => {
                let Some(table) = &self.table else { return };
                let (drawn, offset) = partner_table(self, f, list, frame, table.partners.as_ref(), offset);
                for (id, row) in drawn {
                    self.hits.add(row, Action::Word(id));
                }
                offset
            }
            TableKind::Splits => {
                let found = self.table.as_ref().and_then(|table| table.splits.as_ref());
                let (rows, counts) =
                    found.map_or((Vec::new(), (0, false)), |f| (f.rows.clone(), (f.total, f.cut)));
                self.draw_split_rows(f, list, frame, &rows, counts, offset, Rows::Table, None)
            }
        };
        if let Some(table) = &mut self.table {
            table.offset = offset;
        }
        let close = Button::new("Close", "Esc", Action::Close);
        self.buttons(f, Rect::new(buttons.x + 1, buttons.y, buttons.width.saturating_sub(1), 1), &[close]);
    }
}

/// Draws a word's partners in `inner`, with their counts on the bottom edge
/// of `area`. Returns each partner shown with its row, and the first row shown.
fn partner_table(
    app: &App,
    f: &mut Frame,
    inner: Rect,
    area: Rect,
    partners: Option<&Partners>,
    offset: usize,
) -> (Vec<(UnitId, Rect)>, usize) {
    let Some(d) = partners.and_then(|p| p.data.as_ref()) else {
        let message = match partners {
            None => "Unavailable",
            Some(p) => p.error.as_deref().unwrap_or("Indexing..."),
        };
        f.render_widget(Paragraph::new(message).style(dim()), inner);
        return (Vec::new(), 0);
    };
    let edge = Rect::new(area.x + 1, area.bottom().saturating_sub(1), area.width.saturating_sub(2), 1);
    f.render_widget(Paragraph::new(d.counts()), edge.intersection(area));
    let offset = offset.min(d.order.len().saturating_sub(WordTable::page(inner)));
    let table = WordTable {
        ids: &d.order,
        offset,
        selected: None,
        partners: Some(d),
        budget: app.show_budget,
        need: app.rack(),
        built_fits: None,
        level: None,
    };
    let shown = table.render(&app.db, f, inner);
    (shown.into_iter().filter_map(|(n, row)| Some((*d.order.get(n)?, row))).collect(), offset)
}
