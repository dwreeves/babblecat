//! The modal a click on a word leads to.
//!
//! It shows a word or a rack split. A word has tabs: its details (and beside
//! them, where there is room, its semantic bonuses and the rack splits that
//! use it), each of those tables on its own, and the level it makes. A click
//! in it turns it to what was clicked, and it remembers where it has been
//! since it opened, to go back and forward.

use super::draw::Button;
use super::draw::NARROW;
use super::layout::{Linked, scrolled};
use super::modals::LevelPreview;
use super::partners::Partners;
use super::split::{Beside, page_of};
use super::table::WordTable;
use super::theme::{self, dim};
use super::{Action, App, Pane, Popup, Step};
use crate::data::UnitId;
use crate::filter::Search;
use crate::level::{GoalKind, Level};
use crate::split::Split;
use crate::store::search_sql;
use crate::term::KeyCode;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

/// How many things the modal remembers having shown.
const HISTORY: usize = 100;

/// What the modal can show.
#[derive(Clone, PartialEq, Debug)]
pub(super) enum Shown {
    /// A word, turned to one of its tabs.
    Word(UnitId, Tab),
    Rack(Split),
}

/// The tabs of a word.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Tab {
    Details,
    /// One of its tables on its own.
    Table(TableKind),
    /// The level it makes.
    Level,
}

impl Tab {
    pub(super) const ALL: [Tab; 4] =
        [Tab::Details, Tab::Table(TableKind::Bonuses), Tab::Table(TableKind::Splits), Tab::Level];

    fn name(self) -> &'static str {
        match self {
            Tab::Details => "Details",
            Tab::Table(TableKind::Bonuses) => "Semantic Bonuses",
            Tab::Table(TableKind::Splits) => "Rack splits",
            Tab::Level => "Level",
        }
    }
}

/// The tables of splits a click can come from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Rows {
    /// The box under Details.
    Side,
    /// The modal's own.
    Modal,
}

/// The two tables of a word: the box under Details shows one of them, and
/// either opens on its own.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum TableKind {
    #[default]
    Bonuses,
    Splits,
}

impl TableKind {
    /// The other of the two.
    pub(super) fn other(self) -> TableKind {
        match self {
            TableKind::Bonuses => TableKind::Splits,
            TableKind::Splits => TableKind::Bonuses,
        }
    }
}

/// Something the modal has shown, and where it was left.
struct Entry {
    item: Shown,
    /// The first row shown of a word's or a split's details.
    detail: usize,
    /// The row a table's cursor is on.
    cursor: usize,
    /// The search over its tables: its own, and kept with it.
    search: Search,
}

#[derive(Default)]
pub(super) struct WordModal {
    /// What it has shown since it opened, oldest first, and which of them it shows now.
    history: Vec<Entry>,
    at: usize,
    /// The partners of the word shown; `None` without semantic data, or for a split.
    partners: Option<Partners>,
    /// The rack splits that use the word shown.
    splits: Option<Beside>,
    /// The first row shown of a word's bonuses and of its splits.
    pub(super) bonuses: usize,
    pub(super) splits_offset: usize,
    /// The first row shown of a table on its own.
    offset: usize,
}

impl WordModal {
    fn shown(&self) -> Option<&Shown> {
        self.history.get(self.at).map(|entry| &entry.item)
    }

