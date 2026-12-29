//! The word list as an in-memory `DuckDB` database. All searching, filtering
//! and sorting happens here in SQL.
//!
//! Building the tables from the game files is most of the start-up time, so
//! they are kept in a `DuckDB` file in the cache folder and copied back into
//! memory on later runs. The file is keyed to the game files and to this
//! program, so an update of either rebuilds it.
//!
//! `words` has one row per playable word (id = its `UnitId`) with a count
//! column per letter, so "spellable from this rack" is 26 comparisons.
//! `effects` has one row per stat a word has. `partners` holds semantic bonus
//! partner lists computed by `semantic`, keyed by what they belong to.
//!
//! Queries are assembled as text, since there is no query builder for
//! `DuckDB`; `Conditions` keeps that in one place. Values typed by the player
//! are always bound as parameters, and names that become part of the SQL go
//! through `column` or `literal`. The one exception is the condition box,
//! which is SQL by design: `check_condition` lets through only a plain
//! expression over the columns of `words`, and the connection is locked down
//! as well.

use crate::data::{Body, Db, FileStamp, Unit, UnitId, letter_value};
use crate::filter::{Double, Edge, Filter, Rules, Search, Sort, Status, WordKind};
use anyhow::{Context, Result, bail};
use duckdb::types::Value;
use duckdb::{Connection, appender_params_from_iter, params, params_from_iter};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::RangeInclusive;
use std::path::Path;

/// Columns of `words` that describe the spelling, for use in a custom condition.
pub(crate) const SPELLING_COLUMNS: &str = "word, kind ('tower', 'harvester', 'mod'), len, points, rating (points + 1.5 x len), budget, \
     vowels (AEIOU), consonants (not AEIOUY), distinct_vowels, distinct_letters, \
     doubled (letters used 2+ times), max_repeat, adjacent_double, cursed, palindrome, \
     favorite, unlocked, known, mastery (from your save), l_a .. l_z (count of each letter), \
     p_1 p_2 p_3 p_4 p_5 p_8 p_10 (letters worth exactly that), p_ge2 .. p_ge10 (letters worth at least that)";

/// The point values a letter can have.
const LETTER_VALUES: [u32; 7] = [1, 2, 3, 4, 5, 8, 10];

/// Base stat columns of `words`; mods store their change to damage, range and armor in the same columns.
/// A building's `damage` and `harvest_amount` are its difference from the standard building, like its
/// `attack_speed` and `harvest_speed` effect columns, so a condition on them finds buildings and mods alike.
const BASE_STATS: [&str; 9] = [
    "damage",
    "range",
    "attack_interval",
    "health",
    "armor",
    "harvest_amount",
    "harvest_interval",
    "harvest_range",
    "resources",
];

/// Which stat columns hold a building's difference from the standard, for the help texts.
pub(crate) const RELATIVE_STATS_NOTE: &str = "For a building, damage, attack_speed, harvest_amount and harvest_speed are relative to the standard one.";

/// Most partner lists kept in the `partners` table before it is emptied.
const MAX_PARTNER_LISTS: usize = 64;

/// The vowels, for the `vowels` and `distinct_vowels` columns. Y counts as neither vowel nor consonant.
const VOWELS: [u8; 5] = *b"aeiou";

/// A string as an SQL literal.
fn literal(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// A column name, quoted. `None` unless the name is a plain identifier, so
/// that nothing else can reach the SQL this way.
fn column(name: &str) -> Option<String> {
    let plain = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    plain.then(|| format!("\"{name}\""))
}

/// The words a condition may use besides column names: the logic of a WHERE
/// clause and a few plain functions. Nothing that starts a query of its own.
const CONDITION_WORDS: [&str; 28] = [
    "and",
    "or",
    "not",
    "is",
    "null",
    "in",
    "like",
    "ilike",
    "glob",
    "between",
    "true",
    "false",
    "contains",
    "starts_with",
    "ends_with",
    "left",
    "right",
    "lower",
    "upper",
    "length",
    "reverse",
    "substr",
    "abs",
    "round",
    "greatest",
    "least",
    "coalesce",
    "regexp_matches",
];

/// Refuses a condition that is anything but a simple expression: numbers,
/// quoted strings, comparisons and arithmetic, balanced brackets, and names
/// that are a column of `words` or one of `CONDITION_WORDS`. So it cannot
/// hold a subquery, a second statement or a comment, nor close the brackets
/// it is put in to get out from under the other filters.
fn check_condition(text: &str, columns: &HashSet<String>) -> Result<()> {
    let mut depth = 0usize;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            _ if c.is_ascii_whitespace() => {}
            '(' => depth += 1,
            ')' => depth = depth.checked_sub(1).context("the condition has a ) too many")?,
            // A string; two quotes inside it are one quote.
            '\'' => loop {
                match chars.next() {
                    Some('\'') if chars.next_if_eq(&'\'').is_none() => break,
                    Some(_) => {}
                    None => bail!("the condition has an unclosed quote"),
                }
            },
            '"' | 'a'..='z' | 'A'..='Z' | '_' => {
                let mut name = String::new();
                if c == '"' {
                    loop {
                        match chars.next() {
                            Some('"') => break,
                            Some(other) => name.push(other),
                            None => bail!("the condition has an unclosed quote"),
                        }
                    }
                } else {
                    name.push(c);
                    while let Some(more) = chars.next_if(|n| n.is_ascii_alphanumeric() || *n == '_') {
                        name.push(more);
                    }
                }
                let lower = name.to_ascii_lowercase();
                let word = c != '"' && CONDITION_WORDS.contains(&lower.as_str());
                if !word && !columns.contains(&lower) {
                    bail!("the condition can't use {name:?}: not a column");
                }
            }
            '0'..='9' | '.' => while chars.next_if(|n| n.is_ascii_digit() || *n == '.').is_some() {},
            '-' if chars.peek() == Some(&'-') => bail!("the condition can't hold a comment"),
            '/' if chars.peek() == Some(&'*') => bail!("the condition can't hold a comment"),
            '=' | '<' | '>' | '!' | '+' | '-' | '*' | '/' | '%' | ',' => {}
            _ => bail!("the condition can't use {c:?}"),
        }
    }
    if depth > 0 {
        bail!("the condition has an unclosed (");
    }
    Ok(())
}

