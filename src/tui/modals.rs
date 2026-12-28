//! The modals: level, advanced search, sort, options, used words, bonuses and help.

use super::draw::Button;
use super::glyph::{big_text, glyph_lines};
use super::layout::{Window, cells, scrolled, wrap_around};
use super::search::{Choice, FIELDS, Field, FieldView, Mark, SEARCH_ROWS, STAT_COLUMNS};
use super::table::WordTable;
use super::theme::{ORANGE, changed, dim, styled, typing};
use super::{Action, App, Pane, Popup, SORTS, VIEW_ROWS};
use crate::data::LOADOUT_MAX;
use crate::data::{Unit, stat_name};
use crate::filter::Rules;
use crate::level::Level;
use crate::store::{RELATIVE_STATS_NOTE, SPELLING_COLUMNS};
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph, Widget, Wrap};

const CLOSE: Button = Button::new("Close", "Esc", Action::Close);

/// Where a modal's buttons go: its last line, indented by one.
fn button_row(inner: Rect) -> Rect {
    Rect::new(inner.x + 1, inner.bottom().saturating_sub(1), inner.width.saturating_sub(1), 1)
}

/// The style of a row: reversed when the cursor is on it.
fn cursor_style(on: bool) -> Style {
    if on { Style::new().add_modifier(Modifier::REVERSED) } else { Style::new() }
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
        let input = Rect::new(inner.x, inner.y, inner.width.min(40), 3).intersection(inner);
        let block = Block::bordered().border_style(typing());
        Self::text_box(f, input, block, &self.level_modal.input, Style::new(), !self.confirm_quit);
        self.buttons(
            f,
            button_row(inner),
            &[
                Button::new("Load", "Enter", Action::LevelLoad),
                Button::new("Clear level", "^X", Action::LevelClear),
                Button::new("Loadout", "^D", Action::Open(Popup::Loadout)),
                CLOSE,
            ],
        );
        let typed = self.level_modal.input.to_string();
        let typed = typed.as_str();
        // The loadout, checked against the level typed.
        let playable = !typed.is_empty() && self.db.level_problem(typed).is_none();
        let spans = self.loadout_spans(playable.then(|| Level::of(typed)).as_ref());
        let beside =
            Rect::new(input.right() + 1, inner.y + 1, inner.width.saturating_sub(input.width + 1), 1);
        let beside = beside.intersection(inner);
        f.render_widget(Paragraph::new(Line::from(spans)), beside);
        self.hits.add(beside, Action::Open(Popup::Loadout));
        if typed.is_empty() {
            return;
        }
        if let Some(problem) = self.db.level_problem(typed) {
            let at =
                Rect::new(inner.x + 1, inner.y + 4, inner.width.saturating_sub(2), 2).intersection(inner);
            let style = Style::new().fg(Color::Red);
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
        let unit = self.db.get(&level.word).map(|(_, unit)| unit);
        let preview = level_preview(&level, unit, page.width);
        // Scrolling stops at the end of the preview.
        let hidden = preview.area.height.saturating_sub(page.height);
        let skip = self.level_modal.offset.min(hidden);
        self.level_modal.offset = skip;
        let screen = f.buffer_mut();
        for (from, to) in (skip..preview.area.height).zip(page.top()..page.bottom()) {
            for (x, column) in (page.left()..page.right()).enumerate() {
                if let (Some(cell), Some(shown)) =
                    (preview.cell((cells(x), from)), screen.cell_mut((column, to)))
                {
                    *shown = cell.clone();
                }
            }
        }
        if hidden > 0 {
            let more = Rect::new(inner.x + 1, inner.bottom(), 17, 1).intersection(area);
            f.render_widget(Paragraph::new(" scroll for more "), more);
        }
        self.scrolls.add(inner, Pane::LevelModal);
    }

    pub(super) fn draw_search(&mut self, f: &mut Frame) {
        let stat_rows = cells(self.store.stat_columns.len().div_ceil(STAT_COLUMNS));
        let level = self.level.as_ref().filter(|l| l.rules != Rules::default()).map(|l| l.rules.summary());
        let top = if level.is_some() { 2 } else { 0 };
        let fields = cells(SEARCH_ROWS);
        // The page: the fields, the stats and the search as text. The buttons stay put below it.
        let (stats_at, sql_at) = (top + fields + 2, top + fields + stat_rows + 3);
        let rows = sql_at + 3;
        let inner = self.modal(f, " Advanced search ".into(), 88, rows + 3);
        let area = Rect { height: inner.height.saturating_sub(1), ..inner };
        // The page follows the cursor when it moves, and the wheel otherwise.
        let at = self.form.cursor;
        if self.form.shown != Some(at) {
            let row = match at.checked_sub(SEARCH_ROWS) {
                Some(stat) => stats_at + cells(stat / STAT_COLUMNS),
                None => top + cells(at),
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
        for ((row, &field), y) in FIELDS.iter().enumerate().zip(top..) {
            if let Some(at) = page.row(y) {
                self.draw_search_field(f, at, row, field);
            }
        }
        if let Some(at) = page.row(stats_at - 1) {
            f.render_widget(Paragraph::new(" Has stat").style(dim()), at);
        }
        self.draw_stat_grid(f, page, stats_at);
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
        if hidden > 0 {
            let more = Rect::new(inner.x + 1, inner.bottom(), 17, 1).intersection(f.area());
            f.render_widget(Paragraph::new(" scroll for more "), more);
        }
        let copy = if self.copied.is_some() { "Copied" } else { "Copy" };
        self.buttons(
            f,
            button_row(inner),
            &[
                Button::new(copy, "^Y", Action::CopySearch),
                Button::new("Reset", "^X", Action::SearchReset),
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
        let mut spans = vec![Span::raw(format!(" {label:<30}  "))];
        if choices.is_empty() {
            spans.push(Span::raw("<  "));
            spans.push(Span::styled(format!("{value:<12}"), if set { changed() } else { Style::new() }));
            spans.push(Span::raw("  >"));
            self.hits.add(Rect::new(area.x + VALUE_AT - 1, area.y, 4, 1), Action::SearchAdjust(row, false));
            self.hits.add(Rect::new(area.x + VALUE_AT + 17, area.y, 4, 1), Action::SearchAdjust(row, true));
        }
        let mut x = area.x + VALUE_AT;
        let mut first_radio = true;
        for (n, Choice { label, mark }) in choices.into_iter().enumerate() {
            // A radio group's first choice is its default; anything else stands out.
            let default = matches!(mark, Mark::Radio(_)) && first_radio;
            if matches!(mark, Mark::Radio(_)) {
                first_radio = false;
            }
            // A tick box says must with a tick, must not with a cross.
            let (shown, style) = match mark {
                Mark::Radio(true) if default => ("(o)", Style::new()),
                Mark::Radio(true) => ("(o)", changed()),
                Mark::Radio(false) => ("( )", Style::new()),
                Mark::Tick(Some(true)) => ("[\u{2713}]", changed()),
                Mark::Tick(Some(false)) => {
                    ("[\u{2717}]", Style::new().fg(Color::Red).add_modifier(Modifier::BOLD))
                }
                Mark::Tick(None) => ("[ ]", Style::new()),
            };
            let text = format!("{shown} {label}");
            let w = cells(text.chars().count());
            spans.push(Span::styled(text, style));
            spans.push(Span::raw("  "));
            self.hits.add(Rect::new(x, area.y, w, 1).intersection(area), Action::SearchPick(row, n));
            x += w + 2;
        }
        f.render_widget(Paragraph::new(Line::from(spans)).style(cursor_style(row == self.form.cursor)), area);
    }

    /// The tick boxes of the stats a word can be required to have, from row `top` of the page.
    fn draw_stat_grid(&mut self, f: &mut Frame, page: Window, top: u16) {
        let width = page.area.width / cells(STAT_COLUMNS);
        for (i, name) in self.store.stat_columns.iter().enumerate() {
            let Some(row) = page.row(top + cells(i / STAT_COLUMNS)) else {
                continue;
            };
            let cell = Rect { x: row.x + cells(i % STAT_COLUMNS) * width, width, ..row };
            let on = self.search.stats.contains(name);
            let text = format!(" [{}] {}", tick(on), stat_name(name));
            let style = if on { changed() } else { Style::new() };
            let style = style.patch(cursor_style(SEARCH_ROWS + i == self.form.cursor));
            f.render_widget(Paragraph::new(text).style(style), cell);
            self.hits.add(cell, Action::StatToggle(i));
        }
    }

    pub(super) fn draw_options(&mut self, f: &mut Frame) {
        let inner = self.modal(f, " Options ".into(), 44, 5);
        let row = Rect::new(inner.x + 1, inner.y, inner.width.saturating_sub(1), 1).intersection(inner);
        let text = format!("[{}] Budget column", tick(self.show_budget));
        let style = cursor_style(true);
        f.render_widget(
            Paragraph::new(text).style(if self.show_budget { style.fg(ORANGE) } else { style }),
            row,
        );
        self.hits.add(row, Action::ToggleBudget);
        self.buttons(f, button_row(inner), &[CLOSE]);
    }

    pub(super) fn draw_view(&mut self, f: &mut Frame) {
        let inner = self.modal(f, " Sort ".into(), 56, cells(VIEW_ROWS) + 7);
        let line = |y: u16| Rect::new(inner.x + 1, y, inner.width.saturating_sub(1), 1).intersection(inner);
        f.render_widget(Paragraph::new("Sort by").style(dim()), line(inner.y));
        // The orders, a gap, then the bonus-only tick box.
        let mut rows: Vec<(u16, String)> = (inner.y + 1..)
            .zip(SORTS)
            .map(|(y, s)| (y, format!("({}) {}", if self.sort == s { "o" } else { " " }, s.label())))
            .collect();
        let after = inner.y + 2 + cells(SORTS.len());
        rows.push((after, format!("[{}] Only words with a bonus", tick(self.built.only))));
        for (row, (y, text)) in rows.into_iter().enumerate() {
            f.render_widget(Paragraph::new(text).style(cursor_style(row == self.sort_cursor)), line(y));
            self.hits.add(line(y), Self::view_action(row));
        }
        self.buttons(f, button_row(inner), &[CLOSE]);
    }

    pub(super) fn draw_used(&mut self, f: &mut Frame) {
        // The loadout's modal is the same list and box over its own words.
        let loadout = self.on_loadout();
        let (words, modal) = if loadout {
            (self.built.loadout.clone(), &self.loadout_modal)
        } else {
            (self.built.used.clone(), &self.used_modal)
        };
        let (cursor, field) = (modal.cursor, modal.input.clone());
        let count = words.len();
        // The loadout always shows its five slots; the used words grow with the list.
        let slots = if loadout { LOADOUT_MAX } else { count };
        let h = cells(slots).saturating_add(9).clamp(11, f.area().height.saturating_sub(4).max(11));
        let title = if loadout {
            format!(" Loadout ({count}/{LOADOUT_MAX}) ")
        } else {
            format!(" Used words ({count}) ")
        };
        let inner = self.modal(f, title, 90, h);
        self.scrolls.add(inner, Pane::UsedModal);
        // Any word can be added by name; the loadout takes only buildings, and says why not.
        let typed = field.as_str();
        let input = Rect::new(inner.x, inner.y, inner.width.min(40), 3).intersection(inner);
        let problem = match (typed.is_empty(), loadout) {
            (true, _) => None,
            (false, true) => self.loadout_problem(typed),
            (false, false) => self.db.get(typed).is_none().then_some("not a word"),
        };
        let style = if problem.is_none() { Style::new() } else { Style::new().fg(Color::Red) };
        let mut block = Block::bordered().title("Add word").border_style(typing());
        // The game only brings unlocked buildings; here it is a warning, not a bar.
        let locked = loadout
            && problem.is_none()
            && !typed.is_empty()
            && !self.db.save.is_empty()
            && !self.db.save.marks(&typed.to_lowercase()).unlocked;
        if let Some(problem) = problem {
            block = block.title_bottom(Line::styled(problem, Style::new().fg(Color::Red)));
        } else if locked {
            block = block.title_bottom(Line::styled("not unlocked", Style::new().fg(Color::Yellow)));
        }
        Self::text_box(f, input, block, &field, style, !self.confirm_quit);
        let inner = Rect { y: inner.y + 3, height: inner.height.saturating_sub(3), ..inner };
        let list = Rect {
            x: inner.x + 1,
            width: inner.width.saturating_sub(2),
            height: inner.height.saturating_sub(2),
            ..inner
        };
        let page = WordTable::page(list);
        let table = WordTable {
            ids: &words,
            offset: cursor.saturating_sub(page.saturating_sub(1)),
            selected: Some(cursor),
            partners: None,
            budget: self.show_budget,
            need: None,
            built_fits: None,
            level: self.level.as_ref().filter(|_| loadout),
        };
        for (n, row) in table.render(&self.db, f, list) {
            self.hits.add(row, Action::UsedRow(n));
        }
        // The loadout's free slots.
        for y in (list.y + 1..list.bottom()).skip(count).take(slots.saturating_sub(count)) {
            f.render_widget(Paragraph::new("\u{2014}").style(dim()), Rect::new(list.x, y, list.width, 1));
        }
        self.buttons(
            f,
            button_row(inner),
            &[
                Button::new("Add", "Enter", Action::UsedAdd),
                Button::new("Remove selected", "Del", Action::UsedRemove),
                Button::new("Clear all", "^X", Action::UsedClear),
                CLOSE,
            ],
        );
    }

    pub(super) fn draw_bonuses(&mut self, f: &mut Frame) {
        let area = f.area();
        let title = self.bonus_title(self.partners.as_ref().map(|p| p.unit));
        let inner = self.modal(f, title, area.width.saturating_sub(8), area.height.saturating_sub(4));
        let [counts, list, buttons] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(1), Constraint::Length(1)]).areas(inner);
        self.scrolls.add(list, Pane::BonusModal);
        self.bonus_modal.page = WordTable::page(list);
        if let Some(d) = self.partners.as_ref().and_then(|p| p.data.as_ref()) {
            f.render_widget(Paragraph::new(d.counts()).style(dim()), counts);
            let cursor = self.bonus_modal.cursor.min(d.order.len().saturating_sub(1));
            let offset = scrolled(self.bonus_modal.offset, cursor, self.bonus_modal.page);
            let table = WordTable {
                ids: &d.order,
                offset,
                selected: Some(cursor),
                partners: Some(d),
                budget: self.show_budget,
                need: self.rack(),
                built_fits: None,
                level: None,
            };
            let shown = table.render(&self.db, f, list);
            (self.bonus_modal.cursor, self.bonus_modal.offset) = (cursor, offset);
            for (n, row) in shown {
                self.hits.add(row, Action::BonusRow(n));
            }
        } else {
            let message = self.partners.as_ref().and_then(|p| p.error.as_deref()).unwrap_or("Indexing...");
            f.render_widget(Paragraph::new(format!(" {message}")).style(dim()), list);
        }
        self.buttons(f, Rect::new(buttons.x + 1, buttons.y, buttons.width.saturating_sub(1), 1), &[CLOSE]);
    }

    pub(super) fn draw_help(&mut self, f: &mut Frame) {
        let bold = Style::new().add_modifier(Modifier::BOLD);
        let lines = vec![
            Line::styled("Boxes", bold),
            Line::from("Rack                empty searches every word"),
            Line::from("Off by              letters a word may need beyond the rack, shown in yellow"),
            Line::from("Pattern             * any letters, ? one letter"),
            Line::from("Build word adds the selected word to Used and takes its letters off the rack."),
            Line::from("Shift+Up/Down       scroll Details"),
            Line::from(
                "Loadout             up to 5 buildings brought into each level; starts as the game's last",
            ),
            Line::default(),
            Line::styled("Your save", bold),
            Line::from(
                "\u{2665} favorite   \u{25cf} unlocked   \u{00b7} known   \u{2b51} mastered   \u{2b52} partially mastered",
            ),
            Line::default(),
            Line::styled("Semantic Bonuses status", bold),
            Line::from("built      already built"),
            Line::from("playable   the rack spells it and the level allows it"),
            Line::from("unplayable the level allows it, the rack can't spell it; nearest misses first"),
            Line::from("restricted the level's rules forbid it"),
            Line::default(),
            Line::styled("Numbers", bold),
            Line::from(
                "Orange is better than the standard building, red is worse. Values are before talents.",
            ),
            Line::default(),
            Line::styled("Condition box", bold),
            Line::from("Any SQL condition over the word table. Examples:"),
            Line::from("  doubled >= 2                      two different letters each used twice"),
            Line::from("  len >= 6 and consonants <= 2      long words with few consonants"),
            Line::from("  vowels = 0                        no A, E, I, O or U"),
            Line::from("  pierce > 5 or splash is not null  by effect"),
            Line::styled("Spelling columns", dim()),
            Line::from(SPELLING_COLUMNS),
            Line::styled("Stat columns (empty when a word lacks the stat)", dim()),
            Line::from(self.store.stat_column_list()),
            Line::from(RELATIVE_STATS_NOTE),
        ];
        let area = f.area();
        let inner = self.modal(f, " Help ".into(), 110, area.height.saturating_sub(2));
        // A click anywhere closes it, like any key but the arrows.
        self.hits.add(area, Action::Close);
        self.scrolls.add(inner, Pane::HelpModal);
        let page = Rect { height: inner.height.saturating_sub(1), ..inner };
        let width = usize::from(page.width.max(1));
        let lines = wrap_around(lines, width, 0, width);
        // Scrolling stops at the end of the text.
        let hidden = lines.len().saturating_sub(usize::from(page.height));
        self.help_offset = self.help_offset.min(hidden);
        f.render_widget(Paragraph::new(lines).scroll((cells(self.help_offset), 0)), page);
        if hidden > 0 {
            let more = Rect::new(inner.x + 1, inner.bottom(), 17, 1).intersection(area);
            f.render_widget(Paragraph::new(" scroll for more "), more);
        }
        self.buttons(f, button_row(inner), &[CLOSE]);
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

/// The level's preview at its full height, to be shown a window at a time.
fn level_preview(level: &Level, unlocks: Option<&Unit>, width: u16) -> Buffer {
    let summary = level_summary(level, width);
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
    let card = if unlocks.is_some() { CARD_ROWS } else { 0 };
    let below = definition.as_ref().map_or(0, |lines| 1 + cells(lines.len()));
    let area = Rect::new(0, 0, width, top + card + below);
    let mut buffer = Buffer::empty(area);
    Paragraph::new(summary).render(Rect { height: top, ..area }, &mut buffer);
    if let Some(unit) = unlocks {
        draw_unlocked_building(&mut buffer, Rect::new(0, top, width.min(72), card), unit);
    }
    if let Some(lines) = definition {
        let rest = Rect::new(0, top + card + 1, width, cells(lines.len()));
        Paragraph::new(lines).render(rest, &mut buffer);
    }
    buffer
}

/// The level's name in block letters, its difficulty line and its modifiers.
fn level_summary(level: &Level, width: u16) -> Vec<Line<'static>> {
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
        lines.push(Line::styled("none", dim()));
    }
    lines.push(Line::default());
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