    /// Puts something new after what is showing, in place of anything that
    /// was ahead of it, and shows it.
    pub(super) fn remember(&mut self, item: Shown) {
        if self.shown() == Some(&item) {
            return;
        }
        self.history.truncate(self.at + 1);
        self.history.push(Entry { item, detail: 0, cursor: 0, search: Search::default() });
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
    #[cfg(test)]
    pub(super) fn unit(&self) -> Option<UnitId> {
        match self.shown() {
            Some(Shown::Word(id, Tab::Details)) => Some(*id),
            _ => None,
        }
    }

    /// How many partners the word shown has, under its search.
    #[cfg(test)]
    pub(super) fn partner_count(&self) -> usize {
        self.partners.as_ref().and_then(|p| p.data.as_ref()).map_or(0, |d| d.order.len())
    }

    /// The table shown, if it is one.
    #[cfg(test)]
    pub(super) fn table(&self) -> Option<(TableKind, UnitId, usize)> {
        match self.history.get(self.at) {
            Some(Entry { item: Shown::Word(unit, Tab::Table(kind)), cursor, .. }) => {
                Some((*kind, *unit, *cursor))
            }
            _ => None,
        }
    }

    /// True when what it shows has a table of splits.
    pub(super) fn lists_splits(&self) -> bool {
        matches!(self.shown(), Some(Shown::Word(_, Tab::Details | Tab::Table(TableKind::Splits))))
    }

    /// The tab of the word showing.
    pub(super) fn tab(&self) -> Option<Tab> {
        match self.shown() {
            Some(Shown::Word(_, tab)) => Some(*tab),
            _ => None,
        }
    }

    /// The search of what is showing.
    pub(super) fn search(&self) -> Option<&Search> {
        self.history.get(self.at).map(|entry| &entry.search)
    }

    pub(super) fn search_mut(&mut self) -> Option<&mut Search> {
        self.history.get_mut(self.at).map(|entry| &mut entry.search)
    }

    /// The scroll of the details showing.
    pub(super) fn detail(&mut self) -> Option<&mut usize> {
        self.history.get_mut(self.at).map(|entry| &mut entry.detail)
    }

    /// The cursor of the table showing.
    pub(super) fn cursor(&mut self) -> Option<&mut usize> {
        self.history.get_mut(self.at).map(|entry| &mut entry.cursor)
    }
}

impl App {
    /// The "↗" after a table's title, at column `x` of the top of `area`:
    /// opens the table on its own, larger. The space after it takes the click too.
    pub(super) fn larger(&mut self, x: u16, area: Rect, action: Action) -> Span<'static> {
        self.hits.add(Rect::new(x, area.y, 2, 1).intersection(area), action);
        Span::styled("\u{2197}", Style::new().add_modifier(Modifier::BOLD))
    }

    /// Opens the modal of a word, or turns the open one to it.
    pub(super) fn open_word(&mut self, unit: UnitId) {
        self.show(Shown::Word(unit, Tab::Details));
    }

    /// The same for the split on row `n` of one of the tables of splits.
    pub(super) fn open_rack(&mut self, rows: Rows, n: usize) {
        let from = match rows {
            Rows::Side => self.split.beside.as_ref(),
            Rows::Modal => self.word.as_ref().and_then(|word| word.splits.as_ref()),
        };
        if let Some(split) = from.and_then(|beside| beside.rows.get(n)).cloned() {
            self.show(Shown::Rack(split));
        }
    }

    /// The same for one of a word's tables on its own: a tab of the word.
    pub(super) fn open_table(&mut self, kind: TableKind, unit: UnitId) {
        let tab = Tab::Table(kind);
        let open = self.popup == Some(Popup::Word);
        match self.word.as_ref().and_then(WordModal::shown) {
            Some(Shown::Word(shown, _)) if open && *shown == unit => self.turn(tab),
            _ => self.show(Shown::Word(unit, tab)),
        }
    }

    /// Whether a word makes a level: only then does it have one to show or load.
    pub(super) fn makes_level(&self, unit: UnitId) -> bool {
        self.db.level_problem(&self.unit(unit).word).is_none()
    }

    /// The tabs a word has.
    fn word_tabs(&self, unit: UnitId) -> Vec<Tab> {
        let level = self.makes_level(unit);
        Tab::ALL.into_iter().filter(|tab| level || *tab != Tab::Level).collect()
    }

