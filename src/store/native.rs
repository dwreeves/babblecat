//! `DuckDB` itself: building the tables from the game files, the cache file
//! they are kept in between runs, and the searches of a terminal.

use super::{
    BASE_STATS, CacheUse, Engine, LETTER_VALUES, VOWELS, column, effect_columns, effect_rows, letter_column,
    literal, site, stat_cells,
};
use crate::data::{Body, Db, FileStamp, Unit, UnitId, letter_value};
use crate::level::{GoalRow, Level};
use anyhow::{Context, Result};
use duckdb::types::Value;
use duckdb::{Connection, appender_params_from_iter, params, params_from_iter};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

/// `DuckDB` in this process.
pub(super) struct Native(Connection);

impl Engine for Native {
    fn search(&self, sql: &str, params: &[String]) -> Result<Vec<(u32, i64)>> {
        let mut stmt = self.0.prepare_cached(sql)?;
        let mut rows = stmt.query(params_from_iter(params.iter()))?;
        let mut found = Vec::new();
        while let Some(row) = rows.next()? {
            found.push((row.get(0)?, row.get(1)?));
        }
        Ok(found)
    }

    fn add_partners(&self, owner: u32, rows: &[(u32, f64)]) -> Result<()> {
        let mut table = self.0.appender("partners")?;
        for (id, fraction) in rows {
            table.append_row(params![owner, id, fraction])?;
        }
        table.flush()?;
        Ok(())
    }

    fn add_goals(&self, rows: &[GoalRow]) -> Result<()> {
        append_goals(&self.0, rows)
    }

    fn clear_partners(&self) -> Result<()> {
        self.0.execute_batch("DELETE FROM partners")?;
        Ok(())
    }

    fn exec(&self, sql: &str) -> Result<()> {
        self.0.execute_batch(sql)?;
        Ok(())
    }

    fn columns(&self) -> Result<Vec<String>> {
        let mut names = self
            .0
            .prepare("SELECT column_name FROM information_schema.columns WHERE table_name = 'words'")?;
        let found = names.query_map([], |row| row.get::<_, String>(0))?;
        Ok(found.collect::<Result<Vec<String>, _>>()?)
    }

    fn numbers(&self, sql: &str) -> Result<Vec<f64>> {
        let mut stmt = self.0.prepare(sql)?;
        let mut rows = stmt.query([])?;
        let mut found = Vec::new();
        while let Some(row) = rows.next()? {
            let mut column = 0;
            while let Ok(value) = row.get::<_, f64>(column) {
                found.push(value);
                column += 1;
            }
        }
        Ok(found)
    }

    fn strings(&self, sql: &str) -> Result<Vec<String>> {
        let mut stmt = self.0.prepare(sql)?;
        let found = stmt.query_map([], |row| row.get::<_, String>(0))?;
        Ok(found.collect::<Result<Vec<String>, _>>()?)
    }

    fn blob(&self, sql: &str) -> Result<Vec<u8>> {
        let mut stmt = self.0.prepare(sql)?;
        let mut rows = stmt.query([])?;
        Ok(match rows.next()? {
            Some(row) => row.get(0)?,
            None => Vec::new(),
        })
    }
}

/// Where the cache is; `None` when it is off.
fn cache_file(db: &Db) -> Option<PathBuf> {
    Some(db.paths.cache.as_ref()?.join("words.duckdb"))
}

/// The tables of the game as it is installed, through the cache, with what the save says.
pub(super) fn open(db: &Db) -> Result<(Native, CacheUse)> {
    let stat_columns = effect_columns(db);
    let file = cache_file(db);
    let (key, goals_key) = (cache_key(db), goals_key(db));
    let (conn, cache) = match file.as_deref().and_then(|file| load_cache(file, &key)) {
        Some(conn) => (conn, CacheUse::Loaded),
        None => {
            let conn = build(db, &stat_columns)?;
            // The goals of a cache for another program, but these game files, are still good.
            if let Some(file) = &file {
                carry_goals(&conn, file, &goals_key);
            }
            let cache = match file.as_deref().map(|file| write_cache(&conn, file, &key, &goals_key)) {
                None => CacheUse::Off,
                Some(Ok(())) => CacheUse::Written,
                Some(Err(e)) => CacheUse::Failed(format!("{e:#}")),
            };
            (conn, cache)
        }
    };
    conn.execute_batch(CREATE_PARTNERS)?;
    conn.execute_batch(CREATE_GOALS)?;
    add_mastery(&conn, db, &stat_columns)?;
    add_marks(&conn, db)?;
    // The condition box is typed SQL: keep it away from files and settings.
    conn.execute_batch("SET enable_external_access = false; SET lock_configuration = true")?;
    Ok((Native(conn), cache))
}