/// The count column of a letter.
fn letter_column(letter: char) -> String {
    format!("l_{}", letter.to_ascii_lowercase())
}

/// The conditions of a WHERE clause, all of which must hold, with the values
/// for their `?` placeholders. Columns are those of `words`.
#[derive(Default)]
struct Conditions {
    clauses: Vec<String>,
    params: Vec<String>,
}

impl Conditions {
    fn push(&mut self, clause: impl Into<String>) {
        self.clauses.push(clause.into());
    }

    /// A clause with one `?`, and the value bound to it.
    fn bind(&mut self, clause: &str, value: impl Into<String>) {
        self.push(clause);
        self.params.push(value.into());
    }

    /// `column IN (...)`, negated or not, further narrowed to one kind of word.
    fn kind_not_in(&mut self, kind: WordKind, column: &str, items: impl IntoIterator<Item = String>) {
        let list: Vec<String> = items.into_iter().collect();
        self.push(format!("NOT (kind = {} AND {column} IN ({}))", literal(kind.name()), list.join(", ")));
    }

    fn min_len(&mut self, len: usize) {
        self.push(format!("len >= {len}"));
    }

    /// A set of word rules, apart from the minimum length.
    fn rules(&mut self, r: &Rules) {
        if r.min_points > 0 {
            self.push(format!("points >= {}", r.min_points));
        }
        if let Some(letter) = r.required.filter(u8::is_ascii_lowercase) {
            self.push(format!("{} >= 1", letter_column(char::from(letter))));
        }
        if r.valuable_count > 0 {
            self.push(match r.valuable_points {
                0 | 1 => format!("len >= {}", r.valuable_count),
                2..=10 => format!("p_ge{} >= {}", r.valuable_points, r.valuable_count),
                _ => "FALSE".to_string(),
            });
        }
        match r.double {
            Double::Any => {}
            Double::Require => self.push("doubled >= 1"),
            Double::Forbid => self.push("doubled = 0"),
        }
        // Edge codes: 0 consonant, 1 vowel, 2 Y, which passes as either.
        for (edge, column) in [(r.start, "first_edge"), (r.end, "last_edge")] {
            match edge {
                Edge::Any => {}
                Edge::Vowel => self.push(format!("{column} >= 1")),
                Edge::Consonant => self.push(format!("{column} <> 1")),
            }
        }
    }

    /// The advanced search beyond its word rules.
    fn search(&mut self, s: &Search) {
        if let Some(n) = s.max_len {
            self.push(format!("len <= {n}"));
        }
        if let Some(n) = s.max_consonants {
            self.push(format!("consonants <= {n}"));
        }
        if let Some(n) = s.max_vowels {
            self.push(format!("vowels <= {n}"));
        }
        if s.repeated > 0 {
            self.push(format!("doubled >= {}", s.repeated));
        }
        if s.same_ends {
            self.push("left(word, 1) = right(word, 1)");
        }
        for (flag, column) in [(s.palindrome, "palindrome"), (s.cursed, "cursed")] {
            match flag {
                Some(true) => self.push(column),
                Some(false) => self.push(format!("NOT {column}")),
                None => {}
            }
        }
        for (status, must) in &s.status {
            let clause = match status {
                Status::Known => "known",
                Status::Unlocked => "unlocked",
                Status::Favorite => "favorite",
                Status::Mastered => "mastery = 7",
                Status::Partial => "mastery BETWEEN 1 AND 6",
            };
            self.push(if *must { clause.to_string() } else { format!("NOT ({clause})") });
        }
        for (kinds, test) in [(&s.kinds, "IN"), (&s.kinds_not, "NOT IN")] {
            if !kinds.is_empty() {
                let list: Vec<String> = kinds.iter().map(|k| literal(k.name())).collect();
                self.push(format!("kind {test} ({})", list.join(", ")));
            }
        }
        // Only harvesters have resources at all; the rest harvest none of them.
        for resource in &s.harvests_not {
            self.push(format!("NOT coalesce(contains(resources, {}), false)", literal(resource.name())));
        }
        for resource in &s.harvests {
            self.push(format!("contains(resources, {})", literal(resource.name())));
        }
        for stat in s.stats.iter().filter_map(|name| column(name)) {
            self.push(format!("{stat} > 0"));
        }
    }

    /// The letters on screen, and how many more a word may need.
    fn rack(&mut self, f: &Filter) {
        let Some(rack) = &f.rack else { return };
        if f.missing == 0 {
            for (letter, n) in rack.iter() {
                self.push(format!("{} <= {n}", letter_column(letter)));
            }
        } else {
            // Letters the word needs beyond the rack, summed over the alphabet.
            let short: Vec<String> = rack
                .iter()
                .map(|(letter, n)| format!("greatest({}::INTEGER - {n}, 0)", letter_column(letter)))
                .collect();
            self.push(format!("({}) <= {}", short.join(" + "), f.missing));
        }
    }

