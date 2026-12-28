//! The one text box, shared by every place that takes typing: its text, its
//! cursor and the editing keys.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::ops::Deref;

/// What a key did to a text box.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Edit {
    /// Not an editing key.
    Ignored,
    /// Only the cursor moved, or nothing did.
    Moved,
    Changed,
}

/// A line of ASCII text and the cursor in it.
#[derive(Clone, Default, Debug)]
pub(super) struct TextField {
    text: String,
    /// Where typing goes: 0 is before the first character.
    cursor: usize,
}

impl Deref for TextField {
    type Target = str;

    fn deref(&self) -> &str {
        &self.text
    }
}

impl PartialEq<&str> for TextField {
    fn eq(&self, other: &&str) -> bool {
        self.text == *other
    }
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

impl TextField {
    pub(super) fn as_str(&self) -> &str {
        &self.text
    }

    /// Replaces the text and puts the cursor at its end.
    pub(super) fn set(&mut self, text: &str) {
        self.text = text.chars().filter(char::is_ascii).collect();
        self.cursor = self.text.len();
    }

    pub(super) fn clear(&mut self) {
        self.set("");
    }

    /// Types a character at the cursor.
    pub(super) fn insert(&mut self, c: char) {
        if c.is_ascii() && !c.is_ascii_control() {
            self.text.insert(self.cursor, c);
            self.cursor += 1;
        }
    }

    /// Adds text at the end, leaving the cursor where it is in the text.
    pub(super) fn append(&mut self, text: &str) {
        let at_end = self.cursor == self.text.len();
        self.text.extend(text.chars().filter(char::is_ascii));
        if at_end {
            self.cursor = self.text.len();
        }
    }

    /// Takes the first `c` out of the text; false if there is none.
    pub(super) fn take(&mut self, c: char) -> bool {
        let Some(at) = self.text.find(c) else { return false };
        self.text.remove(at);
        if at < self.cursor {
            self.cursor -= 1;
        }
        true
    }

    /// The start of the word at or before the cursor.
    fn word_start(&self) -> usize {
        let before = self.text.as_bytes().iter().take(self.cursor).rev();
        let gap = before.clone().take_while(|&&b| !is_word(b)).count();
        let word = before.skip(gap).take_while(|&&b| is_word(b)).count();
        self.cursor - gap - word
    }

    /// The end of the word at or after the cursor.
    fn word_end(&self) -> usize {
        let after = self.text.as_bytes().iter().skip(self.cursor);
        let gap = after.clone().take_while(|&&b| !is_word(b)).count();
        let word = after.skip(gap).take_while(|&&b| is_word(b)).count();
        self.cursor + gap + word
    }

    /// The editing keys: arrows, Home and End, Backspace and Delete, by word
    /// with Option or Control and by line with Command, plus the shell's
    /// ^A ^E ^W ^U and Option-B, -F and -D. Terminals send the Mac's Command
    /// and Option combinations as these.
    pub(super) fn edit(&mut self, key: KeyEvent) -> Edit {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let line = key.modifiers.contains(KeyModifiers::SUPER);
        let word = ctrl || alt;
        let (len, at) = (self.text.len(), self.cursor);
        let (to, delete) = match key.code {
            KeyCode::Left if line => (0, false),
            KeyCode::Left if word => (self.word_start(), false),
            KeyCode::Left => (at.saturating_sub(1), false),
            KeyCode::Right if line => (len, false),
            KeyCode::Right if word => (self.word_end(), false),
            KeyCode::Right => ((at + 1).min(len), false),
            KeyCode::Home => (0, false),
            KeyCode::End => (len, false),
            KeyCode::Char('a') if ctrl => (0, false),
            KeyCode::Char('e') if ctrl => (len, false),
            KeyCode::Char('b') if alt => (self.word_start(), false),
            KeyCode::Char('f') if alt => (self.word_end(), false),
            KeyCode::Backspace if line => (0, true),
            KeyCode::Backspace if word => (self.word_start(), true),
            KeyCode::Backspace => (at.saturating_sub(1), true),
            KeyCode::Char('u') if ctrl => (0, true),
            // Control-Backspace arrives as ^H in most terminals.
            KeyCode::Char('w' | 'h') if ctrl => (self.word_start(), true),
            KeyCode::Delete if line => (len, true),
            KeyCode::Delete if word => (self.word_end(), true),
            KeyCode::Delete => ((at + 1).min(len), true),
            KeyCode::Char('d') if alt => (self.word_end(), true),
            _ => return Edit::Ignored,
        };
        if !delete {
            self.cursor = to;
            return Edit::Moved;
        }
        let (from, until) = (at.min(to), at.max(to));
        if from == until {
            return Edit::Moved;
        }
        self.text.replace_range(from..until, "");
        self.cursor = from;
        Edit::Changed
    }

