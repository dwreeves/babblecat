//! The main screen. Every clickable region is recorded in `hits` as it is drawn.

use super::field::TextField;
use super::glyph::{glyph_lines, glyph_small};
use super::layout::{Linked, cells, centered, scrolled};
use super::table::WordTable;
use super::theme::{
    self, ORANGE, accent, changed, dim, goal_line, kind_color, marks_line, pane, pct, styled, typing,
};
use super::{Action, App, Focus, Pane, Popup, Typed};
use crate::data::{Counterpart, LOADOUT_MAX, LetterCounts, UnitId, capitalized};
use crate::level::Level;
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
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

/// Under this many columns the panes are stacked.
pub(super) const NARROW: u16 = 70;

/// The space between two keys of the line of them.
const KEY_GAP: u16 = 3;

/// A key's width in the line of keys: the key, a space, what it does.
fn key_width(key: &Button) -> u16 {
    cells(key.key.chars().count() + 1 + key.label.chars().count())
}

/// The keys as `keys` draws them across `width`: line by line, and each line's width.
fn key_rows<'a, 'b>(keys: &'a [Button<'b>], width: u16) -> Vec<(u16, Vec<&'a Button<'b>>)> {
    let mut rows: Vec<(u16, Vec<&Button>)> = vec![(0, Vec::new())];
    for key in keys {
        let w = key_width(key);
        match rows.last_mut() {
            Some((taken, row)) if row.is_empty() || *taken + KEY_GAP + w <= width => {
                *taken += if row.is_empty() { w } else { KEY_GAP + w };
                row.push(key);
            }
            _ => rows.push((w, vec![key])),
        }
    }
    rows
}