    /// Everything a filter asks for.
    fn filter(f: &Filter) -> Conditions {
        let mut c = Conditions::default();
        // The level's rules and the player's both apply; the longer minimum covers the other.
        c.min_len(f.rules.min_len.max(f.search.rules.min_len));
        c.rules(&f.rules);
        c.rules(&f.search.rules);
        c.search(&f.search);
        if let Some(kind) = f.kind {
            c.push(format!("kind = {}", literal(kind.name())));
        }
        c.rack(f);
        // Any one of the patterns will do.
        let globs: Vec<&str> = f.glob.split([',', ' ']).filter(|glob| !glob.is_empty()).collect();
        if !globs.is_empty() {
            let clause =
                |glob: &&str| if glob.contains(['*', '?']) { "word GLOB ?" } else { "contains(word, ?)" };
            c.push(format!("({})", globs.iter().map(clause).collect::<Vec<_>>().join(" OR ")));
            c.params.extend(globs.iter().map(ToString::to_string));
        }
        if !f.taken_tower_initials.is_empty() {
            let initials = f.taken_tower_initials.iter().filter(|c| c.is_ascii_lowercase());
            c.kind_not_in(
                WordKind::Tower,
                "left(word, 1)",
                initials.map(|&c| literal(&char::from(c).to_string())),
            );
        }
        for (kind, lens) in [(WordKind::Tower, &f.taken_tower_lens), (WordKind::Mod, &f.taken_mod_lens)] {
            if !lens.is_empty() {
                c.kind_not_in(kind, "len", lens.iter().map(usize::to_string));
            }
        }
        // The player's own SQL. Parenthesized so it stays one condition.
        if !f.condition.trim().is_empty() {
            c.push(format!("({})", f.condition.trim()));
        }
        for term in f.stat.split_whitespace() {
            c.bind("w.id IN (SELECT id FROM effects WHERE contains(stat, ?))", term);
        }
        c
    }

    fn sql(&self) -> String {
        self.clauses.join(" AND ")
    }
}

/// The advanced search as the SQL condition it runs, for the player to read or copy.
pub(crate) fn search_sql(s: &Search) -> String {
    let mut c = Conditions::default();
    if s.rules.min_len != Rules::default().min_len {
        c.min_len(s.rules.min_len);
    }
    c.rules(&s.rules);
    c.search(s);
    c.sql()
}

/// 0 consonant, 1 vowel, 2 Y (which passes both the vowel and consonant rules).
fn edge_code(c: u8) -> i8 {
    match c {
        b'a' | b'e' | b'i' | b'o' | b'u' => 1,
        b'y' => 2,
        _ => 0,
    }
}

/// Every stat a word can be filtered or sorted by with `--stat`, in display order.
fn effect_rows(u: &Unit) -> Vec<(String, f32)> {
    let mut rows: Vec<(String, f32)> = u.specials.iter().map(|s| (s.name.clone(), s.value)).collect();
    rows.extend(u.deltas.iter().map(|d| (d.stat.clone(), d.value)));
    match &u.body {
        Body::Tower(t) => rows.extend([
            ("damage".to_string(), t.damage.value),
            ("range".to_string(), t.range.value),
            ("health".to_string(), t.health.value),
            ("armor".to_string(), t.armor.value),
        ]),
        Body::Harvester(h) => {
            rows.extend(h.resources.iter().map(|r| (r.clone(), h.amount.value)));
            rows.push(("harvest".to_string(), h.amount.value));
            rows.push(("health".to_string(), h.health.value));
        }
        _ => {}
    }
    rows
}

/// The stats a building's own speed is filed under, whether or not any
/// modifier changes them.
const SPEED_STATS: [&str; 2] = ["attack_speed", "harvest_speed"];

/// The effect names that appear in the data (pierce, slow, `heal_aura`, ...),
/// sorted. Each gets a column of `words`.
fn effect_columns(db: &Db) -> Vec<String> {
    let named = db
        .units()
        .flat_map(|u| u.specials.iter().map(|s| &s.name).chain(u.deltas.iter().map(|d| &d.stat)))
        .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'))
        .filter(|n| !BASE_STATS.contains(&n.as_str()))
        .cloned();
    let columns: BTreeSet<String> = named.chain(SPEED_STATS.map(String::from)).collect();
    columns.into_iter().collect()
}

fn create_tables(conn: &Connection, stat_columns: &[String]) -> Result<()> {
    let mut letters: Vec<String> = ('a'..='z').map(|l| format!("{} UTINYINT", letter_column(l))).collect();
    letters.extend(LETTER_VALUES.iter().map(|v| format!("p_{v} UTINYINT")));
    letters.extend((2..=10).map(|v| format!("p_ge{v} UTINYINT")));
    let stats: String =
        stat_columns.iter().filter_map(|c| column(c)).map(|c| format!(", {c} DOUBLE")).collect();
    conn.execute_batch(&format!(
        "CREATE TABLE words (
             id UINTEGER, word VARCHAR, kind VARCHAR, len INTEGER, points INTEGER, rating DOUBLE, budget DOUBLE,
             vowels INTEGER, consonants INTEGER, distinct_vowels INTEGER, distinct_letters INTEGER,
             doubled INTEGER, max_repeat INTEGER, adjacent_double BOOLEAN, cursed BOOLEAN, palindrome BOOLEAN,
             first_edge TINYINT, last_edge TINYINT, {},
             damage DOUBLE, \"range\" DOUBLE, attack_interval DOUBLE, health DOUBLE, armor DOUBLE,
             harvest_amount DOUBLE, harvest_interval DOUBLE, harvest_range DOUBLE, resources VARCHAR
             {stats});
         CREATE TABLE effects (id UINTEGER, seq UINTEGER, stat VARCHAR, value DOUBLE);",
        letters.join(", "),
    ))?;
    Ok(())
}

/// The tables built from the game files, which the cache holds.
const CACHED_TABLES: [&str; 2] = ["words", "effects"];

/// The table of partner lists, which belongs to the run and is never cached.
const CREATE_PARTNERS: &str = "CREATE TABLE partners (owner UINTEGER, id UINTEGER, fraction DOUBLE)";

/// Gives the mastered buildings their mastered stats. Like the marks, this is
/// the save's, so it is done on every start and never cached.
fn add_mastery(conn: &Connection, db: &Db, stat_columns: &[String]) -> Result<()> {
    let ids: Vec<UnitId> = db.mastered().collect();
    if ids.is_empty() {
        return Ok(());
    }
    let list: Vec<String> = ids.iter().map(|id| id.raw().to_string()).collect();
    let list = list.join(", ");
    conn.execute_batch(&format!(
        "DELETE FROM words WHERE id IN ({list}); DELETE FROM effects WHERE id IN ({list});"
    ))?;
    let mut words = conn.appender("words")?;
    for &id in &ids {
        words.append_row(appender_params_from_iter(word_row(db, id, &db[id], stat_columns)))?;
    }
    words.flush()?;
    drop(words);
    let mut effects = conn.appender("effects")?;
    for &id in &ids {
        for (seq, (stat, value)) in (0u32..).zip(effect_rows(&db[id])) {
            effects.append_row(params![id.raw(), seq, stat, f64::from(value)])?;
        }
    }
    effects.flush()?;
    Ok(())
}