    /// Turns the word showing to another of its tabs. It is the same place been.
    pub(super) fn turn(&mut self, tab: Tab) {
        let Some(&Shown::Word(unit, _)) = self.word.as_ref().and_then(WordModal::shown) else { return };
        if !self.word_tabs(unit).contains(&tab) {
            return;
        }
        let entry = self.word.as_mut().and_then(|word| word.history.get_mut(word.at));
        let Some(Entry { item: Shown::Word(_, shown), detail, cursor, .. }) = entry else { return };
        if *shown != tab {
            (*shown, *detail, *cursor) = (tab, 0, 0);
            self.load_shown();
        }
    }

    /// Shows something new: it goes after what is showing, in place of
    /// anything that was ahead of it. A modal just opened remembers nothing
    /// of the last time.
    fn show(&mut self, item: Shown) {
        if self.popup != Some(Popup::Word) {
            self.word = None;
        }
        self.word.get_or_insert_default().remember(item);
        // Opened from the used words, the loadout or a level, it closes back onto them.
        match self.popup {
            Some(from @ (Popup::Used | Popup::Loadout | Popup::Level)) => self.back.push(from),
            Some(Popup::Word) => {}
            _ => self.back.clear(),
        }
        self.popup = Some(Popup::Word);
        self.load_shown();
    }

    /// Back or forward through what the modal has shown.
    pub(super) fn history_step(&mut self, step: Step) {
        let Some(word) = &mut self.word else { return };
        let to = match step {
            Step::Forward => word.at + 1,
            Step::Back => word.at.wrapping_sub(1),
        };
        if to < word.history.len() {
            word.at = to;
            self.load_shown();
        }
    }

    /// Works out the tables of what is now shown, under its own search.
    pub(super) fn load_shown(&mut self) {
        let search = self.word.as_ref().and_then(WordModal::search).cloned().unwrap_or_default();
        let (bonuses, splits) = match self.word.as_ref().and_then(WordModal::shown) {
            Some(Shown::Word(unit, Tab::Details)) => (Some(*unit), Some(*unit)),
            Some(Shown::Word(unit, Tab::Table(TableKind::Bonuses))) => (Some(*unit), None),
            Some(Shown::Word(unit, Tab::Table(TableKind::Splits))) => (None, Some(*unit)),
            _ => (None, None),
        };
        let partners = bonuses.and_then(|unit| self.partners_of(unit, &search));
        let splits = splits.map(|unit| self.splits_with(unit, Some(&search)));
        if let Some(word) = &mut self.word {
            (word.partners, word.splits) = (partners, splits);
            (word.bonuses, word.splits_offset, word.offset) = (0, 0, 0);
        }
    }

    /// True while a list of bonuses that is open waits for the semantic
    /// index, and the index is ready.
    pub(super) fn word_modal_stale(&self) -> bool {
        let waiting = |word: &WordModal| word.partners.as_ref().is_some_and(Partners::waiting);
        self.popup == Some(Popup::Word)
            && self.word.as_ref().is_some_and(waiting)
            && self.index.thresholds().is_some()
    }

    pub(super) fn update_word_modal(&mut self) {
        if !self.word_modal_stale() {
            return;
        }
        let Some(unit) = self.word.as_ref().and_then(|word| word.partners.as_ref()).map(|p| p.unit) else {
            return;
        };
        let search = self.word.as_ref().and_then(WordModal::search).cloned().unwrap_or_default();
        let partners = self.partners_of(unit, &search);
        if let Some(word) = &mut self.word {
            word.partners = partners;
        }
    }

