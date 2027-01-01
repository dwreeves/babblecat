//! The modals: level, advanced search, sort, options, used words and help. A word's own modal is in `word`.

use super::draw::Button;
use super::glyph::{big_text, glyph_lines};
use super::layout::{Window, cells, scrolled, wrap_around};
use super::search::{self, FIELDS, Field, FieldView, Mark, Pick, SEARCH_ROWS, STAT_COLUMNS};
use super::strip::StripId;
use super::table::WordTable;
use super::theme::{self, ORANGE, changed, dim, pane, styled, typing};
use super::tiles::{DOWN_MOST, Fit, TILE_ROWS, Tiles, width_of};
use super::{Action, App, Ask, Detail, OPTIONS, Pane, Popup, SORTS, Scope, Step, Typed};
use crate::data::{Db, Unit, capitalized, stat_name};
use crate::filter::{Rules, Tri};
use crate::level::Mod;
use crate::level::{Level, Quests};
use crate::split::SplitSort;
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph, Widget, Wrap};

/// The width of a word's details beside the grid of used words, and the least they are squeezed to.
const DETAILS: u16 = 52;
const DETAILS_LEAST: u16 = 24;

pub(super) const CLOSE: Button = Button::new("Close", "Esc", Action::Close);

/// Where a modal's buttons go: its last line, indented by one.
pub(super) fn button_row(inner: Rect) -> Rect {
    Rect::new(inner.x + 1, inner.bottom().saturating_sub(1), inner.width.saturating_sub(1), 1)
}

/// The mark of a tick box.
fn tick(on: bool) -> &'static str {
    if on { "\u{2713}" } else { " " }
}

impl App {
    pub(super) fn draw_level(&mut self, f: &mut Frame) {
        let area = f.area();
        let inner = self.modal(
            f,
            " Level ".into(),
            area.width.saturating_sub(4).min(126),
            area.height.saturating_sub(2).min(40),
        );
        self.scrolls.add(inner, Pane::LevelModal);
        let input = Rect::new(inner.x, inner.y, inner.width.min(40), 3).intersection(inner);
        let block = Block::bordered().border_style(typing());
        Self::text_box(f, input, block, &self.level_modal.input, Style::new(), !self.confirm_quit);
        self.scrolls.add(input, Self::field_pane(Typed::Level, input));
        self.buttons(
            f,
            button_row(inner),
            &[
                Button::new("Load", "Enter", Action::LevelLoad),
                Button::new("Clear level", "^X", Action::LevelClear),
                Button::new("Loadout", "^D", Action::Open(Popup::Loadout)),
                Button::new("Talents", "^Y", Action::Talents),
                CLOSE,
            ],
        );
        let typed = self.level_modal.input.to_string();
        let typed = typed.as_str();
        // The loadout, checked against the level typed.
        let spans = self.loadout_spans(self.typed_level().as_ref());
        let beside =
            Rect::new(input.right() + 1, inner.y + 1, inner.width.saturating_sub(input.width + 1), 1);
        let beside = beside.intersection(inner);
        self.hits.add(beside, Action::Open(Popup::Loadout));
        self.strip(f, beside, StripId::Loadout, spans.into());
        let under = Rect { y: beside.y + 1, ..beside }.intersection(inner);
        self.hits.add(under, Action::Talents);
        self.strip(f, under, StripId::Talents, self.talent_spans().into());
        if typed.is_empty() {
            return;
        }
        if let Some(problem) = self.db.level_problem(typed) {
            let at =
                Rect::new(inner.x + 1, inner.y + 4, inner.width.saturating_sub(2), 2).intersection(inner);
            let style = theme::error();
            f.render_widget(Paragraph::new(problem).style(style).wrap(Wrap { trim: true }), at);
            return;
        }
        // The preview follows what is typed, laid out like the game's.
        let level = Level::of(typed);
        let page = Rect::new(
            inner.x + 1,
            inner.y + 3,
            inner.width.saturating_sub(2),
            inner.height.saturating_sub(5),
        );
        let unlocks = self.db.get(&level.word);
        let preview = LevelPreview::new(&level, &self.db, unlocks.map(|(_, unit)| unit), page.width);
        let (skip, more) = preview.show(f, page, self.level_modal.offset);
        self.level_modal.offset = skip;
        // The building it unlocks opens as a word.
        if let (Some((id, _)), Some(card)) = (unlocks, preview.card) {
            let (top, bottom) = (card.y.max(skip), card.bottom().min(skip + page.height));
            let at = Rect::new(page.x + card.x, page.y + top.saturating_sub(skip), card.width, 0);
            let at = Rect { height: bottom.saturating_sub(top), ..at };
            self.hits.add(at.intersection(page), Action::Word(id));
        }
        theme::modal_marks(f, theme::around(inner), skip > 0, more);
    }