/// Adds what the player's save says about each word, as columns of `words`.
/// This is done on every start, after the cache: the cache file holds only
/// what comes from the game's own files, which change only when it updates.
fn add_marks(conn: &Connection, db: &Db) -> Result<()> {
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

/// What the word table had to do with the cache this run.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum CacheUse {
    /// The cache is off.
    Off,
    /// The tables came from the cache.
    Loaded,
    /// The tables were built and the cache written.
    Written,
    /// The tables were built, and the cache could not be written.
    Failed(String),
}

/// What a cache file must have been built from to be used: this program and
/// these game files, each as its size and modification time.
fn cache_key(db: &Db) -> String {
    let stamp = |path: &Path| {
        let FileStamp { len, modified } = FileStamp::of(path);
        format!("{len}:{modified}")
    };
    let mut key = vec![std::env::current_exe().map_or_else(|_| "?".to_string(), |exe| stamp(&exe))];
    let files = ["units.json", "balance.json", "blacklist.txt", "cursed_words.txt", "definitions.json"];
    key.extend(files.map(|file| stamp(&db.paths.streaming.join(file))));
    key.join("|")
}

/// A fresh in-memory database.
fn connect() -> Result<Connection> {
    let conn = Connection::open_in_memory()?;
    // The table is small; with a thread per core DuckDB spends longer
    // coordinating than scanning (measured: ~8 ms a search against ~2.6).
    conn.execute_batch("SET threads = 4")?;
    Ok(conn)
}

/// The tables built from the game files.
fn build(db: &Db, stat_columns: &[String]) -> Result<Connection> {
    let conn = connect()?;
    create_tables(&conn, stat_columns)?;
    let mut words = conn.appender("words")?;
    // Without mastery, which is the save's and not the game's: see `add_mastery`.
    for (id, _) in db.iter() {
        words.append_row(appender_params_from_iter(word_row(db, id, db.plain(id), stat_columns)))?;
    }
    words.flush()?;
    drop(words);
    let mut effects = conn.appender("effects")?;
    for (id, _) in db.iter() {
        for (seq, (stat, value)) in (0u32..).zip(effect_rows(db.plain(id))) {
            effects.append_row(params![id.raw(), seq, stat, f64::from(value)])?;
        }
    }
    effects.flush()?;
    drop(effects);
    Ok(conn)
}

/// The tables copied into memory from the cache file. `None` if there is no
/// file, it was built from something else, or it can't be read.
fn load_cache(file: &Path, key: &str) -> Option<Connection> {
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
    conn.execute_batch("DETACH cache").ok()?;
    Some(conn)
}

/// Writes the tables to the cache file: to a file of this process's own
/// first, then renamed into place, so no run ever reads half a cache.
fn write_cache(conn: &Connection, file: &Path, key: &str) -> Result<()> {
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

fn double(v: f32) -> Value {
    Value::Double(f64::from(v))
}

/// A count as an INTEGER. Counts here are letters of a word, so they always fit.
fn int(n: usize) -> Value {
    Value::Int(i32::try_from(n).unwrap_or(i32::MAX))
}

/// A count as a UTINYINT.
fn tiny(n: usize) -> Value {
    Value::UTinyInt(u8::try_from(n).unwrap_or(u8::MAX))
}

/// A word's row of `words`, in column order.
fn word_row(db: &Db, id: UnitId, u: &Unit, stat_columns: &[String]) -> Vec<Value> {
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
        Value::Double(f64::from(u.budget)),
        int(vowels),
        int(counts.counts().map(usize::from).sum::<usize>() - vowels - usize::from(counts.get(b'y'))),
        int(VOWELS.iter().filter(|&&v| counts.get(v) > 0).count()),
        int(counts.counts().filter(|&n| n > 0).count()),
        int(counts.counts().filter(|&n| n > 1).count()),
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
    let delta =
        |name: &str| u.deltas.iter().find(|d| d.stat == name).map_or(Value::Null, |d| double(d.value));
    // In the order of `BASE_STATS`.
    match &u.body {
        Body::Tower(t) => row.extend([
            double(t.damage.delta),
            double(t.range.value),
            double(t.attack_interval),
            double(t.health.value),
            double(t.armor.value),
            Value::Null,
            Value::Null,
            Value::Null,
            Value::Null,
        ]),
        Body::Harvester(h) => row.extend([
            Value::Null,
            Value::Null,
            Value::Null,
            double(h.health.value),
            Value::Null,
            double(h.amount.delta),
            double(h.interval.value),
            double(h.range.value),
            Value::Text(h.resources.join("+")),
        ]),
        _ => row.extend([
            delta("damage"),
            delta("range"),
            Value::Null,
            Value::Null,
            delta("armor"),
            delta("harvest_amount"),
            Value::Null,
            delta("harvest_range"),
            Value::Null,
        ]),
    }
    for col in stat_columns {
        let v = match (&u.body, col.as_str()) {
            (Body::Tower(_), "attack_speed") | (Body::Harvester(_), "harvest_speed") => u.speed_bonus(),
            _ => u
                .specials
                .iter()
                .find(|s| &s.name == col)
                .map(|s| s.value)
                .or_else(|| u.deltas.iter().find(|d| &d.stat == col).map(|d| d.value)),
        };
        row.push(v.map_or(Value::Null, double));
    }
    row
}

/// The result of a search.
pub(crate) struct Found {
    /// How many words match in total.
    pub(crate) total: usize,
    /// The best matches, in order, up to the requested limit.
    pub(crate) ids: Vec<UnitId>,
}

/// Names a list of semantic bonus partners held in the `partners` table.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum PartnerKey {
    /// The partners of one word.
    Word(UnitId),
    /// The mods with a bonus on anything built, as of this version of the built list.
    Built(u32),
}

