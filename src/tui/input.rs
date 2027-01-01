//! Keyboard and mouse handling. Both end in `App::perform`.

use super::field::Edit;
use super::layout::{cells, paged, stepped};
use super::search::{self, FIELDS, Field, SEARCH_ROWS};
use super::word::TableKind;
use super::{Action, App, Ask, Focus, OPTIONS, Pane, Popup, SORTS, Scope, Step, loadout};
use crate::data::{Communal, LOADOUT_MAX, Talents};
use crate::split::SplitSort;
use crate::term::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Position;
use std::io;

/// Puts `text` on the clipboard: `pbcopy` where there is one, else the
/// terminal's own clipboard escape (OSC 52).
#[cfg(all(not(test), feature = "native"))]
fn to_clipboard(text: &str) -> io::Result<()> {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use std::io::Write;
    use std::process::{Command, Stdio};

    let piped = Command::new("pbcopy").stdin(Stdio::piped()).spawn().and_then(|mut child| {
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(text.as_bytes())?;
        }
        child.wait()
    });
    if piped.is_ok() {
        return Ok(());
    }
    let mut out = io::stdout();
    write!(out, "\x1b]52;c;{}\x07", STANDARD.encode(text))?;
    out.flush()
}

/// On a page the clipboard is the page's to write: the text is left for it to take.
#[cfg(all(not(test), not(feature = "native")))]
#[expect(clippy::unnecessary_wraps, reason = "same signature as the terminal's")]
fn to_clipboard(text: &str) -> io::Result<()> {
    crate::web::copy(text);
    Ok(())
}

/// Tests leave the clipboard alone.
#[cfg(test)]
#[expect(clippy::unnecessary_wraps, reason = "same signature as the real one")]
fn to_clipboard(_text: &str) -> io::Result<()> {
    Ok(())
}

/// A row count as a cursor movement.
fn rows(n: usize) -> isize {
    isize::try_from(n).unwrap_or(isize::MAX)
}

impl Focus {
    fn next(self) -> Focus {
        match self {
            Focus::Letters => Focus::Missing,
            Focus::Missing => Focus::Glob,
            Focus::Glob => Focus::Condition,
            Focus::Condition => Focus::Letters,
        }
    }

    fn previous(self) -> Focus {
        match self {
            Focus::Letters => Focus::Condition,
            Focus::Missing => Focus::Letters,
            Focus::Glob => Focus::Missing,
            Focus::Condition => Focus::Glob,
        }
    }

    /// Whether the box takes this character, and how it stores it.
    fn accept(self, c: char) -> Option<char> {
        match self {
            Focus::Letters => c.is_ascii_alphabetic().then(|| c.to_ascii_uppercase()),
            Focus::Missing => c.is_ascii_digit().then_some(c),
            Focus::Glob => (c.is_ascii_alphabetic() || "*?, ".contains(c)).then(|| c.to_ascii_lowercase()),
            Focus::Condition => (c.is_ascii() && !c.is_ascii_control()).then_some(c),
        }
    }
}

