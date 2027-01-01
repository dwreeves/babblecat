//! The whole of the game in one database file, for a page: besides `words`
//! and `effects`, which are searched, the words themselves as the browser
//! shows them (`units`, `specials`, `deltas`), what little else it knows
//! (`meta`) and the semantic data (`assets`). `native` writes these tables;
//! this reads them back, through whatever `Engine` has the file.

use super::Engine;
use crate::data::{
    Body, Communal, Db, Delta, GamePaths, Harvester, Kind, LetterCounts, Marks, Measure, Op, Rgb, Save,
    Special, Talents, Tower, Unit, UnitId, word_points,
};
use anyhow::{Context, Result, ensure};
use std::collections::HashSet;

/// How many numbers a word's row of `units` holds: its kind, color
/// (three), whether it is cursed and whether a noun mod, then ten of its body.
pub(super) const NUMBERS: usize = 16;

/// The semantic data in `assets`, by name.
pub(crate) const VECTORS: &str = "vectors";
pub(crate) const BARE: &str = "bare";
pub(crate) const PAIRS: &str = "pairs";
pub(crate) const THRESHOLDS: &str = "thresholds";

fn kind_code(kind: Kind) -> f64 {
    match kind {
        Kind::Tower => 0.0,
        Kind::Harvester => 1.0,
        Kind::Action => 2.0,
        Kind::Quality => 3.0,
        Kind::Other => 4.0,
    }
}

pub(super) fn op_code(op: Op) -> f64 {
    match op {
        Op::Add => 0.0,
        Op::Mult => 1.0,
        Op::Grant => 2.0,
        Op::Other => 3.0,
    }
}

/// A word's row of numbers.
pub(super) fn numbers_of(db: &Db, unit: &Unit) -> [f64; NUMBERS] {
    let flag = |on: bool| f64::from(u8::from(on));
    let pair = |m: Measure| [f64::from(m.value), f64::from(m.delta)];
    let Rgb(r, g, b) = unit.color;
    let mut row = [0.0; NUMBERS];
    let head = [
        kind_code(unit.kind()),
        f64::from(r),
        f64::from(g),
        f64::from(b),
        flag(db.cursed.contains(&unit.word)),
        flag(db.is_noun_mod(&unit.word)),
    ];
    let body: Vec<f64> = match &unit.body {
        Body::Tower(t) => [pair(t.health), pair(t.armor), pair(t.damage), pair(t.range)]
            .into_iter()
            .flatten()
            .chain([f64::from(t.attack_interval)])
            .collect(),
        Body::Harvester(h) => {
            [pair(h.health), pair(h.armor), pair(h.amount), pair(h.interval), pair(h.range)].concat()
        }
        _ => Vec::new(),
    };
    for (slot, value) in row.iter_mut().zip(head.into_iter().chain(body)) {
        *slot = value;
    }
    row
}

/// A harvester's resources as one text.
pub(super) fn resources_of(unit: &Unit) -> String {
    match &unit.body {
        Body::Harvester(h) => h.resources.join(","),
        _ => String::new(),
    }
}

#[expect(clippy::cast_possible_truncation, reason = "these were f32 before they were written")]
fn single(n: f64) -> f32 {
    n as f32
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "small whole numbers, written as such"
)]
fn whole(n: f64) -> usize {
    n as usize
}

fn byte(n: f64) -> u8 {
    u8::try_from(whole(n)).unwrap_or(u8::MAX)
}

/// What parts the texts of a column, which hold none of it.
const BETWEEN: char = '\u{1f}';

/// A column of text, in `order`. Asked for as one text: handing a page's
/// engine a text for every row is most of the time it takes to start.
fn texts(engine: &dyn Engine, column: &str, table: &str, order: &str) -> Result<Vec<String>> {
    let sql = format!(
        "SELECT coalesce(string_agg({column}, chr(31) ORDER BY {order}), '') FROM {table} \
         UNION ALL SELECT count(*)::VARCHAR FROM {table}"
    );
    let found = engine.strings(&sql)?;
    let rows: usize = found.get(1).and_then(|n| n.parse().ok()).unwrap_or(0);
    let all = found.first().map_or("", String::as_str);
    let texts: Vec<String> =
        if rows == 0 { Vec::new() } else { all.split(BETWEEN).map(str::to_string).collect() };
    ensure!(texts.len() == rows, "the site's {table} table is not this program's");
    Ok(texts)
}

