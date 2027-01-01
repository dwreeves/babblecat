//! Loads the word database straight from a Towers of Babble install.

mod card;
mod color;
mod paths;
mod raw;
mod save;
mod talents;
mod unit;

pub(crate) use card::{Styled, Tone, capitalized, stat_name};
pub(crate) use color::ORANGE;
pub(crate) use paths::{FileStamp, GamePaths};
#[cfg(feature = "native")]
pub(crate) use paths::{cache_dir, resolve};
pub(crate) use save::{LOADOUT_MAX, Marks, Save};
pub(crate) use talents::{Boost, COMMUNAL, COMMUNAL_MAX, Communal, TALENTS, Talents};
pub(crate) use unit::{
    Body, Delta, Harvester, Kind, LetterCounts, Measure, Op, Rgb, Special, Tower, Unit, UnitId, letter_value,
    rating_of, word_points,
};

use anyhow::{Context, Result};
use raw::{RawBalance, RawCatalog, RawDefinitions, RawUnit};
use serde::de::DeserializeOwned;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Index;
use std::path::Path;

/// Which buildings have the stats mastery gives.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(crate) enum MasteryStats {
    /// The ones the save says are mastered.
    #[default]
    Auto,
    /// Every one that can be mastered.
    All,
    None,
}

impl MasteryStats {
    pub(crate) const ALL: [MasteryStats; 3] = [MasteryStats::Auto, MasteryStats::All, MasteryStats::None];

    pub(crate) fn label(self) -> &'static str {
        match self {
            MasteryStats::Auto => "Auto",
            MasteryStats::All => "All",
            MasteryStats::None => "None",
        }
    }
}

/// Every playable word, with the word lists that change how the game treats some of them.
#[derive(Clone)]
pub(crate) struct Db {
    units: Vec<Unit>,
    /// Lowercase word -> its id.
    index: HashMap<String, UnitId>,
    /// How many words the blacklist removed.
    pub(crate) blacklisted: usize,
    pub(crate) cursed: HashSet<String>,
    /// Mods that are sometimes nouns; the game words their rejection differently.
    noun_mods: HashSet<String>,
    /// The words a mystery-word quest picks from, in the game's order.
    pub(crate) quest_words: Vec<String>,
    /// What the player has done, as of this start.
    pub(crate) save: Save,
    pub(crate) paths: GamePaths,
    /// The buildings that have their mastered stats, as they are without
    /// them: `units` holds them with. See `set_mastery`.
    plain: HashMap<UnitId, Unit>,
}

impl Index<UnitId> for Db {
    type Output = Unit;

    fn index(&self, id: UnitId) -> &Unit {
        // A `UnitId` is only ever made by `load`, for a unit it has just stored.
        #[expect(clippy::indexing_slicing, reason = "ids are minted with their unit")]
        &self.units[id.index()]
    }
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_slice(&bytes).with_context(|| format!("parsing {}", path.display()))
}

/// A word list file: one word a line, `#` for comments. Empty if the file is missing.
fn read_words(path: &Path) -> HashSet<String> {
    word_list(&std::fs::read_to_string(path).unwrap_or_default())
}

/// The words of a word list file, in the file's order.
fn read_ordered(path: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let words = text.lines().map(|l| l.trim().to_lowercase());
    words.filter(|l| !l.is_empty() && !l.starts_with('#')).collect()
}

/// The words of a word list file's text.
fn word_list(text: &str) -> HashSet<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_lowercase)
        .collect()
}

/// The game's files as they are read, before the words are made of them.
struct Parts {
    catalog: RawCatalog,
    definitions: Option<RawDefinitions>,
    balance: RawBalance,
    blacklist: HashSet<String>,
    cursed: HashSet<String>,
    noun_mods: HashSet<String>,
    quest_words: Vec<String>,
    save: Save,
    paths: GamePaths,
}

/// The standard tower and harvester, from the defaults of `units.json` and the
/// scales of `balance.json`. Building stats are measured against these.
#[derive(Default)]
struct Standards {
    tower_health: f32,
    tower_armor: f32,
    /// Damage and range of the standard tower as `units.json` gives them.
    tower_damage: f32,
    tower_range: f32,
    /// What the game adds to every tower's damage and range when it loads.
    damage_bonus: f32,
    range_bonus: f32,
    harvester_health: f32,
    harvester_armor: f32,
    harvester_amount: f32,
    harvester_interval: f32,
    harvester_range: f32,
    /// How far the game stretches a harvester's range beyond the standard.
    harvester_range_scale: f32,
}