impl App {
    /// Draws a row of buttons, wrapping onto the following lines of `area`.
    pub(super) fn buttons(&mut self, f: &mut Frame, area: Rect, buttons: &[Button]) {
        let face = theme::button();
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

    /// Draws the line of keys under the browser, centered: each key, then what
    /// it does, dimmer. A click does it too.
    fn keys(&mut self, f: &mut Frame, area: Rect, keys: &[Button]) {
        let bold = Style::new().add_modifier(Modifier::BOLD);
        for ((taken, row), y) in key_rows(keys, area.width).into_iter().zip(area.y..area.bottom()) {
            let mut x = area.x + area.width.saturating_sub(taken) / 2;
            for key in row {
                let line = Line::from(vec![
                    Span::styled(key.key, bold),
                    Span::raw(" "),
                    Span::styled(key.label, dim()),
                ]);
                let at = Rect::new(x, y, key_width(key), 1).intersection(area);
                f.render_widget(Paragraph::new(line), at);
                self.hits.add(at, key.action);
                x += key_width(key) + KEY_GAP;
            }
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
        // The keys most used; Help has the rest.
        // The same width either way, so the line of keys never shifts.
        let mode = if self.split.on { "Word mode" } else { "Rack mode" };
        let mut keys = vec![
            Button::new("Build", "Enter", Action::Build),
            Button::new(mode, "^S", Action::ToggleSplit),
            Button::new("Level", "^L", Action::Open(Popup::Level)),
            Button::new("Search", "^R", Action::Open(Popup::Search)),
            Button::new("Loadout", "^D", Action::Open(Popup::Loadout)),
            Button::new("Options", "^O", Action::Open(Popup::Options)),
            Button::new("Help", "^G", Action::Open(Popup::Help)),
        ];
        // A page has nothing to quit to.
        if cfg!(feature = "native") {
            keys.push(Button::new("Quit", "^Q", Action::Quit));
        }
        // Too narrow for two panes side by side: a phone held upright, say.
        let narrow = f.area().width < NARROW;
        // The rack has a row of tiles to itself, however narrow the screen.
        let [inputs, level, status, used, body, footer] = Layout::vertical([
            Constraint::Length(if self.rack_look.tile().is_none() { 3 } else { 6 }),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(5),
            Constraint::Length(cells(key_rows(&keys, f.area().width).len())),
        ])
        .areas(f.area());

        self.draw_inputs(f, inputs);
        self.draw_level_line(f, level);
        self.draw_status(f, status);
        self.draw_used_line(f, used);
        let across = if narrow { Direction::Vertical } else { Direction::Horizontal };
        let [list, right] =
            Layout::new(across, [Constraint::Percentage(52), Constraint::Percentage(48)]).areas(body);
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
        self.keys(f, footer, &keys);
        match self.popup {
            None => {}
            Some(Popup::Level) => self.draw_level(f),
            Some(Popup::Search) => self.draw_search(f),
            Some(Popup::View) => self.draw_view(f),
            Some(Popup::Options) => self.draw_options(f),
            Some(Popup::Used) => self.draw_used(f),
            Some(Popup::Loadout) => self.draw_loadout(f),
            Some(Popup::Word) => self.draw_word_modal(f),
            Some(Popup::Help) => self.draw_help(f),
        }
        if self.confirm_level.is_some() {
            self.draw_confirm_level(f);
        }
        if self.confirm_quit {
            self.draw_confirm_quit(f);
        }
    }

    /// What the wheel finds over the text box drawn in `area`.
    pub(super) fn field_pane(of: Typed, area: Rect) -> Pane {
        Pane::Field { of, room: area.width.saturating_sub(3), step: 3 }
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
        let view = field.view(usize::from(area.width.saturating_sub(3)));
        let none = LetterCounts::default();
        let covered = used.unwrap_or(&none).cover(field.as_str()).skip(view.start).take(view.text.len());
        let letters = covered.map(|(letter, marked)| {
            let style = if marked { Style::new().fg(ORANGE) } else { Style::new() };
            Span::styled(char::from(letter).to_string(), style)
        });
        let shown = Line::from(letters.collect::<Vec<_>>());
        f.render_widget(Paragraph::new(shown).style(style).block(block), area);
        if let Some(column) = view.cursor.filter(|_| on) {
            f.set_cursor_position((area.x + 1 + cells(column), area.y + 1));
        }
    }

    /// The rack as a row of tiles, a letter to each, typed into like any box.
    /// The tiles of the letters the selected word would take have an orange edge.
    fn draw_rack(&mut self, f: &mut Frame, area: Rect, on: bool) {
        // Too narrow for wide tiles, they are skinny ones.
        let across = self.rack_look.tile().filter(|_| area.width >= NARROW).unwrap_or(3);
        let pad = if across >= 5 { " " } else { "" };
        let line = "\u{2500}".repeat(usize::from(across) - 2);
        let room = usize::from(area.width / across).saturating_sub(1).max(1);
        let view = self.inputs.letters.view(room);
        let used = self.selected_letters().unwrap_or_default();
        // Which letters the word takes is counted from the rack's first, in sight or not.
        let covered: Vec<(u8, bool)> = used.cover(self.inputs.letters.as_str()).collect();
        let last = view.start + view.text.len();
        let rest = if on { Style::new() } else { dim() };
        let (mut top, mut middle, mut bottom) = (Vec::new(), Vec::new(), Vec::new());
        for &(letter, marked) in covered.iter().skip(view.start).take(view.text.len()) {
            // Only the tile's edge says so: the letter stays as it is.
            let edge = if marked { Style::new().fg(ORANGE) } else { rest };
            let face = Style::new().add_modifier(Modifier::BOLD);
            top.push(Span::styled(format!("\u{250c}{line}\u{2510}"), edge));
            middle.extend([
                Span::styled(format!("\u{2502}{pad}"), edge),
                Span::styled(char::from(letter).to_string(), face),
                Span::styled(format!("{pad}\u{2502}"), edge),
            ]);
            bottom.push(Span::styled(format!("\u{2514}{line}\u{2518}"), edge));
        }
        if covered.is_empty() {
            middle.push(Span::styled("   Rack", dim()));
        }
        f.render_widget(Paragraph::new(vec![Line::from(top), Line::from(middle), Line::from(bottom)]), area);
        // An arrow on the first or last tile's edge where letters are cut off:
        // orange when one the word takes is among them.
        let cut = |f: &mut Frame, x: u16, text: &'static str, hidden: &[(u8, bool)]| {
            let face = theme::arrow();
            let face = if hidden.iter().any(|&(_, marked)| marked) { face.bg(ORANGE) } else { face };
            let at = Rect::new(x, area.y + 1, 1, 1).intersection(area);
            if !hidden.is_empty() {
                f.render_widget(Paragraph::new(text).style(face), at);
            }
        };
        cut(f, area.x, "\u{25c0}", covered.get(..view.start).unwrap_or_default());
        let edge = area.x + (cells(view.text.len()) * across).saturating_sub(1);
        cut(f, edge, "\u{25b6}", covered.get(last..).unwrap_or_default());
        if let Some(column) = view.cursor.filter(|_| on) {
            // On the tile the next letter goes in front of, or where the next tile will be.
            f.set_cursor_position((area.x + cells(column) * across + across / 2, area.y + 1));
        }
        self.hits.add(area, Action::Focus(Focus::Letters));
        let of = Typed::Main(Focus::Letters);
        self.scrolls.add(area, Pane::Field { of, room: cells(room), step: 1 });
    }

    fn draw_inputs(&mut self, f: &mut Frame, area: Rect) {
        // Tall enough for it: the rack is tiles across the top, and the rest go under it.
        let tiles = area.height >= 6;
        let area = if tiles {
            let on = self.inputs.focus == Focus::Letters && self.popup.is_none() && !self.confirm_quit;
            self.draw_rack(f, Rect { height: 3, ..area }, on);
            Rect { y: area.y + 3, height: area.height - 3, ..area }
        } else {
            area
        };
        let fields = [
            (Focus::Letters, "Rack", &self.inputs.letters, Constraint::Percentage(24)),
            (Focus::Missing, "Off by", &self.inputs.missing, Constraint::Length(11)),
            (Focus::Glob, "Pattern", &self.inputs.glob, Constraint::Percentage(16)),
            (Focus::Condition, "Condition", &self.inputs.condition, Constraint::Min(10)),
        ];
        // A split spends the rack: no word of it can be short of a letter.
        let fields: Vec<_> = fields
            .into_iter()
            .filter(|field| !(self.split.on && field.0 == Focus::Missing))
            .filter(|field| !(tiles && field.0 == Focus::Letters))
            .collect();
        let areas = Layout::horizontal(fields.iter().map(|field| field.3)).split(area);
        let used = self.selected_letters();
        // A condition that fails says why on its own box; the list keeps the last good search.
        let failed = self.list.error.as_deref().filter(|_| !self.inputs.condition.is_empty());
        for ((focus, title, field, _), &area) in fields.into_iter().zip(areas.iter()) {
            let on = self.inputs.focus == focus && self.popup.is_none() && !self.confirm_quit;
            // At rest the border steps back and the name does not.
            let name = Line::styled(
                format!(" {title} "),
                if on { typing() } else { Style::new().fg(Color::Reset).remove_modifier(Modifier::DIM) },
            );
            let mut block = Block::bordered().title(name).border_style(if on {
                typing()
            } else {
                typing().add_modifier(Modifier::DIM)
            });
            if let Some(error) = failed.filter(|_| focus == Focus::Condition) {
                block = block
                    .border_style(theme::error())
                    .title_bottom(Line::styled(format!(" {error} "), theme::error()));
            }
            let used = used.as_ref().filter(|_| focus == Focus::Letters);
            Self::text_box_marking(f, area, block, field, Style::new(), on, used);
            self.hits.add(area, Action::Focus(focus));
            self.scrolls.add(area, Self::field_pane(Typed::Main(focus), area));
        }
    }

    fn draw_level_line(&mut self, f: &mut Frame, area: Rect) {
        self.hits.add(area, Action::Open(Popup::Level));
        let mut spans = vec![Span::styled(" Level: ", dim())];
        match &self.level {
            None => spans.push(Span::raw("(not set)")),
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
            Span::styled(" Sort: ", dim()),
            Span::raw(if self.split.on { self.split.sort.label() } else { self.sort.label() }),
            Span::styled("   Search: ", dim()),
            match self.search_summary() {
                None => Span::raw("(all)"),
                Some(summary) => Span::styled(summary, changed()),
            },
            Span::styled("   Matches: ", dim()),
            Span::raw(if self.list.total > self.list_len() {
                format!("{} (top {} listed)", self.list.total, self.list_len())
            } else {
                self.list.total.to_string()
            }),
        ]);
        // Sort and Search each open their modal.
        let mut x = area.x;
        for (pair, popup) in spans.chunks(2).zip([Popup::View, Popup::Search]) {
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
            spans.push(Span::styled(format!("   Search failed: {e}"), theme::error()));
        }
        if let Some(e) = &self.index.error {
            spans.push(Span::styled(format!("   Semantic bonuses unavailable: {e}"), theme::error()));
        } else if let Some(done) = self.index.building() {
            spans.push(Span::styled(format!("   Building semantic index {done}%"), dim()));
        }
        f.render_widget(Paragraph::new(Line::from(spans)), area);
    }

