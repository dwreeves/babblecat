//! The browser as a page.
//!
//! `site` is the terminal's side: `babblecat web` puts what the page needs
//! from the installed game into one database file, builds this same program for
//! WebAssembly beside it, and serves the folder. `page` is the other side:
//! the program as it runs there, drawing with ratzilla and searching with
//! `DuckDB`'s own WebAssembly build.

#[cfg(target_arch = "wasm32")]
pub(crate) mod page;
#[cfg(feature = "native")]
pub(crate) mod site;

/// The one file of the site that holds the game: the word table the searches
/// read, the words as they are shown, and the semantic data, gzipped. See `store::site`.
pub(crate) const WORDS: &str = "words.duckdb.gz";

#[cfg(not(feature = "native"))]
thread_local! {
    /// Text the browser wants on the clipboard, until the page takes it.
    static COPIED: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Leaves text for the page to put on the clipboard.
#[cfg(not(feature = "native"))]
pub(crate) fn copy(text: &str) {
    COPIED.with(|copied| *copied.borrow_mut() = Some(text.to_string()));
}

/// The text left by `copy`, once.
#[cfg(target_arch = "wasm32")]
pub(crate) fn take_copied() -> Option<String> {
    COPIED.with(|copied| copied.borrow_mut().take())
}