    /// The part of the text a box `room` cells wide shows, and the cursor's
    /// column in it. A text too long for the box scrolls to keep the cursor in view.
    pub(super) fn view(&self, room: usize) -> (&str, usize) {
        let len = self.text.len();
        let start = len.saturating_sub(room).min(self.cursor.saturating_sub(room / 2));
        let end = (start + room).min(len);
        (self.text.get(start..end).unwrap_or(""), self.cursor - start)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(field: &mut TextField, code: KeyCode, modifiers: KeyModifiers) -> Edit {
        field.edit(KeyEvent::new(code, modifiers))
    }

    #[test]
    fn typing_at_the_cursor() {
        let mut f = TextField::default();
        f.set("len > 3");
        assert_eq!(key(&mut f, KeyCode::Home, KeyModifiers::NONE), Edit::Moved);
        f.insert('x');
        assert_eq!(f, "xlen > 3");
        key(&mut f, KeyCode::Right, KeyModifiers::NONE);
        assert_eq!(key(&mut f, KeyCode::Backspace, KeyModifiers::NONE), Edit::Changed);
        assert_eq!(key(&mut f, KeyCode::Delete, KeyModifiers::NONE), Edit::Changed);
        assert_eq!(f, "xn > 3");
        // Nothing left of the start to delete.
        key(&mut f, KeyCode::Char('a'), KeyModifiers::CONTROL);
        assert_eq!(key(&mut f, KeyCode::Backspace, KeyModifiers::NONE), Edit::Moved);
        assert_eq!(key(&mut f, KeyCode::Tab, KeyModifiers::NONE), Edit::Ignored);
    }

    #[test]
    fn by_word_and_by_line() {
        let mut f = TextField::default();
        f.set("len >= 6 and vowels = 0");
        // Option-Left as either of the two ways terminals send it.
        key(&mut f, KeyCode::Left, KeyModifiers::ALT);
        key(&mut f, KeyCode::Char('b'), KeyModifiers::ALT);
        assert_eq!(f.cursor, "len >= 6 and ".len());
        assert_eq!(key(&mut f, KeyCode::Backspace, KeyModifiers::ALT), Edit::Changed);
        assert_eq!(f, "len >= 6 vowels = 0");
        key(&mut f, KeyCode::Char('f'), KeyModifiers::ALT);
        assert_eq!(f.cursor, "len >= 6 vowels".len());
        // Command-Backspace, sent as ^U, deletes back to the start.
        key(&mut f, KeyCode::Char('u'), KeyModifiers::CONTROL);
        assert_eq!(f, " = 0");
        key(&mut f, KeyCode::Char('e'), KeyModifiers::CONTROL);
        key(&mut f, KeyCode::Char('w'), KeyModifiers::CONTROL);
        assert_eq!(f, " = ");
    }

    #[test]
    fn letters_leave_and_return() {
        let mut f = TextField::default();
        f.set("SOUP");
        key(&mut f, KeyCode::Left, KeyModifiers::NONE);
        assert!(f.take('O') && !f.take('X'));
        assert_eq!((f.as_str(), f.cursor), ("SUP", 2));
        f.append("O");
        assert_eq!((f.as_str(), f.cursor), ("SUPO", 2));
    }

    #[test]
    fn long_text_scrolls_with_the_cursor() {
        let mut f = TextField::default();
        f.set("abcdefghij");
        assert_eq!(f.view(20), ("abcdefghij", 10));
        // At the end the box shows the tail.
        assert_eq!(f.view(4), ("ghij", 4));
        key(&mut f, KeyCode::Home, KeyModifiers::NONE);
        assert_eq!(f.view(4), ("abcd", 0));
    }
}