    /// Left and right go back and forward, Tab through a word's tabs. In a
    /// table the other arrows move its cursor and Enter opens the row under
    /// it; elsewhere they scroll and Enter closes, like Esc, or loads the level.
    pub(super) fn key_word(&mut self, code: KeyCode) {
        match code {
            KeyCode::Left => return self.perform(Action::History(Step::Back)),
            KeyCode::Right => return self.perform(Action::History(Step::Forward)),
            _ => {}
        }
        let Some(word) = &self.word else { return };
        if let (KeyCode::Tab | KeyCode::BackTab, Some(&Shown::Word(unit, tab))) = (code, word.shown()) {
            let tabs = self.word_tabs(unit);
            let at = tabs.iter().position(|of| *of == tab).unwrap_or(0);
            // Round and round.
            let to = (at + if code == KeyCode::Tab { 1 } else { tabs.len() - 1 }) % tabs.len();
            return self.perform(Action::WordTab(tabs.get(to).copied().unwrap_or(tab)));
        }
        let Some(word) = &mut self.word else { return };
        if let (KeyCode::Enter, Some(&Shown::Word(unit, Tab::Level))) = (code, word.shown()) {
            return self.perform(Action::LevelOf(unit));
        }
        let table = matches!(word.tab(), Some(Tab::Table(_)));
        if table && code == KeyCode::Enter {
            let cursor = word.cursor().map_or(0, |cursor| *cursor);
            let partner = word.partners.as_ref().and_then(|p| p.data.as_ref()).map(|d| d.order.get(cursor));
            return match partner {
                Some(Some(&id)) => self.open_word(id),
                Some(None) => {}
                None => self.open_rack(Rows::Modal, cursor),
            };
        }
        if code == KeyCode::Enter {
            return self.perform(Action::Close);
        }
        // Clamped when drawn.
        let Some(at) = (if table { word.cursor() } else { word.detail() }) else { return };
        match code {
            KeyCode::Up => *at = at.saturating_sub(1),
            KeyCode::Down => *at = at.saturating_add(1),
            KeyCode::PageUp => *at = at.saturating_sub(10),
            KeyCode::PageDown => *at = at.saturating_add(10),
            KeyCode::Home => *at = 0,
            KeyCode::End if table => *at = usize::MAX,
            _ => {}
        }
    }

