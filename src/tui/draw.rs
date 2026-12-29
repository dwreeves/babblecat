//! The main screen. Every clickable region is recorded in `hits` as it is drawn.

use super::field::TextField;
use super::glyph::{glyph_lines, glyph_small};
use super::layout::{cells, centered, scrolled, wrap_around};
use super::table::WordTable;
use super::theme::{
    self, ORANGE, accent, changed, dim, goal_line, kind_color, marks_line, pct, styled, typing,
};
use super::{Action, App, Focus, Pane, Popup};
use crate::data::UnitId;
use crate::data::{LOADOUT_MAX, LetterCounts};
use crate::filter::Search;
use crate::level::Level;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};

/// A button: its label, the key that does the same, and what it does.
#[derive(Clone, Copy)]
pub(super) struct Button<'a> {
    label: &'a str,
    /// Shown after the label; empty if there is no key.
    key: &'a str,
    action: Action,
    /// Dim, and deaf to clicks, when false.
    on: bool,
}

impl<'a> Button<'a> {
    pub(super) const fn new(label: &'a str, key: &'a str, action: Action) -> Button<'a> {
        Button { label, key, action, on: true }
    }

    /// The same button, dim and deaf to clicks unless `on`.
    pub(super) const fn enabled(self, on: bool) -> Button<'a> {
        Button { on, ..self }
    }
}

/// The letter of a building, drawn in the corner of the Details pane.
struct Icon {
    rows: Vec<Line<'static>>,
    width: u16,
}

impl App {
    /// Draws a row of buttons, wrapping onto the following lines of `area`.
    pub(super) fn buttons(&mut self, f: &mut Frame, area: Rect, buttons: &[Button]) {
        // Fixed colors, so the buttons read the same on a light or dark terminal.
        let face = Style::new().fg(Color::Rgb(15, 23, 42)).bg(Color::Rgb(203, 213, 225));
        let (mut x, mut y) = (area.x, area.y);
        // A button that can't be used keeps its place, faded.
        let off = Style::new().fg(Color::Rgb(100, 116, 139)).bg(Color::Rgb(51, 65, 85));
        for &Button { label, key, action, on } in buttons {
            let face = if on { face } else { off };
            let mut spans = vec![Span::styled(format!(" {label} "), face)];
            if !key.is_empty() {
                let key_face = if on { face.fg(Color::Rgb(71, 85, 105)) } else { face };
                spans.push(Span::styled(format!("{key} "), key_face));
            }
            let line = Line::from(spans);
            let w = cells(line.width());
            if x + w > area.right() && x > area.x {
                x = area.x;
                y += 1;
            }
            if y >= area.bottom() {
                break;
            }
            let rect = Rect::new(x, y, w.min(area.right().saturating_sub(x)), 1);
            f.render_widget(Paragraph::new(line), rect);
            if on {
                self.hits.add(rect, action);
            }
            x += w + 1;
        }
    }

    /// Opens a modal frame and returns the area inside it. Clicks outside close it.
    pub(super) fn modal(&mut self, f: &mut Frame, title: String, w: u16, h: u16) -> Rect {
        let rect = centered(f.area(), w, h);
        self.hits.clear();
        self.scrolls.clear();
        self.hits.add(f.area(), Action::Close);
        self.hits.add(rect, Action::Nothing);
        let block = Block::bordered().title(title).border_style(typing());
        let inner = block.inner(rect);
        f.render_widget(Clear, rect);
        f.render_widget(block, rect);
        inner
    }