    pub(super) fn draw_search(&mut self, f: &mut Frame) {
        self.keep_search_cursor();
        let tab = self.form.tab;
        let (grid, across) = self.search_grid();
        let stat_rows = cells(grid.div_ceil(across));
        // The rules of the level loaded are a word's business, not a level's.
        let level = self.level.as_ref().filter(|l| l.rules != Rules::default()).map(|l| l.rules.summary());
        let rules = if level.is_some() { 2 } else { 0 };
        let level = level.filter(|_| tab == search::Tab::Unit);
        let top = if level.is_some() { 2 } else { 0 };
        // Either tab is one list: the Level tab's has its tick boxes in it, the Unit tab's above them.
        let list = match tab {
            search::Tab::Unit => search::unit_rows(),
            search::Tab::Level => search::level_rows(),
            search::Tab::Rack => (0..search::SPLIT_ROWS).map(search::Row::Field).collect(),
        };
        let unit = tab == search::Tab::Unit;
        let fields = cells(list.len());
        // The page: the fields, the stats and the search as text. The buttons stay put below it.
        let (stats_at, sql_at) = (top + fields + 2, top + fields + stat_rows + 3);
        let sql_at = if unit { sql_at } else { fields + 1 };
        let rows = sql_at + 3;
        // The modal is as tall as a word's side needs, whichever tab shows: the other scrolls.
        let words = cells(search::unit_rows().len());
        let stats = cells(self.store.search_stats.len().div_ceil(STAT_COLUMNS));
        let title = match self.scope {
            Scope::Main => " Advanced search ",
            Scope::Loadout => " Advanced search: loadout ",
            Scope::Page => " Advanced search: this page ",
        };
        let inner = self.modal(f, title.into(), 88, words + stats + rules + 10);
        let name = |of: search::Tab| match of {
            search::Tab::Unit => "Unit",
            search::Tab::Level => "Level",
            search::Tab::Rack => "Rack",
        };
        let tabs: Vec<_> =
            self.search_tabs().into_iter().map(|of| (name(of), of == tab, Action::SearchTab(of))).collect();
        self.tabs(f, inner, &tabs);
        // The marks of more above and below go on the modal's own edge, over the tabs.
        let frame = theme::around(inner);
        let inner = Rect { y: inner.y + 1, height: inner.height.saturating_sub(1), ..inner };
        let area = Rect { height: inner.height.saturating_sub(1), ..inner };
        // The page follows the cursor when it moves, and the wheel otherwise.
        let at = self.form.cursor;
        if self.form.shown != Some(at) {
            let listed = list.iter().position(|row| row.cursor() == Some(at));
            let row = match (listed, at.checked_sub(SEARCH_ROWS)) {
                (Some(row), _) => top + cells(row),
                (None, Some(stat)) => stats_at + cells(stat / across),
                (None, None) => top,
            };
            self.form.offset = scrolled(self.form.offset, usize::from(row), usize::from(area.height));
            self.form.shown = Some(at);
        }
        let hidden = rows.saturating_sub(area.height);
        self.form.offset = self.form.offset.min(usize::from(hidden));
        let page = Window { area, skip: cells(self.form.offset) };
        self.scrolls.add(inner, Pane::SearchModal);

        if let (Some(rules), Some(at)) = (level, page.row(0)) {
            let line = Line::from(vec![Span::styled(" Level: ", dim()), Span::styled(rules, changed())]);
            f.render_widget(Paragraph::new(line), at);
        }
        for (row, y) in list.iter().zip(top..) {
            let Some(at) = page.row(y) else { continue };
            match *row {
                search::Row::Blank => {}
                search::Row::Heading(name) => {
                    f.render_widget(Paragraph::new(format!(" {name}")).style(dim()), at);
                }
                search::Row::Field(row) => {
                    if let Some(&field) = FIELDS.get(row) {
                        self.draw_search_field(f, at, row, field);
                    }
                }
                search::Row::Mod(n) => self.draw_level_mod(f, at, n),
            }
        }
        if unit {
            if let Some(at) = page.row(stats_at - 1) {
                f.render_widget(Paragraph::new(" Buffs").style(dim()), at);
            }
            self.draw_stat_grid(f, page, stats_at);
        }
        let width = usize::from(inner.width.saturating_sub(2));
        let sql = wrap_around(vec![Line::from(self.search_text())], width, 0, width);
        for (line, y) in sql.into_iter().take(3).zip(sql_at..) {
            if let Some(at) = page.row(y) {
                f.render_widget(
                    Paragraph::new(line).style(dim()),
                    Rect { x: at.x + 1, width: cells(width), ..at },
                );
            }
        }
        let (above, below) = (self.form.offset > 0, self.form.offset < usize::from(hidden));
        theme::modal_marks(f, frame, above, below);
        let copy = if self.copied.is_some() { "Copied" } else { "Copy" };
        self.buttons(
            f,
            button_row(inner),
            &[
                Button::new(copy, "^Y", Action::CopySearch),
                Button::new("Reset", "^X", Action::SearchReset(self.scope)),
                CLOSE,
            ],
        );
    }

