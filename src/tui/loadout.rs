//! The loadout's modal: its five slots, each with its building's letter, and
//! beside them the buildings to pick from, narrowed by what is typed and by
//! the advanced search.

use super::draw::Button;
use super::layout::{cells, paged, stepped};
use super::modals::{CLOSE, button_row};
use super::table::WordTable;
use super::theme::{self, dim, typing};
use super::tiles::{DOWN_MOST, TILE_ROWS, Tiles, width_of};
use super::{Action, App, Pane, Popup, Typed, brief};
use crate::data::{COMMUNAL, COMMUNAL_MAX, Communal, LOADOUT_MAX, TALENTS, Talents, UnitId};
use crate::filter::Filter;
use crate::store::search_sql;
use crate::term::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use std::collections::HashSet;

/// The width of the list of buildings where there is room for it, and the least it is left.
const LIST: u16 = 67;
const LIST_LEAST: u16 = 44;

/// The most buildings listed to pick from.
const MOST: usize = 2000;

/// The tabs of the modal.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum Tab {
    #[default]
    Loadout,
    Talents,
    Communal,
}

impl Tab {
    const ALL: [Tab; 3] = [Tab::Loadout, Tab::Talents, Tab::Communal];

    /// The tab after this one, or before it, round and round.
    fn stepped(self, back: bool) -> Tab {
        let at = Tab::ALL.iter().position(|tab| *tab == self).unwrap_or(0);
        let to = if back { at + Tab::ALL.len() - 1 } else { at + 1 };
        Tab::ALL.get(to % Tab::ALL.len()).copied().unwrap_or_default()
    }
}

/// The width of a talent in its row.
const TALENT: u16 = 17;

/// The buildings to pick from.
#[derive(Default)]
pub(super) struct Picks {
    /// What they were found for: the text typed, the search, the order.
    found_for: Option<String>,
    pub(super) ids: Vec<UnitId>,
    total: usize,
    selected: usize,
    offset: usize,
    error: Option<String>,
}

impl App {
    /// The buildings to pick from: whatever is typed and searched for, with
    /// the level the loadout is for there to be asked about.
    fn pick_filter(&self) -> Filter {
        let of = self.loadout_level();
        Filter {
            search: self.loadout_search.clone(),
            glob: self.loadout_modal.input.to_lowercase(),
            condition: "kind IN ('tower', 'harvester')".to_string(),
            rules: of.as_ref().map_or_default(|level| level.rules.clone()),
            starters: of.as_ref().map_or_default(|level| level.starters),
            ..Filter::default()
        }
    }

    /// Finds the buildings to pick from again, if what they are found for has changed.
    fn refresh_picks(&mut self) {
        let filter = self.pick_filter();
        let found_for = format!("{filter:?}|{:?}", self.order());
        if self.picks.found_for.as_ref() == Some(&found_for) {
            return;
        }
        self.picks.found_for = Some(found_for);
        match self.store.search(&self.db, &filter, self.order(), None, MOST) {
            Ok(found) => {
                self.picks = Picks { ids: found.ids, total: found.total, ..std::mem::take(&mut self.picks) };
                (self.picks.selected, self.picks.offset, self.picks.error) = (0, 0, None);
            }
            // The list keeps what the last good search found.
            Err(e) => self.picks.error = Some(brief(&e)),
        }
    }

    /// Puts the building of that row in the loadout, or takes it out again.
    pub(super) fn pick_building(&mut self, row: usize) {
        let Some(&id) = self.picks.ids.get(row) else { return };
        self.picks.selected = row;
        if let Some(at) = self.built.loadout.iter().position(|held| *held == id) {
            self.edit_loadout(|loadout| {
                loadout.remove(at);
            });
        } else if self.built.loadout.len() < LOADOUT_MAX {
            self.loadout_modal.cursor = self.built.loadout.len();
            self.edit_loadout(|loadout| loadout.push(id));
        }
    }

