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
//! `effects` has one row per stat a word has. `goals` has a row for each of a
//! word's mastery goals, once they have been worked out. `partners` holds semantic bonus
//! partner lists computed by `semantic`, keyed by what they belong to.
//!
//! Queries are assembled as text, since there is no query builder for
//! `DuckDB`; `Conditions` keeps that in one place. Values typed by the player
//! are always bound as parameters, and names that become part of the SQL go
//! through `column` or `literal`. The one exception is the condition box,
//! which is SQL by design: `check_condition` lets through only a plain
//! expression over the columns of `words`, and the connection is locked down
//! as well.

use crate::data::{Body, Db, Unit, UnitId};
use crate::filter::{Double, Edge, Filter, LevelSearch, Order, Rules, Search, Sort, Status, Tri, WordKind};
use crate::level::{GoalRow, Starters};
use anyhow::{Context, Result, bail};
use std::collections::{BTreeSet, HashMap, HashSet};

#[cfg(feature = "native")]
mod native;
pub(crate) mod site;
#[cfg(feature = "native")]
pub(crate) use native::{keep_goals, write_file};

/// What runs the SQL: `DuckDB` itself in a terminal, its WebAssembly build on a page.
pub(crate) trait Engine {
    /// Runs a search: `sql` selects a word's id and the count of all matches, and
    /// has a `?` for each of `params`, which are text. Returns each row.
    fn search(&self, sql: &str, params: &[String]) -> Result<Vec<(u32, i64)>>;

    /// Adds rows (word id, fraction) to `partners` under `owner`.
    fn add_partners(&self, owner: u32, rows: &[(u32, f64)]) -> Result<()>;

    /// Adds rows to `goals`.
    fn add_goals(&self, rows: &[GoalRow]) -> Result<()> {
        for rows in rows.chunks(1000) {
            let values: Vec<String> =
                rows.iter().map(|(id, seq, level)| format!("({id},{seq},{level})")).collect();
            self.exec(&format!("INSERT INTO goals VALUES {}", values.join(",")))?;
        }
        Ok(())
    }

    /// Runs statements that find nothing.
    fn exec(&self, sql: &str) -> Result<()>;

    /// The names of the columns of `words`.
    fn columns(&self) -> Result<Vec<String>>;

    /// A query's numbers, row after row. Every column must be a DOUBLE with nothing missing.
    fn numbers(&self, sql: &str) -> Result<Vec<f64>>;

    /// A query's first column, which must be text.
    fn strings(&self, sql: &str) -> Result<Vec<String>>;

    /// The one blob a query finds; empty if it finds none.
    fn blob(&self, sql: &str) -> Result<Vec<u8>>;
}

/// Columns of `words` that describe the spelling, for use in a custom condition.
pub(crate) const SPELLING_COLUMNS: &str = "word, kind ('tower', 'harvester', 'mod'), len, points, rating (points + 1.5 x len), \
     vowels (AEIOU), consonants (not AEIOUY), distinct_vowels, distinct_letters, \
     doubled (letters used 2+ times), tripled (3+), quadrupled (4+), max_repeat, adjacent_double, cursed, palindrome, \
     favorite, unlocked, known, mastery (from your save), l_a .. l_z (count of each letter), \
     p_1 p_2 p_3 p_4 p_5 p_8 p_10 (letters worth exactly that), p_ge2 .. p_ge10 (letters worth at least that), \
     level_tier, level_faction, level_starts, level_curse, level_mods (of the level a building's word makes)";

/// The point values a letter can have.
const LETTER_VALUES: [u32; 7] = [1, 2, 3, 4, 5, 8, 10];

/// Base stat columns of `words`. A building's stat is its difference from the standard building, like its
/// `attack_speed` and `harvest_speed` effect columns, and a mod stores its change to the stat in the same
/// column, so `health > 0` finds what improves health, buildings and mods alike. The intervals stay as
/// they are.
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
pub(crate) const RELATIVE_STATS_NOTE: &str =
    "A building's stats are relative to the standard one (all but the intervals); a mod's are what it adds.";

/// The stats the advanced search offers first: the ones every building has, where a tick asks for
/// better than standard. The effects follow them.
const IMPROVABLE: [&str; 8] = [
    "damage",
    "range",
    "attack_speed",
    "health",
    "armor",
    "harvest_amount",
    "harvest_speed",
    "harvest_range",
];

/// What a mod calls its change to health.
const MOD_HEALTH: &str = "toughness";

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