    /// One field of the advanced search: its label, then either a value with
    /// arrows either side or its tick boxes and radio buttons.
    fn draw_search_field(&mut self, f: &mut Frame, area: Rect, row: usize, field: Field) {
        /// Where the value starts, after the label.
        const VALUE_AT: u16 = 33;
        let FieldView { label, value, changed: set } = self.search_field(field);
        self.hits.add(area, Action::SearchRow(row));
        let choices = self.search_choices(field);
        // A letter a modifier rolls reads as the modifier does, ticked once a letter is asked for.
        // Its letter comes straight after the game's words for it.
        let rolled = matches!(field, Field::LevelStarts | Field::LevelCurse);
        let value_at = if rolled { cells(label.len()) + 7 } else { VALUE_AT };
        let mut spans = if rolled {
            let tick = Span::styled(format!(" [{}] ", tick(set)), if set { changed() } else { Style::new() });
            if set {
                self.hits
                    .add(Rect::new(area.x + 1, area.y, 3, 1).intersection(area), Action::SearchPick(row, 0));
            }
            vec![tick, Span::raw(format!("{label}  "))]
        } else {
            vec![Span::raw(format!(" {label:<30}  "))]
        };
        if choices.is_empty() {
            spans.push(Span::raw("<  "));
            spans.push(Span::styled(format!("{value:<12}"), if set { changed() } else { Style::new() }));
            spans.push(Span::raw("  >"));
            self.hits
                .add(Rect::new(area.x + value_at - 1, area.y, 4, 1), Action::SearchAdjust(row, Step::Back));
            self.hits.add(
                Rect::new(area.x + value_at + 17, area.y, 4, 1),
                Action::SearchAdjust(row, Step::Forward),
            );
        }
        let mut x = area.x + VALUE_AT;
        for (n, Pick { label, mark }) in choices.into_iter().enumerate() {
            // A tick box says must with a tick, must not with a cross. A radio
            // button off its default stands out.
            let (shown, style) = match mark {
                Mark::Radio { on: true, default: true } => ("(o)", Style::new()),
                Mark::Radio { on: true, default: false } => ("(o)", changed()),
                Mark::Radio { on: false, .. } => ("( )", Style::new()),
                Mark::Tick(Tri::Yes) => ("[\u{2713}]", changed()),
                Mark::Tick(Tri::No) => ("[\u{2717}]", theme::error().add_modifier(Modifier::BOLD)),
                Mark::Tick(Tri::Any) => ("[ ]", Style::new()),
            };
            let text = format!("{shown} {label}");
            let w = cells(text.chars().count());
            spans.push(Span::styled(text, style));
            spans.push(Span::raw("  "));
            self.hits.add(Rect::new(x, area.y, w, 1).intersection(area), Action::SearchPick(row, n));
            x += w + 2;
        }
        f.render_widget(
            Paragraph::new(Line::from(spans)).style(theme::cursor(row == self.form.cursor)),
            area,
        );
    }