    pub(super) fn draw(&mut self, f: &mut Frame) {
        self.hits.clear();
        self.scrolls.clear();
        let [inputs, level, status, loadout, used, body, footer] = Layout::vertical([
            Constraint::Length(3),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(5),
            Constraint::Length(2),
        ])
        .areas(f.area());

        self.draw_inputs(f, inputs);
        self.draw_level_line(f, level);
        self.draw_status(f, status);
        let spans = self.loadout_spans(self.level.as_ref());
        f.render_widget(Paragraph::new(Line::from(spans)), loadout);
        self.hits.add(loadout, Action::Open(Popup::Loadout));
        self.draw_used_line(f, used);
        let [list, right] =
            Layout::horizontal([Constraint::Percentage(52), Constraint::Percentage(48)]).areas(body);
        let [detail, bonuses] =
            Layout::vertical([Constraint::Percentage(50), Constraint::Percentage(50)]).areas(right);
        if self.split.on {
            // No partner box in rack mode: the splits' words fill the side.
            self.draw_splits(f, list);
            self.draw_split_detail(f, right);
        } else {
            self.draw_list(f, list);
            self.draw_detail(f, detail);
            self.draw_bonus_box(f, bonuses);
        }
        let (build, mode) =
            if self.split.on { ("Build all", "Word mode") } else { ("Build word", "Rack mode") };
        let buttons = [
            Button::new(build, "Enter", Action::Build),
            Button::new("Undo", "^Z", Action::Undo),
            Button::new(mode, "^S", Action::ToggleSplit),
            Button::new("Level", "^L", Action::Open(Popup::Level)),
            Button::new("Advanced search", "^R", Action::Open(Popup::Search)),
            Button::new("Sort", "^K", Action::Open(Popup::View)),
            Button::new("Loadout", "^D", Action::Open(Popup::Loadout)),
            Button::new("Used words", "^T", Action::Open(Popup::Used)),
            Button::new("Options", "^O", Action::Open(Popup::Options)),
            Button::new("Help", "^G", Action::Open(Popup::Help)),
            Button::new("Quit", "^Q", Action::Quit),
        ];
        self.buttons(f, footer, &buttons);
        match self.popup {
            None => {}
            Some(Popup::Level) => self.draw_level(f),
            Some(Popup::Search) => self.draw_search(f),
            Some(Popup::View) => self.draw_view(f),
            Some(Popup::Options) => self.draw_options(f),
            Some(Popup::Used | Popup::Loadout) => self.draw_used(f),
            Some(Popup::Word) => self.draw_word_modal(f),
            Some(Popup::Help) => self.draw_help(f),
        }
        if self.confirm_quit {
            self.draw_confirm_quit(f);
        }
    }

    /// Draws a text box and returns its area. The focused one shows the cursor.
    pub(super) fn text_box(
        f: &mut Frame,
        area: Rect,
        block: Block,
        field: &TextField,
        style: Style,
        on: bool,
    ) {
        Self::text_box_marking(f, area, block, field, style, on, None);
    }

    /// A text box whose letters are orange where `used` would take them:
    /// as many of each letter as it counts, from the left.
    fn text_box_marking(
        f: &mut Frame,
        area: Rect,
        block: Block,
        field: &TextField,
        style: Style,
        on: bool,
        used: Option<&LetterCounts>,
    ) {
        // One cell is kept free for the cursor after the last character.
        let (shown, column) = field.view(usize::from(area.width.saturating_sub(3)));
        let mut taken = [0u8; 256];
        let letters = shown.bytes().map(|letter| {
            let n = taken.get_mut(usize::from(letter.to_ascii_lowercase()));
            let marked = n.is_some_and(|n| {
                *n = n.saturating_add(1);
                used.is_some_and(|used| *n <= used.get(letter))
            });
            let style = if marked { Style::new().fg(ORANGE) } else { Style::new() };
            Span::styled(char::from(letter).to_string(), style)
        });
        let shown = Line::from(letters.collect::<Vec<_>>());
        f.render_widget(Paragraph::new(shown).style(style).block(block), area);
        if on {
            f.set_cursor_position((area.x + 1 + cells(column), area.y + 1));
        }
    }

    fn draw_inputs(&mut self, f: &mut Frame, area: Rect) {
        let fields = [
            (Focus::Letters, "Rack", &self.inputs.letters, Constraint::Percentage(24)),
            (Focus::Missing, "Off by", &self.inputs.missing, Constraint::Length(11)),
            (Focus::Glob, "Pattern", &self.inputs.glob, Constraint::Percentage(16)),
            (Focus::Condition, "Condition", &self.inputs.condition, Constraint::Min(10)),
        ];
        // A split spends the rack: no word of it can be short of a letter.
        let fields: Vec<_> =
            fields.into_iter().filter(|field| !(self.split.on && field.0 == Focus::Missing)).collect();
        let areas = Layout::horizontal(fields.iter().map(|field| field.3)).split(area);
        let red = Style::new().fg(Color::Red);
        let used = self.selected_letters();
        // A condition that fails says why on its own box; the list keeps the last good search.
        let failed = self.list.error.as_deref().filter(|_| !self.inputs.condition.is_empty());
        for ((focus, title, field, _), &area) in fields.into_iter().zip(areas.iter()) {
            let on = self.inputs.focus == focus && self.popup.is_none() && !self.confirm_quit;
            let mut block = Block::bordered().title(title).border_style(if on { typing() } else { dim() });
            if let Some(error) = failed.filter(|_| focus == Focus::Condition) {
                block = block.border_style(red).title_bottom(Line::styled(format!(" {error} "), red));
            }
            let used = used.as_ref().filter(|_| focus == Focus::Letters);
            Self::text_box_marking(f, area, block, field, Style::new(), on, used);
            self.hits.add(area, Action::Focus(focus));
        }
    }

