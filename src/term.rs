//! The keys and the mouse as the browser hears of them.
//!
//! In a terminal these are crossterm's own. Crossterm can't be built for a
//! page, so there the same few types stand in for it, shaped alike.

#[cfg(feature = "native")]
pub(crate) use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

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
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub(crate) struct MouseEvent {
        pub(crate) kind: MouseEventKind,
        pub(crate) column: u16,
        pub(crate) row: u16,
        pub(crate) modifiers: KeyModifiers,
    }
}