    /// The tick boxes of the stats a word can be required to have, from row `top` of the page.
    fn draw_stat_grid(&mut self, f: &mut Frame, page: Window, top: u16) {
        let width = page.area.width / cells(STAT_COLUMNS);
        for (i, name) in self.store.search_stats.iter().enumerate() {
            let Some(row) = page.row(top + cells(i / STAT_COLUMNS)) else {
                continue;
            };
            let cell = Rect { x: row.x + cells(i % STAT_COLUMNS) * width, width, ..row };
            let on = self.scoped().stats.contains(name);
            // Two ranges share the grid, so the harvester's says whose it is.
            let label = if name == "harvest_range" { "Hrv Range".into() } else { stat_name(name) };
            let text = format!(" [{}] {label}", tick(on));
            let style = if on { changed() } else { Style::new() };
            let style = style.patch(theme::cursor(SEARCH_ROWS + i == self.form.cursor));
            f.render_widget(Paragraph::new(text).style(style), cell);
            self.hits.add(cell, Action::StatToggle(i));
        }
    }

    /// The tick box of a modifier a level can be asked to have, or not to.
    fn draw_level_mod(&mut self, f: &mut Frame, row: Rect, n: usize) {
        let Some(&id) = Mod::all().get(n) else { return };
        let (shown, style) = match self.scoped().level.mods.get(&id) {
            Some(true) => ("\u{2713}", changed()),
            Some(false) => ("\u{2717}", theme::error().add_modifier(Modifier::BOLD)),
            None => (" ", Style::new()),
        };
        let style = style.patch(theme::cursor(SEARCH_ROWS + n == self.form.cursor));
        f.render_widget(Paragraph::new(format!(" [{shown}] {}", capitalized(&id.label()))).style(style), row);
        self.hits.add(row, Action::StatToggle(n));
    }

    pub(super) fn draw_options(&mut self, f: &mut Frame) {
        let inner = self.modal(f, " Options ".into(), 44, 25);
        let line = |y: u16| Rect::new(inner.x + 1, y, inner.width.saturating_sub(1), 1).intersection(inner);
        let view = |grid: bool| if grid { "Grid" } else { "Table" };
        // Each is one of a few, under the name of what it is of.
        let (mut y, mut last) = (inner.y, "");
        for (n, option) in OPTIONS.into_iter().enumerate() {
            let (of, on, name) = match option {
                Action::LoadoutGrid(grid) => ("Loadout", grid == self.grid, view(grid)),
                Action::UsedGrid(grid) => ("Used words", grid == self.grid_used, view(grid)),
                Action::Look(look) => ("Rack", look == self.rack_look, look.label()),
                Action::Mastery(which) => ("Mastery stats", which == self.mastery_stats, which.label()),
                Action::TalentsStats(on) => ("Talents", on == self.talents_on, if on { "On" } else { "Off" }),
                _ => continue,
            };
            if of != last {
                y += u16::from(!last.is_empty());
                f.render_widget(Paragraph::new(of).style(dim()), line(y));
                (y, last) = (y + 1, of);
            }
            let row = line(y);
            y += 1;
            let style = theme::cursor(n == self.options_cursor);
            let text = format!("[{}] {name}", tick(on));
            f.render_widget(Paragraph::new(text).style(if on { style.fg(ORANGE) } else { style }), row);
            self.hits.add(row, option);
        }
        self.buttons(f, button_row(inner), &[CLOSE]);
    }

