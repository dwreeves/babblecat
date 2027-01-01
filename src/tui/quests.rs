//! The quests of the level in play: their place on the level's line, and the
//! popup of one, which searches for its words and says it is done.

use super::draw::Button;
use super::layout::{cells, stepped, wrap_around};
use super::strip::{Strip, StripId};
use super::theme::{self, ORANGE, changed, dim};
use super::{Action, App, Popup};
use crate::level::{Quest, Quests};
use crate::term::KeyCode;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

/// What the level's line calls them.
const NAME: &str = "Quests: ";

/// The space between the level and its quests, where they share a line.
const GAP: u16 = 3;

/// The width of the popup, where the screen has it.
const POPUP: u16 = 58;

/// The most slices a quest's bar has: past it, a slice stands for more than one.
const SLICES: u32 = 14;

/// A quest's progress as the game draws it: a white bar, a slice to each
/// thing asked for, that fills with orange from the left.
fn progress_bar(quest: &Quest, width: usize) -> Line<'static> {
    let each = quest.target.div_ceil(SLICES).max(1);
    let slices = quest.target.div_ceil(each).max(1);
    let filled = if quest.done() { slices } else { (quest.progress() / each).min(slices) };
    // A gap between one slice and the next; what is left over widens the first ones.
    let slices_len = usize::try_from(slices).unwrap_or(1);
    let room = width.saturating_sub(slices_len - 1).max(slices_len);
    let (across, spare) = (room / slices_len, room % slices_len);
    let mut spans = Vec::new();
    for n in 0..slices_len {
        let face = if n < usize::try_from(filled).unwrap_or(0) { ORANGE } else { Color::White };
        let len = across + usize::from(n < spare);
        spans.push(Span::styled("\u{2501}".repeat(len), Style::new().fg(face)));
        spans.push(Span::raw(" "));
    }
    spans.pop();
    Line::from(spans)
}

impl App {
    /// Starts the quests of the level in play afresh: what is built already counts for nothing.
    pub(super) fn start_quests(&mut self) {
        self.quests = self.level.as_ref().map(|level| Quests::new(level, &self.db));
        self.quest_open = None;
        self.made.clone_from(&self.built.used);
    }

    /// Counts the used words that are new towards the quests, and takes back
    /// those that are gone. Call after any change to the used words.
    pub(super) fn track_quests(&mut self) {
        let mut gone = std::mem::replace(&mut self.made, self.built.used.clone());
        let Some(quests) = &mut self.quests else { return };
        for &id in &self.built.used {
            match gone.iter().position(|made| *made == id) {
                Some(at) => drop(gone.swap_remove(at)),
                None => {
                    let word = &self.db[id].word;
                    quests.made(word, self.db.cursed.contains(word));
                }
            }
        }
        for id in gone {
            quests.unmade(&self.db[id].word);
        }
    }

    pub(super) fn quests(&self) -> &[Quest] {
        self.quests.as_ref().map_or(&[], Quests::active)
    }

    /// The quest whose popup is open.
    fn open_quest(&self) -> Option<&Quest> {
        self.quests().get(self.quest_open?)
    }