impl Standards {
    fn new(defaults: &[RawUnit], balance: &RawBalance) -> Standards {
        // The game's own fallbacks when balance.json omits a scale.
        let scale = |value: f32, fallback: f32| if value > 0.0 { value } else { fallback };
        let mut s = Standards {
            harvester_range_scale: scale(balance.harvester_range_bonus_scale, 1.0),
            ..Standards::default()
        };
        for d in defaults {
            match d.kind {
                Kind::Tower => {
                    s.tower_health = d.health;
                    s.tower_armor = d.armor;
                    s.tower_damage = d.damage;
                    s.tower_range = d.range;
                }
                Kind::Harvester => {
                    s.harvester_health = d.health;
                    s.harvester_armor = d.armor;
                    s.harvester_amount = d.harvest_amount;
                    s.harvester_interval = d.harvest_interval;
                    s.harvester_range = d.harvest_range;
                }
                _ => {}
            }
        }
        s.damage_bonus = s.tower_damage * (scale(balance.tower_damage_baseline_scale, 3.0) - 1.0);
        s.range_bonus = s.tower_range * (scale(balance.tower_range_baseline_scale, 1.0) - 1.0);
        s
    }

    /// A unit's stats as the game has them once it has loaded `units.json`:
    /// adjusted the way it adjusts them, and measured against the standard
    /// building of the unit's kind.
    fn body(&self, raw: &mut RawUnit) -> Body {
        let measure = |value: f32, standard: f32| Measure { value, delta: value - standard };
        match raw.kind {
            Kind::Tower => Body::Tower(Tower {
                health: measure(raw.health, self.tower_health),
                armor: measure(raw.armor, self.tower_armor),
                damage: measure(raw.damage + self.damage_bonus, self.tower_damage + self.damage_bonus),
                range: measure(raw.range + self.range_bonus, self.tower_range + self.range_bonus),
                attack_interval: raw.attack_interval,
            }),
            Kind::Harvester => {
                let standard = self.harvester_range;
                let range = if raw.harvest_range > standard {
                    standard + (raw.harvest_range - standard) * self.harvester_range_scale
                } else {
                    raw.harvest_range
                };
                Body::Harvester(Harvester {
                    health: measure(raw.health, self.harvester_health),
                    armor: measure(raw.armor, self.harvester_armor),
                    amount: measure(raw.harvest_amount, self.harvester_amount),
                    interval: measure(raw.harvest_interval, self.harvester_interval),
                    range: measure(range, standard),
                    resources: std::mem::take(&mut raw.harvest_resources),
                })
            }
            Kind::Action => Body::Action,
            Kind::Quality => Body::Quality,
            Kind::Other => Body::Other,
        }
    }
}

/// A word as it would be the other way about: see `Db::other`.
pub(crate) enum Counterpart {
    /// What a mastered word was without its mastery.
    Plain(Unit),
    /// What a word would be with mastery.
    Mastered(Unit),
}

impl Counterpart {
    pub(crate) fn unit(&self) -> &Unit {
        match self {
            Counterpart::Plain(unit) | Counterpart::Mastered(unit) => unit,
        }
    }
}

/// Whether the game lets a word be mastered: a building of three letters or more that isn't cursed.
fn can_master(cursed: &HashSet<String>, unit: &Unit) -> bool {
    unit.word.len() >= 3 && unit.kind().is_building() && !cursed.contains(&unit.word)
}

impl Db {
    pub(crate) fn load(paths: GamePaths) -> Result<Db> {
        let dir = &paths.streaming;
        // The two big files are parsed side by side. Only units.json is required.
        let (catalog, definitions) = std::thread::scope(|scope| {
            let definitions = scope.spawn(|| read_json::<RawDefinitions>(&dir.join("definitions.json")).ok());
            let catalog = read_json::<RawCatalog>(&dir.join("units.json"));
            (catalog, definitions.join().ok().flatten())
        });
        let save = paths.save.as_deref().map_or_default(Save::load);
        Db::build(Parts {
            catalog: catalog?,
            definitions,
            balance: read_json(&dir.join("balance.json")).unwrap_or_default(),
            blacklist: read_words(&dir.join("blacklist.txt")),
            cursed: read_words(&dir.join("cursed_words.txt")),
            noun_mods: read_words(&dir.join("noun_mods.txt")),
            quest_words: read_ordered(&dir.join("definition_quest_words.txt")),
            save,
            paths,
        })
    }