impl PartnerKey {
    /// The `owner` column. Built lists sit far above any word id.
    fn owner(self) -> u32 {
        const BUILT_BASE: u32 = 2_000_000_000;
        match self {
            PartnerKey::Word(id) => id.raw(),
            PartnerKey::Built(version) => BUILT_BASE.wrapping_add(version),
        }
    }
}

/// The in-memory database. See the module documentation for its tables.
pub(crate) struct Store {
    conn: Connection,
    /// The partner lists in `partners` right now.
    partner_lists: HashSet<PartnerKey>,
    /// The effect columns of `words` (pierce, slow, `heal_aura`, ...), found in the data.
    pub(crate) stat_columns: Vec<String>,
    /// Every column of `words`, lowercase: the names a condition may use.
    columns: HashSet<String>,
    pub(crate) cache: CacheUse,
    /// Every search finds only words the player has played or unlocked.
    pub(crate) known_only: bool,
}

impl Store {
    pub(crate) fn new(db: &Db) -> Result<Store> {
        let stat_columns = effect_columns(db);
        let file = db.paths.cache.as_ref().map(|dir| dir.join("words.duckdb"));
        let key = cache_key(db);
        let (conn, cache) = match file.as_deref().and_then(|file| load_cache(file, &key)) {
            Some(conn) => (conn, CacheUse::Loaded),
            None => {
                let conn = build(db, &stat_columns)?;
                let cache = match file.as_deref().map(|file| write_cache(&conn, file, &key)) {
                    None => CacheUse::Off,
                    Some(Ok(())) => CacheUse::Written,
                    Some(Err(e)) => CacheUse::Failed(format!("{e:#}")),
                };
                (conn, cache)
            }
        };
        conn.execute_batch(CREATE_PARTNERS)?;
        add_mastery(&conn, db, &stat_columns)?;
        add_marks(&conn, db)?;
        let columns = {
            let mut names = conn
                .prepare("SELECT column_name FROM information_schema.columns WHERE table_name = 'words'")?;
            let found = names.query_map([], |row| row.get::<_, String>(0))?;
            found.map(|name| name.map(|n| n.to_lowercase())).collect::<Result<HashSet<String>, _>>()?
        };
        // The condition box is typed SQL: keep it away from files and settings.
        conn.execute_batch("SET enable_external_access = false; SET lock_configuration = true")?;
        Ok(Store { conn, partner_lists: HashSet::new(), stat_columns, columns, cache, known_only: false })
    }

    /// Whether a word may be shown at all: always, unless only known words are.
    pub(crate) fn shows(&self, db: &Db, id: UnitId) -> bool {
        let marks = db.save.marks(&db[id].word);
        !self.known_only || marks.known || marks.unlocked
    }

    /// Every stat column of `words`, for use in a custom condition.
    pub(crate) fn stat_column_list(&self) -> String {
        let columns = BASE_STATS.into_iter().chain(self.stat_columns.iter().map(String::as_str));
        columns.collect::<Vec<_>>().join(", ")
    }

    /// Puts a partner list (word -> fraction of the full bonus) in the
    /// `partners` table under `key`, unless it is already there. A search can
    /// then be restricted to it.
    pub(crate) fn set_partners(&mut self, key: PartnerKey, partners: &HashMap<UnitId, f32>) -> Result<()> {
        if self.partner_lists.contains(&key) {
            return Ok(());
        }
        if self.partner_lists.len() >= MAX_PARTNER_LISTS {
            self.conn.execute_batch("DELETE FROM partners")?;
            self.partner_lists.clear();
        }
        let mut rows = self.conn.appender("partners")?;
        for (&id, &fraction) in partners {
            rows.append_row(params![key.owner(), id.raw(), f64::from(fraction)])?;
        }
        rows.flush()?;
        self.partner_lists.insert(key);
        Ok(())
    }