    /// The talents' tab: up and down the rows, left and right through a row's talents.
    fn key_talents(&mut self, key: KeyEvent) {
        let row = self.talent_cursor.min(TALENTS.len() - 1);
        let (picked, most) =
            (self.talents.picks.get(row).copied().flatten(), TALENTS.get(row).map_or(0, |r| r.len()));
        // None comes before the first.
        let at = picked.map_or(0, |pick| usize::from(pick) + 1);
        let pick = |at: usize| u8::try_from(at).ok().and_then(|at| at.checked_sub(1));
        match key.code {
            KeyCode::Up => self.talent_cursor = row.saturating_sub(1),
            KeyCode::Down => self.talent_cursor = (row + 1).min(TALENTS.len() - 1),
            KeyCode::Left => self.perform(Action::Talent(row, pick(at.saturating_sub(1)))),
            KeyCode::Right => self.perform(Action::Talent(row, pick((at + 1).min(most)))),
            KeyCode::Enter | KeyCode::Char(' ') => self.perform(Action::ToggleTalents),
            KeyCode::Char('x') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.perform(Action::TalentsClear);
            }
            KeyCode::Char('r') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.perform(Action::TalentsReset);
            }
            _ => {}
        }
    }

    fn draw_talents(&mut self, f: &mut Frame, inner: Rect) {
        let on = self.talents_on;
        let cursor = self.talent_cursor.min(TALENTS.len() - 1);
        let radio = |picked: bool, name: &str| format!("({}) {name}", if picked { "o" } else { " " });
        for ((row, &picked), n) in TALENTS.iter().zip(&self.talents.picks).zip(0u16..) {
            let line = Rect::new(inner.x + 1, inner.y + 1 + n, inner.width.saturating_sub(2), 1);
            let line = line.intersection(inner);
            f.render_widget(Paragraph::new(format!(" {}", n + 1)).style(dim()), line);
            let names = std::iter::once("None").chain(row.iter().map(|talent| talent.name));
            for ((name, at), pick) in names.zip(0u16..).zip(std::iter::once(None).chain((0u8..).map(Some))) {
                let cell = Rect { x: line.x + 4 + at * TALENT, width: TALENT - 2, ..line }.intersection(line);
                let style = match (pick == picked, on && pick.is_some()) {
                    (true, true) => Style::new().fg(theme::ORANGE),
                    (true, false) => Style::new(),
                    (false, _) => dim(),
                };
                let style = style.patch(theme::cursor(pick == picked && usize::from(n) == cursor));
                f.render_widget(Paragraph::new(radio(pick == picked, name)).style(style), cell);
                self.hits.add(cell, Action::Talent(usize::from(n), pick));
            }
        }
        // What the talents of the row the cursor is on do.
        let (row, picked) =
            (TALENTS.get(cursor).copied().unwrap_or_default(), self.talents.picks.get(cursor));
        let picked = picked.copied().flatten();
        let said: Vec<Line> = row
            .iter()
            .zip(0u8..)
            .map(|(talent, pick)| {
                let style = if picked == Some(pick) { Style::new() } else { dim() };
                Line::styled(format!(" {:<13}{}", talent.name, talent.effect), style)
            })
            .collect();
        let top = inner.y + 2 + cells(TALENTS.len());
        let below = Rect::new(
            inner.x + 1,
            top,
            inner.width.saturating_sub(2),
            inner.bottom().saturating_sub(top + 2),
        );
        f.render_widget(Paragraph::new(said), below.intersection(inner));
        let game = self.db.save.talents;
        let mut buttons = vec![
            Button::new(if on { "Talents on" } else { "Talents off" }, "Enter", Action::ToggleTalents),
            Button::new("Clear all", "^X", Action::TalentsClear),
        ];
        if game != Talents::default() {
            buttons.push(Button::new("Reset", "^R", Action::TalentsReset));
        }
        buttons.push(CLOSE);
        self.buttons(f, button_row(inner), &buttons);
    }

    /// The communal talents' tab: up and down the talents, each picked or not.
    fn key_communal(&mut self, key: KeyEvent) {
        let at = self.communal_cursor.min(COMMUNAL.len() - 1);
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Up => self.communal_cursor = at.saturating_sub(1),
            KeyCode::Down => self.communal_cursor = (at + 1).min(COMMUNAL.len() - 1),
            KeyCode::Enter | KeyCode::Char(' ') => self.perform(Action::Communal(at)),
            KeyCode::Char('x') if ctrl => self.perform(Action::CommunalClear),
            KeyCode::Char('r') if ctrl => self.perform(Action::CommunalReset),
            _ => {}
        }
    }

    fn draw_communal(&mut self, f: &mut Frame, inner: Rect) {
        let cursor = self.communal_cursor.min(COMMUNAL.len() - 1);
        for (((_, talent), picked), n) in COMMUNAL.iter().zip(self.communal.picks).zip(0u16..) {
            let line = Rect::new(inner.x + 2, inner.y + 1 + n, inner.width.saturating_sub(4), 1);
            let line = line.intersection(inner);
            let style = if picked { Style::new() } else { dim() };
            let name = Rect { width: line.width.min(TALENT - 2), ..line };
            let box_of = format!("[{}] {}", if picked { "x" } else { " " }, talent.name);
            let on = usize::from(n) == cursor;
            f.render_widget(Paragraph::new(box_of).style(style.patch(theme::cursor(on))), name);
            let effect = Rect { x: line.x + TALENT, width: line.width.saturating_sub(TALENT), ..line };
            f.render_widget(Paragraph::new(talent.effect).style(style), effect.intersection(line));
            self.hits.add(line, Action::Communal(usize::from(n)));
        }
        let count = format!("{}/{COMMUNAL_MAX}", self.communal.count());
        let under =
            Rect::new(inner.x + 2, inner.y + 2 + cells(COMMUNAL.len()), inner.width.saturating_sub(4), 1);
        f.render_widget(Paragraph::new(count).style(dim()), under.intersection(inner));
        let picked = self.communal.picks.get(cursor).copied().unwrap_or(false);
        let mut buttons = vec![
            Button::new(if picked { "Drop" } else { "Pick" }, "Enter", Action::Communal(cursor)),
            Button::new("Clear all", "^X", Action::CommunalClear),
        ];
        if self.db.save.communal != Communal::default() {
            buttons.push(Button::new("Reset", "^R", Action::CommunalReset));
        }
        buttons.push(CLOSE);
        self.buttons(f, button_row(inner), &buttons);
    }

    /// Moves the cursor of the list of buildings.
    pub(super) fn move_pick(&mut self, delta: isize) {
        self.picks.selected = stepped(self.picks.selected, delta, self.picks.ids.len());
    }

    pub(super) fn key_loadout(&mut self, key: KeyEvent) {
        let key = crate::term::word_arrow(key);
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match (key.code, self.loadout_tab) {
            (KeyCode::Tab | KeyCode::BackTab, tab) => {
                return self.perform(Action::LoadoutTab(tab.stepped(key.code == KeyCode::BackTab)));
            }
            (KeyCode::Char('y'), _) if ctrl => return self.perform(Action::LoadoutTab(Tab::Talents)),
            (_, Tab::Talents) => return self.key_talents(key),
            (_, Tab::Communal) => return self.key_communal(key),
            (KeyCode::Char('b'), _) if ctrl => return self.perform(Action::SwapView),
            _ => {}
        }
        // In the grid the free slots are tiles too.
        let slots = if self.grid { LOADOUT_MAX } else { self.built.loadout.len() };
        // A key may come before the list was last drawn.
        self.refresh_picks();
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let cmd = key.modifiers.contains(KeyModifiers::SUPER);
        let modal = &mut self.loadout_modal;
        match key.code {
            // With Command to either end, with Option a page: of the list, or of the slots.
            KeyCode::Up if cmd => self.move_pick(-isize::MAX),
            KeyCode::Down if cmd => self.move_pick(isize::MAX),
            KeyCode::Up if alt => self.move_pick(-10),
            KeyCode::Down if alt => self.move_pick(10),
            KeyCode::Left | KeyCode::Right if alt || cmd => {
                let per = if self.grid { modal.across.max(1) * modal.down.max(1) } else { slots };
                modal.cursor = paged(modal.cursor, slots, per, key.code == KeyCode::Right, cmd);
            }
            KeyCode::Up => self.move_pick(-1),
            KeyCode::Down => self.move_pick(1),
            KeyCode::PageUp => self.move_pick(-10),
            KeyCode::PageDown => self.move_pick(10),
            // Left and right are the slots'; up and down the list's.
            KeyCode::Left => self.loadout_modal.cursor = stepped(self.loadout_modal.cursor, -1, slots),
            KeyCode::Right => self.loadout_modal.cursor = stepped(self.loadout_modal.cursor, 1, slots),
            // Delete is for the slots; Backspace only ever edits the box.
            KeyCode::Delete => self.perform(Action::UsedRemove),
            KeyCode::Char('x') if ctrl => self.perform(Action::UsedClear),
            KeyCode::Char('r') if ctrl => self.perform(Action::Open(Popup::Search)),
            KeyCode::Enter => self.pick_building(self.picks.selected),
            _ => {
                Self::type_word(&mut self.loadout_modal.input, key);
                self.refresh_picks();
            }
        }
    }

    /// A word in a line, as a row of the table would tell it: for under a grid, which has no rows.
    pub(super) fn word_blurb(&self, id: UnitId) -> Line<'static> {
        let u = self.unit(id);
        let mut line = vec![
            Span::styled(format!(" {}", u.word.to_uppercase()), Style::new().add_modifier(Modifier::BOLD)),
            Span::raw("  "),
            Span::styled(u.kind().label(), Style::new().fg(theme::kind_color(u.kind()))),
        ];
        if !self.db.save.is_empty() {
            line.push(Span::raw("  "));
            line.extend(theme::marks(self.db.save.marks(&u.word), true).spans);
        }
        line.push(Span::styled(format!("  {:.1} rating  ", u.rating()), dim()));
        line.extend(theme::styled(&u.summary_with(&self.boost()), true).spans);
        Line::from(line)
    }

    pub(super) fn draw_loadout(&mut self, f: &mut Frame) {
        self.refresh_picks();
        let count = self.built.loadout.len();
        // Room for three rows of tiles.
        let h = f.area().height.saturating_sub(2).clamp(12, 3 * TILE_ROWS + 9);
        // The slots: as few across as shows them all in the height there is.
        let slots = cells(LOADOUT_MAX);
        let tiles = if self.grid {
            let down = (h.saturating_sub(9) / TILE_ROWS).clamp(1, DOWN_MOST);
            let across = (2..4).find(|across| across * down >= slots).unwrap_or(4);
            width_of(across, across * down < slots)
        } else {
            width_of(2, false)
        };
        let inner = self.modal(f, format!(" Loadout ({count}/{LOADOUT_MAX}) "), tiles + LIST + 3, h);
        let tab = self.loadout_tab;
        let tabs =
            [("Loadout", Tab::Loadout), ("Talents", Tab::Talents), ("Communal Talents", Tab::Communal)];
        self.tabs(f, inner, &tabs.map(|(name, of)| (name, of == tab, Action::LoadoutTab(of))));
        let inner = Rect { y: inner.y + 1, height: inner.height.saturating_sub(1), ..inner };
        match tab {
            Tab::Loadout => {}
            Tab::Talents => return self.draw_talents(f, inner),
            Tab::Communal => return self.draw_communal(f, inner),
        }
        self.scrolls.add(inner, Pane::WordsModal);

        // What is typed narrows the list; beside it, how many it leaves and the search in force.
        let field = self.loadout_modal.input.clone();
        let input = Rect::new(inner.x, inner.y, inner.width.min(34), 3).intersection(inner);
        let mut block = Block::bordered().title(" Find ").border_style(typing());
        if let Some(error) = &self.picks.error {
            block = block.title_bottom(Line::styled(error.clone(), theme::error()));
        } else if count >= LOADOUT_MAX {
            block = block.title_bottom(Line::styled("Full", Style::new().fg(Color::Yellow)));
        }
        Self::text_box(f, input, block, &field, Style::new(), !self.confirm_quit);
        self.scrolls.add(input, Self::field_pane(Typed::Loadout, input));
        let sql = search_sql(&self.loadout_search);
        let said = vec![
            Line::from(vec![Span::styled("Buildings: ", dim()), Span::raw(self.picks.total.to_string())]),
            Line::from(vec![
                Span::styled("Search: ", dim()),
                Span::raw(if sql.is_empty() { "(all)".to_string() } else { sql }),
            ]),
        ];
        let beside =
            Rect::new(input.right() + 1, inner.y, inner.right().saturating_sub(input.right() + 1), 2);
        f.render_widget(Paragraph::new(said), beside.intersection(inner));
        self.hits.add(
            Rect { y: beside.y + 1, height: 1, ..beside }.intersection(inner),
            Action::Open(Popup::Search),
        );

        // The loadout on the left, as tiles or as a table; on the right the buildings to pick from.
        let under = if self.grid { 6 } else { 5 };
        let body = Rect { y: inner.y + 3, height: inner.height.saturating_sub(under), ..inner };
        // Under the tiles, the word of the one the cursor is on, in a line: a table says as much itself.
        let under_tiles = Rect { y: body.bottom(), height: 1, ..inner }.intersection(inner);
        if let Some(&id) = self.built.loadout.get(self.loadout_modal.cursor).filter(|_| self.grid) {
            f.render_widget(Paragraph::new(self.word_blurb(id)), under_tiles);
        }
        let wide = (tiles + 1).min((body.width / 2).max(body.width.saturating_sub(LIST_LEAST)));
        let left = Rect { x: body.x + 1, width: wide.saturating_sub(1), ..body };
        let list = Rect { x: body.x + wide, width: body.width - wide, ..body };
        let held = self.built.loadout.clone();
        let cursor = self.loadout_modal.cursor;
        let level = self.loadout_level();
        // Struck out: of the loadout, what is left behind; of the rest, what could not start.
        let behind = self.left_behind(level.as_ref());
        let cannot: HashSet<UnitId> = match &level {
            Some(level) => {
                let barred = |id: &&UnitId| !level.starters.allow(&self.unit(**id).word);
                self.picks.ids.iter().filter(barred).copied().collect()
            }
            None => HashSet::new(),
        };
        let shown = if self.grid {
            let tiles = Tiles { ids: &held, slots: LOADOUT_MAX, selected: cursor, barred: Some(&behind) };
            let shown = tiles.render(self, f, left);
            shown.count(f, under_tiles);
            (self.loadout_modal.across, self.loadout_modal.down) = (shown.fit.across, shown.fit.down);
            shown.tiles.into_iter().map(|(_, at, action)| (at, action)).collect::<Vec<_>>()
        } else {
            let top = Rect { height: (cells(LOADOUT_MAX) + 1).min(left.height), ..left };
            let table = WordTable {
                selected: Some(cursor),
                barred: Some(&behind),
                boost: self.boost(),
                ..WordTable::new(&held)
            };
            let shown = table.render(&self.db, f, top);
            // The free slots.
            for y in (top.y + 1..top.bottom()).skip(count) {
                f.render_widget(Paragraph::new("\u{2014}").style(dim()), Rect::new(top.x, y, top.width, 1));
            }
            shown.into_iter().map(|(n, at)| (at, Action::UsedRow(n))).collect()
        };
        for (at, action) in shown {
            self.hits.add(at, action);
        }

        let list = Rect { x: list.x + 1, width: list.width.saturating_sub(2), ..list };
        let page = WordTable::page(list);
        let selected = self.picks.selected.min(self.picks.ids.len().saturating_sub(1));
        // The cursor stays in sight.
        let offset = self.picks.offset.clamp(selected.saturating_sub(page.saturating_sub(1)), selected);
        (self.picks.selected, self.picks.offset) = (selected, offset);
        let table = WordTable {
            offset,
            selected: Some(selected),
            barred: Some(&cannot),
            held: Some(&self.built.loadout),
            boost: self.boost(),
            ..WordTable::new(&self.picks.ids)
        };
        for (n, row) in table.render(&self.db, f, list) {
            self.hits.add(row, Action::Pick(n));
        }
        let held = self.picks.ids.get(selected).is_some_and(|id| self.built.loadout.contains(id));
        self.buttons(
            f,
            button_row(inner),
            &[
                Button::new(if held { "Take out" } else { "Add" }, "Enter", Action::Pick(selected)),
                Button::new("Remove slot", "Del", Action::UsedRemove),
                Button::new("Clear all", "^X", Action::UsedClear),
                Button::new("Advanced search", "^R", Action::Open(Popup::Search)),
                Button::new(if self.grid { "Table" } else { "Grid" }, "^B", Action::SwapView),
                CLOSE,
            ],
        );
    }
}