    pub(super) fn draw_view(&mut self, f: &mut Frame) {
        let inner = self.modal(f, " Sort ".into(), 56, cells(SORTS.len() + 1) + 7);
        let line = |y: u16| Rect::new(inner.x + 1, y, inner.width.saturating_sub(1), 1).intersection(inner);
        f.render_widget(Paragraph::new("Sort by").style(dim()), line(inner.y));
        // The orders, a gap, then the tick box that turns the one picked round.
        let radio = |on: bool, label: &str| format!("({}) {label}", if on { "o" } else { " " });
        let (labels, reverse): (Vec<String>, bool) = if self.split.on {
            let sorts = SplitSort::ALL.into_iter();
            (sorts.map(|s| radio(self.split.sort == s, s.label())).collect(), self.split.reverse)
        } else {
            (SORTS.into_iter().map(|s| radio(self.sort == s, s.label())).collect(), self.reverse)
        };
        let after = inner.y + 2 + cells(labels.len());
        let mut rows: Vec<(u16, String)> = (inner.y + 1..).zip(labels).collect();
        rows.push((after, format!("[{}] Reverse order", tick(reverse))));
        for (row, (y, text)) in rows.into_iter().enumerate() {
            f.render_widget(Paragraph::new(text).style(theme::cursor(row == self.sort_cursor)), line(y));
            let action = self.view_action(row);
            self.hits.add(line(y), action);
        }
        self.buttons(f, button_row(inner), &[CLOSE]);
    }

