//! `babblecat web`: makes the site and serves it.

use super::WORDS;
use crate::data::{Db, GamePaths};
use crate::level::Mastery;
use crate::semantic::{Progress, Semantic};
use crate::store::{self, site};
use anyhow::{Context, Result, bail};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

/// What `babblecat web` was asked for.
pub(crate) struct Options {
    /// Where the site goes; the source's `web/dist` if not said.
    pub(crate) out: Option<PathBuf>,
    /// Make the site and stop, without serving it.
    pub(crate) compile_only: bool,
    /// Leave the player's save out of it.
    pub(crate) no_personalization: bool,
    pub(crate) port: u16,
}

/// Where this program was built from: the page is built from the same source.
const SOURCE: &str = env!("CARGO_MANIFEST_DIR");

pub(crate) fn run(mut paths: GamePaths, options: &Options) -> Result<()> {
    let source = Path::new(SOURCE);
    let web = source.join("web");
    if !web.join("index.html").is_file() {
        bail!(
            "the page is built from babblecat's source, which is not at {SOURCE}; run this from a checkout"
        );
    }
    let out = options.out.clone().unwrap_or_else(|| web.join("dist"));
    if options.no_personalization {
        paths.save = None;
    }
    build_page(&web, &out)?;
    let db = Db::load(paths)?;
    write_data(&db, &out.join(WORDS))?;
    // GitHub Pages would otherwise run the folder through Jekyll.
    std::fs::write(out.join(".nojekyll"), "")?;
    let save = if db.save.is_empty() { "no save".to_string() } else { db.save.summary() };
    println!("site: {} ({save})", out.display());
    if options.compile_only {
        return Ok(());
    }
    serve(&out, options.port)
}

/// Runs a tool and waits for it, saying what it was for if it fails.
fn tool(command: &mut Command, what: &str) -> Result<()> {
    let name = command.get_program().to_string_lossy().to_string();
    let status = command.status().with_context(|| {
        let install = match name.as_str() {
            "trunk" => " (install it with `brew install trunk` or `cargo install trunk --locked`)",
            "npm" => " (it comes with Node.js)",
            _ => "",
        };
        format!("{what} needs `{name}`, which could not be run{install}")
    })?;
    if !status.success() {
        bail!("{what} failed (`{name}`)");
    }
    Ok(())
}

/// Builds the program for WebAssembly, and `DuckDB`'s glue, into `out`.
fn build_page(web: &Path, out: &Path) -> Result<()> {
    if !web.join("node_modules").is_dir() {
        tool(Command::new("npm").arg("install").current_dir(web), "fetching DuckDB's WebAssembly build")?;
    }
    tool(Command::new("npm").args(["run", "--silent", "bundle"]).current_dir(web), "bundling DuckDB's glue")?;
    let mut trunk = Command::new("trunk");
    trunk.args(["build", "--release", "--public-url", "./", "--dist"]).arg(out).arg(web.join("index.html"));
    // A page has one thread to rank the semantic bonuses on: it must at least
    // have the vector instructions every current browser runs.
    let mut flags = std::env::var("RUSTFLAGS").unwrap_or_default();
    flags += " -C target-feature=+simd128";
    // The page is for anyone to read: keep this machine's folders out of its messages.
    if let Some(home) = dirs::home_dir().as_deref().and_then(Path::to_str) {
        flags += &format!(" --remap-path-prefix={home}=~");
    }
    trunk.env("RUSTFLAGS", flags.trim());
    tool(&mut trunk, "building the page")
}

/// Writes the one file the page reads: the words, what `db`'s save says of
/// them if it has one, and the semantic data out of the game's assets.
fn write_data(db: &Db, file: &Path) -> Result<()> {
    let (mut assets, mut goals) = (Vec::new(), None);
    match Semantic::export_assets(db) {
        Ok([vectors, bare, pairs]) => {
            let sem = Arc::new(Semantic::load(db)?);
            let thresholds =
                sem.thresholds(db, &Progress::default()).context("the semantic index was not built")?;
            goals = Mastery::new(db, Some(sem)).all(db, &Progress::default());
            assets = vec![
                (site::VECTORS, vectors),
                (site::BARE, bare),
                (site::PAIRS, pairs),
                (site::THRESHOLDS, thresholds.bytes()),
            ];
        }
        // The page says the bonuses are unavailable, as the terminal does.
        Err(e) => eprintln!("no semantic data: {e:#}"),
    }
    // The database is written plain, then packed: it is most of what a visitor downloads.
    let plain = file.with_extension("");
    store::write_file(db, &plain, &assets, goals.as_deref())?;
    let mut packed = flate2::write::GzEncoder::new(
        std::io::BufWriter::new(std::fs::File::create(file)?),
        flate2::Compression::best(),
    );
    std::io::copy(&mut std::fs::File::open(&plain)?, &mut packed)?;
    packed.finish()?;
    std::fs::remove_file(&plain)?;
    Ok(())
}

/// What a browser should take a file for.
fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or_default() {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript",
        "css" => "text/css",
        "json" => "application/json",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        "svg" => "image/svg+xml",
        _ => "application/octet-stream",
    }
}

/// Answers one request for a file under `root`.
fn answer(stream: TcpStream, root: &Path) -> std::io::Result<()> {
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line)?;
    let path = line.split(' ').nth(1).unwrap_or("/").split('?').next().unwrap_or("/");
    // Nothing outside the folder: no step may lead up out of it.
    let inside = path.split('/').all(|part| part != "..");
    let relative = path.trim_start_matches('/');
    let file = root.join(if relative.is_empty() { "index.html" } else { relative });
    let mut stream = stream;
    match std::fs::read(&file).ok().filter(|_| inside) {
        Some(body) => {
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                content_type(&file),
                body.len()
            )?;
            stream.write_all(&body)
        }
        None => stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
    }
}

/// Serves the folder to this machine alone until the program is stopped.
fn serve(root: &Path, port: u16) -> Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", port)).with_context(|| format!("port {port} is taken"))?;
    let url = format!("http://127.0.0.1:{port}/");
    println!("serving it at {url}  (^C to stop)");
    // Opening it is a kindness; the address is printed either way.
    let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    Command::new(opener).arg(&url).spawn().ok();
    for stream in listener.incoming().flatten() {
        let root = root.to_path_buf();
        std::thread::spawn(move || {
            // A browser that hangs up early is no concern of the server's.
            answer(stream, &root).ok();
        });
    }
    Ok(())
}
