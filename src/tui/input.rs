//! Keyboard and mouse handling. Both end in `App::perform`.

use super::field::Edit;
use super::layout::{cells, stepped};
use super::search::{FIELDS, Field, SEARCH_ROWS, STAT_COLUMNS};
use super::{Action, App, Focus, Pane, Popup, SORTS, VIEW_ROWS};
use crate::filter::Search;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Position;
use std::io;

/// Puts `text` on the clipboard: `pbcopy` where there is one, else the
/// terminal's own clipboard escape (OSC 52).
#[cfg(not(test))]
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
            Focus::Glob => (c.is_ascii_alphabetic() || c == '*' || c == '?').then(|| c.to_ascii_lowercase()),
            Focus::Condition => (c.is_ascii() && !c.is_ascii_control()).then_some(c),
        }
    }
}

impl App {
    /// Does what a click or a key asked for.
    fn perform(&mut self, action: Action) {
        match action {
            Action::Nothing => {}
            // The quit question sits on top of whatever else is open.
            Action::Close if self.confirm_quit => self.confirm_quit = false,
            Action::Close => self.popup = self.back.take(),
            Action::Quit => self.quit = true,
            Action::Undo => self.undo_build(),
            Action::Open(p) => {
                if p == Popup::Level {
                    let word = self.level.as_ref().map(|l| l.word.clone()).unwrap_or_default();
                    self.level_modal.input.set(&word);
                    self.level_modal.offset = 0;
                }
                if p == Popup::Help {
                    self.help_offset = 0;
                }
                // The loadout opened from the level goes back to it.
                self.back = (p == Popup::Loadout && self.popup == Some(Popup::Level)).then_some(Popup::Level);
                if p == Popup::Bonuses {
                    self.update_partners();
                }
                if p == Popup::View {
                    self.sort_cursor = SORTS.iter().position(|k| *k == self.sort).unwrap_or(0);
                }
                self.popup = Some(p);
            }
            Action::Focus(f) => self.inputs.focus = f,
            Action::SelectRow(i) => self.list.selected = i.min(self.list.ids.len().saturating_sub(1)),
            Action::Build => {
                if let Some(id) = self.selected_id() {
                    self.build(id);
                }
            }
            Action::SetSort(s) => {
                self.sort = s;
                self.refresh();
            }
            Action::ToggleBuiltOnly => {
                self.built.only = !self.built.only && !self.built.best.is_empty();
                self.refresh();
            }
            Action::SearchRow(i) => self.form.cursor = i,
            Action::SearchAdjust(i, up) => self.adjust_search(i, up),
            Action::StatToggle(i) => self.toggle_stat(i),
            Action::ToggleBudget => self.show_budget = !self.show_budget,
            Action::SearchPick(row, option) => self.pick(row, option),
            Action::CopySearch => {
                let sql = self.search_text();
                // "Copied" only shows if it was.
                self.copied = to_clipboard(&sql).is_ok().then_some(sql);
            }
            Action::SearchReset => {
                self.search = Search::default();
                self.refresh();
            }
            Action::LevelLoad => {
                let word = self.level_modal.input.to_string();
                // Empty clears the level; otherwise only words the game accepts load.
                if word.is_empty() || self.db.level_problem(&word).is_none() {
                    self.load_level(&word);
                }
            }
            Action::LevelClear => self.load_level(""),
            Action::UsedAdd => {
                if self.on_loadout() {
                    let word = self.loadout_modal.input.to_string();
                    if let (None, Some((id, _))) = (self.loadout_problem(&word), self.db.get(&word)) {
                        self.built.loadout.push(id);
                        self.loadout_modal.cursor = self.built.loadout.len() - 1;
                        self.loadout_modal.input.clear();
                        self.loadout_changed();
                    }
                }
                // No rack letters spent, no level rules applied.
                else if let Some((id, _)) = self.db.get(&self.used_modal.input) {
                    self.built.used.push(id);
                    self.used_modal.cursor = self.built.used.len() - 1;
                    self.used_modal.input.clear();
                    self.used_changed();
                    self.refresh();
                }
            }
            Action::UsedRow(i) if self.on_loadout() => self.loadout_modal.cursor = i,
            Action::UsedRow(i) => self.used_modal.cursor = i,
            Action::UsedRemove if self.on_loadout() => {
                if self.loadout_modal.cursor < self.built.loadout.len() {
                    self.built.loadout.remove(self.loadout_modal.cursor);
                    self.loadout_changed();
                }
            }
            Action::UsedClear if self.on_loadout() => {
                self.built.loadout.clear();
                self.loadout_changed();
            }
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
            Action::BonusRow(i) => self.bonus_modal.cursor = i,
            Action::BonusOpenAt(i) => {
                self.update_partners();
                self.bonus_modal.cursor = i;
                self.popup = Some(Popup::Bonuses);
            }
        }
    }