impl App {
    /// Does what a click or a key asked for.
    pub(super) fn perform(&mut self, action: Action) {
        // What Help's rows do, they do to the browser behind it.
        if self.popup == Some(Popup::Help)
            && matches!(action, Action::Build | Action::Undo | Action::ToggleSplit)
        {
            self.popup = None;
        }
        // The cursor of Options goes to the row that was clicked.
        if let Some(row) = OPTIONS.iter().position(|option| *option == action) {
            self.options_cursor = row;
        }
        match action {
            Action::Nothing => {}
            Action::HelpTab(tab) => (self.help_tab, self.help_offset) = (tab, 0),
            // The quit question sits on top of whatever else is open.
            Action::Close if self.confirm_quit => self.confirm_quit = false,
            Action::Close if self.confirm_level.is_some() => self.confirm_level = None,
            Action::Close if self.quest_open.is_some() => self.quest_open = None,
            Action::Close => self.popup = self.back.pop(),
            Action::Quit => self.quit = true,
            Action::Undo => self.undo_build(),
            Action::Open(p) => {
                if p == Popup::Level {
                    let word = self.level.as_ref().map_or_default(|l| l.word.clone());
                    self.level_modal.input.set(&word);
                    self.level_modal.offset = 0;
                }
                if p == Popup::Help {
                    self.help_offset = 0;
                }
                if p == Popup::Loadout {
                    self.loadout_tab = loadout::Tab::Loadout;
                }
                // The search is that of the view it is opened from.
                if p == Popup::Search {
                    self.scope = match self.popup {
                        Some(Popup::Loadout) => Scope::Loadout,
                        Some(Popup::Word) => Scope::Page,
                        _ => Scope::Main,
                    };
                }
                // The loadout opened from the level goes back to it.
                match (p, self.popup) {
                    // And the search opened from the loadout, to the loadout.
                    (Popup::Loadout, Some(from @ Popup::Level))
                    | (Popup::Search, Some(from @ (Popup::Loadout | Popup::Word))) => {
                        self.back.push(from);
                    }
                    _ => self.back.clear(),
                }
                if p == Popup::View {
                    self.sort_cursor = if self.split.on {
                        SplitSort::ALL.iter().position(|k| *k == self.split.sort).unwrap_or(0)
                    } else {
                        SORTS.iter().position(|k| *k == self.sort).unwrap_or(0)
                    };
                }
                self.keep_search_cursor();
                self.popup = Some(p);
            }
            Action::Focus(f) => self.inputs.focus = f,
            Action::SelectRow(i) => self.list.selected = i.min(self.list_len().saturating_sub(1)),
            Action::Build if self.split.on => self.build_split(),
            Action::BuildWord(id) => {
                // The split a modal shows is gone with the word's letters.
                self.popup = None;
                self.back.clear();
                self.build(id);
            }
            Action::Lock(id) => {
                match self.split.locked.iter().position(|locked| *locked == id) {
                    Some(at) => drop(self.split.locked.remove(at)),
                    None => self.split.locked.push(id),
                }
                if self.split.on {
                    self.refresh();
                }
            }
            Action::Build => {
                if let Some(id) = self.selected_id() {
                    self.build(id);
                }
            }
            Action::SetSort(s) => {
                self.sort = s;
                self.refresh();
            }
            Action::SetSplitSort(s) => {
                self.split.sort = s;
                self.refresh();
            }
            Action::Side(side) => self.split.side = side,
            Action::ToggleSplit => {
                self.split.on = !self.split.on;
                // Rack mode has no Off by box.
                if self.inputs.focus == Focus::Missing {
                    self.inputs.focus = Focus::Letters;
                }
                self.keep_search_cursor();
                self.refresh();
            }
            Action::ToggleReverse => {
                let reverse = if self.split.on { &mut self.split.reverse } else { &mut self.reverse };
                *reverse = !*reverse;
                self.refresh();
            }
            Action::SearchRow(i) => self.form.cursor = i,
            Action::SearchAdjust(i, step) => self.adjust_search(i, step),
            Action::StatToggle(i) => self.toggle_stat(i),
            Action::UsedGrid(grid) => (self.grid_used, self.options_changed) = (grid, true),
            Action::Look(look) => (self.rack_look, self.options_changed) = (look, true),
            Action::Mastery(which) => {
                self.set_mastery_stats(which);
                self.options_changed = true;
            }
            Action::LoadoutGrid(grid) => (self.grid, self.options_changed) = (grid, true),
            Action::SwapView if self.on_loadout() => self.perform(Action::LoadoutGrid(!self.grid)),
            Action::SwapView => self.perform(Action::UsedGrid(!self.grid_used)),
            Action::Talents => {
                self.perform(Action::Open(Popup::Loadout));
                self.loadout_tab = loadout::Tab::Talents;
            }
            Action::LoadoutTab(tab) => self.loadout_tab = tab,
            Action::SearchTab(tab) => {
                (self.form.tab, self.form.offset) = (tab, 0);
                self.form.cursor = self.search_rows().0;
            }
            Action::Talent(row, pick) => {
                if let Some(slot) = self.talents.picks.get_mut(row) {
                    (*slot, self.talent_cursor) = (pick, row);
                }
            }
            Action::ToggleTalents => self.perform(Action::TalentsStats(!self.talents_on)),
            Action::TalentsStats(on) => (self.talents_on, self.options_changed) = (on, true),
            Action::TalentsClear => self.talents = Talents::default(),
            Action::TalentsReset => self.talents = self.db.save.talents,
            Action::Communal(at) => {
                self.communal.toggle(at);
                self.communal_cursor = at;
            }
            Action::CommunalClear => self.communal = Communal::default(),
            Action::CommunalReset => self.communal = self.db.save.communal,
            Action::SearchPick(row, option) => self.pick(row, option),
            Action::CopySearch => {
                let sql = self.search_text();
                // "Copied" only shows if it was.
                self.copied = to_clipboard(&sql).is_ok().then_some(sql);
            }
            Action::SearchReset(scope) => {
                // Whichever view's search the modal is on, or was last.
                let on = std::mem::replace(&mut self.scope, scope);
                *self.scoped_mut() = self.default_search(scope);
                self.search_changed();
                self.scope = on;
            }
            Action::LevelLoad => {
                let word = self.level_modal.input.to_string();
                // Empty clears the level; otherwise only words the game accepts load.
                if word.is_empty() || self.db.level_problem(&word).is_none() {
                    self.ask_level(&word);
                }
            }
            Action::LevelClear => self.ask_level(""),
            Action::LevelFresh | Action::LevelKeep => {
                if let Some((word, _)) = self.confirm_level.take() {
                    self.load_level(&word, action == Action::LevelKeep);
                }
            }
            Action::LevelProceed => {
                if let Some((word, _)) = self.confirm_level.take() {
                    self.ask_used(&word);
                }
            }
            Action::UsedAdd => {
                // No rack letters spent, no level rules applied.
                if let Some((id, _)) = self.db.get(&self.used_modal.input) {
                    self.built.used.push(id);
                    self.used_modal.cursor = self.built.used.len() - 1;
                    self.used_modal.input.clear();
                    self.used_changed();
                    self.refresh();
                }
            }
            Action::Tile(i) => {
                self.perform(Action::UsedRow(i));
                let words = if self.on_loadout() { &self.built.loadout } else { &self.built.used };
                if let Some(&id) = words.get(i) {
                    self.open_word(id);
                }
            }
            Action::UsedAt(i) => {
                self.perform(Action::Open(Popup::Used));
                self.perform(Action::UsedRow(i));
            }
            Action::UsedRow(i) if self.on_loadout() => self.loadout_modal.cursor = i.min(LOADOUT_MAX - 1),
            Action::UsedRow(i) => self.used_modal.cursor = i,
            Action::UsedRemove if self.on_loadout() => {
                let at = self.loadout_modal.cursor;
                if at < self.built.loadout.len() {
                    self.edit_loadout(|loadout| {
                        loadout.remove(at);
                    });
                }
            }
            Action::UsedClear if self.on_loadout() => self.edit_loadout(Vec::clear),
            Action::UsedRemove => {
                if self.used_modal.cursor < self.built.used.len() {
                    let id = self.built.used.remove(self.used_modal.cursor);
                    // Removed by hand: no longer Undo's to take back.
                    if let Some(at) = self.undo.iter().rposition(|(built, _)| *built == id) {
                        self.undo.remove(at);
                    }
                    self.used_changed();
                    self.refresh();
                }
            }
            Action::UsedClear => {
                self.built.used.clear();
                self.undo.clear();
                self.used_changed();
                self.refresh();
            }
            Action::Word(id) => self.open_word(id),
            Action::Pick(row) => self.pick_building(row),
            Action::LevelOf(id) => {
                let word = self.unit(id).word.to_uppercase();
                self.level_modal.input.set(&word);
                self.level_modal.offset = 0;
                self.popup = Some(Popup::Level);
                self.back.clear();
            }
            Action::Rack(rows, n) => self.open_rack(rows, n),
            Action::History(step) => self.history_step(step),
            Action::Table(kind, id) => self.open_table(kind, id),
            Action::WordTab(tab) => self.turn(tab),
            Action::Quest(at) => self.open_quest_at(at),
            Action::QuestSearch => self.hunt_quest(),
            Action::QuestDone => self.finish_quest(),
        }
    }