    pub(super) fn draw_word_modal(&mut self, f: &mut Frame) {
        let Some(word) = &mut self.word else { return };
        let Some(shown) = word.shown().cloned() else { return };
        let (at, len) = (word.at, word.history.len());
        let detail = word.detail().map_or(0, |detail| *detail);
        let area = f.area();
        let title = match &shown {
            Shown::Word(unit, _) => format!(" {} ", self.unit(*unit).word.to_uppercase()),
            Shown::Rack(_) => " Rack split ".to_string(),
        };
        let inner = self.modal(f, title, area.width.saturating_sub(8), area.height.saturating_sub(4));
        let [body, buttons] = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);
        // A column in from the frame.
        let padded = |area: Rect| Rect { x: area.x + 1, width: area.width.saturating_sub(2), ..area };
        let (detail, more) = match shown {
            Shown::Word(unit, tab) => {
                let tabs: Vec<_> = self
                    .word_tabs(unit)
                    .into_iter()
                    .map(|of| (of.name(), of == tab, Action::WordTab(of)))
                    .collect();
                self.tabs(f, body, &tabs);
                let body = Rect { y: body.y + 1, height: body.height.saturating_sub(1), ..body };
                match tab {
                    // Too narrow for the tables beside the details: they have their tabs.
                    Tab::Details if area.width < NARROW => {
                        self.scrolls.add(body, Pane::WordDetail);
                        let text = self.word_lines(unit);
                        self.draw_word(f, padded(body), unit, text, detail)
                    }
                    Tab::Details => {
                        let [left, right] =
                            Layout::horizontal([Constraint::Percentage(70), Constraint::Percentage(30)])
                                .areas(body);
                        let [bonuses, splits] =
                            Layout::vertical([Constraint::Percentage(50), Constraint::Percentage(50)])
                                .areas(right);
                        self.scrolls.add(left, Pane::WordDetail);
                        let text = self.word_lines(unit);
                        let drawn = self.draw_word(f, padded(left), unit, text, detail);
                        let bonus_offset = self.draw_word_bonuses(f, bonuses, unit);
                        let split_offset = self.draw_word_modal_splits(f, splits, unit);
                        if let Some(word) = &mut self.word {
                            (word.bonuses, word.splits_offset) = (bonus_offset, split_offset);
                        }
                        drawn
                    }
                    Tab::Table(kind) => {
                        self.draw_table(f, body, inner, kind);
                        (detail, false)
                    }
                    Tab::Level => self.draw_word_level(f, padded(body), unit, detail),
                }
            }
            Shown::Rack(split) => {
                self.scrolls.add(body, Pane::WordDetail);
                self.draw_split(f, padded(body), &split, detail)
            }
        };
        if let Some(at) = self.word.as_mut().and_then(WordModal::detail) {
            *at = detail;
        }
        theme::modal_marks(f, theme::around(inner), detail > 0, more);
        // Back and forward are always there, and dim with nowhere to go.
        // Neither a split nor a level has a table to search.
        let searched = self.word.as_ref().and_then(WordModal::search).map_or_default(search_sql);
        let has_tables =
            matches!(self.word.as_ref().and_then(WordModal::tab), Some(Tab::Details | Tab::Table(_)));
        let row = [
            Button::new("Back", "\u{2190}", Action::History(Step::Back)).enabled(at > 0),
            Button::new("Forward", "\u{2192}", Action::History(Step::Forward)).enabled(at + 1 < len),
            Button::new("Search", "^R", Action::Open(Popup::Search)).enabled(has_tables),
            Button::new("Close", "Esc", Action::Close),
        ];
        let row_at = Rect::new(buttons.x + 1, buttons.y, buttons.width.saturating_sub(1), 1);
        self.buttons(f, row_at, &row);
        // What the page is searched for, after the buttons where there is room.
        const BUTTONS: u16 = 52;
        if !searched.is_empty() && row_at.width > BUTTONS {
            let at = Rect { x: row_at.x + BUTTONS, width: row_at.width - BUTTONS, ..row_at };
            let line =
                Line::from(vec![Span::styled("Search: ", dim()), Span::styled(searched, theme::changed())]);
            f.render_widget(Paragraph::new(line), at);
        }
    }

    /// The words whose mastery has a goal on the level `unit` makes, as the
    /// lines that say so: each word opens. While the goals are still being
    /// worked out, how far that has got.
    fn mastered_on(&mut self, unit: UnitId) -> Linked {
        let heading = |rest: String| Line::from(Span::styled(format!("MASTERY FOR:{rest}"), dim()));
        let mut lines = Linked::from(Vec::new());
        // The store is given the goals once the worker has them.
        if !self.goals_kept
            && let Some(goals) = self.index.goals()
        {
            self.goals_kept = self.store.set_goals(goals).is_ok();
        }
        if !self.goals_kept {
            if let Some(done) = self.index.finding_goals(self.db.len()) {
                lines.push(heading(format!(" {done}%")));
            }
            return lines;
        }
        let (db, store) = (&self.db, &self.store);
        let on = self.goals_on.entry(unit).or_insert_with(|| store.goals_on(db, unit));
        let mut words: Vec<(&str, UnitId, usize)> =
            on.iter().map(|&(id, bit)| (self.db[id].word.as_str(), id, bit)).collect();
        words.sort_unstable();
        if !words.is_empty() {
            lines.push(heading(String::new()));
        }
        for (word, id, bit) in words {
            let kind = GoalKind::of(word).get(bit).copied().unwrap_or(GoalKind::Solo);
            let done = self.db.save.marks(word).mastery & (1 << bit) != 0;
            lines.push(theme::goal_line(word.to_uppercase(), kind, done));
            lines.link(theme::GOAL_NAME, word.len(), Action::Word(id));
        }
        lines
    }

    /// The level a word makes, as its preview, then the words it is a mastery
    /// goal of, and under it all the way to load it. Returns the first row
    /// shown and whether there is more below.
    fn draw_word_level(&mut self, f: &mut Frame, area: Rect, unit: UnitId, offset: usize) -> (usize, bool) {
        self.scrolls.add(area, Pane::WordDetail);
        let word = self.unit(unit).word.clone();
        let mut preview = LevelPreview::new(&Level::of(&word), &self.db, None, area.width);
        let mastered = self.mastered_on(unit);
        let links = (!mastered.lines.is_empty()).then(|| {
            // An empty row after them keeps the button clear of the last.
            let rows = mastered.lines.iter().cloned().chain([Line::default()]).collect();
            let top = preview.append(rows);
            (top, mastered)
        });
        // The last rows are the button's.
        let page = Rect { height: area.height.saturating_sub(2), ..area };
        let (skip, more) = preview.show(f, page, u16::try_from(offset).unwrap_or(u16::MAX));
        if let Some((top, mastered)) = links {
            let shown = Rect { y: page.y + top.saturating_sub(skip), ..page };
            let hidden = usize::from(skip.saturating_sub(top));
            for (at, action) in mastered.hits(shown.intersection(page), hidden) {
                if !at.is_empty() {
                    self.hits.add(at, action);
                }
            }
        }
        let under =
            Rect::new(area.x, page.y + preview.rows().saturating_sub(skip).min(page.height), area.width, 1);
        let load = Button::new("Load level", "Enter", Action::LevelOf(unit));
        self.buttons(f, under.intersection(area), &[load]);
        (usize::from(skip), more)
    }

    /// A table's box: its name, then the "↗" that opens it larger.
    fn table_block(&mut self, area: Rect, name: &'static str, larger: Action) -> Block<'static> {
        let x = area.x.saturating_add(1).saturating_add(u16::try_from(name.len()).unwrap_or(0));
        let button = self.larger(x, area, larger);
        theme::pane().title(Line::from(vec![Span::raw(name), button, Span::raw(" ")]))
    }

    /// The open word's partners; returns the first row shown.
    fn draw_word_bonuses(&mut self, f: &mut Frame, area: Rect, unit: UnitId) -> usize {
        self.scrolls.add(area, Pane::WordBonuses);
        let block = self.table_block(area, " Semantic Bonuses ", Action::Table(TableKind::Bonuses, unit));
        let inner = block.inner(area);
        f.render_widget(block, area);
        let Some(word) = &self.word else { return 0 };
        let (drawn, offset) = partner_table(self, f, inner, area, word.partners.as_ref(), word.bonuses, None);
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
        let offset = self.word.as_ref().map_or(0, |word| word.splits_offset);
        self.draw_split_rows(f, inner, area, offset, None).0
    }

    /// The modal's splits in a box with their counts on the bottom edge; a
    /// row opens its split. The page follows `cursor`, where there is one.
    /// Returns the first row shown and the cursor, kept within the rows.
    fn draw_split_rows(
        &mut self,
        f: &mut Frame,
        inner: Rect,
        area: Rect,
        offset: usize,
        cursor: Option<usize>,
    ) -> (usize, usize) {
        let found = self.word.as_ref().and_then(|word| word.splits.as_ref());
        let (rows, total, cut) =
            found.map_or((&[][..], 0, false), |found| (found.rows.as_slice(), found.total, found.cut));
        if rows.is_empty() {
            let message = if self.rack().is_none() { "Rack is empty." } else { "No splits." };
            f.render_widget(Paragraph::new(message).style(dim()), inner);
            return (0, 0);
        }
        let counts = format!(" Total: {total}{} ", if cut { "  Search cut short" } else { "" });
        let edge = Rect::new(area.x + 1, area.bottom().saturating_sub(1), area.width.saturating_sub(2), 1);
        f.render_widget(Paragraph::new(counts), edge.intersection(area));
        let page = usize::from(inner.height.saturating_sub(1)).max(1);
        let cursor = cursor.map(|cursor| cursor.min(rows.len() - 1));
        let offset = cursor.map_or(offset, |cursor| scrolled(offset, cursor, page));
        let offset = offset.min(rows.len().saturating_sub(page));
        let (above, below) = (offset > 0, offset + page < rows.len());
        // On its own the table fills the modal: its arrows go on the modal's frame.
        if cursor.is_some() {
            theme::modal_marks(f, area, above, below);
        } else {
            theme::scroll_marks(f, theme::around(inner), above, below);
        }
        let visible = page_of(rows, offset, page);
        for (n, row) in self.split_table(f, inner, &visible, cursor) {
            self.hits.add(row, Action::Rack(Rows::Modal, n));
        }
        (offset, cursor.unwrap_or(0))
    }

    /// One of a word's tables on its own, with a cursor on one of its rows.
    fn draw_table(&mut self, f: &mut Frame, list: Rect, inner: Rect, kind: TableKind) {
        self.scrolls.add(list, Pane::Table);
        // The counts go on the frame's bottom edge.
        let frame = Rect { y: inner.y.saturating_sub(1), height: inner.height.saturating_add(2), ..inner };
        let Some(word) = &mut self.word else { return };
        let (offset, cursor) = (word.offset, word.cursor().map_or(0, |cursor| *cursor));
        let (offset, cursor) = match kind {
            TableKind::Bonuses => {
                let Some(word) = &self.word else { return };
                let rows = word.partners.as_ref().and_then(|p| p.data.as_ref()).map_or(0, |d| d.order.len());
                let cursor = cursor.min(rows.saturating_sub(1));
                let (drawn, offset) =
                    partner_table(self, f, list, frame, word.partners.as_ref(), offset, Some(cursor));
                for (id, row) in drawn {
                    self.hits.add(row, Action::Word(id));
                }
                (offset, cursor)
            }
            TableKind::Splits => self.draw_split_rows(f, list, frame, offset, Some(cursor)),
        };
        if let Some(word) = &mut self.word {
            word.offset = offset;
            if let Some(at) = word.cursor() {
                *at = cursor;
            }
        }
    }
}

