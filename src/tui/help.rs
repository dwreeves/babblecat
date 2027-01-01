//! The Help modal: four tabs, and under them the text of the one chosen.

use super::layout::{cells, wrap_around};
use super::modals::{CLOSE, button_row};
use super::theme::{self, dim};
use super::{Action, App, Pane, Popup};
use crate::filter::Choice;
use crate::store::{RELATIVE_STATS_NOTE, SPELLING_COLUMNS};
use crate::term::KeyCode;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

/// The tabs of Help, left to right.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum Tab {
    #[default]
    Overview,
    Navigation,
    Search,
    About,
}

impl Choice for Tab {
    const ALL: &'static [Tab] = &[Tab::Overview, Tab::Navigation, Tab::Search, Tab::About];

    fn label(self) -> &'static str {
        match self {
            Tab::Overview => "Overview",
            Tab::Navigation => "Navigation",
            Tab::Search => "Search",
            Tab::About => "About",
        }
    }
}

/// The width of the column of keys and names, before what they mean.
const NAMES: usize = 18;

fn heading(text: &str) -> Line<'static> {
    Line::styled(format!(" {text}"), Style::new().add_modifier(Modifier::BOLD))
}

/// A key or a name, and what it means.
fn entry(name: &str, means: &str) -> Line<'static> {
    Line::from(vec![Span::raw(format!("   {name:<NAMES$}")), Span::styled(means.to_string(), dim())])
}

fn text(text: &str) -> Line<'static> {
    Line::from(format!("   {text}"))
}

fn overview() -> Vec<Line<'static>> {
    vec![
        text("Type the letters on your rack. The list shows the words they spell, best first."),
        Line::default(),
        heading("Boxes"),
        entry("Rack", "Your letters; empty lists every word"),
        entry("Off by", "Letters a word may be short of, shown in yellow"),
        entry("Pattern", "Letters the word must have"),
        entry("Condition", "A rule of your own"),
        Line::default(),
        heading("Numbers"),
        entry("Orange", "Better than the standard building"),
        entry("Red", "Worse"),
        entry("", "Talents count in what is shown, never in a search"),
        Line::default(),
        heading("Your save"),
        entry("\u{2665}", "Favorite"),
        entry("\u{25cf}", "Unlocked"),
        entry("\u{00b7}", "Known"),
        entry("\u{2b51}", "Mastered"),
        entry("\u{2b52}", "Partly mastered"),
        Line::default(),
        heading("Semantic Bonuses"),
        entry("Built", "Already built"),
        entry("Playable", "The rack spells it and the level allows it"),
        entry("Unplayable", "The level allows it, the rack can't spell it"),
        entry("Restricted", "The level forbids it"),
        Line::default(),
        heading("Rack mode"),
        entry("Splits", "Ways to spend the rack on several words"),
        entry("\u{2b51}", "Uses every letter"),
        entry("Lock", "Only the splits with that word"),
        Line::default(),
        heading("Loadout"),
        entry("", "Up to 5 buildings brought into each level"),
    ]
}

/// The keys, and for those that do one thing, the thing: a click on the row does it too.
const KEYS: [(&str, &str, Option<Action>); 11] = [
    ("Enter", "Build the selected word", Some(Action::Build)),
    ("^Z", "Undo", Some(Action::Undo)),
    ("^S", "Rack mode, and back", Some(Action::ToggleSplit)),
    ("^L", "Level", Some(Action::Open(Popup::Level))),
    ("^X", "Quests of the level", Some(Action::Quest(0))),
    ("^R", "Advanced search", Some(Action::Open(Popup::Search))),
    ("^K", "Sort", Some(Action::Open(Popup::View))),
    ("^D", "Loadout", Some(Action::Open(Popup::Loadout))),
    ("^Y", "Talents", Some(Action::Talents)),
    ("^T", "Used words", Some(Action::Open(Popup::Used))),
    ("^O", "Options", Some(Action::Open(Popup::Options))),
];