    fn level_spans(&self) -> Vec<Span<'static>> {
        let mut spans = vec![Span::styled(" Level: ", dim())];
        match &self.level {
            None => spans.push(Span::raw("(not set)")),
            Some(l) => {
                spans.push(Span::styled(l.word.clone(), changed()));
                spans.push(Span::raw(format!(" ({})", l.difficulty)));
            }
        }
        spans
    }

    /// The quests as the level's line shows them: a button to each, orange once it is done.
    fn quest_strip(&self) -> Strip {
        let mut row = Strip::default();
        for (n, quest) in self.quests().iter().enumerate() {
            row.push(if n == 0 { Span::styled(NAME, dim()) } else { Span::raw(" ") });
            let face = if quest.done() { theme::button().bg(ORANGE) } else { theme::button() };
            row.link([Span::styled(format!(" {} ", quest.title()), face)], Action::Quest(n));
        }
        row
    }

    /// The width of the level on its line, and of its quests; none, no width.
    fn level_widths(&self) -> (u16, u16) {
        (Strip::from(self.level_spans()).width(), self.quest_strip().width())
    }

    /// The rows the level's line takes across `width`: its quests go under
    /// the level where there is no room for them beside it.
    pub(super) fn level_rows(&self, width: u16) -> u16 {
        let (level, quests) = self.level_widths();
        if quests == 0 || level + GAP + quests <= width { 1 } else { 2 }
    }

    pub(super) fn draw_level_line(&mut self, f: &mut Frame, area: Rect) {
        self.hits.add(area, Action::Open(Popup::Level));
        let (level, quests) = self.level_widths();
        let row = Rect { height: area.height.min(1), ..area };
        // Under the level, the quests have a row to themselves, which scrolls if it must.
        let under = area.height > 1;
        let beside = if under || quests == 0 { row.width } else { (level + GAP).min(row.width) };
        self.strip(f, Rect { width: beside, ..row }, StripId::Level, self.level_spans().into());
        let mut quests = self.quest_strip();
        let at = if under {
            // Indented like the rows under it, in a row as wide as theirs.
            quests.indent();
            Rect { y: row.y + 1, ..row }
        } else {
            Rect { x: row.x + beside, width: row.width - beside, ..row }
        };
        self.strip(f, at, StripId::Quests, quests);
    }

    /// The popup of a quest: what it asks for in the game's words, and its two buttons.
    pub(super) fn draw_quest(&mut self, f: &mut Frame) {
        let Some(quest) = self.open_quest() else { return };
        let title = format!(" {} ({}/{}) ", quest.title(), quest.progress(), quest.target);
        let width = POPUP.min(f.area().width);
        let room = usize::from(width.saturating_sub(4));
        let mut lines = vec![progress_bar(quest, room), Line::default()];
        if quest.major {
            lines.push(Line::styled("Major quest", Style::new().fg(ORANGE)));
        }
        lines.extend(wrap_around(vec![Line::raw(quest.tooltip(&self.db))], room, 0, room));
        // The major quest, which nothing follows, can be said not to be done after all.
        let (label, can) = match (quest.major, quest.done()) {
            (true, true) => ("Mark as not completed", quest.marked()),
            _ => ("Mark as completed", true),
        };
        let buttons = [
            Button::new("Search for words", "S", Action::QuestSearch).enabled(quest.hunt().is_some()),
            Button::new(label, "M", Action::QuestDone).enabled(can),
        ];
        // Too narrow for the two side by side, they are one over the other.
        let rows = if room >= 46 { 1 } else { 2 };
        let text = cells(lines.len());
        let inner = self.modal(f, title, width, text + rows + 3);
        let inner = Rect { x: inner.x + 1, width: inner.width.saturating_sub(2), ..inner };
        f.render_widget(Paragraph::new(lines), Rect { height: text.min(inner.height), ..inner });
        let under = Rect { y: inner.bottom().saturating_sub(rows), height: rows, ..inner };
        self.buttons(f, under.intersection(inner), &buttons);
    }

    /// The keys of a quest's popup.
    pub(super) fn key_quest(&mut self, code: KeyCode) {
        let step = |at: usize, by: isize| stepped(at, by, self.quests().len());
        match (code, self.quest_open) {
            (KeyCode::Esc, _) => self.perform(Action::Close),
            (KeyCode::Char('s' | 'S'), _) => self.perform(Action::QuestSearch),
            (KeyCode::Char('m' | 'M') | KeyCode::Enter, _) => self.perform(Action::QuestDone),
            (KeyCode::Left, Some(at)) => self.quest_open = Some(step(at, -1)),
            (KeyCode::Right | KeyCode::Tab, Some(at)) => self.quest_open = Some(step(at, 1)),
            _ => {}
        }
    }

    /// Opens the popup of the quest at `at`, if there is one.
    pub(super) fn open_quest_at(&mut self, at: usize) {
        if at < self.quests().len() {
            (self.popup, self.quest_open) = (None, Some(at));
            self.back.clear();
        }
    }

    /// Searches for the words that count towards the open quest, in place of
    /// the search there was: the pattern and the advanced search. The
    /// condition stays.
    pub(super) fn hunt_quest(&mut self) {
        let Some(hunt) = self.open_quest().and_then(Quest::hunt) else { return };
        self.quest_open = None;
        self.search = hunt.search;
        self.inputs.glob.set(&hunt.glob);
        self.refresh();
    }

    /// Says the open quest is done; for a minor one, the next comes up.
    pub(super) fn finish_quest(&mut self) {
        let (Some(at), Some(quest)) = (self.quest_open, self.open_quest()) else { return };
        if quest.major && quest.done() && !quest.marked() {
            return;
        }
        if let Some(quests) = &mut self.quests {
            quests.finish(at, &self.db);
        }
        self.quest_open = None;
    }
}
