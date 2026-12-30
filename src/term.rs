//! The keys and the mouse as the browser hears of them.
//!
//! In a terminal these are crossterm's own. Crossterm can't be built for a
//! page, so there the same few types stand in for it, shaped alike.

#[cfg(feature = "native")]
pub(crate) use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

/// Option with an arrow, as some terminals send it (the Mac's own, with
/// Option as Meta): two escapes and the arrow's letter, which crossterm reads
/// as Esc and two characters typed. Puts the arrow back in their place, with Alt.
#[cfg(feature = "native")]
pub(crate) fn meta_arrows(events: &[Event]) -> Vec<Event> {
    let pressed = |event: &Event| match event {
        Event::Key(key) if key.kind == KeyEventKind::Press && key.modifiers.is_empty() => Some(key.code),
        _ => None,
    };
    let mut out = Vec::with_capacity(events.len());
    let mut rest = events;
    while let [first, tail @ ..] = rest {
        if let [esc, lead, letter, after @ ..] = rest
            && pressed(esc) == Some(KeyCode::Esc)
            && matches!(pressed(lead), Some(KeyCode::Char('[' | 'O')))
        {
            let arrow = match pressed(letter) {
                Some(KeyCode::Char('A')) => Some(KeyCode::Up),
                Some(KeyCode::Char('B')) => Some(KeyCode::Down),
                Some(KeyCode::Char('C')) => Some(KeyCode::Right),
                Some(KeyCode::Char('D')) => Some(KeyCode::Left),
                _ => None,
            };
            if let Some(arrow) = arrow {
                out.push(Event::Key(KeyEvent::new(arrow, KeyModifiers::ALT)));
                rest = after;
                continue;
            }
        }
        out.push(first.clone());
        rest = tail;
    }
    out
}

#[cfg(feature = "native")]
use ratatui::crossterm::event::{Event, KeyEventKind};

#[cfg(all(test, feature = "native"))]
mod tests {
    use super::*;

    #[test]
    fn option_arrows_sent_as_two_escapes() {
        let key = |code| Event::Key(KeyEvent::new(code, KeyModifiers::NONE));
        let typed =
            [key(KeyCode::Char('x')), key(KeyCode::Esc), key(KeyCode::Char('[')), key(KeyCode::Char('B'))];
        let read = meta_arrows(&typed);
        assert_eq!(
            read,
            [key(KeyCode::Char('x')), Event::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::ALT))]
        );
        // Esc on its own, and brackets typed, are left as they are.
        let plain = [key(KeyCode::Esc), key(KeyCode::Char('[')), key(KeyCode::Char('x'))];
        assert_eq!(meta_arrows(&plain), plain);
    }
}

#[cfg(not(feature = "native"))]
pub(crate) use stand_in::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

#[cfg(not(feature = "native"))]
mod stand_in {
    use std::ops::BitOr;

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub(crate) enum KeyCode {
        Char(char),
        F(u8),
        Backspace,
        Enter,
        Left,
        Right,
        Up,
        Down,
        Tab,
        BackTab,
        Delete,
        Home,
        End,
        PageUp,
        PageDown,
        Esc,
        Null,
    }

    /// The modifier keys held, as a set of bits.
    #[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
    pub(crate) struct KeyModifiers(u8);

    impl KeyModifiers {
        pub(crate) const NONE: KeyModifiers = KeyModifiers(0);
        pub(crate) const SHIFT: KeyModifiers = KeyModifiers(1);
        pub(crate) const CONTROL: KeyModifiers = KeyModifiers(2);
        pub(crate) const ALT: KeyModifiers = KeyModifiers(4);
        pub(crate) const SUPER: KeyModifiers = KeyModifiers(8);

        pub(crate) fn contains(self, other: KeyModifiers) -> bool {
            self.0 & other.0 == other.0
        }

        pub(crate) fn intersects(self, other: KeyModifiers) -> bool {
            self.0 & other.0 != 0
        }
    }

    impl BitOr for KeyModifiers {
        type Output = KeyModifiers;

        fn bitor(self, other: KeyModifiers) -> KeyModifiers {
            KeyModifiers(self.0 | other.0)
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub(crate) struct KeyEvent {
        pub(crate) code: KeyCode,
        pub(crate) modifiers: KeyModifiers,
    }

    impl KeyEvent {
        pub(crate) fn new(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
            KeyEvent { code, modifiers }
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub(crate) enum MouseButton {
        Left,
        Right,
        Middle,
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub(crate) enum MouseEventKind {
        Down(MouseButton),
        Up(MouseButton),
        Moved,
        ScrollUp,
        ScrollDown,
        ScrollLeft,
        ScrollRight,
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub(crate) struct MouseEvent {
        pub(crate) kind: MouseEventKind,
        pub(crate) column: u16,
        pub(crate) row: u16,
        pub(crate) modifiers: KeyModifiers,
    }
}

/// Option with left or right, as terminals that take it for a word's move
/// send it (Ghostty, say): Alt with B or F. Read back as the arrow it was.
pub(crate) fn word_arrow(key: KeyEvent) -> KeyEvent {
    let code = match key.code {
        KeyCode::Char('b') if key.modifiers == KeyModifiers::ALT => KeyCode::Left,
        KeyCode::Char('f') if key.modifiers == KeyModifiers::ALT => KeyCode::Right,
        code => code,
    };
    KeyEvent::new(code, key.modifiers)
}