/// Writes the game to a database file of its own, for a page: `words` and
/// `effects` with what `db`'s save says of each word (nothing, if it has no
/// save), and the tables `site` reads the words themselves back from.
/// `assets` are the semantic data, by name, and `goals` every word's mastery
/// goals, which come of it.
pub(crate) fn write_file(
    db: &Db,
    file: &Path,
    assets: &[(&str, Vec<u8>)],
    goals: Option<&[GoalRow]>,
) -> Result<()> {
    let stat_columns = effect_columns(db);
    let conn = build(db, &stat_columns)?;
    conn.execute_batch(CREATE_GOALS)?;
    append_goals(&conn, goals.unwrap_or_default())?;
    add_mastery(&conn, db, &stat_columns)?;
    add_marks(&conn, db)?;
    add_site_tables(&conn, db, assets)?;
    std::fs::remove_file(file).ok();
    let path = file.to_str().context("the file's name is not text")?;
    // In the oldest format still written, which DuckDB's WebAssembly build is sure to read.
    conn.execute_batch(&format!("ATTACH {} AS site (STORAGE_VERSION 'v1.0.0')", literal(path)))?;
    for table in CACHED_TABLES.into_iter().chain([GOALS]).chain(SITE_TABLES) {
        conn.execute_batch(&format!("CREATE TABLE site.{table} AS SELECT * FROM {table}"))?;
    }
    conn.execute_batch("DETACH site")?;
    drop(conn);
    // Read back as the page will read it.
    let written = open_file(file)?;
    let whole = site::read_db(&written)?.len() == db.len()
        && assets.iter().all(|(name, data)| site::asset(&written, name).is_ok_and(|read| read == *data));
    anyhow::ensure!(whole, "the site's file does not read back whole");
    Ok(())
}

/// The tables only a site's file has.
const SITE_TABLES: [&str; 5] = ["units", "specials", "deltas", "meta", "assets"];

/// The words as they are without mastery, which the page works out again from the save's marks.
fn add_site_tables(conn: &Connection, db: &Db, assets: &[(&str, Vec<u8>)]) -> Result<()> {
    let numbers: String = (0..site::NUMBERS).map(|n| format!(", n{n} DOUBLE")).collect();
    conn.execute_batch(&format!(
        "CREATE TABLE units (id UINTEGER, word VARCHAR, pos VARCHAR, definition VARCHAR, resources VARCHAR{numbers});
         CREATE TABLE specials (id UINTEGER, seq UINTEGER, name VARCHAR, value DOUBLE);
         CREATE TABLE deltas (id UINTEGER, seq UINTEGER, stat VARCHAR, op DOUBLE, value DOUBLE);
         CREATE TABLE meta (key VARCHAR, value VARCHAR);
         CREATE TABLE assets (name VARCHAR, data BLOB);"
    ))?;
    let mut units = conn.appender("units")?;
    for (id, _) in db.iter() {
        let unit = db.plain(id);
        let mut row = vec![
            Value::UInt(id.raw()),
            Value::Text(unit.word.clone()),
            Value::Text(unit.pos.clone()),
            Value::Text(unit.definition.clone()),
            Value::Text(site::resources_of(unit)),
        ];
        row.extend(site::numbers_of(db, unit).map(Value::Double));
        units.append_row(appender_params_from_iter(row))?;
    }
    units.flush()?;
    drop(units);
    let mut specials = conn.appender("specials")?;
    let mut deltas = conn.appender("deltas")?;
    for (id, _) in db.iter() {
        let unit = db.plain(id);
        for (seq, special) in (0u32..).zip(&unit.specials) {
            specials.append_row(params![id.raw(), seq, special.name, f64::from(special.value)])?;
        }
        for (seq, delta) in (0u32..).zip(&unit.deltas) {
            deltas.append_row(params![
                id.raw(),
                seq,
                delta.stat,
                site::op_code(delta.op),
                f64::from(delta.value)
            ])?;
        }
    }
    specials.flush()?;
    deltas.flush()?;
    drop((specials, deltas));
    let mut meta = conn.prepare("INSERT INTO meta VALUES (?, ?)")?;
    meta.execute(params!["blacklisted", db.blacklisted.to_string()])?;
    meta.execute(params!["loadout", db.save.loadout.join(",")])?;
    meta.execute(params!["talents", db.save.talents.listed()])?;
    meta.execute(params!["communal", db.save.communal.listed()])?;
    let mut blobs = conn.prepare("INSERT INTO assets VALUES (?, ?)")?;
    for (name, data) in assets {
        blobs.execute(params![name, data])?;
    }
    Ok(())
}