    fn draw_level_line(&mut self, f: &mut Frame, area: Rect) {
        self.hits.add(area, Action::Open(Popup::Level));
        let mut spans = vec![Span::styled(" Level: ", dim())];
        match &self.level {
            None => spans.push(Span::raw("none")),
            Some(l) => {
                spans.push(Span::styled(l.word.clone(), changed()));
                spans.push(Span::raw(format!(" ({})", l.difficulty)));
            }
        }
        f.render_widget(Paragraph::new(Line::from(spans)), area);
    }

    fn draw_status(&mut self, f: &mut Frame, area: Rect) {
        let mut spans = Vec::new();
        spans.extend([
            Span::styled(" Kind: ", dim()),
            Span::raw(if self.search.kind_names().is_empty() {
                "all".to_string()
            } else {
                self.search.kind_names().join(", ")
            }),
            Span::styled("   Sort: ", dim()),
            Span::raw(if self.split.on { self.split.sort.label() } else { self.sort.label() }),
            Span::styled("   Search: ", dim()),
            match self.search_summary() {
                None => Span::raw("none"),
                Some(summary) => Span::styled(summary, changed()),
            },
            Span::styled("   Matches: ", dim()),
            Span::raw(if self.list.total > self.list_len() {
                format!("{} (top {} listed)", self.list.total, self.list_len())
            } else {
                self.list.total.to_string()
            }),
        ]);
        // Kind, Sort and Search each open their modal.
        let mut x = area.x;
        for (pair, popup) in spans.chunks(2).zip([Popup::Search, Popup::View, Popup::Search]) {
            let w = cells(pair.iter().map(Span::width).sum());
            self.hits.add(Rect::new(x, area.y, w, 1).intersection(area), Action::Open(popup));
            x += w;
        }
        if self.split.on && self.split.cut {
            spans.push(Span::styled("   Search cut short", accent()));
        }
        if self.built.only && !self.split.on {
            spans.push(Span::styled("   Bonus only", accent()));
        }
        if self.store.known_only {
            spans.push(Span::styled("   Known only", accent()));
        }
        if let Some(e) = self.list.error.as_ref().filter(|_| self.inputs.condition.is_empty()) {
            spans.push(Span::styled(format!("   Search failed: {e}"), Style::new().fg(Color::Red)));
        }
        if let Some(e) = &self.index.error {
            spans.push(Span::styled(
                format!("   Semantic bonuses unavailable: {e}"),
                Style::new().fg(Color::Red),
            ));
        } else if let Some(done) = self.index.building() {
            spans.push(Span::styled(format!("   Building semantic index {done}%"), dim()));
        }
        f.render_widget(Paragraph::new(Line::from(spans)), area);
    }

    /// The advanced search in a few words; `None` when nothing is set.
    fn search_summary(&self) -> Option<String> {
        let mut parts = if self.split.on { self.split.search.parts() } else { Vec::new() };
        if self.search != Search::default() {
            parts.push(self.search.summary());
        }
        (!parts.is_empty()).then(|| parts.join(", "))
    }

