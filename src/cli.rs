//! The command line: argument parsing and the non-interactive commands.

use crate::data::{self, Db, Kind};
use crate::filter::{self, Double, Edge, Filter, KindFilter, Rules, Sort};
use crate::level::Level;
use crate::semantic::{PER_MOD_MAX, Progress, Semantic, Thresholds};
use crate::store::{CacheUse, PartnerKey, RELATIVE_STATS_NOTE, SPELLING_COLUMNS, Store};
use crate::tui;
use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};

/// Word browser for Towers of Babble. Reads the word database straight from
/// your installed copy of the game, so it always matches the current patch.
///
/// Run with no subcommand for the interactive browser.
#[derive(Parser)]
#[command(name = "babblecat", version)]
struct Cli {
    /// Folder Steam installed the game into (the one containing
    /// TowersOfBabble.app). The app, its Data folder or `StreamingAssets` also
    /// work. Defaults to the standard Steam location.
    #[arg(long, short = 'd', env = "BABBLECAT_GAME_DIR", global = true, value_name = "DIR")]
    game_dir: Option<PathBuf>,

    /// Folder the game keeps your save in (the one containing save.json).
    /// Defaults to the game's own location.
    #[arg(long, env = "BABBLECAT_SAVE_DIR", global = true, value_name = "DIR")]
    save_dir: Option<PathBuf>,

    /// Only ever show words you have played or unlocked, going by your save
    #[arg(long, global = true)]
    known_only: bool,

    /// Work everything out from the game files, neither reading nor writing the cache
    #[arg(long, global = true)]
    no_cache: bool,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// List words matching the given letters, filters and level rules
    Words(WordsArgs),
    /// Show the semantic bonus partners of a word, in whichever direction applies
    Bonus {
        word: String,
        /// Only show partners that can be spelled from these letters
        #[arg(long, short)]
        letters: Option<String>,
        #[arg(long, short = 'n', default_value_t = 60)]
        limit: usize,
    },
    /// Show the rules and modifiers of the level a word makes
    Level { word: String },
    /// Show where the data was found and what it contains
    Info,
    /// Manage what is kept between runs to start faster
    Cache {
        #[command(subcommand)]
        action: CacheAction,
    },
    /// Build the browser as a web page from your installed game, and serve it on this machine
    Web {
        /// Where to put the site; `web/dist` in the source if not given
        #[arg(long, value_name = "DIR")]
        out: Option<PathBuf>,
        /// Build the site and stop, without serving it (to publish the folder yourself)
        #[arg(long)]
        compile_only: bool,
        /// Leave your save out of the site: no favorites, unlocks, known words, mastery or loadout
        #[arg(long)]
        no_personalization: bool,
        #[arg(long, default_value_t = 8617)]
        port: u16,
    },
    /// Check the semantic bonus logic against the bonuses recorded in a save file
    #[command(hide = true)]
    Check { save: PathBuf },
}

#[derive(Subcommand)]
enum CacheAction {
    /// Delete the cache; the next run rebuilds it
    Clear,
}

#[derive(Args)]
struct WordsArgs {
    /// The letters you have on screen; omit to search the whole dictionary
    #[arg(long, short)]
    letters: Option<String>,
    #[arg(long, short, value_enum, default_value_t)]
    kind: KindFilter,
    /// `*` is any run of letters, `?` is one letter; without either, matches anywhere in the word
    #[arg(long, short)]
    glob: Option<String>,
    /// Only words with this stat or effect (e.g. pierce, `heal_aura`, crystal); repeatable
    #[arg(long, short = 't')]
    stat: Vec<String>,
    /// Any SQL condition over the word table, e.g. "doubled >= 2 and consonants <= 2"
    /// (`babblecat info` lists the columns)
    #[arg(long = "where", short = 'w', value_name = "SQL")]
    condition: Option<String>,
    /// Apply the word rules of this level (the rule flags below override them)
    #[arg(long, value_name = "WORD")]
    level: Option<String>,
    /// Level rule: minimum word length
    #[arg(long)]
    min_len: Option<usize>,
    /// Level rule: minimum total letter points
    #[arg(long)]
    min_points: Option<u32>,
    /// Level rule: this many letters must be valuable
    #[arg(long)]
    valuable_letters: Option<u32>,
    /// Level rule: points a letter needs to count as valuable
    #[arg(long)]
    valuable_points: Option<u32>,
    /// Level rule: repeated letters
    #[arg(long, value_enum)]
    double: Option<Double>,
    /// Level rule: first letter
    #[arg(long, value_enum)]
    start: Option<Edge>,
    /// Level rule: last letter
    #[arg(long, value_enum)]
    end: Option<Edge>,
    /// Level rule: a letter every word must include
    #[arg(long)]
    require_letter: Option<char>,
    #[arg(long, short, value_enum, default_value_t)]
    sort: Sort,
    #[arg(long, short = 'n', default_value_t = 50)]
    limit: usize,
}