/// A site's file, opened as it is: what a page does with it.
pub(crate) fn open_file(file: &Path) -> Result<Native> {
    Ok(Native(Connection::open(file)?))
}

/// 0 consonant, 1 vowel, 2 Y (which passes both the vowel and consonant rules).
pub(super) fn edge_code(c: u8) -> i8 {
    match c {
        b'a' | b'e' | b'i' | b'o' | b'u' => 1,
        b'y' => 2,
        _ => 0,
    }
}

pub(super) fn create_tables(conn: &Connection, stat_columns: &[String]) -> Result<()> {
    let mut letters: Vec<String> = ('a'..='z').map(|l| format!("{} UTINYINT", letter_column(l))).collect();
    letters.extend(LETTER_VALUES.iter().map(|v| format!("p_{v} UTINYINT")));
    letters.extend((2..=10).map(|v| format!("p_ge{v} UTINYINT")));
    let stats: String =
        stat_columns.iter().filter_map(|c| column(c)).map(|c| format!(", {c} DOUBLE")).collect();
    conn.execute_batch(&format!(
        "CREATE TABLE words (
             id UINTEGER, word VARCHAR, kind VARCHAR, len INTEGER, points INTEGER, rating DOUBLE,
             vowels INTEGER, consonants INTEGER, distinct_vowels INTEGER, distinct_letters INTEGER,
             doubled INTEGER, tripled INTEGER, quadrupled INTEGER, max_repeat INTEGER, adjacent_double BOOLEAN, cursed BOOLEAN, palindrome BOOLEAN,
             first_edge TINYINT, last_edge TINYINT, {},
             damage DOUBLE, \"range\" DOUBLE, attack_interval DOUBLE, health DOUBLE, armor DOUBLE,
             harvest_amount DOUBLE, harvest_interval DOUBLE, harvest_range DOUBLE, resources VARCHAR,
             level_tier VARCHAR, level_faction VARCHAR, level_starts VARCHAR, level_curse VARCHAR,
             level_mods VARCHAR
             {stats});
         CREATE TABLE effects (id UINTEGER, seq UINTEGER, stat VARCHAR, value DOUBLE);",
        letters.join(", "),
    ))?;
    Ok(())
}

/// The tables built from the game files, which the cache holds.
pub(super) const CACHED_TABLES: [&str; 2] = ["words", "effects"];

/// The table of mastery goals: a word, which of its three goals, and the
/// goal's level. They take a while to work out, so a cache is written
/// without them and given them later: see `keep_goals`.
const GOALS: &str = "goals";

/// Makes `goals` where there is none: a run always has the table, empty
/// until the goals have been worked out.
const CREATE_GOALS: &str = "CREATE TABLE IF NOT EXISTS goals (id UINTEGER, seq UINTEGER, level UINTEGER)";

fn append_goals(conn: &Connection, goals: &[GoalRow]) -> Result<()> {
    let mut rows = conn.appender(GOALS)?;
    for (id, seq, level) in goals {
        rows.append_row(params![id, seq, level])?;
    }
    rows.flush()?;
    Ok(())
}

