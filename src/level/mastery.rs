//! The three goals that master a building, and the levels they are set on.
//!
//! The game derives them from the word alone (its `WordMastery.GoalsFor`):
//! levels of the word's own difficulty, preferring those whose words mean
//! something similar, shuffled by a generator seeded from the word. This is a
//! port of that code. The save holds which goals are done as three bits, one
//! per goal, so 7 is mastered.

use super::random::{rng, stable_seed};
use super::{Level, Tier, round_to_int};
use crate::data::{Db, letter_value};
use crate::semantic::{Semantic, Similarities};

/// What a mastery value is when every goal is done.
pub(crate) const MASTERED: u8 = 7;

/// How many of a level's nearest words in meaning are tried first.
const BAND: usize = 150;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum GoalKind {
    /// Clear the level with only this word in the loadout.
    Solo,
    /// Reach this score on the level, with this word in the loadout.
    Score(i32),
    /// Finish the major quest and clear the level, with this word in the loadout.
    Major,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Goal {
    pub(crate) kind: GoalKind,
    /// The level, in capitals; `None` if the game finds none that will do.
    pub(crate) level: Option<String>,
}

/// The words that make levels, by difficulty: what the goals are picked from.
pub(crate) struct Mastery {
    /// Lowercase, in byte order, one list for each tier.
    tiers: Vec<Vec<String>>,
}

fn tier_of(word: &str) -> Tier {
    let points: u32 = word.bytes().map(letter_value).sum();
    Tier::of_score(points as f32 + 1.5 * word.len() as f32)
}

/// Whether the game lets a word be mastered: a building that isn't cursed.
fn is_level_word(db: &Db, word: &str) -> bool {
    word.len() >= 3
        && db.get(word).is_some_and(|(_, unit)| unit.kind().is_building())
        && !db.cursed.contains(word)
}

/// The game's test for two words being too alike to stand for different levels.
fn too_similar(a: &str, b: &str) -> bool {
    if a.starts_with(b) || b.starts_with(a) || a.ends_with(b) || b.ends_with(a) {
        return true;
    }
    let shorter = a.len().min(b.len());
    let shared = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
    if shared >= 5 || (shared >= 4 && shared + 1 >= shorter) {
        return true;
    }
    one_edit_apart(a.as_bytes(), b.as_bytes())
}

/// Whether one letter added, dropped or changed turns `a` into `b`.
fn one_edit_apart(a: &[u8], b: &[u8]) -> bool {
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if long.len() - short.len() > 1 {
        return false;
    }
    let front = short.iter().zip(long).take_while(|(x, y)| x == y).count();
    let back = short.iter().rev().zip(long.iter().rev()).take_while(|(x, y)| x == y).count();
    // What is left between the shared front and back is at most one letter of each.
    front + back + 1 >= long.len()
}

/// Whether `candidate` is unlike every level picked so far.
fn distinct(candidate: &str, picked: &[Option<&str>]) -> bool {
    picked.iter().flatten().all(|level| !too_similar(level, candidate))
}

/// Whether `word` may be brought into `level` as a starting building.
fn playable(level: &str, word: &str) -> bool {
    Level::of(level).starters.allow(word)
}

impl Mastery {
    pub(crate) fn new(db: &Db) -> Mastery {
        let mut tiers = vec![Vec::new(); Tier::ALL.len()];
        for unit in db.units().filter(|unit| is_level_word(db, &unit.word)) {
            if let Some(list) = tiers.get_mut(tier_of(&unit.word).index()) {
                list.push(unit.word.clone());
            }
        }
        for list in &mut tiers {
            list.sort_unstable();
        }
        Mastery { tiers }
    }

    fn tier_words(&self, tier: Tier) -> &[String] {
        self.tiers.get(tier.index()).map_or(&[], Vec::as_slice)
    }

    /// The words of a tier nearest `word` in meaning, nearest first.
    fn band(&self, word: &str, tier: Tier, sims: Option<&Similarities>) -> Vec<&str> {
        let Some(sims) = sims else { return Vec::new() };
        let mut near: Vec<(f32, &str)> = self
            .tier_words(tier)
            .iter()
            .filter(|other| !too_similar(word, other))
            .filter_map(|other| Some((sims.to(other)?, other.as_str())))
            .collect();
        // Stable, so equally near words stay in byte order, as the game leaves them.
        near.sort_by(|a, b| b.0.total_cmp(&a.0));
        near.truncate(BAND);
        near.into_iter().map(|(_, other)| other).collect()
    }

    /// The levels to try for `word`, in the game's order: the band, then the
    /// whole tier, each shuffled by the word's own generator.
    fn candidates<'a>(&'a self, word: &str, tier: Tier, band: &[&'a str]) -> Vec<&'a str> {
        let salt = 192_985 * (i32::try_from(tier.index()).unwrap_or(0) + 1);
        let shuffled = |mut list: Vec<&'a str>| {
            let mut random = rng(stable_seed(word), salt);
            for i in (1..list.len()).rev() {
                let j = random.next(i32::try_from(i + 1).unwrap_or(i32::MAX));
                list.swap(i, usize::try_from(j).unwrap_or(0));
            }
            list
        };
        let mut all = shuffled(band.to_vec());
        all.extend(shuffled(self.tier_words(tier).iter().map(String::as_str).collect()));
        all
    }

    /// The three goals that master `word`; `None` if it can't be mastered.
    /// Without the semantic data the levels are picked as the game would pick
    /// them without it, which are not the ones it shows.
    pub(crate) fn goals(&self, db: &Db, sem: Option<&Semantic>, word: &str) -> Option<[Goal; 3]> {
        let word = word.to_lowercase();
        if !is_level_word(db, &word) {
            return None;
        }
        let tier = tier_of(&word);
        let sims = sem.and_then(|sem| sem.similarities(&word));
        let band = self.band(&word, tier, sims.as_ref());
        let mut slots: [Option<&str>; 3] = [None; 3];
        let mut filled = 0;
        for level in self.candidates(&word, tier, &band) {
            if filled >= slots.len() {
                break;
            }
            if !too_similar(&word, level) && distinct(level, &slots) {
                if let Some(slot) = slots.get_mut(filled) {
                    *slot = Some(level);
                }
                filled += 1;
            }
        }
        // A level the word can't be brought into is replaced, from easier tiers if need be.
        for slot in &mut slots {
            *slot = slot.filter(|level| playable(level, &word));
        }
        for below in Tier::ALL.iter().rev().skip_while(|t| **t != tier) {
            if slots.iter().all(Option::is_some) {
                break;
            }
            let near = if *below == tier { band.clone() } else { self.band(&word, *below, sims.as_ref()) };
            let mut hole = slots.iter().position(Option::is_none);
            for level in self.candidates(&word, *below, &near) {
                let Some(at) = hole else { break };
                if !too_similar(&word, level) && distinct(level, &slots) && playable(level, &word) {
                    if let Some(slot) = slots.get_mut(at) {
                        *slot = Some(level);
                    }
                    hole = slots.iter().enumerate().skip(at + 1).find(|(_, s)| s.is_none()).map(|(i, _)| i);
                }
            }
        }
        let target = round_to_int((30.0 + 5.0 * tier.index() as f32) * 0.75);
        let kinds = [GoalKind::Solo, GoalKind::Score(target), GoalKind::Major];
        let mut levels = slots.into_iter().map(|level| level.map(str::to_uppercase));
        Some(kinds.map(|kind| Goal { kind, level: levels.next().flatten() }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{fixture, fixture_semantic, game};

    #[test]
    fn alike_words() {
        for (a, b) in [("ore", "ores"), ("retain", "detain"), ("stone", "stones"), ("farm", "arm")] {
            assert!(too_similar(a, b) && too_similar(b, a), "{a} {b}");
        }
        // Five shared first letters is alike however the words end.
        assert!(too_similar("overadjust", "overachieve"));
        for (a, b) in [("soup", "stone"), ("fire", "fore2"), ("axe", "tin")] {
            assert!(!too_similar(a, b), "{a} {b}");
        }
    }

    #[test]
    fn only_buildings_that_are_not_cursed_have_goals() {
        let db = fixture();
        let sem = fixture_semantic(&db);
        let mastery = Mastery::new(&db);
        assert!(mastery.goals(&db, Some(&sem), "fry").is_none());
        assert!(mastery.goals(&db, Some(&sem), "zzz").is_none());
        let goals = mastery.goals(&db, Some(&sem), "SOUP").unwrap();
        assert_eq!(goals.each_ref().map(|g| g.kind), [GoalKind::Solo, GoalKind::Score(22), GoalKind::Major]);
        // Never the word itself, nor the same level twice.
        let levels: Vec<&str> = goals.iter().filter_map(|g| g.level.as_deref()).collect();
        assert!(!levels.is_empty() && !levels.contains(&"SOUP"));
        assert!(levels.iter().all(|l| levels.iter().filter(|m| m == &l).count() == 1));
    }

    /// The game's own mastery screen for HYPEREFFICIENCY asks for OVERADJUSTMENT.
    #[test]
    #[ignore = "needs the installed game"]
    fn game_goals() {
        let db = game();
        let sem = Semantic::load(&db).unwrap();
        let mastery = Mastery::new(&db);
        let goals = mastery.goals(&db, Some(&sem), "hyperefficiency").unwrap();
        let levels: Vec<&str> = goals.iter().filter_map(|g| g.level.as_deref()).collect();
        assert!(levels.contains(&"OVERADJUSTMENT"), "{levels:?}");
    }

    /// Prints the goals of every word the save has mastery for, and whether
    /// each level is in the save's play history.
    #[test]
    #[ignore = "a report, not a check: run with --ignored --nocapture; needs the installed game and a save"]
    fn goals_against_the_save() {
        let db = game();
        let sem = Semantic::load(&db).unwrap();
        let mastery = Mastery::new(&db);
        let dir = db.paths.save.clone().unwrap();
        let save = std::fs::read_to_string(dir.join("save.json")).unwrap();
        let (mut hit, mut miss) = (0, 0);
        for (word, marks) in db.save.marked().filter(|(_, m)| m.mastery > 0) {
            let Some(goals) = mastery.goals(&db, Some(&sem), word) else { continue };
            for (bit, goal) in goals.iter().enumerate() {
                let level = goal.level.clone().unwrap_or_default();
                let done = marks.mastery & (1 << bit) != 0;
                let played = save.contains(&format!("{}\\t", level.to_lowercase()));
                if done {
                    if played { hit += 1 } else { miss += 1 }
                }
                println!("{word:<16} goal {bit} {level:<18} done {done:<5} played {played}");
            }
        }
        println!("{hit} done goals whose level was played, {miss} whose level was not");
    }
}