    fn build(parts: Parts) -> Result<Db> {
        let Parts { catalog, definitions, balance, blacklist, cursed, noun_mods, quest_words, save, paths } =
            parts;
        let standards = Standards::new(&catalog.defaults, &balance);
        let costs: HashMap<&str, f32> =
            balance.cost.iter().filter(|c| c.value > 0.0).map(|c| (c.stat.as_str(), c.value)).collect();
        let cost = |stat: &str| costs.get(stat).copied().unwrap_or(1.0);

        let mut definitions: HashMap<String, (String, String)> = definitions
            .map_or_default(|d| d.defs.into_iter().map(|x| (x.w.to_lowercase(), (x.p, x.d))).collect());

        let mut units = Vec::with_capacity(catalog.units.len());
        let mut blacklisted = 0;
        for mut raw in catalog.units {
            if raw.word.is_empty() {
                continue;
            }
            let word = raw.word.to_lowercase();
            if blacklist.contains(&word) {
                blacklisted += 1;
                continue;
            }
            UnitId::from_index(units.len()).context("units.json holds too many words")?;
            let (pos, definition) = definitions.remove(&word).unwrap_or_default();
            let mut unit = Unit {
                points: word_points(&word),
                counts: LetterCounts::of(&word),
                body: standards.body(&mut raw),
                specials: raw.specials,
                deltas: raw.deltas,
                pos,
                definition,
                color: color::NO_BODY,
                word,
            };
            unit.color = color::body_color(&unit, cursed.contains(&unit.word), cost);
            units.push(unit);
        }
        let mut db = Db::assemble(units, blacklisted, cursed, noun_mods, save, paths);
        db.quest_words = quest_words;
        Ok(db)
    }

    /// The database of words already made, the mastered buildings of `save`
    /// with their mastery.
    pub(crate) fn assemble(
        units: Vec<Unit>,
        blacklisted: usize,
        cursed: HashSet<String>,
        noun_mods: HashSet<String>,
        save: Save,
        paths: GamePaths,
    ) -> Db {
        let index = units
            .iter()
            .enumerate()
            .filter_map(|(n, unit)| Some((unit.word.clone(), UnitId::from_index(n)?)))
            .collect();
        let mut db = Db {
            units,
            index,
            blacklisted,
            cursed,
            noun_mods,
            quest_words: Vec::new(),
            save,
            paths,
            plain: HashMap::new(),
        };
        db.set_mastery(MasteryStats::Auto);
        db
    }

    /// Gives the buildings `which` says their mastered stats, and the rest
    /// their own: a building is the one or the other wherever it is shown or
    /// searched. Returns the buildings this changed.
    pub(crate) fn set_mastery(&mut self, which: MasteryStats) -> Vec<UnitId> {
        let Db { units, plain, cursed, save, .. } = self;
        let mut changed = Vec::new();
        for (n, unit) in units.iter_mut().enumerate() {
            let Some(id) = UnitId::from_index(n) else { continue };
            let with = match which {
                MasteryStats::Auto => save.marks(&unit.word).mastery == crate::level::MASTERED,
                MasteryStats::All => true,
                MasteryStats::None => false,
            };
            let with = with && can_master(cursed, unit);
            if with == plain.contains_key(&id) {
                continue;
            }
            let other = if with { unit.mastered() } else { plain.remove(&id) };
            let Some(other) = other else { continue };
            let was = std::mem::replace(unit, other);
            if with {
                plain.insert(id, was);
            }
            changed.push(id);
        }
        changed
    }