/// Adds the goals to the cache, for the next run to find there. Nothing is
/// kept with the cache off; a cache that is by now for other game files is
/// left alone.
pub(crate) fn keep_goals(db: &Db, goals: &[GoalRow]) -> Result<()> {
    let Some(file) = cache_file(db) else { return Ok(()) };
    let conn = Connection::open(file)?;
    let key: String = conn.query_row("SELECT key FROM cache_key", [], |row| row.get(0))?;
    anyhow::ensure!(key == cache_key(db), "the cache is for other game files");
    conn.execute_batch(&format!("DROP TABLE IF EXISTS {GOALS}; {CREATE_GOALS}"))?;
    append_goals(&conn, goals)
}

/// The table of partner lists, which belongs to the run and is never cached.
pub(super) const CREATE_PARTNERS: &str =
    "CREATE TABLE partners (owner UINTEGER, id UINTEGER, fraction DOUBLE)";

/// Gives the mastered buildings their mastered stats. Like the marks, this is
/// the save's, so it is done on every start and never cached.
pub(super) fn add_mastery(conn: &Connection, db: &Db, stat_columns: &[String]) -> Result<()> {
    let ids: Vec<UnitId> = db.mastered().collect();
    if ids.is_empty() {
        return Ok(());
    }
    let list: Vec<String> = ids.iter().map(|id| id.raw().to_string()).collect();
    let list = list.join(", ");
    conn.execute_batch(&format!(
        "DELETE FROM words WHERE id IN ({list}); DELETE FROM effects WHERE id IN ({list});"
    ))?;
    let units: Vec<(UnitId, &Unit)> = ids.iter().map(|&id| (id, &db[id])).collect();
    append_words(conn, db, &units, stat_columns)
}

/// Adds words to `words`, and what each does to `effects`.
fn append_words(
    conn: &Connection,
    db: &Db,
    units: &[(UnitId, &Unit)],
    stat_columns: &[String],
) -> Result<()> {
    let mut words = conn.appender("words")?;
    for &(id, unit) in units {
        words.append_row(appender_params_from_iter(word_row(db, id, unit, stat_columns)))?;
    }
    words.flush()?;
    drop(words);
    let mut effects = conn.appender("effects")?;
    for &(id, unit) in units {
        for (seq, (stat, value)) in (0u32..).zip(effect_rows(unit)) {
            effects.append_row(params![id.raw(), seq, stat, f64::from(value)])?;
        }
    }
    effects.flush()?;
    Ok(())
}

/// Adds what the player's save says about each word, as columns of `words`.
/// This is done on every start, after the cache: the cache file holds only
/// what comes from the game's own files, which change only when it updates.
pub(super) fn add_marks(conn: &Connection, db: &Db) -> Result<()> {
    conn.execute_batch(
        "ALTER TABLE words ADD COLUMN favorite BOOLEAN DEFAULT false;
         ALTER TABLE words ADD COLUMN unlocked BOOLEAN DEFAULT false;
         ALTER TABLE words ADD COLUMN known BOOLEAN DEFAULT false;
         ALTER TABLE words ADD COLUMN mastery INTEGER DEFAULT 0;",
    )?;
    if db.save.is_empty() {
        return Ok(());
    }
    conn.execute_batch(
        "CREATE TABLE marks (id UINTEGER, favorite BOOLEAN, unlocked BOOLEAN, known BOOLEAN, mastery INTEGER)",
    )?;
    let mut rows = conn.appender("marks")?;
    for (word, m) in db.save.marked() {
        // The save can name words a later patch took out of the game.
        let Some((id, _)) = db.get(word) else { continue };
        rows.append_row(params![id.raw(), m.favorite, m.unlocked, m.known, i32::from(m.mastery)])?;
    }
    rows.flush()?;
    drop(rows);
    conn.execute_batch(
        "UPDATE words SET favorite = m.favorite, unlocked = m.unlocked, known = m.known, mastery = m.mastery
         FROM marks m WHERE words.id = m.id;
         DROP TABLE marks;",
    )?;
    Ok(())
}

fn stamp(path: &Path) -> String {
    let FileStamp { len, modified } = FileStamp::of(path);
    format!("{len}:{modified}")
}

/// What a cache's goals must have been worked out from to be used: these
/// game files, each as its size and modification time, by whatever program.
/// The number is for the day the goals are worked out another way.
pub(super) fn goals_key(db: &Db) -> String {
    let files = ["units.json", "balance.json", "blacklist.txt", "cursed_words.txt", "definitions.json"];
    let mut key = vec!["goals 1".to_string()];
    key.extend(files.map(|file| stamp(&db.paths.streaming.join(file))));
    // The semantic data, which the goals come of.
    key.push(stamp(&db.paths.resources));
    key.join("|")
}