/// Parses the command line and runs the chosen command.
pub(crate) fn run() -> Result<()> {
    let cli = Cli::parse();
    // Clearing the cache needs no game to be installed.
    if let Some(Command::Cache { action: CacheAction::Clear }) = cli.command {
        return clear_cache();
    }
    let mut paths = data::resolve(cli.game_dir.as_deref())?;
    if cli.no_cache {
        paths.cache = None;
    }
    if cli.save_dir.is_some() {
        paths.save = cli.save_dir;
    }
    if cli.known_only && paths.save.is_none() {
        bail!("--known-only needs your save, which was not found; pass --save-dir");
    }
    let known_only = cli.known_only;
    match cli.command {
        None => tui::run(paths, known_only),
        Some(Command::Web { out, compile_only, no_personalization, port }) => {
            let options = crate::web::site::Options { out, compile_only, no_personalization, port };
            crate::web::site::run(paths, &options)
        }
        Some(command) => {
            let db = Db::load(paths)?;
            match command {
                Command::Cache { action: CacheAction::Clear } => clear_cache(),
                Command::Words(args) => words(&db, &args, known_only),
                Command::Bonus { word, letters, limit } => {
                    bonus(&db, &word, letters.as_deref(), limit, known_only)
                }
                Command::Level { word } => level(&db, &word),
                Command::Info => info(&db),
                Command::Check { save } => check(&db, &save),
                // Handled above: it loads the game its own way.
                Command::Web { .. } => Ok(()),
            }
        }
    }
}