    /// The advanced search in a few words; `None` when nothing is set.
    fn search_summary(&self) -> Option<String> {
        let mut parts =
            if self.over_splits(super::Scope::Main) { self.search.split.parts() } else { Vec::new() };
        parts.extend(self.search.parts());
        (!parts.is_empty()).then(|| capitalized(&parts.join(", ")))
    }

    /// The loadout in a line; struck out, the buildings `level` won't let start.
    pub(super) fn loadout_spans(&self, level: Option<&Level>) -> Vec<Span<'static>> {
        let count = self.built.loadout.len();
        let mut spans = vec![Span::styled(format!(" Loadout ({count}/{LOADOUT_MAX}): "), dim())];
        let left = self.left_behind(level);
        let held = self.built.loadout.iter().map(|&id| {
            let u = self.unit(id);
            let style = if left.contains(&id) { theme::barred() } else { Style::new() };
            Some(Span::styled(u.word.to_uppercase(), style.fg(kind_color(u.kind()))))
        });
        spans.extend(theme::slots(held.chain(std::iter::repeat_n(None, LOADOUT_MAX - count))));
        spans
    }

    /// The talents picked, in a line.
    pub(super) fn talent_spans(&self) -> Vec<Span<'static>> {
        let mut spans = vec![Span::styled(" Talents: ", dim())];
        let style = if self.talents_on { Style::new() } else { dim() };
        let picks = self.talents.picks().map(|pick| pick.map(|talent| Span::styled(talent.name, style)));
        spans.extend(theme::slots(picks));
        if !self.talents_on && self.talents.picked().next().is_some() {
            spans.push(Span::styled(" Off", dim()));
        }
        spans
    }

    fn draw_used_line(&mut self, f: &mut Frame, area: Rect) {
        self.hits.add(area, Action::Open(Popup::Used));
        let mut spans = vec![Span::styled(format!(" Used ({}): ", self.built.used.len()), dim())];
        for &id in &self.built.used {
            let u = self.unit(id);
            spans.push(Span::styled(u.word.to_uppercase(), Style::new().fg(kind_color(u.kind()))));
            spans.push(Span::raw("  "));
        }
        f.render_widget(Paragraph::new(Line::from(spans)), area);
    }

    fn draw_list(&mut self, f: &mut Frame, area: Rect) {
        self.scrolls.add(area, Pane::List);
        let block = pane().title(" Words ");
        let inner = block.inner(area);
        f.render_widget(block, area);
        self.list.page = WordTable::page(inner);
        self.list.offset = scrolled(self.list.offset, self.list.selected, self.list.page);
        let table = WordTable {
            offset: self.list.offset,
            selected: Some(self.list.selected),
            need: self.rack().filter(|_| self.allowance() > 0),
            built_fits: (!self.built.best.is_empty()).then_some(&self.built.fits),
            barred: Some(&self.list.barred),
            boost: self.boost(),
            ..WordTable::new(&self.list.ids)
        };
        let shown = table.render(&self.db, f, inner);
        for (n, row) in shown {
            self.hits.add(row, Action::SelectRow(n));
        }
    }

    fn draw_detail(&mut self, f: &mut Frame, area: Rect) {
        self.scrolls.add(area, Pane::Detail);
        let Some(id) = self.selected_id() else {
            let block = pane().title(" Details ");
            f.render_widget(Paragraph::new("No words match.").block(block), area);
            return;
        };
        // The word opens on its own, larger.
        let larger = self.larger(area.x + 10, area, Action::Word(id));
        let block = pane().title(Line::from(vec![Span::raw(" Details "), larger, Span::raw(" ")]));
        if self.detail.unit != Some(id) {
            self.detail.unit = Some(id);
            self.detail.offset = 0;
        }
        // The last line is the word's buttons.
        let [inner, below] =
            Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(block.inner(area));
        let text = self.word_lines(id);
        let (offset, more) = self.draw_word(f, inner, id, text, self.detail.offset);
        self.detail.offset = offset;
        f.render_widget(block, area);
        theme::scroll_marks(f, area, offset > 0, more);
        let level = self.makes_level(id).then(|| Button::new("Level", "", Action::LevelOf(id)));
        self.buttons(f, below, level.as_slice());
        // The word itself opens its modal.
        if offset == 0 {
            let width = cells(self.unit(id).word.len());
            self.hits.add(Rect::new(inner.x, inner.y, width, 1).intersection(inner), Action::Word(id));
        }
    }

    /// Everything Details says of a word.
    /// The top of a word's card, the same wherever the word is shown: its
    /// name and kind, its stats, its marks, and that it is cursed if it is.
    pub(super) fn card_head(&self, id: UnitId) -> Vec<Line<'static>> {
        let u = &self.db[id];
        let mut lines = vec![Line::from(vec![
            Span::styled(u.word.to_uppercase(), Style::new().fg(ORANGE).add_modifier(Modifier::BOLD)),
            Span::styled(format!(" ({})", u.kind().label()), dim()),
        ])];
        lines.extend(u.card_with(&self.boost()).iter().map(|l| styled(l, true)));
        lines.extend(marks_line(self.db.save.marks(&u.word)));
        if self.db.cursed.contains(&u.word) {
            lines.push(Line::styled("CURSED", Style::new().fg(Color::Magenta)));
        }
        lines
    }

    /// Everything said of a word. Its goals' levels open as words.
    pub(super) fn word_lines(&mut self, id: UnitId) -> Linked {
        // The goals that master the word, worked out the first time it is shown.
        let goals = {
            let (db, sem, mastery) = (&self.db, self.index.sem.as_deref(), &self.mastery);
            self.goals.entry(id).or_insert_with(|| mastery.goals(db, sem, &db[id].word)).clone()
        };
        let u = &self.db[id];
        let label = |text: &str| Span::styled(text.to_string(), dim());
        let mut lines = Linked::from(self.card_head(id));
        if !u.definition.is_empty() {
            lines.push(Line::default());
            lines.push(Line::from(vec![
                Span::styled(format!("{}. ", u.pos), dim()),
                Span::raw(u.definition.clone()),
            ]));
        }
        if let Some(goals) = goals {
            let done = self.db.save.marks(&u.word).mastery;
            let mut first = true;
            for (bit, goal) in goals.iter().enumerate() {
                let Some(line) = goal_line(goal, done & (1 << bit) != 0) else { continue };
                if std::mem::take(&mut first) {
                    lines.push(Line::default());
                    lines.push(Line::from(label("MASTERY:")));
                }
                lines.push(line);
                // The level is after the tick box, and opens as a word.
                let level = goal.level.as_deref().unwrap_or_default();
                if let Some((word, _)) = self.db.get(level) {
                    lines.link(4, level.len(), Action::Word(word));
                }
            }
        }
        // What mastery changes: the rows that differ without it, or would with it.
        if let Some(other) = self.db.other(id) {
            let boost = self.boost();
            let (now, then) = (u.card_with(&boost), other.unit().card_with(&boost));
            let changed: Vec<Line> = now
                .iter()
                .zip(&then)
                .filter(|(now, then)| now != then)
                .map(|(_, l)| styled(l, true))
                .collect();
            if !changed.is_empty() {
                lines.push(Line::default());
                lines.push(Line::from(label(match other {
                    Counterpart::Mastered(_) => "WITH MASTERY:",
                    Counterpart::Plain(_) => "WITHOUT MASTERY:",
                })));
                lines.lines.extend(changed);
            }
        }
        if let Some(fits) = self.built.fits.get(&id) {
            let mut spans = vec![label("SEMANTIC BONUSES: ")];
            for (n, fit) in fits.iter().enumerate() {
                if n > 0 {
                    spans.push(Span::raw(", "));
                }
                let text = self.bonus_text(id, fit.partner, fit.fraction);
                spans.push(Span::styled(text, accent()));
            }
            lines.push(Line::default());
            lines.push(Line::from(spans));
        }
        lines
    }

    /// A semantic bonus between two words, as it is written everywhere: the
    /// mod, then the building it is put on, whichever of them is being described.
    pub(super) fn bonus_text(&self, one: UnitId, other: UnitId, fraction: f32) -> String {
        let (modifier, building) = if self.unit(one).kind().is_mod() { (one, other) } else { (other, one) };
        let name = |id: UnitId| self.unit(id).word.to_uppercase();
        format!("{} \u{2192} {} ({})", name(modifier), name(building), pct(fraction))
    }

    /// Draws a word's details, `text`, in `inner` from row `offset` of them.
    /// Returns the offset, held to the end of the text, and whether there is
    /// more text than fits.
    pub(super) fn draw_word(
        &mut self,
        f: &mut Frame,
        inner: Rect,
        id: UnitId,
        text: Linked,
        offset: usize,
    ) -> (usize, bool) {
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
        let text = text.wrap(full.saturating_sub(taken), icon_rows, full);
        // Scrolling stops at the end of the wrapped text.
        let skip = offset.min(text.lines.len().saturating_sub(height));
        let more = skip + height < text.lines.len();
        for (at, action) in text.hits(inner, skip) {
            self.hits.add(at, action);
        }
        f.render_widget(Paragraph::new(text.lines).scroll((cells(skip), 0)), inner);
        // The letter scrolls away with the text beside it.
        if let Some(icon) = icon {
            let rows: Vec<Line> = icon.rows.into_iter().skip(skip).collect();
            let at = Rect::new(inner.right() - icon.width, inner.y, icon.width, cells(rows.len()));
            f.render_widget(Paragraph::new(rows), at.intersection(inner));
        }
        (skip, more)
    }

    fn draw_bonus_box(&mut self, f: &mut Frame, area: Rect) {
        if self.split.side == super::word::TableKind::Splits {
            return self.draw_word_splits(f, area);
        }
        self.scrolls.add(area, Pane::BonusBox);
        let selected = self.selected_id();
        let block = pane().title(self.side_title(area));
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
        f.render_widget(block, area);
        let offset = self.bonus_box_offset.min(d.order.len().saturating_sub(WordTable::page(inner)));
        let table = WordTable {
            offset,
            partners: Some(d),
            need: self.rack(),
            boost: self.boost(),
            ..WordTable::new(&d.order)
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