/// Draws a word's partners in `inner`. With a cursor the table is on its own
/// in a modal whose frame is `area`: its counts go on the frame's bottom edge
/// where they fit beside the arrow. Returns each partner shown with its row,
/// and the first row shown.
fn partner_table(
    app: &App,
    f: &mut Frame,
    inner: Rect,
    area: Rect,
    partners: Option<&Partners>,
    offset: usize,
    selected: Option<usize>,
) -> (Vec<(UnitId, Rect)>, usize) {
    let Some(d) = partners.and_then(|p| p.data.as_ref()) else {
        let message = match partners {
            None => "Unavailable",
            Some(p) => p.error.as_deref().unwrap_or("Indexing..."),
        };
        f.render_widget(Paragraph::new(message).style(dim()), inner);
        return (Vec::new(), 0);
    };
    let counts = d.counts();
    let room = usize::from((area.width.saturating_sub(3) / 2).saturating_sub(2));
    if selected.is_some() && counts.chars().count() <= room {
        let edge = Rect::new(area.x + 1, area.bottom().saturating_sub(1), area.width.saturating_sub(2), 1);
        f.render_widget(Paragraph::new(counts), edge.intersection(area));
    }
    let page = WordTable::page(inner);
    // The page follows the cursor, where there is one.
    let offset = selected.map_or(offset, |cursor| scrolled(offset, cursor, page));
    let offset = offset.min(d.order.len().saturating_sub(page));
    let table = WordTable {
        offset,
        selected,
        partners: Some(d),
        need: app.rack(),
        frame: selected.map(|_| area),
        boost: app.boost(),
        ..WordTable::new(&d.order)
    };
    let shown = table.render(&app.db, f, inner);
    (shown.into_iter().filter_map(|(n, row)| Some((*d.order.get(n)?, row))).collect(), offset)
}