fn navigation() -> Vec<(Line<'static>, Option<Action>)> {
    let plain = |line| (line, None);
    let mut lines = vec![plain(heading("Actions"))];
    lines.extend(KEYS.map(|(key, means, action)| (entry(key, means), action)));
    lines.extend(
        [
            entry("^B", "Grid or table, in loadout and used words"),
            entry("^R", "In loadout or a word: a search of its own"),
            entry("Tab", "In loadout: its tabs; in search: unit or level"),
            entry("^Q", "Quit"),
            Line::default(),
            heading("Moving"),
            entry("Up / Down", "Through the list"),
            entry("PgUp / PgDn", "A page"),
            entry("Opt+arrow", "A page"),
            entry("Cmd+arrow", "To the end"),
            entry("Tab", "The next box"),
            entry("Shift+Up / Down", "Scroll Details"),
            entry("Shift+Left / Right", "Under Details: bonuses or splits"),
            entry("Esc", "Close"),
            Line::default(),
            heading("Mouse"),
            entry("A word", "Opens it on its own"),
            entry("A split's row", "Opens the split"),
            entry("\u{2197}", "Opens that table larger"),
            entry("Left / Right", "There: back and forward"),
            entry("Tab", "There: the word's tabs"),
            entry("Wheel", "Scrolls what is under it"),
        ]
        .map(plain),
    );
    lines
}

fn search(stat_columns: &str) -> Vec<Line<'static>> {
    vec![
        heading("Pattern"),
        entry("*", "Any letters"),
        entry("?", "One letter"),
        entry("ing", "Anywhere in the word"),
        entry("s*, *ed", "Either"),
        entry("", "In rack mode, a word for each"),
        Line::default(),
        heading("Advanced search  ^R"),
        entry("", "Kinds, lengths, letters, what the word improves"),
        Line::default(),
        heading("Condition"),
        text("SQL over the word table."),
        entry("doubled >= 2", "Two letters each used twice"),
        entry("vowels = 0", "No A, E, I, O or U"),
        entry("pierce > 5", "By effect"),
        Line::default(),
        heading("Columns"),
        text(SPELLING_COLUMNS),
        Line::default(),
        heading("Stat columns"),
        text(stat_columns),
        text(RELATIVE_STATS_NOTE),
    ]
}

fn about() -> Vec<Line<'static>> {
    vec![text("Slopped up by Daniel Reeves with Claude Code. Please use responsibly and with some shame.")]
}

impl App {
    pub(super) fn key_help(&mut self, code: KeyCode) {
        // The offset is clamped when drawn.
        let offset = &mut self.help_offset;
        match code {
            KeyCode::Up => *offset = offset.saturating_sub(1),
            KeyCode::Down => *offset = offset.saturating_add(1),
            KeyCode::PageUp => *offset = offset.saturating_sub(10),
            KeyCode::PageDown => *offset = offset.saturating_add(10),
            KeyCode::Home => *offset = 0,
            KeyCode::End => *offset = usize::MAX,
            KeyCode::Right | KeyCode::Tab => self.perform(Action::HelpTab(self.help_tab.step(true))),
            KeyCode::Left | KeyCode::BackTab => self.perform(Action::HelpTab(self.help_tab.step(false))),
            _ => self.popup = None,
        }
    }

    pub(super) fn draw_help(&mut self, f: &mut Frame) {
        let area = f.area();
        let inner = self.modal(f, " Help ".into(), 96, area.height.saturating_sub(2).min(40));
        self.scrolls.add(inner, Pane::HelpModal);
        // The tabs stay put above the text.
        let tabs = Tab::ALL.iter().map(|&tab| (tab.label(), tab == self.help_tab, Action::HelpTab(tab)));
        self.tabs(f, inner, &tabs.collect::<Vec<_>>());

        let page = Rect { y: inner.y + 2, height: inner.height.saturating_sub(4), ..inner };
        let width = usize::from(page.width.max(1));
        let (lines, actions): (Vec<Line>, Vec<Option<Action>>) = match self.help_tab {
            Tab::Overview => (overview(), Vec::new()),
            Tab::Navigation => navigation().into_iter().unzip(),
            Tab::Search => (search(&self.store.stat_column_list()), Vec::new()),
            Tab::About => (about(), Vec::new()),
        };
        let lines = wrap_around(lines, width, 0, width);
        // Scrolling stops at the end of the text.
        let hidden = lines.len().saturating_sub(usize::from(page.height));
        self.help_offset = self.help_offset.min(hidden);
        f.render_widget(Paragraph::new(lines).scroll((cells(self.help_offset), 0)), page);
        // None of the rows that do something wrap, so each is where it was listed.
        for (row, action) in actions.into_iter().enumerate().skip(self.help_offset) {
            let y = page.y + cells(row - self.help_offset);
            if let (Some(action), true) = (action, y < page.bottom()) {
                self.hits.add(Rect::new(page.x, y, page.width, 1), action);
            }
        }
        theme::modal_marks(f, theme::around(inner), self.help_offset > 0, self.help_offset < hidden);
        self.buttons(f, button_row(inner), &[CLOSE]);
    }
}