    /// The buildings that have their mastered stats.
    pub(crate) fn mastered(&self) -> impl Iterator<Item = UnitId> + '_ {
        self.plain.keys().copied()
    }

    /// A word as the game files have it: a mastered building without its mastery.
    pub(crate) fn plain(&self, id: UnitId) -> &Unit {
        self.plain.get(&id).unwrap_or(&self[id])
    }

    /// A word's stats the other way about: without mastery if it has its
    /// mastered stats, and with if it has not. `None` for a word that can't
    /// be mastered.
    pub(crate) fn other(&self, id: UnitId) -> Option<Counterpart> {
        if let Some(plain) = self.plain.get(&id) {
            return Some(Counterpart::Plain(plain.clone()));
        }
        let unit = &self[id];
        unit.mastered().filter(|_| can_master(&self.cursed, unit)).map(Counterpart::Mastered)
    }

    pub(crate) fn len(&self) -> usize {
        self.units.len()
    }

    /// Every word with its id, in id order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (UnitId, &Unit)> {
        self.index_order().zip(&self.units)
    }

    pub(crate) fn units(&self) -> impl Iterator<Item = &Unit> {
        self.units.iter()
    }

    fn index_order(&self) -> impl Iterator<Item = UnitId> + use<> {
        (0..self.units.len()).filter_map(UnitId::from_index)
    }

    /// The id the store's `id` column holds, if it names a word.
    pub(crate) fn id(&self, raw: u32) -> Option<UnitId> {
        UnitId::from_index(usize::try_from(raw).ok()?).filter(|id| id.index() < self.units.len())
    }

    /// Looks a word up, whatever its case.
    pub(crate) fn get(&self, word: &str) -> Option<(UnitId, &Unit)> {
        let word = if word.bytes().any(|b| b.is_ascii_uppercase()) {
            Cow::Owned(word.to_lowercase())
        } else {
            Cow::Borrowed(word)
        };
        let id = *self.index.get(word.as_ref())?;
        Some((id, &self[id]))
    }

    /// Whether a word is a mod that is sometimes a noun.
    pub(crate) fn is_noun_mod(&self, word: &str) -> bool {
        self.noun_mods.contains(word)
    }

    /// Why the game won't make a level from `word`, in its own words; `None` if it will.
    pub(crate) fn level_problem(&self, word: &str) -> Option<String> {
        let shown = word.to_uppercase();
        if word.len() < 3 {
            return Some("Too short, words must be 3+ letters.".into());
        }
        let Some((_, unit)) = self.get(word) else {
            return Some(format!("'{shown}' isn't a known word."));
        };
        if unit.kind().is_mod() && self.noun_mods.contains(&unit.word) {
            return Some("Sometimes a noun, but this word doesn't make a level. Sorry!".into());
        }
        if unit.kind().is_mod() {
            return Some(format!("'{shown}' is a modifier, not a noun. Only nouns seed levels."));
        }
        if !unit.kind().is_building() {
            return Some(format!("'{shown}' can't seed a level, needs to be a tower or harvester word."));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{fixture, game};

    #[test]
    fn loads_words() {
        let db = fixture();
        // NOPE is in units.json and on the blacklist.
        assert_eq!((db.len(), db.blacklisted), (20, 1));
        assert!(db.get("nope").is_none());
        assert!(db.cursed.contains("dire") && db.noun_mods.contains("fine"));

        // Lookup ignores case; ids index the database.
        let (id, fire) = db.get("FIRE").unwrap();
        assert_eq!((db[id].word.as_str(), fire.kind(), fire.points), ("fire", Kind::Tower, 7));
        assert_eq!(fire.definition, "Flames given off by something burning.");
        assert_eq!(db.id(id.raw()), Some(id));
        assert_eq!(db.id(1000), None);
    }

    /// Building stats are adjusted as the game adjusts them, and measured
    /// against the standard building.
    #[test]
    fn measures_buildings_against_the_standard() {
        let db = fixture();
        let Body::Tower(fire) = &db.get("fire").unwrap().1.body else { panic!("fire is a tower") };
        // The game adds twice the standard damage of 5 to every tower.
        assert_eq!((fire.damage.value, fire.damage.delta), (21.0, 6.0));
        assert_eq!((fire.health.value, fire.health.delta), (100.0, 0.0));
        let Body::Tower(banana) = &db.get("banana").unwrap().1.body else { panic!("banana is a tower") };
        assert_eq!(banana.speed_bonus(), 1.0);

        let Body::Harvester(mine) = &db.get("mine").unwrap().1.body else { panic!("mine is a harvester") };
        // Range beyond the standard 3 is stretched by 1.4.
        assert!((mine.range.value - 4.4).abs() < 1e-5 && (mine.range.delta - 1.4).abs() < 1e-5);
        assert!((mine.speed_bonus() - 0.6).abs() < 1e-5);
        assert_eq!(mine.resources, ["ore", "crystal"]);
        assert!(matches!(db.get("fry").unwrap().1.body, Body::Action));
    }

    /// Mastery as the game applies it: 40% more of what beats the standard
    /// building and of every special, nothing for what falls short.
    #[test]
    fn mastery() {
        let db = fixture();
        let close = |a: f32, b: f32| (a - b).abs() < 0.001;
        let (stone, unit) = db.get("stone").unwrap();
        let (Body::Tower(plain), Some(Counterpart::Mastered(other))) = (&unit.body, db.other(stone)) else {
            panic!()
        };
        let Body::Tower(better) = &other.body else { panic!() };
        assert!(close(plain.health.value, 180.0) && close(better.health.value, 212.0));
        assert!(close(better.armor.value, 5.2) && close(better.armor.delta, 4.2));
        // Standard damage and a slower shot stay as they are.
        assert!(close(better.damage.value, plain.damage.value));
        assert!(close(better.attack_interval, 1.4));
        let Body::Tower(fire) = &db.get("fire").unwrap().1.mastered().unwrap().body else { panic!() };
        assert!(close(fire.damage.delta, 8.4));
        // The save's mastered word is the stronger one, with the other kept.
        let (soup, unit) = db.get("soup").unwrap();
        assert!(close(unit.specials[0].value, 1.54) && close(db.plain(soup).specials[0].value, 1.1));
        assert!(matches!(db.other(soup), Some(Counterpart::Plain(_))));
        assert_eq!(db.mastered().collect::<Vec<_>>(), [soup]);
        // No mastery for a modifier or a cursed word.
        assert!(db.other(db.get("fry").unwrap().0).is_none());
        assert!(db.other(db.get("dire").unwrap().0).is_none());
    }

    /// The stats can be everything's mastered ones, or nothing's, whatever the save says.
    #[test]
    fn mastery_stats() {
        let mut db = fixture();
        let health = |db: &Db, word: &str| match &db.get(word).unwrap().1.body {
            Body::Tower(t) => t.health.value,
            _ => panic!(),
        };
        let (stone, soup) = (db.get("stone").unwrap().0, db.get("soup").unwrap().0);
        let all = db.set_mastery(MasteryStats::All);
        assert!(all.contains(&stone) && !all.contains(&soup));
        assert!(all.iter().all(|&id| db[id].kind().is_building() && !db.cursed.contains(&db[id].word)));
        assert!((health(&db, "stone") - 212.0).abs() < 0.001);
        assert!(matches!(db.other(stone), Some(Counterpart::Plain(_))));
        assert!(db.set_mastery(MasteryStats::All).is_empty());
        let none = db.set_mastery(MasteryStats::None);
        assert_eq!(none.len(), all.len() + 1);
        assert!((health(&db, "stone") - 180.0).abs() < 0.001);
        assert!(matches!(db.other(soup), Some(Counterpart::Mastered(_))));
        assert_eq!((db.mastered().count(), db.save.marks("soup").mastery), (0, 7));
        assert_eq!(db.set_mastery(MasteryStats::Auto), [soup]);
    }

    #[test]
    fn says_why_a_word_cannot_be_a_level() {
        let db = fixture();
        let problem = |word: &str| db.level_problem(word).unwrap_or_default();
        assert_eq!(problem("fire"), "");
        assert_eq!(problem("SOUP"), "");
        assert!(problem("fi").starts_with("Too short"));
        assert_eq!(problem("zzz"), "'ZZZ' isn't a known word.");
        assert!(problem("fine").starts_with("Sometimes a noun"));
        assert_eq!(problem("hot"), "'HOT' is a modifier, not a noun. Only nouns seed levels.");
    }

    /// Checked against the game's level preview.
    #[test]
    #[ignore = "needs the installed game"]
    fn body_colors() {
        let db = game();
        // DRILLABILITIES is drawn in the armour blue-gray.
        assert_eq!(db.get("drillabilities").unwrap().1.color, Rgb(140, 160, 184));
        // Every building gets a color; only words that aren't buildings go without.
        assert!(db.units().filter(|u| u.kind().is_building()).all(|u| u.color != color::NO_BODY));
    }
}
