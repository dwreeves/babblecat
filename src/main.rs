// The page leaves out the command line, the cache and the terminal, and with them some of what
// only they use; none of that is worth a second set of `cfg`s.
#![cfg_attr(not(feature = "native"), allow(dead_code, unused_imports))]

#[cfg(feature = "native")]
mod cli;
mod data;
mod filter;
mod level;
mod semantic;
mod split;
mod store;
mod term;
#[cfg(test)]
mod testing;
mod tui;
mod web;

#[cfg(feature = "native")]
fn main() -> anyhow::Result<()> {
    cli::run()
}

/// As a page there is no command line: the browser starts at once.
#[cfg(not(feature = "native"))]
fn main() {
    #[cfg(target_arch = "wasm32")]
    web::page::start();
}