/// The words, with their specials and deltas, as `native` wrote them.
pub(crate) fn read_db(engine: &dyn Engine) -> Result<Db> {
    let words = texts(engine, "word", "units", "id")?;
    let pos = texts(engine, "pos", "units", "id")?;
    let definitions = texts(engine, "definition", "units", "id")?;
    let resources = texts(engine, "resources", "units", "id")?;
    let columns: Vec<String> = (0..NUMBERS).map(|n| format!("n{n}")).collect();
    let numbers = engine.numbers(&format!("SELECT {} FROM units ORDER BY id", columns.join(", ")))?;
    ensure!(numbers.len() == words.len() * NUMBERS, "the site's units table is not this program's");

    let (mut cursed, mut noun_mods) = (HashSet::new(), HashSet::new());
    let mut units = Vec::with_capacity(words.len());
    let told = words.into_iter().zip(pos).zip(definitions).zip(resources);
    for ((((word, pos), definition), resources), row) in told.zip(numbers.as_chunks::<NUMBERS>().0) {
        let at = |n: usize| row.get(n).copied().unwrap_or(0.0);
        let measure = |n: usize| Measure { value: single(at(n)), delta: single(at(n + 1)) };
        let body = match whole(at(0)) {
            0 => Body::Tower(Tower {
                health: measure(6),
                armor: measure(8),
                damage: measure(10),
                range: measure(12),
                attack_interval: single(at(14)),
            }),
            1 => Body::Harvester(Harvester {
                health: measure(6),
                armor: measure(8),
                amount: measure(10),
                interval: measure(12),
                range: measure(14),
                resources: resources.split(',').filter(|r| !r.is_empty()).map(str::to_string).collect(),
            }),
            2 => Body::Action,
            3 => Body::Quality,
            _ => Body::Other,
        };
        if at(4) > 0.0 {
            cursed.insert(word.clone());
        }
        if at(5) > 0.0 {
            noun_mods.insert(word.clone());
        }
        units.push(Unit {
            points: word_points(&word),
            counts: LetterCounts::of(&word),
            body,
            specials: Vec::new(),
            deltas: Vec::new(),
            pos,
            definition,
            color: Rgb(byte(at(1)), byte(at(2)), byte(at(3))),
            word,
        });
    }

    // In the order they were written: by word, then as the game lists them.
    let names = texts(engine, "name", "specials", "id, seq")?;
    let values = engine.numbers("SELECT id, value FROM specials ORDER BY id, seq")?;
    for (name, row) in names.into_iter().zip(values.as_chunks::<2>().0) {
        if let (Some(unit), Some(value)) =
            (units.get_mut(whole(row.first().copied().unwrap_or(-1.0))), row.get(1))
        {
            unit.specials.push(Special { name, value: single(*value) });
        }
    }
    let stats = texts(engine, "stat", "deltas", "id, seq")?;
    let values = engine.numbers("SELECT id, op, value FROM deltas ORDER BY id, seq")?;
    for (stat, row) in stats.into_iter().zip(values.as_chunks::<3>().0) {
        let at = |n: usize| row.get(n).copied().unwrap_or(0.0);
        let op = match whole(at(1)) {
            0 => Op::Add,
            1 => Op::Mult,
            2 => Op::Grant,
            _ => Op::Other,
        };
        if let Some(unit) = units.get_mut(whole(at(0))) {
            unit.deltas.push(Delta { stat, op, value: single(at(2)) });
        }
    }

    let meta = |key: &str| -> Result<String> {
        let found = engine.strings(&format!("SELECT value FROM meta WHERE key = '{key}'"))?;
        Ok(found.into_iter().next().unwrap_or_default())
    };
    let blacklisted = meta("blacklisted")?.parse().unwrap_or(0);
    let loadout = meta("loadout")?.split(',').filter(|w| !w.is_empty()).map(str::to_string).collect();
    // What the save says is in `words`, where the searches read it.
    let marked = "FROM words WHERE favorite OR unlocked OR known OR mastery > 0 ORDER BY id";
    let marked_words = engine.strings(&format!("SELECT word {marked}"))?;
    let marks = engine.numbers(&format!(
        "SELECT favorite::INTEGER::DOUBLE, unlocked::INTEGER::DOUBLE, known::INTEGER::DOUBLE, mastery::DOUBLE {marked}"
    ))?;
    let marks = marked_words.into_iter().zip(marks.as_chunks::<4>().0).map(|(word, row)| {
        let at = |n: usize| row.get(n).copied().unwrap_or(0.0);
        let on = |n: usize| at(n) > 0.0;
        (word, Marks { favorite: on(0), unlocked: on(1), known: on(2), mastery: byte(at(3)) })
    });
    // Already only the rows the rank had opened.
    let talents = Talents::parse(&meta("talents")?, usize::MAX);
    let save = Save::from_marks(marks, loadout, talents, Communal::parse(&meta("communal")?));
    let mut db = Db::assemble(units, blacklisted, cursed, noun_mods, save, GamePaths::none());
    db.quest_words = meta("quest_words")?.split(',').filter(|w| !w.is_empty()).map(str::to_string).collect();
    Ok(db)
}