    pub(super) fn view_action(row: usize) -> Action {
        match SORTS.get(row) {
            Some(sort) => Action::SetSort(*sort),
            None => Action::ToggleBuiltOnly,
        }
    }

    pub(super) fn on_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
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
        self.copied = None;
        let Some(popup) = self.popup else { return self.key_main(key) };
        if key.code == KeyCode::Esc {
            return self.perform(Action::Close);
        }
        match popup {
            Popup::Help => self.key_help(key.code),
            Popup::Level => self.key_level(key),
            Popup::Search => self.key_search(key.code, ctrl),
            Popup::Options => {
                if matches!(key.code, KeyCode::Enter | KeyCode::Char(' ')) {
                    self.perform(Action::ToggleBudget);
                }
            }
            Popup::View => self.key_sort(key.code),
            Popup::Used | Popup::Loadout => self.key_used(key),
            Popup::Bonuses => self.key_bonuses(key.code),
        }
    }

    /// Keys of the main screen: shortcuts, the focused text box, the word list.
    fn key_main(&mut self, key: KeyEvent) {
        let code = key.code;
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        let shortcut = match code {
            KeyCode::Char('l') if ctrl => Some(Popup::Level),
            KeyCode::Char('r') if ctrl => Some(Popup::Search),
            KeyCode::Char('k') if ctrl => Some(Popup::View),
            KeyCode::Char('o') if ctrl => Some(Popup::Options),
            KeyCode::Char('t') if ctrl => Some(Popup::Used),
            KeyCode::Char('d') if ctrl => Some(Popup::Loadout),
            KeyCode::Char('p') if ctrl => Some(Popup::Bonuses),
            KeyCode::Char('g') if ctrl => Some(Popup::Help),
            KeyCode::F(1) => Some(Popup::Help),
            _ => None,
        };
        if let Some(popup) = shortcut {
            return self.perform(Action::Open(popup));
        }
        // Keys of the list and the panes, which the text box would otherwise take.
        match code {
            KeyCode::Char('z') if ctrl => return self.perform(Action::Undo),
            KeyCode::Tab => return self.inputs.focus = self.inputs.focus.next(),
            KeyCode::BackTab => return self.inputs.focus = self.inputs.focus.previous(),
            // Shift scrolls the Details pane; its offset is clamped when drawn.
            KeyCode::Up if shift => return self.detail.offset = self.detail.offset.saturating_sub(1),
            KeyCode::Down if shift => return self.detail.offset = self.detail.offset.saturating_add(1),
            KeyCode::Up => return self.move_by(-1),
            KeyCode::Down => return self.move_by(1),
            KeyCode::PageUp => return self.move_by(-rows(self.list.page)),
            KeyCode::PageDown => return self.move_by(rows(self.list.page)),
            KeyCode::Home => return self.list.selected = 0,
            KeyCode::End => return self.list.selected = self.list.ids.len().saturating_sub(1),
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

    /// The help: the arrows scroll it, any other key closes it.
    fn key_help(&mut self, code: KeyCode) {
        // The offset is clamped when drawn.
        let offset = &mut self.help_offset;
        match code {
            KeyCode::Up => *offset = offset.saturating_sub(1),
            KeyCode::Down => *offset = offset.saturating_add(1),
            KeyCode::PageUp => *offset = offset.saturating_sub(10),
            KeyCode::PageDown => *offset = offset.saturating_add(10),
            KeyCode::Home => *offset = 0,
            KeyCode::End => *offset = usize::MAX,
            _ => self.popup = None,
        }
    }

    fn key_level(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        // The preview's offset is clamped when drawn.
        let offset = &mut self.level_modal.offset;
        match key.code {
            KeyCode::Enter => return self.perform(Action::LevelLoad),
            KeyCode::Char('x') if ctrl => return self.perform(Action::LevelClear),
            KeyCode::Char('d') if ctrl => return self.perform(Action::Open(Popup::Loadout)),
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
    fn type_word(input: &mut super::field::TextField, key: KeyEvent) -> bool {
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
            return self.perform(Action::SearchReset);
        }
        let total = SEARCH_ROWS + self.store.stat_columns.len();
        let at = self.form.cursor;
        // Past the fields the cursor is on the grid of stats.
        let stat = at.checked_sub(SEARCH_ROWS);
        match (code, stat) {
            (KeyCode::Enter | KeyCode::Char(' '), Some(i)) => self.toggle_stat(i),
            (KeyCode::Enter, None) => self.popup = None,
            (KeyCode::Up, Some(i)) if i >= STAT_COLUMNS => self.form.cursor = at - STAT_COLUMNS,
            (KeyCode::Up, Some(_)) => self.form.cursor = SEARCH_ROWS - 1,
            (KeyCode::Up, None) => self.form.cursor = stepped(at, -1, total),
            (KeyCode::Down, Some(_)) => self.form.cursor = stepped(at, rows(STAT_COLUMNS), total),
            (KeyCode::Down, None) | (KeyCode::Right, Some(_)) => self.form.cursor = stepped(at, 1, total),
            (KeyCode::Left, Some(_)) => self.form.cursor = (at - 1).max(SEARCH_ROWS),
            (KeyCode::Left, None) => self.adjust_search(at, false),
            (KeyCode::Right | KeyCode::Char(' '), None) => self.adjust_search(at, true),
            (KeyCode::Backspace | KeyCode::Delete, None) if FIELDS.get(at) == Some(&Field::Required) => {
                self.search.rules.required = None;
                self.refresh();
            }
            (KeyCode::Char(c), None) if !ctrl => self.type_search(c),
            _ => {}
        }
    }

    fn key_sort(&mut self, code: KeyCode) {
        match code {
            KeyCode::Up => self.sort_cursor = stepped(self.sort_cursor, -1, VIEW_ROWS),
            KeyCode::Down => self.sort_cursor = stepped(self.sort_cursor, 1, VIEW_ROWS),
            KeyCode::Char(' ') => self.perform(Self::view_action(self.sort_cursor)),
            KeyCode::Enter => {
                self.perform(Self::view_action(self.sort_cursor));
                self.popup = None;
            }
            _ => {}
        }
    }

    fn key_used(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let (modal, len) = if self.on_loadout() {
            (&mut self.loadout_modal, self.built.loadout.len())
        } else {
            (&mut self.used_modal, self.built.used.len())
        };
        match key.code {
            KeyCode::Up => modal.cursor = stepped(modal.cursor, -1, len),
            KeyCode::Down => modal.cursor = stepped(modal.cursor, 1, len),
            // Delete is for the list; Backspace only ever edits the box.
            KeyCode::Delete => self.perform(Action::UsedRemove),
            KeyCode::Char('x') if ctrl => self.perform(Action::UsedClear),
            KeyCode::Enter if !modal.input.is_empty() => self.perform(Action::UsedAdd),
            KeyCode::Enter => self.perform(Action::Close),
            _ => {
                Self::type_word(&mut modal.input, key);
            }
        }
    }

    fn key_bonuses(&mut self, code: KeyCode) {
        let len = self.partner_data().map_or(0, |d| d.order.len());
        let page = rows(self.bonus_modal.page);
        let cursor = &mut self.bonus_modal.cursor;
        match code {
            KeyCode::Up => *cursor = stepped(*cursor, -1, len),
            KeyCode::Down => *cursor = stepped(*cursor, 1, len),
            KeyCode::PageUp => *cursor = stepped(*cursor, -page, len),
            KeyCode::PageDown => *cursor = stepped(*cursor, page, len),
            KeyCode::Home => *cursor = 0,
            KeyCode::End => *cursor = len.saturating_sub(1),
            _ => {}
        }
    }

    pub(super) fn on_mouse(&mut self, mouse: MouseEvent) {
        let at = Position::new(mouse.column, mouse.row);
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
        let Some(pane) = self.scrolls.at(at) else {
            return;
        };
        let partners = self.partner_data().map_or(0, |d| d.order.len());
        let moved = |cursor: usize, len: usize| stepped(cursor, delta, len);
        match pane {
            Pane::List => self.move_by(delta),
            Pane::Detail => self.detail.offset = moved(self.detail.offset, usize::MAX),
            Pane::BonusBox => self.bonus_box_offset = moved(self.bonus_box_offset, partners),
            Pane::BonusModal => self.bonus_modal.cursor = moved(self.bonus_modal.cursor, partners),
            Pane::UsedModal if self.on_loadout() => {
                self.loadout_modal.cursor = moved(self.loadout_modal.cursor, self.built.loadout.len());
            }
            Pane::UsedModal => self.used_modal.cursor = moved(self.used_modal.cursor, self.built.used.len()),
            Pane::SearchModal => self.form.offset = moved(self.form.offset, usize::MAX),
            Pane::HelpModal => self.help_offset = moved(self.help_offset, usize::MAX),
            Pane::LevelModal => {
                self.level_modal.offset = cells(moved(usize::from(self.level_modal.offset), usize::MAX));
            }
        }
    }
}
