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
use crate::data::{LOADOUT_MAX, UnitId};
use crate::filter::Filter;
use crate::store::search_sql;
use crate::term::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

/// The width of the list of buildings where there is room for it, and the least it is left.
const LIST: u16 = 67;
const LIST_LEAST: u16 = 44;

/// The most buildings listed to pick from.
const MOST: usize = 2000;

/// The buildings to pick from.
#[derive(Default)]
pub(super) struct Picks {
    /// What they were found for: the text typed, the search, the order.
    found_for: Option<String>,
    ids: Vec<UnitId>,
    total: usize,
    selected: usize,
    offset: usize,
    error: Option<String>,
}

impl App {
    /// The buildings the player may bring: the unlocked ones, or all of them
    /// where there is no save to say; then whatever is typed and searched for.
    fn pick_filter(&self) -> Filter {
        let mut condition = "kind IN ('tower', 'harvester')".to_string();
        if !self.db.save.is_empty() {
            condition += " AND unlocked";
        }
        Filter {
            search: self.search.clone(),
            glob: self.loadout_modal.input.to_lowercase(),
            condition,
            ..Filter::default()
        }
    }

    /// Finds the buildings to pick from again, if what they are found for has changed.
    fn refresh_picks(&mut self) {
        let typed = self.loadout_modal.input.as_str();
        let found_for = format!("{typed}|{}|{:?}", search_sql(&self.search), self.sort);
        if self.picks.found_for.as_ref() == Some(&found_for) {
            return;
        }
        self.picks.found_for = Some(found_for);
        match self.store.search(&self.db, &self.pick_filter(), self.sort, None, MOST) {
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
            self.built.loadout.remove(at);
        } else if self.built.loadout.len() < LOADOUT_MAX {
            self.built.loadout.push(id);
            self.loadout_modal.cursor = self.built.loadout.len() - 1;
        } else {
            return;
        }
        self.loadout_changed();
    }

    /// Moves the cursor of the list of buildings.
    pub(super) fn move_pick(&mut self, delta: isize) {
        self.picks.selected = stepped(self.picks.selected, delta, self.picks.ids.len());
    }

    pub(super) fn key_loadout(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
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
        line.push(Span::styled(format!("  {} pts  ", u.points), dim()));
        line.extend(theme::styled(&u.summary(), true).spans);
        Line::from(line)
    }

    pub(super) fn draw_loadout(&mut self, f: &mut Frame) {
        self.refresh_picks();
        let count = self.built.loadout.len();
        // Room for three rows of tiles.
        let h = f.area().height.saturating_sub(2).clamp(11, 3 * TILE_ROWS + 8);
        // The slots: as few across as shows them all in the height there is.
        let slots = cells(LOADOUT_MAX);
        let tiles = if self.grid {
            let down = (h.saturating_sub(8) / TILE_ROWS).clamp(1, DOWN_MOST);
            let across = (2..4).find(|across| across * down >= slots).unwrap_or(4);
            width_of(across, across * down < slots)
        } else {
            width_of(2, false)
        };
        let inner = self.modal(f, format!(" Loadout ({count}/{LOADOUT_MAX}) "), tiles + LIST + 3, h);
        self.scrolls.add(inner, Pane::WordsModal);

        // What is typed narrows the list; beside it, how many it leaves and the search in force.
        let field = self.loadout_modal.input.clone();
        let input = Rect::new(inner.x, inner.y, inner.width.min(34), 3).intersection(inner);
        let mut block = Block::bordered().title(" Find ").border_style(typing());
        if let Some(error) = &self.picks.error {
            block = block.title_bottom(Line::styled(error.clone(), theme::error()));
        } else if count >= LOADOUT_MAX {
            block = block.title_bottom(Line::styled("full", Style::new().fg(Color::Yellow)));
        }
        Self::text_box(f, input, block, &field, Style::new(), !self.confirm_quit);
        self.scrolls.add(input, Self::field_pane(Typed::Loadout, input));
        let of = if self.db.save.is_empty() { "Buildings" } else { "Unlocked" };
        let sql = search_sql(&self.search);
        let said = vec![
            Line::from(vec![Span::styled(format!("{of}: "), dim()), Span::raw(self.picks.total.to_string())]),
            Line::from(vec![
                Span::styled("Search: ", dim()),
                Span::raw(if sql.is_empty() { "none".to_string() } else { sql }),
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
        let shown = if self.grid {
            let tiles =
                Tiles { ids: &held, slots: LOADOUT_MAX, selected: cursor, level: self.level.as_ref() };
            let shown = tiles.render(self, f, left);
            shown.count(f, under_tiles);
            (self.loadout_modal.across, self.loadout_modal.down) = (shown.fit.across, shown.fit.down);
            // A tile opens its word; an arrow turns the page.
            let action = |n, tile| if tile { Action::Tile(n) } else { Action::UsedRow(n) };
            shown.tiles.into_iter().map(|(n, at, tile)| (at, action(n, tile))).collect::<Vec<_>>()
        } else {
            let top = Rect { height: (cells(LOADOUT_MAX) + 1).min(left.height), ..left };
            let table =
                WordTable { selected: Some(cursor), level: self.level.as_ref(), ..WordTable::new(&held) };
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
            level: self.level.as_ref(),
            held: Some(&self.built.loadout),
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
                CLOSE,
            ],
        );
    }
}