    /// Words passing `filter`, best first. With `partners`, only the words of
    /// that list (see `set_partners`), sorted by bonus before anything else.
    pub(crate) fn search(
        &self,
        db: &Db,
        filter: &Filter,
        sort: Sort,
        partners: Option<PartnerKey>,
        limit: usize,
    ) -> Result<Found> {
        check_condition(&filter.condition, &self.columns)?;
        let mut conditions = Conditions::filter(filter);
        if self.known_only {
            conditions.push("(known OR unlocked)");
        }
        let mut from = "FROM words w".to_string();
        let mut params = Vec::new();
        let mut order = Vec::new();
        if let Some(key) = partners {
            from += &format!(" JOIN partners p ON p.id = w.id AND p.owner = {}", key.owner());
            order.push("p.fraction DESC");
        }
        match (sort, filter.stat.split_whitespace().next()) {
            (Sort::Stat, Some(term)) => {
                from += " LEFT JOIN (SELECT id, arg_min(value, seq) AS v FROM effects \
                         WHERE contains(stat, ?) GROUP BY id) s ON s.id = w.id";
                params.push(term.to_string());
                order.push("s.v DESC");
            }
            (Sort::Budget | Sort::Stat, _) => order.push("w.budget DESC"),
            (Sort::Rating, _) => order.extend(["w.rating DESC", "w.budget DESC"]),
            (Sort::Points, _) => order.push("w.points DESC"),
            (Sort::Length, _) => order.push("w.len DESC"),
            (Sort::Alpha, _) => {}
        }
        order.push("w.word");
        params.extend(conditions.params.iter().cloned());
        // One pass: the window count is the number of matches before LIMIT.
        let sql = format!(
            "SELECT w.id, count(*) OVER () {from} WHERE {} ORDER BY {} LIMIT {limit}",
            conditions.sql(),
            order.join(", ")
        );
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let mut rows = stmt.query(params_from_iter(params.iter()))?;
        let (mut total, mut ids) = (0i64, Vec::new());
        while let Some(row) = rows.next()? {
            ids.push(db.id(row.get(0)?).context("the store holds a word the database doesn't")?);
            total = row.get(1)?;
        }
        Ok(Found { total: usize::try_from(total).unwrap_or(0), ids })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{Body, Kind, letter_value};
    use crate::filter::{Double, Edge, Resource, Rules, Search, WordKind, rack};
    use crate::testing::{fixture, fixture_semantic, game};

    /// The words a search of the fixture finds, in order.
    fn found(filter: &Filter, sort: Sort) -> Vec<String> {
        let db = fixture();
        let store = Store::new(&db).unwrap();
        let found = store.search(&db, filter, sort, None, 1000).unwrap();
        assert_eq!(found.total, found.ids.len());
        found.ids.iter().map(|&id| db[id].word.clone()).collect()
    }

    fn condition(sql: &str) -> Vec<String> {
        found(&Filter { condition: sql.into(), ..Filter::default() }, Sort::Alpha)
    }

    /// A store read back from the cache answers as the one built from the
    /// files does, and a cache built from other files is rebuilt.
    #[test]
    fn the_cache_round_trips() {
        let dir = std::env::temp_dir().join(format!("babblecat-test-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let mut db = fixture();
        assert_eq!(Store::new(&db).unwrap().cache, CacheUse::Off);
        db.paths.cache = Some(dir.clone());
        let built = Store::new(&db).unwrap();
        assert_eq!(built.cache, CacheUse::Written);
        let loaded = Store::new(&db).unwrap();
        assert_eq!(loaded.cache, CacheUse::Loaded);
        assert_eq!(loaded.stat_column_list(), built.stat_column_list());
        let filters = [
            Filter::default(),
            Filter { rack: rack("retains"), missing: 1, ..Filter::default() },
            Filter { condition: "pierce > 5 or cursed".into(), ..Filter::default() },
            Filter { stat: "pierce".into(), ..Filter::default() },
            Filter { condition: "favorite or mastery > 0".into(), ..Filter::default() },
        ];
        for filter in &filters {
            let ids = |store: &Store| store.search(&db, filter, Sort::Stat, None, 1000).unwrap().ids;
            assert_eq!(ids(&loaded), ids(&built));
            assert!(!ids(&loaded).is_empty());
        }
        // Only the finished file is left in the folder.
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, ["words.duckdb"]);

        // A file that isn't a cache, or is for other game files, is replaced.
        std::fs::write(dir.join("words.duckdb"), "not a database").unwrap();
        assert_eq!(Store::new(&db).unwrap().cache, CacheUse::Written);
        assert_eq!(Store::new(&db).unwrap().cache, CacheUse::Loaded);
        assert!(load_cache(&dir.join("words.duckdb"), "another key").is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn known_only_hides_the_rest() {
        let db = fixture();
        let mut store = Store::new(&db).unwrap();
        store.known_only = true;
        let found = store.search(&db, &Filter::default(), Sort::Alpha, None, 100).unwrap();
        let words: Vec<&str> = found.ids.iter().map(|&id| db[id].word.as_str()).collect();
        assert_eq!((words, found.total), (vec!["fry", "new", "soup", "stone"], 4));
        assert!(store.shows(&db, db.get("soup").unwrap().0) && !store.shows(&db, db.get("tin").unwrap().0));
    }

    /// The save's marks are columns like any other, whether or not the cache was used.
    /// A mastered building is searched by its mastered stats.
    #[test]
    fn mastered_stats() {
        assert_eq!(condition("multi_harvest > 1.5"), ["soup"]);
        assert_eq!(condition("health > 200"), Vec::<String>::new());
    }

    #[test]
    fn conditions_over_the_save() {
        assert_eq!(condition("favorite"), ["fry", "soup"]);
        assert_eq!(condition("unlocked and not favorite"), ["stone"]);
        assert_eq!(condition("known and kind = 'mod'"), ["fry", "new"]);
        assert_eq!(condition("mastery >= 7"), ["soup"]);
        let status = |pairs: &[(Status, bool)]| {
            let search = Search { status: pairs.iter().copied().collect(), ..Search::default() };
            (search_sql(&search), found(&Filter { search, ..Filter::default() }, Sort::Alpha))
        };
        let (sql, words) = status(&[(Status::Favorite, true), (Status::Unlocked, false)]);
        assert_eq!((sql.as_str(), words), ("NOT (unlocked) AND favorite", vec!["fry".to_string()]));
        assert_eq!(status(&[(Status::Mastered, true)]).1, ["soup"]);
        assert_eq!(status(&[(Status::Partial, true)]).1, ["stone"]);
        assert_eq!(
            status(&[(Status::Known, true), (Status::Partial, false), (Status::Mastered, false)]).1,
            ["fry", "new"]
        );
        assert_eq!(status(&[(Status::Known, true)]).1, ["fry", "new", "soup", "stone"]);
        assert_eq!(status(&[(Status::Known, false)]).1.len(), fixture().len() - 4);

        // Kinds and resources can be ruled out as well as asked for.
        let search = Search {
            kinds_not: [WordKind::Mod, WordKind::Tower].into(),
            harvests_not: vec![Resource::Wood],
            ..Search::default()
        };
        assert_eq!(
            search_sql(&search),
            "kind NOT IN ('tower', 'mod') AND NOT coalesce(contains(resources, 'wood'), false)"
        );
        assert_eq!(found(&Filter { search, ..Filter::default() }, Sort::Alpha), ["mine", "soup"]);
    }

    #[test]
    fn rack_limits_words_to_its_letters() {
        let retains = Filter { rack: rack("retains"), ..Filter::default() };
        assert_eq!(found(&retains, Sort::Alpha), ["retain", "retina", "tin"]);
        // With one letter to spare.
        let near = Filter { missing: 1, ..retains };
        let got = found(&near, Sort::Alpha);
        assert_eq!(
            got,
            ["axe", "dire", "fare", "fine", "fire", "mine", "new", "retain", "retina", "stone", "tin"]
        );
        // FORE needs an F and an O.
        assert!(!got.contains(&"fore".to_string()));
    }

    #[test]
    fn patterns() {
        let glob =
            |glob: &str, kind| found(&Filter { glob: glob.into(), kind, ..Filter::default() }, Sort::Alpha);
        assert_eq!(glob("f?re", None), ["fare", "fire", "fore"]);
        // Without a wildcard the pattern matches anywhere in the word.
        assert_eq!(glob("ret", None), ["retain", "retina"]);
        assert_eq!(glob("f*e", Some(WordKind::Mod)), ["fine"]);
        assert_eq!(glob("f*e", Some(WordKind::Harvester)), ["fare"]);
    }

    #[test]
    fn level_rules() {
        let rules = Rules { min_len: 4, end: Edge::Vowel, double: Double::Forbid, ..Rules::default() };
        let got = found(&Filter { rules, ..Filter::default() }, Sort::Alpha);
        assert_eq!(got, ["dire", "fare", "fine", "fire", "fore", "mine", "retina", "stone"]);

        // Two letters worth 4 points or more, one of them an F.
        let rules = Rules { valuable_count: 2, valuable_points: 4, required: Some(b'f'), ..Rules::default() };
        assert_eq!(found(&Filter { rules, ..Filter::default() }, Sort::Alpha), ["fry"]);

        // A tower may not start with a taken letter, nor a mod have a taken length.
        let taken = Filter {
            glob: "f*".into(),
            taken_tower_initials: vec![b'f'],
            taken_mod_lens: vec![3],
            ..Filter::default()
        };
        assert_eq!(found(&taken, Sort::Alpha), ["fare", "farm", "fine"]);
    }

    #[test]
    fn conditions_over_spelling() {
        assert_eq!(condition("doubled >= 2"), ["banana", "drillabilities"]);
        assert_eq!(condition("len >= 6 and consonants <= 3"), ["banana", "retain", "retina"]);
        assert_eq!(condition("vowels = 1 and kind = 'tower'"), ["tin"]);
        assert_eq!(condition("cursed"), ["dire"]);
    }

    /// A building's damage, speed and harvest are how far it is from the
    /// standard one, so one condition finds buildings and mods alike.
    #[test]
    fn building_stats_are_relative() {
        assert_eq!(condition("damage > 1"), ["axe", "dire", "fire", "fry"]);
        assert_eq!(condition("damage < 0 and kind = 'tower'"), ["banana", "retina"]);
        assert_eq!(condition("attack_speed > 0"), ["banana", "new"]);
        assert_eq!(condition("attack_speed < 0"), ["stone"]);
        assert_eq!(condition("harvest_amount > 0"), ["farm"]);
        assert_eq!(condition("harvest_speed > 0"), ["mine"]);
        // Range, armor and health stay absolute.
        assert_eq!(condition("armor >= 3 and kind = 'tower'"), ["drillabilities", "stone", "tin"]);
    }

    #[test]
    fn bad_conditions_are_errors() {
        let db = fixture();
        let store = Store::new(&db).unwrap();
        for sql in ["nonsense >", "no_such_column > 1", "len > 3; drop table words"] {
            let bad = Filter { condition: sql.into(), ..Filter::default() };
            assert!(store.search(&db, &bad, Sort::Budget, None, 10).is_err(), "{sql}");
        }
        assert_eq!(condition("len > 0").len(), db.len());
    }

    /// A condition is one plain expression: it can't reach other tables, run
    /// a second statement, or close its brackets to escape the other filters.
    #[test]
    fn conditions_stay_simple() {
        let db = fixture();
        let store = Store::new(&db).unwrap();
        let run = |sql: &str| {
            let filter = Filter { condition: sql.into(), rack: rack("tin"), ..Filter::default() };
            store.search(&db, &filter, Sort::Alpha, None, 1000).map(|found| found.ids.len())
        };
        for sql in [
            "len > 0) or (true",
            "id in (select id from effects)",
            "len > 0 -- and more",
            "len > 0 /* more */",
            "len > 0 union select 1",
            "(len > 0",
            "word = 'tin",
            "read_text('/etc/passwd') is not null",
            "current_setting('threads') = '4'",
            "len::varchar = '3'",
        ] {
            assert!(run(sql).is_err(), "{sql}");
        }
        // The rack still applies around a condition that passes.
        for sql in [
            "word like '%;%' or len = 3",
            "\"range\" > 0 or \"len\" = 3",
            "LEN = 3 AND NOT contains(word, 'it''s')",
            "(l_t + l_i) * 2 >= 4.0 and word in ('tin', 'fire')",
        ] {
            assert_eq!(run(sql).unwrap(), 1, "{sql}");
        }
    }

    #[test]
    fn sorts() {
        let towers = |sort| found(&Filter { kind: Some(WordKind::Tower), ..Filter::default() }, sort);
        assert_eq!(
            towers(Sort::Budget),
            ["drillabilities", "stone", "retina", "banana", "axe", "fire", "fore", "tin"]
        );
        assert_eq!(
            towers(Sort::Length),
            ["drillabilities", "banana", "retina", "stone", "fire", "fore", "axe", "tin"]
        );
        assert_eq!(
            towers(Sort::Points),
            ["drillabilities", "axe", "banana", "fire", "fore", "retina", "stone", "tin"]
        );
        // By the stat asked for: AXE pierces 8, FORE 6.
        let pierce = Filter { stat: "pierce".into(), kind: Some(WordKind::Tower), ..Filter::default() };
        assert_eq!(found(&pierce, Sort::Stat), ["axe", "fore"]);
    }

    #[test]
    fn limit_keeps_the_total() {
        let db = fixture();
        let store = Store::new(&db).unwrap();
        let top = store.search(&db, &Filter::default(), Sort::Alpha, None, 3).unwrap();
        assert_eq!((top.total, top.ids.len()), (db.len(), 3));
    }

    #[test]
    fn partner_lists_restrict_and_rank() {
        let db = fixture();
        let sem = fixture_semantic(&db);
        let mut store = Store::new(&db).unwrap();
        let mine = db.get("mine").unwrap().0;
        let key = PartnerKey::Word(mine);
        store.set_partners(key, &sem.mods_for(&db, "mine")).unwrap();
        let got = store.search(&db, &Filter::default(), Sort::Alpha, Some(key), 100).unwrap();
        let words: Vec<&str> = got.ids.iter().map(|&id| db[id].word.as_str()).collect();
        assert_eq!(words, ["old", "retain"]);

        // The bigger bonus comes first, whatever the sort.
        let (fry, hot) = (db.get("fry").unwrap().0, db.get("hot").unwrap().0);
        let key = PartnerKey::Built(1);
        store.set_partners(key, &HashMap::from([(fry, 0.7), (hot, 1.0)])).unwrap();
        let got = store.search(&db, &Filter::default(), Sort::Alpha, Some(key), 100).unwrap();
        assert_eq!(got.ids, [hot, fry]);
    }

    #[test]
    fn search_reads_as_sql() {
        assert_eq!(search_sql(&Search::default()), "");
        let search = Search {
            rules: Rules { min_len: 4, valuable_count: 2, ..Rules::default() },
            kinds: [WordKind::Tower, WordKind::Mod].into(),
            harvests: vec![Resource::Wood, Resource::Ore],
            cursed: Some(false),
            stats: vec!["pierce".into(), "not a column".into()],
            ..Search::default()
        };
        insta::assert_snapshot!(search_sql(&search));
    }

    /// The same against the real dictionary.
    #[test]
    #[ignore = "needs the installed game"]
    fn searches_the_game() {
        let db = game();
        let store = Store::new(&db).unwrap();
        let words = |f: &Filter, sort| -> Vec<&str> {
            let found = store.search(&db, f, sort, None, 100_000).unwrap();
            assert_eq!(found.total, found.ids.len());
            found.ids.iter().map(|&i| db[i].word.as_str()).collect()
        };

        let retains = Filter { rack: rack("retains"), ..Filter::default() };
        let got = words(&retains, Sort::Budget);
        assert!(got.contains(&"retains") && got.contains(&"stainer") && got.contains(&"tin"));
        assert!(!got.contains(&"tree"), "needs two Es");
        assert!(got.iter().all(|w| w.len() >= 3 && w.len() <= 7));

        let glob = Filter { glob: "f?re".into(), ..Filter::default() };
        assert_eq!(words(&glob, Sort::Alpha), ["fare", "fere", "fire", "fore"]);
        let sub = Filter { glob: "bonfir".into(), ..Filter::default() };
        assert_eq!(words(&sub, Sort::Alpha), ["bonfire", "bonfires"]);
        let star = Filter { glob: "bon*s".into(), kind: Some(WordKind::Mod), ..Filter::default() };
        assert!(words(&star, Sort::Alpha).iter().all(|w| w.starts_with("bon") && w.ends_with('s')));

        let rules = Filter {
            rack: rack("soupxyzfirehot"),
            rules: Rules {
                min_len: 6,
                valuable_count: 2,
                valuable_points: 4,
                end: Edge::Consonant,
                double: Double::Forbid,
                required: Some(b'x'),
                ..Rules::default()
            },
            ..Filter::default()
        };
        let got = words(&rules, Sort::Points);
        assert!(!got.is_empty());
        for w in &got {
            let b = w.as_bytes();
            assert!(w.len() >= 6 && w.contains('x'), "{w}");
            assert!(b.iter().filter(|&&c| letter_value(c) >= 4).count() >= 2, "{w}");
            assert!(!b"aeiou".contains(b.last().unwrap()), "{w}");
            assert!((0..b.len()).all(|i| !b[i + 1..].contains(&b[i])), "{w}");
        }

        // "Two letters used twice" and "6+ letters with at most two consonants".
        let cond = Filter { condition: "doubled >= 2 and len <= 6".into(), ..Filter::default() };
        let got = words(&cond, Sort::Alpha);
        assert!(got.contains(&"banana") && got.contains(&"mama") && !got.contains(&"apple"));
        let cond = Filter { condition: "len >= 6 and consonants <= 2".into(), ..Filter::default() };
        let got = words(&cond, Sort::Alpha);
        assert!(got.contains(&"aureole") && !got.contains(&"strong"));
        let cond = Filter { condition: "pierce > 5 and kind = 'tower'".into(), ..Filter::default() };
        assert!(!words(&cond, Sort::Alpha).is_empty());
        // Building stats are relative to the standard building, so these find towers and harvesters too.
        for (cond, kind) in [
            ("damage > 0", Kind::Tower),
            ("attack_speed > 0", Kind::Tower),
            ("harvest_amount > 0", Kind::Harvester),
            ("harvest_speed > 0", Kind::Harvester),
        ] {
            let got = words(&Filter { condition: cond.into(), ..Filter::default() }, Sort::Alpha);
            let of_kind: Vec<_> = got.iter().filter(|w| db.get(w).unwrap().1.kind() == kind).collect();
            assert!(!of_kind.is_empty() && of_kind.len() < got.len(), "{cond}");
        }
        let faster = Filter { condition: "attack_speed > 0 and kind = 'tower'".into(), ..Filter::default() };
        assert!(
            words(&faster, Sort::Alpha)
                .iter()
                .all(|w| matches!(&db.get(w).unwrap().1.body, Body::Tower(t) if t.attack_interval < 1.0))
        );
        let bad = Filter { condition: "nonsense >".into(), ..Filter::default() };
        assert!(store.search(&db, &bad, Sort::Budget, None, 10).is_err());

        let taken = Filter { glob: "s?p".into(), taken_tower_initials: vec![b's'], ..Filter::default() };
        assert!(words(&taken, Sort::Alpha).iter().all(|w| db.get(w).unwrap().1.kind() != Kind::Tower));

        let stat = Filter { stat: "pierce".into(), kind: Some(WordKind::Tower), ..Filter::default() };
        let got = store.search(&db, &stat, Sort::Stat, None, 50).unwrap();
        assert!(got.total > 50);
        let values: Vec<f32> = got
            .ids
            .iter()
            .map(|&i| db[i].specials.iter().find(|s| s.name == "pierce").unwrap().value)
            .collect();
        assert!(values.windows(2).all(|p| p[0] >= p[1]));
    }
}