    pub(super) fn draw_used(&mut self, f: &mut Frame) {
        let words = self.built.used.clone();
        let (cursor, field) = (self.used_modal.cursor, self.used_modal.input.clone());
        let count = words.len();
        let (area, grid) = (f.area(), self.grid_used);
        // The grid may be as large as its largest page, with a word's details beside it.
        let w = if grid { area.width.saturating_sub(4).min(width_of(4, true) + DETAILS + 4) } else { 112 };
        let within = w.min(area.width).saturating_sub(2);
        // The details narrow before they go: they stay while the words keep a column.
        let (wanted, words_least) = if grid { (DETAILS, width_of(1, true) + 2) } else { (within / 2, 34) };
        let half = wanted.min(within / 2).min(within.saturating_sub(words_least));
        let half = if half >= DETAILS_LEAST { half } else { 0 };
        let rows = if grid {
            let fit = Fit::of(within.saturating_sub(half + 2), DOWN_MOST * TILE_ROWS, count);
            cells(count.div_ceil(fit.across)).clamp(1, DOWN_MOST) * TILE_ROWS
        } else {
            cells(count)
        };
        // Tall enough for a word's details beside them.
        let most = area.height.saturating_sub(if grid { 2 } else { 4 }).max(22);
        let h = rows.saturating_add(9).clamp(22, most);
        let inner = self.modal(f, format!(" Used words ({count}) "), w, h);
        self.scrolls.add(inner, Pane::WordsModal);
        // Any word can be added by name.
        let typed = field.as_str();
        // The box gives way to the details beside it.
        let input =
            Rect::new(inner.x, inner.y, inner.width.saturating_sub(half).min(40), 3).intersection(inner);
        let problem = (!typed.is_empty() && self.db.get(typed).is_none()).then_some("Not a word");
        let style = if problem.is_none() { Style::new() } else { theme::error() };
        let mut block = Block::bordered().title(" Add word ").border_style(typing());
        if let Some(problem) = problem {
            block = block.title_bottom(Line::styled(problem, theme::error()));
        }
        Self::text_box(f, input, block, &field, style, !self.confirm_quit);
        self.scrolls.add(input, Self::field_pane(Typed::Used, input));
        let inner = Rect { y: inner.y + 3, height: inner.height.saturating_sub(3), ..inner };
        // The words on the left, and on the right what the one under the cursor is.
        let half = half.min(inner.width);
        // Without the details, the word under the cursor is told in a line under the tiles.
        let told = words.get(cursor).copied().filter(|_| grid && half == 0);
        let list = Rect {
            x: inner.x + 1,
            width: (inner.width - half).saturating_sub(2),
            height: inner.height.saturating_sub(if told.is_some() { 3 } else { 2 }),
            ..inner
        };
        let under = Rect { y: list.bottom(), height: 1, ..list }.intersection(inner);
        if let Some(id) = told {
            f.render_widget(Paragraph::new(self.word_blurb(id)), Rect { x: inner.x, ..under });
        }
        if let Some(&id) = words.get(cursor).filter(|_| half > 0) {
            let side =
                Rect { x: inner.right() - half, y: inner.y - 3, width: half, height: inner.height + 1 };
            // The word opens on its own, with its bonuses and splits.
            let larger = self.larger(side.x + 10, side, Action::Tile(cursor));
            let block = pane().title(Line::from(vec![Span::raw(" Details "), larger, Span::raw(" ")]));
            let within = block.inner(side);
            f.render_widget(block, side);
            // The wheel over them scrolls them, not the words.
            self.scrolls.add(side, Pane::UsedDetail);
            if self.used_modal.detail.unit != Some(id) {
                self.used_modal.detail = Detail { unit: Some(id), ..Detail::default() };
            }
            let text = self.word_lines(id);
            let (offset, more) = self.draw_word(f, within, id, text, self.used_modal.detail.offset);
            self.used_modal.detail.offset = offset;
            theme::scroll_marks(f, side, offset > 0, more);
        }
        let shown = if grid {
            // A page of tiles, a line down from the box.
            let page = Rect { y: list.y + 1, height: list.height.saturating_sub(1), ..list };
            let tiles = Tiles { ids: &words, slots: 0, selected: cursor, barred: None };
            let shown = tiles.render(self, f, page);
            shown.count(f, under);
            (self.used_modal.across, self.used_modal.down) = (shown.fit.across, shown.fit.down);
            shown.tiles
        } else {
            let list = Rect { y: list.y + 1, height: list.height.saturating_sub(1), ..list };
            let page = WordTable::page(list);
            let table = WordTable {
                offset: cursor.saturating_sub(page.saturating_sub(1)),
                selected: Some(cursor),
                boost: self.boost(),
                ..WordTable::new(&words)
            };
            table.render(&self.db, f, list).into_iter().map(|(n, at)| (n, at, Action::UsedRow(n))).collect()
        };
        for (_, row, action) in shown {
            self.hits.add(row, action);
        }
        self.buttons(
            f,
            button_row(inner),
            &[
                if typed.is_empty() && count > 0 {
                    Button::new("Details", "Enter", Action::Tile(cursor))
                } else {
                    Button::new("Add", "Enter", Action::UsedAdd)
                },
                Button::new("Remove selected", "Del", Action::UsedRemove),
                Button::new("Clear all", "^X", Action::UsedClear),
                Button::new(if grid { "Table" } else { "Grid" }, "^B", Action::SwapView),
                CLOSE,
            ],
        );
    }

    /// Tabs along a row: the one showing is the one not dimmed.
    pub(super) fn tabs(&mut self, f: &mut Frame, row: Rect, tabs: &[(&str, bool, Action)]) {
        let mut x = row.x + 1;
        let mut spans = vec![Span::raw(" ")];
        for &(name, on, action) in tabs {
            spans.push(Span::styled(name.to_string(), if on { Style::new() } else { dim() }));
            spans.push(Span::raw("   "));
            let w = cells(name.len());
            self.hits.add(Rect::new(x, row.y, w, 1).intersection(row), action);
            x += w + 3;
        }
        f.render_widget(Paragraph::new(Line::from(spans)), Rect { height: 1, ..row }.intersection(row));
    }