/// One of the semantic assets; empty if the site has none.
/// The words the `goals` table says have a goal on `level`, each with which
/// of its three goals, in the words' order. None if the table can't be asked.
pub(super) fn goals_on(engine: &dyn Engine, db: &Db, level: UnitId) -> Vec<(UnitId, usize)> {
    let sql =
        format!("SELECT id::DOUBLE, seq::DOUBLE FROM goals WHERE level = {} ORDER BY id, seq", level.raw());
    let found = engine.numbers(&sql).unwrap_or_default();
    let word = |n: f64| db.id(u32::try_from(whole(n)).ok()?);
    found.as_chunks::<2>().0.iter().filter_map(|&[id, seq]| Some((word(id)?, whole(seq)))).collect()
}

pub(crate) fn asset(engine: &dyn Engine, name: &str) -> Result<Vec<u8>> {
    engine
        .blob(&format!("SELECT data FROM assets WHERE name = '{name}'"))
        .context("reading the semantic data")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::native::{open_file, write_file};
    use crate::testing::fixture;

    /// Everything of a word the browser shows, as text.
    fn shown(db: &Db, unit: &Unit) -> String {
        let body = match &unit.body {
            Body::Tower(t) => {
                format!("{:?} {:?} {:?} {:?} {}", t.health, t.armor, t.damage, t.range, t.attack_interval)
            }
            Body::Harvester(h) => format!(
                "{:?} {:?} {:?} {:?} {:?} {:?}",
                h.health, h.armor, h.amount, h.interval, h.range, h.resources
            ),
            _ => String::new(),
        };
        format!(
            "{} {:?} {} {} {:?} {:?} {:?} {body} {} {} {:?} {}",
            unit.word,
            unit.kind(),
            unit.points,
            unit.pos,
            unit.definition,
            unit.specials,
            unit.deltas,
            db.cursed.contains(&unit.word),
            db.is_noun_mod(&unit.word),
            db.save.marks(&unit.word).mastery,
            db.save.marks(&unit.word).favorite,
        ) + &format!(" {:?}", unit.color)
    }

    #[test]
    fn a_site_file_reads_back_the_same() {
        let db = fixture();
        let dir = std::env::temp_dir().join(format!("babblecat-site-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("words.duckdb");
        let sem = std::sync::Arc::new(crate::testing::fixture_semantic(&db));
        let goals = crate::level::Mastery::new(&db, Some(sem)).all(&db, &Default::default());
        write_file(&db, &file, &[(VECTORS, vec![1, 2, 3])], goals.as_deref()).unwrap();
        let engine = open_file(&file).unwrap();
        let read = read_db(&engine).unwrap();
        assert_eq!(read.len(), db.len());
        assert_eq!(read.blacklisted, db.blacklisted);
        assert_eq!(read.quest_words, db.quest_words);
        assert!(!read.quest_words.is_empty());
        assert_eq!(read.save.loadout, db.save.loadout);
        assert_eq!(read.save.talents, db.save.talents);
        assert_eq!(read.save.communal, db.save.communal);
        for ((_, was), (_, is)) in db.iter().zip(read.iter()) {
            assert_eq!(shown(&db, was), shown(&read, is));
        }
        assert_eq!(asset(&engine, VECTORS).unwrap(), vec![1, 2, 3]);
        assert!(asset(&engine, BARE).unwrap().is_empty());
        let goals = goals.unwrap();
        let on = |level: UnitId| goals_on(&engine, &read, level).len();
        assert_eq!(read.iter().map(|(level, _)| on(level)).sum::<usize>(), goals.len());
        assert!(!goals.is_empty());
        drop(engine);
        std::fs::remove_dir_all(&dir).ok();
    }
}
