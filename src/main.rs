mod cli;
mod data;
mod filter;
mod level;
mod semantic;
mod split;
mod store;
#[cfg(test)]
mod testing;
mod tui;

fn main() -> anyhow::Result<()> {
    cli::run()
}