    pub(super) fn view_action(&self, row: usize) -> Action {
        if self.split.on {
            return SplitSort::ALL.get(row).map_or(Action::ToggleReverse, |sort| Action::SetSplitSort(*sort));
        }
        SORTS.get(row).map_or(Action::ToggleReverse, |sort| Action::SetSort(*sort))
    }

    pub(super) fn on_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        // Only typing into the boxes can go ahead of a search that is owed.
        let typing = self.popup.is_none()
            && !self.confirm_quit
            && !ctrl
            && matches!(key.code, KeyCode::Char(_) | KeyCode::Backspace);
        if self.stale && !typing {
            let held = self.held;
            self.settle();
            self.held = held;
        }
        if ctrl && key.code == KeyCode::Char('q') {
            return self.perform(Action::Quit);
        }
        // ^C asks first; Enter, Y or ^C again quits, anything else carries on.
        if self.confirm_quit {
            let yes = matches!(key.code, KeyCode::Enter | KeyCode::Char('y' | 'Y'))
                || (ctrl && key.code == KeyCode::Char('c'));
            return self.perform(if yes { Action::Quit } else { Action::Close });
        }
        if ctrl && key.code == KeyCode::Char('c') {
            self.confirm_quit = true;
            return;
        }
        // A level waiting to load: Enter goes on, K keeps the used words, anything else calls it off.
        if let Some((_, ask)) = &self.confirm_level {
            return self.perform(match (ask, key.code) {
                (Ask::Loadout, KeyCode::Enter) => Action::LevelProceed,
                (Ask::Used, KeyCode::Enter | KeyCode::Char('c' | 'C')) => Action::LevelFresh,
                (Ask::Used, KeyCode::Char('k' | 'K')) => Action::LevelKeep,
                _ => Action::Close,
            });
        }
        if self.quest_open.is_some() {
            return self.key_quest(key.code);
        }
        self.copied = None;
        let Some(popup) = self.popup else { return self.key_main(key) };
        if key.code == KeyCode::Esc {
            return self.perform(Action::Close);
        }
        match popup {
            Popup::Help => self.key_help(key.code),
            Popup::Level => self.key_level(key),
            Popup::Search => self.key_search(key.code, ctrl),
            Popup::Options => match key.code {
                KeyCode::Up => self.options_cursor = self.options_cursor.saturating_sub(1),
                KeyCode::Down => self.options_cursor = (self.options_cursor + 1).min(OPTIONS.len() - 1),
                KeyCode::Enter | KeyCode::Char(' ') => {
                    if let Some(&option) = OPTIONS.get(self.options_cursor) {
                        self.perform(option);
                    }
                }
                _ => {}
            },
            Popup::View => self.key_sort(key.code),
            Popup::Used => self.key_used(key),
            Popup::Loadout => self.key_loadout(key),
            Popup::Word if ctrl && key.code == KeyCode::Char('r') => {
                self.perform(Action::Open(Popup::Search));
            }
            Popup::Word => self.key_word(key.code),
        }
    }

    /// Keys of the main screen: shortcuts, the focused text box, the word list.
    fn key_main(&mut self, key: KeyEvent) {
        let code = key.code;
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        let cmd = key.modifiers.contains(KeyModifiers::SUPER);
        let shortcut = match code {
            KeyCode::Char('l') if ctrl => Some(Popup::Level),
            KeyCode::Char('r') if ctrl => Some(Popup::Search),
            KeyCode::Char('k') if ctrl => Some(Popup::View),
            KeyCode::Char('o') if ctrl => Some(Popup::Options),
            KeyCode::Char('t') if ctrl => Some(Popup::Used),
            KeyCode::Char('d') if ctrl => Some(Popup::Loadout),
            KeyCode::Char('g') if ctrl => Some(Popup::Help),
            KeyCode::F(1) => Some(Popup::Help),
            _ => None,
        };
        if let Some(popup) = shortcut {
            return self.perform(Action::Open(popup));
        }
        if ctrl && code == KeyCode::Char('y') {
            return self.perform(Action::Talents);
        }
        if ctrl && code == KeyCode::Char('x') {
            return self.perform(Action::Quest(0));
        }
        // Keys of the list and the panes, which the text box would otherwise take.
        match code {
            KeyCode::Char('z') if ctrl => return self.perform(Action::Undo),
            KeyCode::Char('s') if ctrl => return self.perform(Action::ToggleSplit),
            KeyCode::Tab | KeyCode::BackTab => {
                let step = if code == KeyCode::Tab { Focus::next } else { Focus::previous };
                let to = step(self.inputs.focus);
                // Rack mode has no Off by box.
                let skip = self.split.on && to == Focus::Missing;
                return self.inputs.focus = if skip { step(to) } else { to };
            }
            // Shift scrolls the Details pane; its offset is clamped when drawn.
            // Shift with left or right turns the box under Details over.
            KeyCode::Left | KeyCode::Right if shift && !ctrl && !alt => {
                return self.perform(Action::Side(self.split.side.other()));
            }
            // With Command to either end of the list, with Option a page.
            KeyCode::Up if cmd => return self.list.selected = 0,
            KeyCode::Down if cmd => return self.list.selected = self.list_len().saturating_sub(1),
            KeyCode::Up if alt => return self.move_by(-rows(self.list.page)),
            KeyCode::Down if alt => return self.move_by(rows(self.list.page)),
            KeyCode::Up if shift => return self.detail.offset = self.detail.offset.saturating_sub(1),
            KeyCode::Down if shift => return self.detail.offset = self.detail.offset.saturating_add(1),
            KeyCode::Up => return self.move_by(-1),
            KeyCode::Down => return self.move_by(1),
            KeyCode::PageUp => return self.move_by(-rows(self.list.page)),
            KeyCode::PageDown => return self.move_by(rows(self.list.page)),
            KeyCode::Home => return self.list.selected = 0,
            KeyCode::End => return self.list.selected = self.list_len().saturating_sub(1),
            KeyCode::Enter => return self.perform(Action::Build),
            _ => {}
        }
        match self.inputs.field_mut().edit(key) {
            Edit::Changed => return self.refresh(),
            Edit::Moved => return,
            Edit::Ignored => {}
        }
        if let KeyCode::Char(c) = code
            && !ctrl
            && !alt
            && let Some(c) = self.inputs.focus.accept(c)
        {
            // The allowance is a single digit: a new one replaces it.
            if self.inputs.focus == Focus::Missing {
                self.inputs.missing.clear();
            }
            self.inputs.field_mut().insert(c);
            self.refresh();
        }
    }

    /// The level modal: Enter loads the level typed, the arrows scroll its preview.
    fn key_level(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        // The preview's offset is clamped when drawn.
        let offset = &mut self.level_modal.offset;
        match key.code {
            KeyCode::Enter => return self.perform(Action::LevelLoad),
            KeyCode::Char('x') if ctrl => return self.perform(Action::LevelClear),
            KeyCode::Char('d') if ctrl => return self.perform(Action::Open(Popup::Loadout)),
            KeyCode::Char('y') if ctrl => return self.perform(Action::Talents),
            KeyCode::Up => return *offset = offset.saturating_sub(1),
            KeyCode::Down => return *offset = offset.saturating_add(1),
            KeyCode::PageUp => return *offset = offset.saturating_sub(10),
            KeyCode::PageDown => return *offset = offset.saturating_add(10),
            _ => {}
        }
        if Self::type_word(&mut self.level_modal.input, key) {
            // A new word is read from its top.
            self.level_modal.offset = 0;
        }
    }

    /// Types into a box that takes one word, in capitals. True if the word changed.
    pub(super) fn type_word(input: &mut super::field::TextField, key: KeyEvent) -> bool {
        match (input.edit(key), key.code) {
            (Edit::Changed, _) => true,
            (Edit::Ignored, KeyCode::Char(c))
                if c.is_ascii_alphabetic()
                    && !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                input.insert(c.to_ascii_uppercase());
                true
            }
            (Edit::Moved | Edit::Ignored, _) => false,
        }
    }

    fn key_search(&mut self, code: KeyCode, ctrl: bool) {
        if ctrl && code == KeyCode::Char('y') {
            return self.perform(Action::CopySearch);
        }
        if ctrl && code == KeyCode::Char('x') {
            return self.perform(Action::SearchReset(self.scope));
        }
        if matches!(code, KeyCode::Tab | KeyCode::BackTab) {
            let tabs = self.search_tabs();
            let at = tabs.iter().position(|tab| *tab == self.form.tab).unwrap_or(0);
            // Round and round.
            let to = (at + if code == KeyCode::Tab { 1 } else { tabs.len() - 1 }) % tabs.len();
            return self.perform(Action::SearchTab(tabs.get(to).copied().unwrap_or_default()));
        }
        self.keep_search_cursor();
        // The Level tab is one list, its fields among its tick boxes.
        if self.form.tab == search::Tab::Level && matches!(code, KeyCode::Up | KeyCode::Down) {
            let stops: Vec<usize> =
                search::level_rows().into_iter().filter_map(search::Row::cursor).collect();
            let at = stops.iter().position(|stop| *stop == self.form.cursor).unwrap_or(0);
            let next = stepped(at, if code == KeyCode::Up { -1 } else { 1 }, stops.len());
            self.form.cursor = stops.get(next).copied().unwrap_or(self.form.cursor);
            return;
        }
        let ((first, end), (cells, across)) = (self.search_rows(), self.search_grid());
        let total = SEARCH_ROWS + cells;
        let at = self.form.cursor;
        // Past the fields the cursor is on the grid of tick boxes.
        let cell = at.checked_sub(SEARCH_ROWS);
        match (code, cell) {
            (KeyCode::Enter | KeyCode::Char(' '), Some(i)) => self.toggle_stat(i),
            (KeyCode::Enter, None) => self.perform(Action::Close),
            (KeyCode::Up, Some(i)) if i >= across => self.form.cursor = at - across,
            (KeyCode::Up, Some(_)) => self.form.cursor = end - 1,
            (KeyCode::Up, None) => self.form.cursor = at.saturating_sub(1).max(first),
            (KeyCode::Down, Some(_)) => self.form.cursor = stepped(at, rows(across), total),
            // From the last field down is the grid.
            (KeyCode::Down, None) if at + 1 >= end => {
                self.form.cursor = if cells > 0 { SEARCH_ROWS } else { at }
            }
            (KeyCode::Down, None) => self.form.cursor = at + 1,
            (KeyCode::Right, Some(_)) => self.form.cursor = stepped(at, 1, total),
            (KeyCode::Left, Some(_)) => self.form.cursor = (at - 1).max(SEARCH_ROWS),
            (KeyCode::Left, None) => self.adjust_search(at, Step::Back),
            (KeyCode::Right | KeyCode::Char(' '), None) => self.adjust_search(at, Step::Forward),
            (KeyCode::Backspace | KeyCode::Delete, None) if FIELDS.get(at) == Some(&Field::Required) => {
                self.scoped_mut().rules.required = None;
                self.search_changed();
            }
            (KeyCode::Backspace | KeyCode::Delete, None) if FIELDS.get(at) == Some(&Field::LevelStarts) => {
                self.scoped_mut().level.starts = None;
                self.search_changed();
            }
            (KeyCode::Backspace | KeyCode::Delete, None) if FIELDS.get(at) == Some(&Field::LevelCurse) => {
                self.scoped_mut().level.curse = None;
                self.search_changed();
            }
            (KeyCode::Char(c), None) if !ctrl => self.type_search(c),
            _ => {}
        }
    }

    fn key_sort(&mut self, code: KeyCode) {
        match code {
            KeyCode::Up => self.sort_cursor = stepped(self.sort_cursor, -1, self.view_rows()),
            KeyCode::Down => self.sort_cursor = stepped(self.sort_cursor, 1, self.view_rows()),
            KeyCode::Char(' ') => self.perform(self.view_action(self.sort_cursor)),
            KeyCode::Enter => {
                self.perform(self.view_action(self.sort_cursor));
                self.popup = None;
            }
            _ => {}
        }
    }

    fn key_used(&mut self, key: KeyEvent) {
        // In the grid Option with left or right turns the page, however it is sent.
        let key = if self.grid_used { crate::term::word_arrow(key) } else { key };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && key.code == KeyCode::Char('b') {
            return self.perform(Action::SwapView);
        }
        let (modal, len) = (&mut self.used_modal, self.built.used.len());
        // The arrows move over the page as it lies. Only left from its left
        // edge and right from its right turn it, to the same row of the next.
        let (across, down) = if self.grid_used { (modal.across.max(1), modal.down.max(1)) } else { (1, len) };
        let (at, per, last) = (modal.cursor, across * down, len.saturating_sub(1));
        let (first, row, column) = (at / per.max(1) * per, at % per.max(1) / across, at % across);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let cmd = key.modifiers.contains(KeyModifiers::SUPER);
        // With Option a page at a time, with Command to the first or the last:
        // the grid's pages lie side by side, a table's one under the other.
        let turn = match (key.code, self.grid_used) {
            (KeyCode::Left, true) | (KeyCode::Up, false) => Some(false),
            (KeyCode::Right, true) | (KeyCode::Down, false) => Some(true),
            _ => None,
        };
        if let Some(forward) = turn.filter(|_| alt || cmd) {
            let per = if self.grid_used { per } else { 10 };
            modal.cursor = paged(at, len, per, forward, cmd);
            return;
        }
        match key.code {
            KeyCode::Up if row > 0 => modal.cursor = at - across,
            KeyCode::Down if row + 1 < down && at + across < len => modal.cursor = at + across,
            // From over a last row that is short, down goes to its end.
            KeyCode::Down if row + 1 < down && first + (row + 1) * across < len => modal.cursor = last,
            KeyCode::Up | KeyCode::Down => {}
            KeyCode::Left if self.grid_used => {
                if column > 0 {
                    modal.cursor = at - 1;
                } else if first > 0 {
                    modal.cursor = first - per + row * across + across - 1;
                }
            }
            KeyCode::Right if self.grid_used => {
                if column + 1 < across {
                    modal.cursor = (at + 1).min(last);
                } else if first + per < len {
                    modal.cursor = (first + per + row * across).min(last);
                }
            }
            // Delete is for the list; Backspace only ever edits the box.
            KeyCode::Delete => self.perform(Action::UsedRemove),
            KeyCode::Char('x') if ctrl => self.perform(Action::UsedClear),
            KeyCode::Enter if !modal.input.is_empty() => self.perform(Action::UsedAdd),
            // A tile opens its word.
            KeyCode::Enter if len > 0 => {
                let at = modal.cursor;
                self.perform(Action::Tile(at));
            }
            KeyCode::Enter => self.perform(Action::Close),
            _ => {
                Self::type_word(&mut modal.input, key);
            }
        }
    }

    pub(super) fn on_mouse(&mut self, mouse: MouseEvent) {
        if self.stale {
            let held = self.held;
            self.settle();
            self.held = held;
        }
        let at = Position::new(mouse.column, mouse.row);
        // Turned sideways, or with Shift, the wheel scrolls the text box under
        // it: what it shows, not where its cursor is.
        let shift = mouse.modifiers.contains(KeyModifiers::SHIFT);
        let sideways = match mouse.kind {
            MouseEventKind::ScrollLeft => Some(-1),
            MouseEventKind::ScrollRight => Some(1),
            MouseEventKind::ScrollUp if shift => Some(-1),
            MouseEventKind::ScrollDown if shift => Some(1),
            _ => None,
        };
        if let Some(way) = sideways {
            match self.scrolls.at_where(at, |pane| matches!(pane, Pane::Field { .. } | Pane::Strip(_))) {
                Some(Pane::Field { of, room, step }) => {
                    self.typed_mut(of).scroll_by(way * step, usize::from(room));
                }
                // No further than its end: it is held to that when it is drawn.
                Some(Pane::Strip(id)) => {
                    let offset = self.strips.entry(id).or_default();
                    *offset = offset.saturating_add_signed(i16::try_from(way * 3).unwrap_or(0));
                }
                _ => {}
            }
            return;
        }
        let delta: isize = match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let hit = self.hits.at(at);
                self.copied = None;
                if let Some(action) = hit {
                    self.perform(action);
                }
                return;
            }
            MouseEventKind::Moved if self.popup == Some(Popup::Search) => {
                // Pointing at a row selects it, so typing sets its value.
                match self.hits.at(at) {
                    Some(Action::SearchRow(i) | Action::SearchAdjust(i, _)) => self.form.cursor = i,
                    Some(Action::StatToggle(i)) => self.form.cursor = SEARCH_ROWS + i,
                    _ => {}
                }
                return;
            }
            MouseEventKind::ScrollUp => -3,
            MouseEventKind::ScrollDown => 3,
            _ => return,
        };
        // The wheel acts on the pane under the pointer. Offsets are clamped when drawn.
        let upright = |pane: &Pane| !matches!(pane, Pane::Field { .. } | Pane::Strip(_));
        let Some(pane) = self.scrolls.at_where(at, upright) else { return };
        let partners = self.partner_data().map_or(0, |d| d.order.len());
        let moved = |cursor: usize, len: usize| stepped(cursor, delta, len);
        match pane {
            Pane::List => self.move_by(delta),
            Pane::Detail => self.detail.offset = moved(self.detail.offset, usize::MAX),
            Pane::BonusBox if self.split.side == TableKind::Splits => {
                let len = self.split.beside.as_ref().map_or(0, |beside| beside.rows.len());
                self.split.beside_offset = moved(self.split.beside_offset, len);
            }
            Pane::BonusBox => self.bonus_box_offset = moved(self.bonus_box_offset, partners),
            Pane::Table => {
                // The wheel moves the table's cursor. Clamped when drawn.
                if let Some(cursor) = self.word.as_mut().and_then(super::word::WordModal::cursor) {
                    *cursor = moved(*cursor, usize::MAX);
                }
            }
            Pane::WordDetail | Pane::WordBonuses | Pane::WordSplits => {
                if let Some(word) = &mut self.word {
                    // Clamped when drawn.
                    let offset = match pane {
                        Pane::WordDetail => word.detail(),
                        Pane::WordBonuses => Some(&mut word.bonuses),
                        _ => Some(&mut word.splits_offset),
                    };
                    if let Some(offset) = offset {
                        *offset = moved(*offset, usize::MAX);
                    }
                }
            }
            Pane::WordsModal if self.on_loadout() => self.move_pick(delta),
            // A row of tiles at a time.
            Pane::WordsModal if self.grid_used => {
                let row = delta.signum() * rows(self.used_modal.across.max(1));
                self.used_modal.cursor = stepped(self.used_modal.cursor, row, self.built.used.len());
            }
            Pane::WordsModal => self.used_modal.cursor = moved(self.used_modal.cursor, self.built.used.len()),
            Pane::Field { .. } | Pane::Strip(_) => {}
            Pane::UsedDetail => {
                self.used_modal.detail.offset = moved(self.used_modal.detail.offset, usize::MAX);
            }
            Pane::SearchModal => self.form.offset = moved(self.form.offset, usize::MAX),
            Pane::HelpModal => self.help_offset = moved(self.help_offset, usize::MAX),
            Pane::LevelModal => {
                self.level_modal.offset = cells(moved(usize::from(self.level_modal.offset), usize::MAX));
            }
        }
    }
}