/// What players call a column that has another name: the game's own
/// abbreviations, and the short form of a longer name.
const ALIASES: [(&str, &str); 36] = [
    ("hp", "health"),
    ("dmg", "damage"),
    ("atk_spd", "attack_speed"),
    ("atkspd", "attack_speed"),
    ("attack_spd", "attack_speed"),
    ("atk_speed", "attack_speed"),
    ("spd", "attack_speed"),
    ("speed", "attack_speed"),
    ("interval", "attack_interval"),
    ("atk_interval", "attack_interval"),
    ("rng", "range"),
    ("armour", "armor"),
    ("shred", "armor_shred"),
    ("heal", "heal_aura"),
    ("healing", "heal_aura"),
    ("burn", "burn_aura"),
    ("burning", "burn_aura"),
    ("harvest", "harvest_amount"),
    ("hrv", "harvest_amount"),
    ("hrv_spd", "harvest_speed"),
    ("harvest_spd", "harvest_speed"),
    ("hrv_speed", "harvest_speed"),
    ("hrv_range", "harvest_range"),
    ("hrv_interval", "harvest_interval"),
    ("multi", "multi_harvest"),
    ("critical", "crit"),
    ("knock", "knockback"),
    ("pts", "points"),
    ("type", "kind"),
    ("tier", "level_tier"),
    ("difficulty", "level_tier"),
    ("faction", "level_faction"),
    ("mods", "level_mods"),
    ("fav", "favorite"),
    ("favourite", "favorite"),
    ("mastered", "mastery"),
];

/// How many letters must be typed, dropped or swapped for another to turn `a` into `b`.
fn edits(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    // The edits from what is read of `a` so far to each length of `b`.
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut next = vec![i + 1];
        for ((y, pair), left) in b.iter().zip(row.windows(2)).zip(0..) {
            let (over, up) = (pair.first().copied().unwrap_or(0), pair.last().copied().unwrap_or(0));
            let before = next.get(left).copied().unwrap_or(0);
            next.push((over + usize::from(x != *y)).min(up + 1).min(before + 1));
        }
        row = next;
    }
    row.last().copied().unwrap_or(0)
}