    /// What a level asks before it loads: first of a loadout it won't let all
    /// start, then of used words that are more than the loadout.
    pub(super) fn draw_confirm_level(&mut self, f: &mut Frame) {
        if matches!(self.confirm_level, Some((_, Ask::Loadout))) {
            let inner = self.modal(f, " Loadout affected by mods ".into(), 46, 3);
            let buttons = [
                Button::new("Proceed", "Enter", Action::LevelProceed),
                Button::new("Back", "Esc", Action::Close),
            ];
            return self.buttons(f, button_row(inner), &buttons);
        }
        let inner = self.modal(f, " Clear used words? ".into(), 46, 3);
        self.buttons(
            f,
            button_row(inner),
            &[
                Button::new("Clear", "Enter", Action::LevelFresh),
                Button::new("Keep", "K", Action::LevelKeep),
                Button::new("Cancel", "Esc", Action::Close),
            ],
        );
    }

    /// The question ^C asks, on top of whatever is open.
    pub(super) fn draw_confirm_quit(&mut self, f: &mut Frame) {
        let inner = self.modal(f, " Are you sure? ".into(), 30, 3);
        self.buttons(
            f,
            button_row(inner),
            &[Button::new("Quit", "Enter", Action::Quit), Button::new("Cancel", "Esc", Action::Close)],
        );
    }
}

/// A level's preview at its full height, to be shown a window at a time.
pub(super) struct LevelPreview {
    buffer: Buffer,
    /// Where in it the card of the building the level unlocks is.
    card: Option<Rect>,
}

impl LevelPreview {
    /// The preview of `level`; with `unlocks`, the building it unlocks under it.
    pub(super) fn new(level: &Level, db: &Db, unlocks: Option<&Unit>, width: u16) -> LevelPreview {
        let summary = level_summary(level, db, width);
        let definition = unlocks.filter(|unit| !unit.definition.is_empty()).map(|unit| {
            let line = Line::from(vec![
                Span::raw("Definition: "),
                Span::styled(format!("({}) ", unit.pos), dim().add_modifier(Modifier::ITALIC)),
                Span::raw(unit.definition.clone()),
            ]);
            let full = usize::from(width);
            wrap_around(vec![line], full, 0, full)
        });
        let top = cells(summary.len());
        let card = unlocks.map(|unit| (Rect::new(0, top, width.min(72), CARD_ROWS), unit));
        let below = definition.as_ref().map_or(0, |lines| 1 + cells(lines.len()));
        let under = top + card.map_or(0, |(card, _)| card.height);
        let area = Rect::new(0, 0, width, under + below);
        let mut buffer = Buffer::empty(area);
        Paragraph::new(summary).render(Rect { height: top, ..area }, &mut buffer);
        if let Some((card, unit)) = card {
            draw_unlocked_building(&mut buffer, card, unit);
        }
        if let Some(lines) = definition {
            let rest = Rect::new(0, under + 1, width, cells(lines.len()));
            Paragraph::new(lines).render(rest, &mut buffer);
        }
        LevelPreview { buffer, card: card.map(|(card, _)| card) }
    }

    pub(super) fn rows(&self) -> u16 {
        self.buffer.area.height
    }

    /// Adds `lines` under it, after an empty row. Returns the row of the first.
    pub(super) fn append(&mut self, lines: Vec<Line<'static>>) -> u16 {
        let top = self.rows() + 1;
        let under = Rect::new(0, top, self.buffer.area.width, cells(lines.len()));
        self.buffer.resize(self.buffer.area.union(under));
        Paragraph::new(lines).render(under, &mut self.buffer);
        top
    }