/// Takes the goals out of the cache file as it is, if they are for `key`.
pub(super) fn carry_goals(conn: &Connection, file: &Path, key: &str) {
    let Some(path) = file.to_str().filter(|_| file.is_file()) else { return };
    if conn.execute_batch(&format!("ATTACH {} AS old (READ_ONLY)", literal(path))).is_err() {
        return;
    }
    let found: Option<String> = conn.query_row("SELECT key FROM old.goals_key", [], |row| row.get(0)).ok();
    if found.as_deref() == Some(key) {
        conn.execute_batch(&format!("CREATE TABLE {GOALS} AS SELECT * FROM old.{GOALS}")).ok();
    }
    conn.execute_batch("DETACH old").ok();
}

/// What a cache file must have been built from to be used: this program and
/// these game files, each as its size and modification time.
pub(super) fn cache_key(db: &Db) -> String {
    let mut key = vec![std::env::current_exe().map_or_else(|_| "?".to_string(), |exe| stamp(&exe))];
    key.push(goals_key(db));
    key.join("|")
}

/// A fresh in-memory database.
pub(super) fn connect() -> Result<Connection> {
    let conn = Connection::open_in_memory()?;
    // The table is small; with a thread per core DuckDB spends longer
    // coordinating than scanning (measured: ~8 ms a search against ~2.6).
    conn.execute_batch("SET threads = 4")?;
    Ok(conn)
}

/// The tables built from the game files.
pub(super) fn build(db: &Db, stat_columns: &[String]) -> Result<Connection> {
    let conn = connect()?;
    create_tables(&conn, stat_columns)?;
    // Without mastery, which is the save's and not the game's: see `add_mastery`.
    let units: Vec<(UnitId, &Unit)> = db.iter().map(|(id, _)| (id, db.plain(id))).collect();
    append_words(&conn, db, &units, stat_columns)?;
    Ok(conn)
}

/// The tables copied into memory from the cache file. `None` if there is no
/// file, it was built from something else, or it can't be read.
pub(super) fn load_cache(file: &Path, key: &str) -> Option<Connection> {
    if !file.is_file() {
        return None;
    }
    let conn = connect().ok()?;
    conn.execute_batch(&format!("ATTACH {} AS cache (READ_ONLY)", literal(file.to_str()?))).ok()?;
    let found: String = conn.query_row("SELECT key FROM cache.cache_key", [], |row| row.get(0)).ok()?;
    if found != key {
        return None;
    }
    for table in CACHED_TABLES {
        conn.execute_batch(&format!("CREATE TABLE {table} AS SELECT * FROM cache.{table}")).ok()?;
    }
    // The goals too, if they have been worked out since the cache was written.
    conn.execute_batch(&format!("CREATE TABLE {GOALS} AS SELECT * FROM cache.{GOALS}")).ok();
    conn.execute_batch("DETACH cache").ok()?;
    Some(conn)
}

/// Writes the tables to the cache file: to a file of this process's own
/// first, then renamed into place, so no run ever reads half a cache.
pub(super) fn write_cache(conn: &Connection, file: &Path, key: &str, goals_key: &str) -> Result<()> {
    let dir = file.parent().context("the cache file has no folder")?;
    std::fs::create_dir_all(dir)?;
    let partial = dir.join(format!("words.{}.partial", std::process::id()));
    // One left behind by an earlier run with this process id is not a database to add to.
    std::fs::remove_file(&partial).ok();
    let written = (|| -> Result<()> {
        let path = partial.to_str().context("the cache folder's name is not text")?;
        conn.execute_batch(&format!("ATTACH {} AS cache", literal(path)))?;
        let copied = (|| -> Result<()> {
            for table in CACHED_TABLES {
                conn.execute_batch(&format!("CREATE TABLE cache.{table} AS SELECT * FROM {table}"))?;
            }
            conn.execute_batch(&format!("CREATE TABLE cache.cache_key AS SELECT {} AS key", literal(key)))?;
            conn.execute_batch(&format!(
                "CREATE TABLE cache.goals_key AS SELECT {} AS key",
                literal(goals_key)
            ))?;
            // The goals, where they have been worked out already.
            conn.execute_batch(&format!("CREATE TABLE cache.{GOALS} AS SELECT * FROM {GOALS}")).ok();
            Ok(())
        })();
        conn.execute_batch("DETACH cache")?;
        copied?;
        std::fs::rename(&partial, file)?;
        Ok(())
    })();
    if written.is_err() {
        std::fs::remove_file(&partial).ok();
    }
    written
}