/// The column a name that is none was likely meant for: what it is short
/// for, or the one it is a slip of the keys from. Nothing for a name that is
/// near none of them.
fn suggestion<'a>(name: &str, columns: &'a HashSet<String>) -> Option<&'a str> {
    let alias = ALIASES.iter().find(|(short, _)| *short == name).map(|(_, column)| *column);
    if let Some(column) = alias.and_then(|column| columns.get(column)) {
        return Some(column);
    }
    // The underscores aside: they are the easiest to leave out.
    let bare = |text: &str| text.replace('_', "");
    let typed = bare(name);
    let most = match typed.len() {
        0..=3 => return None,
        4..=5 => 1,
        6..=9 => 2,
        _ => 3,
    };
    // Not the letter counts, which are near everything short.
    let named = columns.iter().filter(|column| !column.starts_with("l_") && !column.starts_with("p_"));
    let mut near: Vec<(usize, &str)> = named
        .map(|column| (edits(&typed, &bare(column)), column.as_str()))
        .filter(|(n, _)| *n <= most)
        .collect();
    near.sort_unstable();
    near.first().map(|(_, column)| *column)
}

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
            ')' => depth = depth.checked_sub(1).context("unmatched )")?,
            // A string; two quotes inside it are one quote.
            '\'' => loop {
                match chars.next() {
                    Some('\'') if chars.next_if_eq(&'\'').is_none() => break,
                    Some(_) => {}
                    None => bail!("unclosed quote"),
                }
            },
            '"' | 'a'..='z' | 'A'..='Z' | '_' => {
                let mut name = String::new();
                if c == '"' {
                    loop {
                        match chars.next() {
                            Some('"') => break,
                            Some(other) => name.push(other),
                            None => bail!("unclosed quote"),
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
                    match suggestion(&lower, columns) {
                        Some(meant) => bail!("{name}: invalid column (did you mean {meant}?)"),
                        None => bail!("{name}: invalid column"),
                    }
                }
            }
            '0'..='9' | '.' => while chars.next_if(|n| n.is_ascii_digit() || *n == '.').is_some() {},
            '-' if chars.peek() == Some(&'-') => bail!("comments aren't allowed"),
            '/' if chars.peek() == Some(&'*') => bail!("comments aren't allowed"),
            '=' | '<' | '>' | '!' | '+' | '-' | '*' | '/' | '%' | ',' => {}
            _ => bail!("{c}: invalid character"),
        }
    }
    if depth > 0 {
        bail!("unclosed (");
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
            let column = match s.repeat_times {
                0..=2 => "doubled",
                3 => "tripled",
                _ => "quadrupled",
            };
            self.push(format!("{column} >= {}", s.repeated));
        }
        if s.same_ends {
            self.push("left(word, 1) = right(word, 1)");
        }
        if s.bonus {
            self.push(format!("id IN (SELECT id FROM partners WHERE owner = {BUILT})"));
        }
        let flags = [(s.adjacent, "adjacent_double"), (s.palindrome, "palindrome"), (s.cursed, "cursed")];
        for (flag, column) in flags {
            match flag {
                Tri::Any => {}
                Tri::Yes => self.push(column),
                Tri::No => self.push(format!("NOT {column}")),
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
        self.level(&s.level);
    }

    /// What the level a word makes must be. A word that makes none has no
    /// level columns, and passes none of these.
    fn level(&mut self, l: &LevelSearch) {
        let tiers = l.tiers.iter().map(|(tier, must)| (tier.name(), *must));
        let factions = l.factions.iter().map(|(faction, must)| (faction.name(), *must));
        let asked: [(&str, Vec<(&str, bool)>); 2] =
            [("level_tier", tiers.collect()), ("level_faction", factions.collect())];
        for (column, asked) in asked {
            for (must, test) in [(true, "IN"), (false, "NOT IN")] {
                let list: Vec<String> =
                    asked.iter().filter(|(_, m)| *m == must).map(|(name, _)| literal(name)).collect();
                if !list.is_empty() {
                    self.push(format!("{column} {test} ({})", list.join(", ")));
                }
            }
        }
        for (column, letter) in [("level_starts", l.starts), ("level_curse", l.curse)] {
            if let Some(letter) = letter {
                self.push(format!("{column} = '{}'", char::from(letter.to_ascii_uppercase())));
            }
        }
        for (id, must) in &l.mods {
            let has = format!("contains(level_mods, ' {} ')", id.key());
            self.push(if *must { has } else { format!("NOT {has}") });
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

    /// What the level asks of the buildings brought into it, word by word:
    /// `Starters::allow`, in SQL.
    fn starters(s: &Starters) -> Conditions {
        let mut c = Conditions::default();
        if s.same_ends {
            c.push("left(word, 1) = right(word, 1)");
        }
        if s.start_vowel {
            c.push("first_edge = 1");
        }
        if let Some(letter) = s.first_letter {
            c.push(format!("left(word, 1) = '{}'", char::from(letter.to_ascii_lowercase())));
        }
        if s.max_len > 0 {
            c.push(format!("len <= {}", s.max_len));
        }
        if s.double_letter {
            c.push("adjacent_double");
        }
        if s.unique_letters {
            c.push("doubled = 0");
        }
        c
    }

    /// What the level in play asks of the words played in it: its word rules,
    /// and its rules between a new word and those already built.
    fn level_in_play(f: &Filter) -> Conditions {
        let mut c = Conditions::default();
        if f.rules.min_len != Rules::default().min_len {
            c.min_len(f.rules.min_len);
        }
        c.rules(&f.rules);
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
        c
    }

    /// Asks that a word meet a set of restrictions, or that it not meet them.
    /// None of these binds a value.
    fn meets(&mut self, asked: Tri, restrictions: Conditions) {
        match asked {
            Tri::Any => {}
            Tri::Yes => self.clauses.extend(restrictions.clauses),
            // With nothing asked, every word meets it.
            Tri::No if restrictions.clauses.is_empty() => self.push("FALSE"),
            Tri::No => self.push(format!("NOT ({})", restrictions.clauses.join(" AND "))),
        }
    }

    /// Everything a filter asks for.
    fn filter(f: &Filter) -> Conditions {
        let mut c = Conditions::default();
        c.min_len(f.search.rules.min_len);
        c.rules(&f.search.rules);
        c.search(&f.search);
        c.meets(f.search.meets.level, Conditions::level_in_play(f));
        c.meets(f.search.meets.starting, Conditions::starters(&f.starters));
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

/// A word's numbers in `words`: the base stats in the order of `BASE_STATS`,
/// but for the last, then `stat_columns`.
fn stat_cells(u: &Unit, stat_columns: &[String]) -> Vec<Option<f32>> {
    let change = |names: &[&str]| u.deltas.iter().find(|d| names.contains(&d.stat.as_str())).map(|d| d.value);
    let mut cells = match &u.body {
        Body::Tower(t) => vec![
            Some(t.damage.delta),
            Some(t.range.delta),
            Some(t.attack_interval),
            Some(t.health.delta),
            Some(t.armor.delta),
            None,
            None,
            None,
        ],
        Body::Harvester(h) => vec![
            None,
            None,
            None,
            Some(h.health.delta),
            Some(h.armor.delta),
            Some(h.amount.delta),
            Some(h.interval.value),
            Some(h.range.delta),
        ],
        _ => vec![
            change(&["damage"]),
            change(&["range"]),
            None,
            // The game says toughness; a mod that says health means the same.
            change(&[MOD_HEALTH, "health"]),
            change(&["armor"]),
            change(&["harvest_amount"]),
            None,
            change(&["harvest_range"]),
        ],
    };
    cells.extend(stat_columns.iter().map(|col| match (&u.body, col.as_str()) {
        (Body::Tower(_), "attack_speed") | (Body::Harvester(_), "harvest_speed") => u.speed_bonus(),
        _ => u.specials.iter().find(|s| &s.name == col).map(|s| s.value).or_else(|| change(&[col])),
    }));
    cells
}

/// Numbers as one text for the engine to part, which it does far sooner than
/// it reads thousands of them written out as SQL.
fn listed<T>(numbers: impl Iterator<Item = T>, show: impl Fn(T) -> String) -> String {
    numbers.map(show).collect::<Vec<_>>().join(",")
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
}

impl PartnerKey {
    /// The `owner` column.
    fn owner(self) -> u32 {
        match self {
            PartnerKey::Word(id) => id.raw(),
        }
    }
}

/// The `owner` of the words with a bonus on a used word, far above any word
/// id: the list a search for such words is of.
const BUILT: u32 = 2_000_000_000;

/// The in-memory database. See the module documentation for its tables.
pub(crate) struct Store {
    engine: Box<dyn Engine>,
    /// The partner lists in `partners` right now.
    partner_lists: HashSet<PartnerKey>,
    /// The effect columns of `words` (pierce, slow, `heal_aura`, ...), found in the data.
    pub(crate) stat_columns: Vec<String>,
    /// The stats the advanced search has a tick box for, in order: a tick asks for more than none of
    /// it, which for a building's own stats is more than the standard building has.
    pub(crate) search_stats: Vec<String>,
    /// Every column of `words`, lowercase: the names a condition may use.
    columns: HashSet<String>,
    pub(crate) cache: CacheUse,
    /// Every search finds only words the player has played or unlocked.
    pub(crate) known_only: bool,
}

impl Store {
    /// The store over the game as it is installed, through the cache.
    #[cfg(feature = "native")]
    pub(crate) fn new(db: &Db) -> Result<Store> {
        let (engine, cache) = native::open(db)?;
        Ok(Store { cache, ..Store::over(db, Box::new(engine))? })
    }

    /// The store over a database that already holds the tables.
    pub(crate) fn over(db: &Db, engine: Box<dyn Engine>) -> Result<Store> {
        let stat_columns = effect_columns(db);
        let columns = engine.columns()?.into_iter().map(|name| name.to_lowercase()).collect();
        let effects = stat_columns.iter().filter(|c| !IMPROVABLE.contains(&c.as_str()) && *c != MOD_HEALTH);
        let search_stats = IMPROVABLE.iter().map(ToString::to_string).chain(effects.cloned()).collect();
        Ok(Store {
            engine,
            partner_lists: HashSet::new(),
            stat_columns,
            search_stats,
            columns,
            cache: CacheUse::Off,
            known_only: false,
        })
    }

    /// Whether a word may be shown at all: always, unless only known words are.
    pub(crate) fn shows(&self, db: &Db, id: UnitId) -> bool {
        let marks = db.save.marks(&db[id].word);
        !self.known_only || marks.known || marks.unlocked
    }

    /// Takes up the stats of `changed` as `db` has them now: buildings that
    /// have gained their mastered stats or lost them, which differ in nothing
    /// but numbers already there.
    pub(crate) fn restate(&self, db: &Db, changed: &[UnitId]) -> Result<()> {
        // What differs from the other way about, as (id, which, value).
        let (mut cells, mut effects) = (Vec::new(), Vec::new());
        for &id in changed {
            let Some(other) = db.other(id) else { continue };
            let (now, was) = (&db[id], other.unit());
            let pairs =
                stat_cells(now, &self.stat_columns).into_iter().zip(stat_cells(was, &self.stat_columns));
            cells.extend(
                (0u32..)
                    .zip(pairs)
                    .filter(|(_, (now, was))| now != was)
                    .filter_map(|(n, (now, _))| Some((id.raw(), n, f64::from(now?)))),
            );
            let pairs = effect_rows(now).into_iter().zip(effect_rows(was));
            effects.extend(
                (0u32..)
                    .zip(pairs)
                    .filter(|(_, (now, was))| now.1 != was.1)
                    .map(|(n, (now, _))| (id.raw(), n, f64::from(now.1))),
            );
        }
        let load = |rows: &[(u32, u32, f64)]| {
            format!(
                "CREATE OR REPLACE TEMP TABLE restated AS SELECT \
                 unnest(string_split('{}', ',')::UINTEGER[]) AS id, \
                 unnest(string_split('{}', ',')::UINTEGER[]) AS n, \
                 unnest(string_split('{}', ',')::DOUBLE[]) AS value",
                listed(rows.iter(), |row| row.0.to_string()),
                listed(rows.iter(), |row| row.1.to_string()),
                listed(rows.iter(), |row| format!("{:?}", row.2)),
            )
        };
        if !cells.is_empty() {
            let names = BASE_STATS.iter().take(BASE_STATS.len() - 1).copied();
            let names = names.chain(self.stat_columns.iter().map(String::as_str));
            let used: HashSet<u32> = cells.iter().map(|cell| cell.1).collect();
            let columns: Vec<(u32, String)> = (0u32..)
                .zip(names)
                .filter(|(n, _)| used.contains(n))
                .filter_map(|(n, name)| Some((n, column(name)?)))
                .collect();
            let set = |(n, name): &(u32, String)| format!("{name} = coalesce(f.c{n}, words.{name})");
            let pick = |(n, _): &(u32, String)| format!("max(value) FILTER (WHERE n = {n}) AS c{n}");
            self.engine.exec(&load(&cells))?;
            self.engine.exec(&format!(
                "UPDATE words SET {} FROM (SELECT id, {} FROM restated GROUP BY id) f WHERE words.id = f.id",
                columns.iter().map(set).collect::<Vec<_>>().join(", "),
                columns.iter().map(pick).collect::<Vec<_>>().join(", "),
            ))?;
        }
        if !effects.is_empty() {
            self.engine.exec(&load(&effects))?;
            self.engine.exec(
                "UPDATE effects SET value = f.value FROM restated f \
                 WHERE effects.id = f.id AND effects.seq = f.n",
            )?;
        }
        self.engine.exec("DROP TABLE IF EXISTS restated")
    }

    /// Every stat column of `words`, for use in a custom condition.
    pub(crate) fn stat_column_list(&self) -> String {
        let columns = BASE_STATS.into_iter().chain(self.stat_columns.iter().map(String::as_str));
        columns.collect::<Vec<_>>().join(", ")
    }

    /// Whether `goals` holds the mastery goals: a cache's does once they have
    /// been worked out, and a site's file's always.
    pub(crate) fn has_goals(&self) -> bool {
        let any = self.engine.numbers("SELECT count(*)::DOUBLE FROM (SELECT 1 FROM goals LIMIT 1)");
        any.is_ok_and(|found| found.first().is_some_and(|n| *n > 0.0))
    }

    /// Puts the mastery goals in `goals`, once they have been worked out.
    pub(crate) fn set_goals(&self, rows: &[GoalRow]) -> Result<()> {
        self.engine.add_goals(rows)
    }

    /// The words whose mastery has a goal on `level`, each with which of its
    /// three goals, in the words' order.
    pub(crate) fn goals_on(&self, db: &Db, level: UnitId) -> Vec<(UnitId, usize)> {
        site::goals_on(self.engine.as_ref(), db, level)
    }

    /// Puts a partner list (word -> fraction of the full bonus) in the
    /// `partners` table under `key`, unless it is already there. A search can
    /// then be restricted to it.
    pub(crate) fn set_partners(&mut self, key: PartnerKey, partners: &HashMap<UnitId, f32>) -> Result<()> {
        if self.partner_lists.contains(&key) {
            return Ok(());
        }
        if self.partner_lists.len() >= MAX_PARTNER_LISTS {
            self.engine.exec(&format!("DELETE FROM partners WHERE owner <> {BUILT}"))?;
            self.partner_lists.clear();
        }
        let rows: Vec<(u32, f64)> = partners.iter().map(|(id, f)| (id.raw(), f64::from(*f))).collect();
        self.engine.add_partners(key.owner(), &rows)?;
        self.partner_lists.insert(key);
        Ok(())
    }

    /// Says which words have a bonus on a used word (word -> fraction of the
    /// full bonus): what a search that asks for such words finds.
    pub(crate) fn set_built(&mut self, partners: &HashMap<UnitId, f32>) -> Result<()> {
        self.engine.exec(&format!("DELETE FROM partners WHERE owner = {BUILT}"))?;
        let rows: Vec<(u32, f64)> = partners.iter().map(|(id, f)| (id.raw(), f64::from(*f))).collect();
        self.engine.add_partners(BUILT, &rows)
    }

    /// Words passing `filter`, best first by `sort`. With `partners`, only the words of
    /// that list (see `set_partners`), sorted by bonus before anything else.
    pub(crate) fn search(
        &self,
        db: &Db,
        filter: &Filter,
        sort: impl Into<Order<Sort>>,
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
            order.push("p.fraction DESC".to_string());
        }
        let Order { by, reverse } = sort.into();
        // Turned round, every key of the order is: the list is the same one, from its other end.
        let (down, up) = if reverse { ("ASC", "DESC") } else { ("DESC", "ASC") };
        match (by, filter.stat.split_whitespace().next()) {
            (Sort::Stat, Some(term)) => {
                from += " LEFT JOIN (SELECT id, arg_min(value, seq) AS v FROM effects \
                         WHERE contains(stat, ?) GROUP BY id) s ON s.id = w.id";
                params.push(term.to_string());
                order.push(format!("s.v {down}"));
            }
            (Sort::Rating | Sort::Stat, _) => order.push(format!("w.rating {down}")),
            (Sort::Points, _) => order.push(format!("w.points {down}")),
            (Sort::Length, _) => order.push(format!("w.len {down}")),
            (Sort::Alpha, _) => {}
        }
        order.push(format!("w.word {up}"));
        params.extend(conditions.params.iter().cloned());
        // One pass: the window count is the number of matches before LIMIT.
        let sql = format!(
            "SELECT w.id, count(*) OVER () {from} WHERE {} ORDER BY {} LIMIT {limit}",
            conditions.sql(),
            order.join(", ")
        );
        let (mut total, mut ids) = (0i64, Vec::new());
        for (id, count) in self.engine.search(&sql, &params)? {
            ids.push(db.id(id).context("the store holds a word the database doesn't")?);
            total = count;
        }
        Ok(Found { total: usize::try_from(total).unwrap_or(0), ids })
    }
}

#[cfg(test)]
mod tests {
    use super::native::load_cache;
    use super::*;
    use crate::data::{Kind, MasteryStats, letter_value};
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
        // The goals are added to the cache once they are worked out, and found there after.
        assert!(!loaded.has_goals());
        let sem = std::sync::Arc::new(crate::testing::fixture_semantic(&db));
        let mastery = crate::level::Mastery::new(&db, Some(sem));
        let goals = mastery.all(&db, &crate::semantic::Progress::default()).unwrap();
        keep_goals(&db, &goals).unwrap();
        let kept = Store::new(&db).unwrap();
        assert_eq!(kept.cache, CacheUse::Loaded);
        assert!(kept.has_goals());
        // A store without a cache is given them, and answers the same.
        loaded.set_goals(&goals).unwrap();
        let mut asked = 0;
        for (level, _) in db.iter() {
            let on: Vec<(UnitId, usize)> = goals
                .iter()
                .filter(|row| row.2 == level.raw())
                .map(|&(id, seq, _)| (db.id(id).unwrap(), seq as usize))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            assert_eq!(kept.goals_on(&db, level), on);
            assert_eq!(loaded.goals_on(&db, level), on);
            asked += on.len();
        }
        assert_eq!(asked, goals.len());
        // A cache rebuilt for another program takes the goals along, if the game files are the same.
        let fresh = super::native::connect().unwrap();
        let file = dir.join("words.duckdb");
        super::native::carry_goals(&fresh, &file, "another key");
        assert!(fresh.execute_batch("SELECT 1 FROM goals").is_err());
        super::native::carry_goals(&fresh, &file, &super::native::goals_key(&db));
        assert!(fresh.execute_batch("SELECT 1 FROM goals").is_ok());
        drop(fresh);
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

    /// The searches follow which buildings have their mastered stats, there and back.
    #[test]
    fn restated_stats() {
        let mut db = fixture();
        let store = Store::new(&db).unwrap();
        let rows = |store: &Store| {
            let names = BASE_STATS.iter().take(BASE_STATS.len() - 1).copied();
            let names = names.chain(store.stat_columns.iter().map(String::as_str));
            let stats: String = names.map(|name| format!(", coalesce(\"{name}\", -999)")).collect();
            let words = store.engine.numbers(&format!("SELECT id::DOUBLE{stats} FROM words ORDER BY id"));
            let effects = "SELECT id::DOUBLE, seq::DOUBLE, value FROM effects ORDER BY id, seq, stat";
            (words.unwrap(), store.engine.numbers(effects).unwrap())
        };
        let auto = rows(&store);
        for which in [MasteryStats::All, MasteryStats::None, MasteryStats::Auto] {
            let changed = db.set_mastery(which);
            store.restate(&db, &changed).unwrap();
            // The same as a store made of it from nothing.
            assert!(rows(&store) == rows(&Store::new(&db).unwrap()), "{which:?}");
            assert_eq!(rows(&store) == auto, which == MasteryStats::Auto);
        }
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

    /// A search asks whether a word meets what the level asks of words, or of
    /// the buildings brought in: either set, met or not, or no matter.
    #[test]
    fn meeting_the_level() {
        use crate::filter::Meets;
        use crate::level::Starters;
        let db = fixture();
        let all = found(&Filter::default(), Sort::Alpha);
        let rules = Rules { end: Edge::Vowel, ..Rules::default() };
        let asked = |meets: Meets, starters: Starters| {
            let search = Search { meets, ..Search::default() };
            found(&Filter { rules: rules.clone(), starters, search, ..Filter::default() }, Sort::Alpha)
        };
        // The words it lets be played, those it doesn't, and both.
        let plain = Starters::default();
        let yes = asked(Meets::default(), plain);
        let no = asked(Meets { level: Tri::No, ..Meets::ANY }, plain);
        assert!(!yes.is_empty() && !no.is_empty() && yes.iter().all(|word| !no.contains(word)));
        assert_eq!((yes.len() + no.len(), asked(Meets::ANY, plain)), (all.len(), all.clone()));
        // Starting is asked the same way, and as `Starters::allow` answers it.
        let each = [
            Starters { same_ends: true, ..plain },
            Starters { start_vowel: true, ..plain },
            Starters { double_letter: true, ..plain },
            Starters { max_len: 6, ..plain },
            Starters { unique_letters: true, ..plain },
            Starters { first_letter: Some(b'F'), ..plain },
            Starters { max_len: 6, unique_letters: true, ..plain },
        ];
        for starters in each {
            let allowed: Vec<String> = all.iter().filter(|word| starters.allow(word)).cloned().collect();
            let barred: Vec<String> = all.iter().filter(|word| !starters.allow(word)).cloned().collect();
            assert!(db.len() > allowed.len(), "{starters:?} bars nothing");
            assert_eq!(asked(Meets { starting: Tri::Yes, ..Meets::ANY }, starters), allowed, "{starters:?}");
            assert_eq!(asked(Meets { starting: Tri::No, ..Meets::ANY }, starters), barred, "{starters:?}");
        }
        // A level that asks nothing is met by every word.
        assert!(asked(Meets { starting: Tri::No, ..Meets::ANY }, plain).is_empty());
    }

    /// A side quest's letters: so many of them, each so many times, or one twice in a row.
    #[test]
    fn repeated_letters() {
        let asked = |search: Search| {
            let sql = search_sql(&search);
            (sql, found(&Filter { search, ..Filter::default() }, Sort::Alpha))
        };
        let repeated =
            |repeated: u32, repeat_times: u32| asked(Search { repeated, repeat_times, ..Search::default() });
        let both = vec!["banana".to_string(), "drillabilities".to_string()];
        assert_eq!(repeated(2, 0), ("doubled >= 2".to_string(), both.clone()));
        assert_eq!(repeated(1, 3), ("tripled >= 1".to_string(), both));
        assert_eq!(repeated(2, 3).1, ["drillabilities"]);
        assert_eq!(repeated(1, 4), ("quadrupled >= 1".to_string(), vec!["drillabilities".to_string()]));
        assert_eq!(repeated(2, 4).1, Vec::<String>::new());
        let adjacent = |adjacent: Tri| asked(Search { adjacent, ..Search::default() });
        assert_eq!(adjacent(Tri::Yes), ("adjacent_double".to_string(), vec!["drillabilities".to_string()]));
        assert_eq!(adjacent(Tri::No).1.len(), fixture().len() - 1);
    }

    #[test]
    fn conditions_over_spelling() {
        assert_eq!(condition("doubled >= 2"), ["banana", "drillabilities"]);
        assert_eq!(condition("len >= 6 and consonants <= 3"), ["banana", "retain", "retina"]);
        assert_eq!(condition("vowels = 1 and kind = 'tower'"), ["tin"]);
        assert_eq!(condition("cursed"), ["dire"]);
    }

    /// A building's stats are how far it is from the standard one, so one
    /// condition finds buildings and mods alike.
    #[test]
    fn building_stats_are_relative() {
        assert_eq!(condition("damage > 1"), ["axe", "dire", "fire", "fry"]);
        assert_eq!(condition("damage < 0 and kind = 'tower'"), ["banana", "retina"]);
        assert_eq!(condition("attack_speed > 0"), ["banana", "new"]);
        assert_eq!(condition("attack_speed < 0"), ["stone"]);
        assert_eq!(condition("harvest_amount > 0"), ["farm"]);
        assert_eq!(condition("harvest_speed > 0"), ["mine"]);
        // So are range, health and armor; a mod's change to health is filed with them.
        assert_eq!(condition("armor > 0 and kind = 'tower'"), ["drillabilities", "stone", "tin"]);
        assert_eq!(condition("health > 0"), ["drillabilities", "retain", "stone"]);
        assert_eq!(condition("range > 0"), ["fore", "old", "retina"]);
        assert_eq!(condition("harvest_range > 0"), ["mine"]);
        assert_eq!(condition("health < 0 or armor < 0"), Vec::<String>::new());
    }

    /// The advanced search offers the stats every building has before the effects, and a tick
    /// finds what betters the standard building: buildings and mods alike.
    #[test]
    fn search_stats() {
        let store = Store::new(&fixture()).unwrap();
        assert_eq!(store.search_stats.get(..IMPROVABLE.len()), Some(IMPROVABLE.map(String::from).as_slice()));
        assert!(store.search_stats.iter().any(|s| s == "pierce"));
        assert!(!store.search_stats.iter().any(|s| s == MOD_HEALTH));
        let stat = |name: &str| {
            let search = Search { stats: vec![name.into()], ..Search::default() };
            found(&Filter { search, ..Filter::default() }, Sort::Alpha)
        };
        assert_eq!(stat("health"), ["drillabilities", "retain", "stone"]);
        assert_eq!(stat("attack_speed"), ["banana", "new"]);
        let damage = stat("damage");
        assert!(damage.contains(&"fire".to_string()) && damage.contains(&"fry".to_string()));
        assert!(!damage.contains(&"banana".to_string()));
    }

    #[test]
    fn bad_conditions_are_errors() {
        let db = fixture();
        let store = Store::new(&db).unwrap();
        for sql in ["nonsense >", "no_such_column > 1", "len > 3; drop table words"] {
            let bad = Filter { condition: sql.into(), ..Filter::default() };
            assert!(store.search(&db, &bad, Sort::Rating, None, 10).is_err(), "{sql}");
        }
        assert_eq!(condition("len > 0").len(), db.len());
    }

    /// A name that is no column is said to be none, in a few words, with the
    /// column it was likely meant for where there is one.
    #[test]
    fn a_wrong_column_is_named() {
        let named = "health damage attack_speed heal_aura burn_aura multi_harvest multishot points len l_a";
        let columns: HashSet<String> = named.split(' ').map(String::from).collect();
        let said = |sql: &str| check_condition(sql, &columns).unwrap_err().to_string();
        // What the game calls it for short.
        assert_eq!(said("hp > 3"), "hp: invalid column (did you mean health?)");
        assert_eq!(said("len > 3 and DMG > 1"), "DMG: invalid column (did you mean damage?)");
        for short in ["atk_spd", "spd", "speed"] {
            assert_eq!(suggestion(short, &columns), Some("attack_speed"), "{short}");
        }
        assert_eq!(suggestion("heal", &columns), Some("heal_aura"));
        // A slip of the keys, or an underscore left out or put in.
        assert_eq!(suggestion("helth", &columns), Some("health"));
        assert_eq!(suggestion("multiharvest", &columns), Some("multi_harvest"));
        assert_eq!(suggestion("multi_shot", &columns), Some("multishot"));
        // Nothing near it: no guess. Nor a guess at what the player might have had in mind.
        assert_eq!(said("zzzzqqq > 1"), "zzzzqqq: invalid column");
        for far in ["fire", "ice", "la", "xyz", "nonsense"] {
            assert_eq!(suggestion(far, &columns), None, "{far}");
        }
        // An alias for a column this data doesn't have is no help.
        assert_eq!(suggestion("tier", &columns), None);
        assert_eq!(said("len > 3 ; x"), ";: invalid character");
        assert_eq!(said("(len > 3"), "unclosed (");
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
            towers(Sort::Rating),
            ["drillabilities", "banana", "retina", "axe", "fire", "fore", "stone", "tin"]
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
        let key = PartnerKey::Word(fry);
        store.set_partners(key, &HashMap::from([(fry, 0.7), (hot, 1.0)])).unwrap();
        let got = store.search(&db, &Filter::default(), Sort::Alpha, Some(key), 100).unwrap();
        assert_eq!(got.ids, [hot, fry]);
    }

    #[test]
    fn a_search_asks_for_a_bonus_on_a_used_word() {
        let db = fixture();
        let mut store = Store::new(&db).unwrap();
        let bonus = Filter { search: Search { bonus: true, ..Search::default() }, ..Filter::default() };
        let found = |store: &Store| store.search(&db, &bonus, Sort::Alpha, None, 100).unwrap().ids;
        // Nothing is used: nothing has a bonus on it.
        assert!(found(&store).is_empty());
        let (fry, hot, old) = (db.get("fry").unwrap().0, db.get("hot").unwrap().0, db.get("old").unwrap().0);
        store.set_built(&HashMap::from([(fry, 0.7), (hot, 1.0)])).unwrap();
        assert_eq!(found(&store), [fry, hot]);
        // The list is the latest one; a word's own list is none of it.
        store.set_built(&HashMap::from([(old, 0.5)])).unwrap();
        store.set_partners(PartnerKey::Word(old), &HashMap::from([(fry, 1.0)])).unwrap();
        assert_eq!(found(&store), [old]);
    }

    #[test]
    fn an_order_turns_round() {
        let db = fixture();
        let store = Store::new(&db).unwrap();
        let towers = Filter { kind: Some(WordKind::Tower), ..Filter::default() };
        for by in [Sort::Rating, Sort::Points, Sort::Length, Sort::Alpha] {
            let found = |reverse| store.search(&db, &towers, Order { by, reverse }, None, 100).unwrap().ids;
            let mut turned = found(true);
            turned.reverse();
            assert_eq!(found(false), turned, "{by:?}");
        }
    }

    #[test]
    fn search_reads_as_sql() {
        assert_eq!(search_sql(&Search::default()), "");
        let search = Search {
            rules: Rules { min_len: 4, valuable_count: 2, ..Rules::default() },
            kinds: [WordKind::Tower, WordKind::Mod].into(),
            harvests: vec![Resource::Wood, Resource::Ore],
            cursed: Tri::No,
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
        let got = words(&retains, Sort::Rating);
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
        assert!(store.search(&db, &bad, Sort::Rating, None, 10).is_err());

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