    /// The loadout in a line; struck out, the buildings `level` won't let start.
    pub(super) fn loadout_spans(&self, level: Option<&Level>) -> Vec<Span<'static>> {
        let count = self.built.loadout.len();
        let mut spans = vec![Span::styled(format!(" Loadout ({count}/{LOADOUT_MAX}): "), dim())];
        for &id in &self.built.loadout {
            let u = self.unit(id);
            let barred = level.is_some_and(|level| !level.starters.allow(&u.word));
            let style = if barred { theme::barred() } else { Style::new() };
            spans.push(Span::styled(u.word.to_uppercase(), style.fg(kind_color(u.kind()))));
            spans.push(Span::raw("  "));
        }
        spans
    }

    fn draw_used_line(&mut self, f: &mut Frame, area: Rect) {
        let mut spans = vec![Span::styled(format!(" Used ({}): ", self.built.used.len()), dim())];
        for &id in &self.built.used {
            let u = self.unit(id);
            spans.push(Span::styled(u.word.to_uppercase(), Style::new().fg(kind_color(u.kind()))));
            spans.push(Span::raw("  "));
        }
        f.render_widget(Paragraph::new(Line::from(spans)), area);
        self.hits.add(area, Action::Open(Popup::Used));
    }

    fn draw_list(&mut self, f: &mut Frame, area: Rect) {
        self.scrolls.add(area, Pane::List);
        let block = Block::bordered().title(" Words ");
        let inner = block.inner(area);
        f.render_widget(block, area);
        self.list.page = WordTable::page(inner);
        self.list.offset = scrolled(self.list.offset, self.list.selected, self.list.page);
        let table = WordTable {
            ids: &self.list.ids,
            offset: self.list.offset,
            selected: Some(self.list.selected),
            partners: None,
            budget: self.show_budget,
            need: self.rack().filter(|_| self.allowance() > 0),
            built_fits: (!self.built.best.is_empty()).then_some(&self.built.fits),
            level: None,
        };
        let shown = table.render(&self.db, f, inner);
        for (n, row) in shown {
            self.hits.add(row, Action::SelectRow(n));
        }
    }

    fn draw_detail(&mut self, f: &mut Frame, area: Rect) {
        self.scrolls.add(area, Pane::Detail);
        let block = Block::bordered().title(" Details ");
        let Some(id) = self.selected_id() else {
            f.render_widget(Paragraph::new("No words match.").block(block), area);
            return;
        };
        if self.detail.unit != Some(id) {
            self.detail.unit = Some(id);
            self.detail.offset = 0;
        }
        let inner = block.inner(area);
        let (offset, more) = self.draw_word(f, inner, id, self.detail.offset);
        self.detail.offset = offset;
        f.render_widget(if more { block.title_bottom(" scroll for more ") } else { block }, area);
        // The word itself opens its modal.
        if offset == 0 {
            let width = cells(self.unit(id).word.len());
            self.hits.add(Rect::new(inner.x, inner.y, width, 1).intersection(inner), Action::Word(id));
        }
    }

    /// Everything Details says of a word.
    pub(super) fn word_lines(&mut self, id: UnitId) -> Vec<Line<'static>> {
        // The goals that master the word, worked out the first time it is shown.
        let goals = {
            let (db, sem, mastery) = (&self.db, self.index.sem.as_deref(), &self.mastery);
            self.goals.entry(id).or_insert_with(|| mastery.goals(db, sem, &db[id].word)).clone()
        };
        let u = &self.db[id];
        let label = |text: &str| Span::styled(text.to_string(), dim());
        let mut lines = vec![Line::from(vec![
            Span::styled(u.word.to_uppercase(), Style::new().fg(ORANGE).add_modifier(Modifier::BOLD)),
            label(&format!(" ({})", u.kind().label())),
        ])];
        lines.extend(u.card().iter().map(|l| styled(l, true)));
        lines.extend(marks_line(self.db.save.marks(&u.word)));
        if self.db.cursed.contains(&u.word) {
            lines.push(Line::styled("CURSED", Style::new().fg(Color::Red)));
        }
        if !u.definition.is_empty() {
            lines.push(Line::default());
            lines.push(Line::from(vec![
                Span::styled(format!("{}. ", u.pos), dim()),
                Span::raw(u.definition.clone()),
            ]));
        }
        if let Some(goals) = goals {
            let done = self.db.save.marks(&u.word).mastery;
            let ticks =
                goals.iter().enumerate().filter_map(|(bit, goal)| goal_line(goal, done & (1 << bit) != 0));
            let ticks: Vec<Line> = ticks.collect();
            if !ticks.is_empty() {
                lines.push(Line::default());
                lines.push(Line::from(label("MASTERY:")));
                lines.extend(ticks);
            }
        }
        // What mastery changes: the rows that differ without it, or would with it.
        if let Some((other, with)) = self.db.other(id) {
            let (now, then) = (u.card(), other.card());
            let changed: Vec<Line> = now
                .iter()
                .zip(&then)
                .filter(|(now, then)| now != then)
                .map(|(_, l)| styled(l, true))
                .collect();
            if !changed.is_empty() {
                lines.push(Line::default());
                lines.push(Line::from(label(if with { "WITH MASTERY:" } else { "WITHOUT MASTERY:" })));
                lines.extend(changed);
            }
        }
        if let Some(fits) = self.built.fits.get(&id) {
            let mut spans = vec![label("SEMANTIC BONUSES: ")];
            for (n, fit) in fits.iter().enumerate() {
                if n > 0 {
                    spans.push(Span::raw(", "));
                }
                let text = format!("{} ({})", self.unit(fit.partner).word.to_uppercase(), pct(fit.fraction));
                spans.push(Span::styled(text, accent()));
            }
            lines.push(Line::default());
            lines.push(Line::from(spans));
        }
        lines
    }

    /// Draws a word's details in `inner` from row `offset` of them. Returns
    /// the offset, held to the end of the text, and whether there is more
    /// text than fits.
    pub(super) fn draw_word(
        &mut self,
        f: &mut Frame,
        inner: Rect,
        id: UnitId,
        offset: usize,
    ) -> (usize, bool) {
        let lines = self.word_lines(id);
        let u = &self.db[id];
        // A building's letter sits in the top-right corner, smaller when the
        // box is narrow and gone when it is narrower still; the text wraps around it.
        let icon = if !u.kind().is_building() {
            None
        } else if inner.width >= 50 && inner.height >= 8 {
            Some(Icon { rows: glyph_lines(u), width: 18 })
        } else if inner.width >= 34 && inner.height >= 4 {
            Some(Icon { rows: glyph_small(u), width: 8 })
        } else {
            None
        };
        let (full, height) = (usize::from(inner.width.max(1)), usize::from(inner.height));
        let (taken, icon_rows) = icon.as_ref().map_or((0, 0), |i| (usize::from(i.width) + 1, i.rows.len()));
        let lines = wrap_around(lines, full.saturating_sub(taken), icon_rows, full);
        // Scrolling stops at the end of the wrapped text.
        let skip = offset.min(lines.len().saturating_sub(height));
        let more = lines.len() > height;
        f.render_widget(Paragraph::new(lines).scroll((cells(skip), 0)), inner);
        // The letter scrolls away with the text beside it.
        if let Some(icon) = icon {
            let rows: Vec<Line> = icon.rows.into_iter().skip(skip).collect();
            let at = Rect::new(inner.right() - icon.width, inner.y, icon.width, cells(rows.len()));
            f.render_widget(Paragraph::new(rows), at.intersection(inner));
        }
        (skip, more)
    }

    fn draw_bonus_box(&mut self, f: &mut Frame, area: Rect) {
        if self.split.side {
            return self.draw_word_splits(f, area);
        }
        self.scrolls.add(area, Pane::BonusBox);
        let selected = self.selected_id();
        let block = Block::bordered().title(self.side_title(area));
        let inner = block.inner(area);
        let current = self.partners.as_ref().filter(|p| Some(p.unit) == selected);
        let Some(d) = current.and_then(|p| p.data.as_ref()) else {
            let msg = match current {
                _ if self.index.sem.is_none() => "Unavailable",
                Some(p) => p.error.as_deref().unwrap_or("Indexing..."),
                None => "",
            };
            f.render_widget(Paragraph::new(msg).style(dim()).block(block), area);
            return;
        };
        f.render_widget(block.title_bottom(d.counts()), area);
        let offset = self.bonus_box_offset.min(d.order.len().saturating_sub(WordTable::page(inner)));
        let table = WordTable {
            ids: &d.order,
            offset,
            selected: None,
            partners: Some(d),
            budget: self.show_budget,
            need: self.rack(),
            built_fits: None,
            level: None,
        };
        let shown = table.render(&self.db, f, inner);
        // A partner opens its own modal.
        let words: Vec<(UnitId, Rect)> =
            shown.into_iter().filter_map(|(n, row)| Some((*d.order.get(n)?, row))).collect();
        self.bonus_box_offset = offset;
        for (id, row) in words {
            self.hits.add(row, Action::Word(id));
        }
    }
}