pub(super) fn double(v: f32) -> Value {
    Value::Double(f64::from(v))
}

/// A count as an INTEGER. Counts here are letters of a word, so they always fit.
pub(super) fn int(n: usize) -> Value {
    Value::Int(i32::try_from(n).unwrap_or(i32::MAX))
}

/// A count as a UTINYINT.
pub(super) fn tiny(n: usize) -> Value {
    Value::UTinyInt(u8::try_from(n).unwrap_or(u8::MAX))
}

/// A word's row of `words`, in column order.
pub(super) fn word_row(db: &Db, id: UnitId, u: &Unit, stat_columns: &[String]) -> Vec<Value> {
    let letters = u.word.as_bytes();
    let counts = &u.counts;
    let vowels: usize = VOWELS.iter().map(|&v| usize::from(counts.get(v))).sum();
    let mut row = vec![
        Value::UInt(id.raw()),
        Value::Text(u.word.clone()),
        Value::Text(u.kind().label().to_string()),
        int(letters.len()),
        Value::Int(i32::try_from(u.points).unwrap_or(i32::MAX)),
        Value::Double(f64::from(u.rating())),
        int(vowels),
        int(counts.counts().map(usize::from).sum::<usize>() - vowels - usize::from(counts.get(b'y'))),
        int(VOWELS.iter().filter(|&&v| counts.get(v) > 0).count()),
        int(counts.counts().filter(|&n| n > 0).count()),
        int(counts.counts().filter(|&n| n > 1).count()),
        int(counts.counts().filter(|&n| n > 2).count()),
        int(counts.counts().filter(|&n| n > 3).count()),
        int(usize::from(counts.counts().max().unwrap_or(0))),
        Value::Boolean(letters.windows(2).any(|pair| pair.first() == pair.last())),
        Value::Boolean(db.cursed.contains(&u.word)),
        Value::Boolean(letters.iter().eq(letters.iter().rev())),
        Value::TinyInt(letters.first().map_or(0, |&c| edge_code(c))),
        Value::TinyInt(letters.last().map_or(0, |&c| edge_code(c))),
    ];
    row.extend(counts.counts().map(Value::UTinyInt));
    // Letters worth exactly, and at least, each point value.
    let worth = |points: RangeInclusive<u32>| {
        tiny(letters.iter().filter(|&&letter| points.contains(&letter_value(letter))).count())
    };
    row.extend(LETTER_VALUES.iter().map(|&v| worth(v..=v)));
    row.extend((2..=10).map(|v| worth(v..=u32::MAX)));
    let mut cells = stat_cells(u, stat_columns).into_iter().map(|cell| cell.map_or(Value::Null, double));
    row.extend(cells.by_ref().take(BASE_STATS.len() - 1));
    row.push(match &u.body {
        Body::Harvester(h) => Value::Text(h.resources.join("+")),
        _ => Value::Null,
    });
    // The level the word makes, if it makes one: its modifiers by name, each between spaces.
    if db.level_problem(&u.word).is_none() {
        let level = Level::of(&u.word);
        let letter =
            |letter: Option<u8>| letter.map_or(Value::Null, |l| Value::Text(char::from(l).to_string()));
        let mods: String = level.mods.iter().map(|id| format!(" {}", id.key())).collect();
        row.extend([
            Value::Text(level.difficulty.name().to_string()),
            Value::Text(level.faction.name().to_string()),
            letter(level.starters.first_letter()),
            letter(level.curse),
            Value::Text(format!("{mods} ")),
        ]);
    } else {
        row.extend([Value::Null, Value::Null, Value::Null, Value::Null, Value::Null]);
    }
    row.extend(cells);
    row
}