/// `cache clear`: deletes the cache folder, which holds nothing but the caches.
fn clear_cache() -> Result<()> {
    let dir = data::cache_dir().context("this system has no cache folder")?;
    match std::fs::remove_dir_all(&dir) {
        Ok(()) => println!("cleared {}", dir.display()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => println!("nothing cached"),
        Err(e) => return Err(e).with_context(|| format!("clearing {}", dir.display())),
    }
    Ok(())
}

/// `words`: lists the words passing the filters.
fn words(db: &Db, a: &WordsArgs, known_only: bool) -> Result<()> {
    let required = match a.require_letter {
        Some(c) if c.is_ascii_alphabetic() => u8::try_from(c.to_ascii_lowercase()).ok(),
        Some(c) => bail!("--require-letter must be a letter, got {c:?}"),
        None => None,
    };
    if let Some(problem) = a.level.as_deref().and_then(|w| db.level_problem(w)) {
        bail!("--level: {problem}");
    }
    let base = a.level.as_deref().map_or_default(|w| Level::of(w).rules);
    let filter = Filter {
        rack: a.letters.as_deref().and_then(filter::rack),
        kind: a.kind.kind(),
        glob: a.glob.as_deref().unwrap_or_default().to_lowercase(),
        stat: a.stat.join(" ").to_lowercase(),
        condition: a.condition.clone().unwrap_or_default(),
        rules: Rules {
            min_len: a.min_len.unwrap_or(base.min_len),
            min_points: a.min_points.unwrap_or(base.min_points),
            valuable_count: a.valuable_letters.unwrap_or(base.valuable_count),
            valuable_points: a.valuable_points.unwrap_or(base.valuable_points),
            double: a.double.unwrap_or(base.double),
            start: a.start.unwrap_or(base.start),
            end: a.end.unwrap_or(base.end),
            required: required.or(base.required),
        },
        ..Filter::default()
    };
    let mut store = Store::new(db)?;
    store.known_only = known_only;
    let found = store.search(db, &filter, a.sort, None, a.limit)?;
    if headings() {
        println!("{:<16} {:<3} {:>5} {:>7}  Stats", "Word", "", "Pts", "Budget");
    }
    for &id in &found.ids {
        let u = &db[id];
        println!(
            "{:<16} {} {:>3}pt {:>7.1}  {}",
            u.word.to_uppercase(),
            u.kind().short(),
            u.points,
            u.budget,
            u.effects()
        );
    }
    eprintln!("{} of {} matching words", found.ids.len(), found.total);
    Ok(())
}

/// Whether to print column headings: only for a person at a terminal, so
/// piped output stays one word a line.
fn headings() -> bool {
    std::io::stdout().is_terminal()
}

/// Builds the semantic index, or loads it from the cache.
fn thresholds(sem: &Semantic, db: &Db) -> Result<Thresholds> {
    let thresholds = sem.thresholds(db, &Progress::default()).context("the semantic index was cancelled")?;
    if let Some(e) = &thresholds.cache_error {
        eprintln!("warning: could not cache the semantic index: {e}");
    }
    Ok(thresholds)
}

/// `bonus`: lists a word's semantic bonus partners, best first.
fn bonus(db: &Db, word: &str, letters: Option<&str>, limit: usize, known_only: bool) -> Result<()> {
    let Some((id, unit)) = db.get(word) else { bail!("{word:?} is not a word in the game") };
    let sem = Semantic::load(db)?;
    let map = if unit.kind().is_building() {
        sem.mods_for(db, word)
    } else {
        eprintln!("building the semantic index (cached after the first run)...");
        sem.hosts_for(db, &thresholds(&sem, db)?, word)
    };
    let filter = Filter { rack: letters.and_then(filter::rack), ..Filter::default() };
    let mut store = Store::new(db)?;
    store.known_only = known_only;
    let key = PartnerKey::Word(id);
    store.set_partners(key, &map)?;
    let found = store.search(db, &filter, Sort::Budget, Some(key), limit)?;
    println!(
        "{} is a {}: {}",
        unit.word.to_uppercase(),
        unit.kind().label(),
        if unit.kind().is_building() {
            "modifiers that get a semantic bonus on it"
        } else {
            "buildings it gets a semantic bonus on"
        }
    );
    if headings() {
        println!("  {:>5}  {:<16} {:<3} {:>7}  Stats", "Bonus", "Word", "", "Budget");
    }
    for id in &found.ids {
        let u = &db[*id];
        println!(
            "  {:>5}  {:<16} {} {:>7.1}  {}",
            format!("+{:.0}%", map.get(id).copied().unwrap_or(0.0) * PER_MOD_MAX * 100.0),
            u.word.to_uppercase(),
            u.kind().short(),
            u.budget,
            u.effects()
        );
    }
    eprintln!("{} of {} partners", found.ids.len(), found.total);
    Ok(())
}

/// `level`: describes the level a word makes.
fn level(db: &Db, word: &str) -> Result<()> {
    if let Some(problem) = db.level_problem(word) {
        bail!("{problem}");
    }
    let l = Level::of(word);
    println!("{}: {}, {} waves, {}", l.word, l.difficulty, l.waves, l.faction);
    println!("word rules: {}", l.rules.summary());
    for d in &l.descriptions {
        println!("  - {d}");
    }
    Ok(())
}

/// `info`: where the data came from, what it holds, and the columns a condition can use.
fn info(db: &Db) -> Result<()> {
    println!("data folder : {}", db.paths.streaming.display());
    println!("words       : {} ({} blacklisted words removed)", db.len(), db.blacklisted);
    let count = |pred: fn(Kind) -> bool| db.units().filter(|u| pred(u.kind())).count();
    println!("  towers      {}", count(|k| k == Kind::Tower));
    println!("  harvesters  {}", count(|k| k == Kind::Harvester));
    println!("  mods        {}", count(Kind::is_mod));
    println!("definitions : {}", db.units().filter(|u| !u.definition.is_empty()).count());
    println!("cursed words: {}", db.cursed.len());
    match Semantic::load(db) {
        Ok(s) => println!("semantic    : {}", s.summary()),
        Err(e) => println!("semantic    : unavailable ({e:#})"),
    }
    let store = Store::new(db)?;
    let cache = match (&db.paths.cache, &store.cache) {
        (Some(dir), CacheUse::Failed(e)) => format!("{} (could not be written: {e})", dir.display()),
        (Some(dir), _) => dir.display().to_string(),
        (None, _) => "off".to_string(),
    };
    println!("cache       : {cache}");
    match &db.paths.save {
        Some(dir) => println!("save        : {} ({})", dir.display(), db.save.summary()),
        None => println!("save        : not found"),
    }
    println!("\ncolumns for --where and the Condition field:");
    println!("  spelling: {SPELLING_COLUMNS}");
    println!("  stats   : {}", store.stat_column_list());
    println!("  {RELATIVE_STATS_NOTE}");
    Ok(())
}

/// `check`: replays the bonuses a save file recorded and reports any the
/// semantic logic fails to reproduce, in either direction.
fn check(db: &Db, save: &Path) -> Result<()> {
    let text = std::fs::read_to_string(save)?;
    let Some(at) = text.find("sns_semantic_known_v1") else { bail!("no semantic log in that save") };
    // The log is a quoted string of `host=mod,mod|host=mod` entries: the text
    // between the quote before the first `=` and the quote after it.
    let (_, rest) = text.split_at(at);
    let Some((before, after)) = rest.split_once('=') else { bail!("unexpected save format") };
    let first_host = before.rsplit('"').next().unwrap_or(before);
    let entries = after.split('"').next().unwrap_or(after);
    let body = format!("{first_host}={entries}");
    let sem = Semantic::load(db)?;
    let t = thresholds(&sem, db)?;
    let (mut ok, mut bad, mut rev_bad) = (0, 0, 0);
    for entry in body.split('|') {
        let Some((host, mods)) = entry.split_once('=') else { continue };
        for m in mods.split(',') {
            if sem.fraction(db, host, m) > 0.0 {
                ok += 1;
            } else {
                bad += 1;
                println!("MISS {host} + {m}");
            }
            let hosts = sem.hosts_for(db, &t, m);
            if !db.get(host).is_some_and(|(i, _)| hosts.contains_key(&i)) {
                rev_bad += 1;
                println!("REVERSE MISS {host} + {m}");
            }
        }
    }
    println!("{ok} recorded bonuses reproduced, {bad} missed, {rev_bad} missed in reverse");
    Ok(())
}