    /// Shows it in `page` from its row `skip`. Returns the row it is shown
    /// from, held to its end, and whether there is more below.
    pub(super) fn show(&self, f: &mut Frame, page: Rect, skip: u16) -> (u16, bool) {
        let hidden = self.rows().saturating_sub(page.height);
        let skip = skip.min(hidden);
        let screen = f.buffer_mut();
        for (from, to) in (skip..self.rows()).zip(page.top()..page.bottom()) {
            for (x, column) in (page.left()..page.right()).enumerate() {
                if let (Some(cell), Some(shown)) =
                    (self.buffer.cell((cells(x), from)), screen.cell_mut((column, to)))
                {
                    *shown = cell.clone();
                }
            }
        }
        (skip, skip < hidden)
    }
}

/// The level's name in block letters, its difficulty line, its modifiers and its major quest.
fn level_summary(level: &Level, db: &Db, width: u16) -> Vec<Line<'static>> {
    let bold = Style::new().add_modifier(Modifier::BOLD);
    let blue = Style::new().fg(Color::Rgb(142, 185, 255));
    let mut lines: Vec<Line> = Vec::new();
    // Block letters are eight columns each; a name too long for them is shown plain.
    if level.word.len() * 8 <= usize::from(width) {
        lines.extend(big_text(&level.word).into_iter().map(|row| Line::styled(row, changed())));
    } else {
        lines.push(Line::styled(level.word.clone(), changed()));
    }
    lines.push(Line::styled("Level Preview", blue.add_modifier(Modifier::BOLD)));
    lines.push(Line::from(vec![
        Span::raw("Difficulty: "),
        Span::styled(level.difficulty.name(), bold),
        Span::styled(" | ", blue),
        Span::raw("Waves: "),
        Span::styled(level.waves.to_string(), bold),
        Span::styled(" | ", blue),
        Span::raw("Faction: "),
        Span::styled(level.faction.name(), bold),
    ]));
    lines.push(Line::default());
    lines.push(Line::from("Level Mods:"));
    for d in &level.descriptions {
        lines
            .push(Line::from(vec![Span::styled("\u{25a0} ", Style::new().fg(ORANGE)), Span::raw(d.clone())]));
    }
    if level.descriptions.is_empty() {
        lines.push(Line::styled("(none)", dim()));
    }
    lines.push(Line::default());
    if let Some(quest) = Quests::major(level, db) {
        let mark = Span::styled("\u{25a0} ", Style::new().fg(ORANGE));
        lines.extend([Line::from("Major Quest:"), Line::from(vec![mark, Span::raw(quest.title())])]);
        lines.push(Line::default());
    }
    lines
}

/// Rows of the card of the building a level unlocks.
const CARD_ROWS: u16 = 11;

/// The card of the building a level unlocks, with its letter.
fn draw_unlocked_building(buffer: &mut Buffer, card: Rect, unit: &Unit) {
    const PANEL: Color = Color::Rgb(30, 41, 59);
    // The card brings its own text color: the terminal's may be dark.
    let panel = Style::new().bg(PANEL).fg(Color::Rgb(226, 232, 240));
    let block = Block::bordered().border_style(panel.fg(PANEL)).style(panel);
    let within = block.inner(card);
    block.render(card, buffer);
    let mut lines = vec![
        Line::styled("Unlocks this building:", Style::new().add_modifier(Modifier::BOLD)),
        Line::from(vec![
            Span::styled(unit.word.to_uppercase(), Style::new().fg(ORANGE)),
            Span::styled(format!(" ({})", unit.kind().label()), dim()),
        ]),
    ];
    lines.extend(unit.card().iter().map(|l| styled(l, true)));
    // The text leaves room for the letter in the corner.
    let full = usize::from(within.width);
    Paragraph::new(wrap_around(lines, full.saturating_sub(21), 8, full)).render(within, buffer);
    let glyph = Rect::new(within.right().saturating_sub(20), within.y, 18, 8).intersection(within);
    Paragraph::new(glyph_lines(unit)).render(glyph, buffer);
}
