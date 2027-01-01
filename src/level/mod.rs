//! Reproduces the rules of a level from its word.
//!
//! A level is named by a word, and the game derives everything about it from
//! that word alone: the difficulty from the word's letter points and length,
//! and the modifiers from a random generator seeded with a hash of the word
//! (the game's `LevelMods.For`). This is a port of that code, including the
//! .NET `System.Random` algorithm, so the same word gives the same rules here.

mod mastery;
mod mods;
mod quests;
mod random;

pub(crate) use mastery::{Goal, GoalKind, GoalRow, MASTERED, Mastery};
pub(crate) use mods::{Faction, Group, Mod, Tier};
pub(crate) use quests::{Quest, Quests};

use crate::data::capitalized;
use crate::filter::{Double, Edge, Rules, Unique};
use mods::{ALL_MODS, LOADOUT_MODS, Spec};
use random::{NetRandom, rng, stable_seed};

/// Unity's `Mathf.RoundToInt`: halves round to the even neighbour.
#[expect(clippy::cast_possible_truncation, reason = "only small percentages and counts are rounded")]
fn round_to_int(f: f32) -> i32 {
    f.round_ties_even() as i32
}

fn pct(f: f32) -> String {
    format!("{}%", round_to_int(f * 100.0))
}

/// A level: its difficulty and modifiers, all derived from the word that names it.
pub(crate) struct Level {
    pub(crate) word: String,
    pub(crate) difficulty: Tier,
    /// As the level preview shows it.
    pub(crate) waves: u32,
    pub(crate) faction: Faction,
    /// Every modifier of the level, as the game words them.
    pub(crate) descriptions: Vec<String>,
    /// The modifiers that restrict which words can be played.
    pub(crate) rules: Rules,
    /// The modifiers that restrict which words can be built together.
    pub(crate) unique: Unique,
    /// What the level asks of the buildings brought into it.
    pub(crate) starters: Starters,
    /// The stats the level cuts to 1 on every building's base.
    pub(crate) ones: Ones,
    /// The modifiers it rolled.
    pub(crate) mods: Vec<Mod>,
    /// The letter some drawn tiles become, in uppercase.
    pub(crate) curse: Option<u8>,
}

/// The base stats a level cuts to 1: a word keeps only what it has over the standard building.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) struct Ones {
    /// Of every building.
    pub(crate) health: bool,
    /// Of towers.
    pub(crate) damage: bool,
    /// Of towers.
    pub(crate) range: bool,
}

/// A level's restrictions on starting buildings (the game's `StarterWordAllowed`).
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) struct Starters {
    pub(crate) same_ends: bool,
    pub(crate) start_vowel: bool,
    /// The same letter twice in a row.
    pub(crate) double_letter: bool,
    /// 0 for no limit.
    pub(crate) max_len: usize,
    pub(crate) unique_letters: bool,
    /// Uppercase.
    pub(crate) first_letter: Option<u8>,
    /// How many buildings may be brought: the slots past it are dropped. 0 for no limit.
    pub(crate) most: usize,
}

impl Starters {
    /// The letter the starting buildings must start with, in uppercase.
    pub(crate) fn first_letter(&self) -> Option<u8> {
        self.first_letter
    }

    /// Which of the loadout's buildings start the level, slot by slot: those
    /// in the slots it has, that it lets start.
    pub(crate) fn bring<'a>(&self, loadout: impl Iterator<Item = &'a str>) -> Vec<bool> {
        let slots = if self.most == 0 { usize::MAX } else { self.most };
        loadout.enumerate().map(|(slot, word)| slot < slots && self.allow(word)).collect()
    }

    /// Whether `word` may start the level, wherever in the loadout it is.
    pub(crate) fn allow(&self, word: &str) -> bool {
        let word = word.to_ascii_uppercase();
        let letters = word.as_bytes();
        let (Some(&first), Some(&last)) = (letters.first(), letters.last()) else { return false };
        !(self.same_ends && first != last
            || self.start_vowel && !b"AEIOU".contains(&first)
            || self.first_letter.is_some_and(|letter| letter != first)
            || self.max_len > 0 && letters.len() > self.max_len
            || self.double_letter && !letters.windows(2).any(|pair| pair.first() == pair.last())
            || self.unique_letters
                && letters
                    .iter()
                    .enumerate()
                    .any(|(at, letter)| letters.iter().skip(at + 1).any(|l| l == letter)))
    }
}

/// The game counts internal waves but shows fewer (`WaveManager.DisplayWaveOf`).
fn display_wave(wave: u32) -> u32 {
    match wave {
        0..=2 => wave,
        3..=12 => 3 + (wave - 3) / 2,
        _ => 8 + (wave - 13) / 3,
    }
}

/// Where enemies come from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Spawn {
    OneSide,
    AdjacentSides,
    OppositeSides,
    AllSides,
    Anywhere,
}

impl Spawn {
    /// Mildest first.
    const ALL: [Spawn; 5] =
        [Spawn::OneSide, Spawn::AdjacentSides, Spawn::OppositeSides, Spawn::AllSides, Spawn::Anywhere];

    /// The harder the level, the likelier the worse ones.
    fn roll(tier: Tier, random: &mut NetRandom) -> Spawn {
        if tier < Tier::Hard {
            return Spawn::OneSide;
        }
        let n = random.next_double();
        let cuts: [f64; 4] = match tier {
            Tier::Hard => [0.5, 2.0, 2.0, 2.0],
            Tier::Nightmare => [0.35, 0.65, 0.85, 0.95],
            Tier::Abyssal => [0.3, 0.55, 0.8, 0.95],
            Tier::Void => [0.25, 0.45, 0.75, 0.95],
            _ => [0.5, 0.75, 0.85, 0.95],
        };
        let passed = cuts.iter().filter(|&&c| n >= c).count();
        Spawn::ALL.get(passed).copied().unwrap_or(Spawn::Anywhere)
    }

    /// Mod slots it takes up.
    fn cost(self) -> i32 {
        match self {
            Spawn::OneSide => 0,
            Spawn::AdjacentSides => 1,
            _ => 2,
        }
    }

    fn description(self) -> Option<&'static str> {
        match self {
            Spawn::OneSide => None,
            Spawn::AdjacentSides => Some("enemies attack from two adjacent sides"),
            Spawn::OppositeSides => Some("enemies attack from opposite sides"),
            Spawn::AllSides => Some("enemies attack from all four sides"),
            Spawn::Anywhere => Some("enemies can spawn anywhere on the map"),
        }
    }
}

/// Orders the modifiers by repeatedly drawing one with a chance proportional to its weight.
fn weighted_shuffle(mut pool: Vec<Spec>, random: &mut NetRandom) -> Vec<Spec> {
    let mut shuffled = Vec::with_capacity(pool.len());
    while !pool.is_empty() {
        let total: f32 = pool.iter().map(|m| m.weight).sum();
        let mut n = random.next_double() * f64::from(total);
        let mut index = pool.len() - 1;
        for (j, m) in pool.iter().enumerate() {
            n -= f64::from(m.weight);
            if n <= 0.0 {
                index = j;
                break;
            }
        }
        shuffled.push(pool.remove(index));
    }
    shuffled
}

/// The modifiers picked so far, and the slots left for more.
struct Picks {
    room: i32,
    mutexes: Vec<u8>,
    picked: Vec<Spec>,
}

impl Picks {
    fn conflicts_with(&self, m: &Spec) -> bool {
        (m.mutex != 0 && self.mutexes.contains(&m.mutex))
            || self.picked.iter().any(|p| m.conflicts.contains(&p.id) || p.conflicts.contains(&m.id))
    }

    fn take(&mut self, m: Spec) {
        self.room -= m.cost;
        if m.mutex != 0 {
            self.mutexes.push(m.mutex);
        }
        self.picked.push(m);
    }
}

impl Level {
    /// Records a modifier's description, capitalized as the game shows it.
    fn describe(&mut self, text: &str) {
        self.descriptions.push(capitalized(text));
    }

    /// The word rules of a modifier whose description is fixed.
    fn restrict(&mut self, id: Mod) {
        match id {
            Mod::TwoValuableLetters => {
                self.rules.valuable_count = 2;
                self.rules.valuable_points = 2;
            }
            Mod::DoubleLetter => self.rules.double = Double::Require,
            Mod::NoDoubleLetter => self.rules.double = Double::Forbid,
            Mod::StartVowel => self.rules.start = Edge::Vowel,
            Mod::EndVowel => self.rules.end = Edge::Vowel,
            Mod::StartConsonant => self.rules.start = Edge::Consonant,
            Mod::EndConsonant => self.rules.end = Edge::Consonant,
            Mod::UniqueTowerLetter => self.unique.tower_letter = true,
            Mod::UniqueTowerLen => self.unique.tower_len = true,
            Mod::UniqueModLen => self.unique.mod_len = true,
            Mod::LoadoutTwo => self.starters.most = 3,
            Mod::LoadoutOne => self.starters.most = 2,
            Mod::StartersSameEnds => self.starters.same_ends = true,
            Mod::StartersStartVowel => self.starters.start_vowel = true,
            Mod::StartersDoubleLetter => self.starters.double_letter = true,
            Mod::StartersMaxLen6 => self.starters.max_len = 6,
            Mod::StartersUniqueLetters => self.starters.unique_letters = true,
            Mod::Hp1Buildings => self.ones.health = true,
            Mod::Dmg1Towers => self.ones.damage = true,
            Mod::Range1Towers => self.ones.range = true,
            _ => {}
        }
    }

    /// Rolls a modifier's strength and applies it: its description, and its
    /// word rules if it has any.
    fn apply(&mut self, id: Mod, intensity: f32, tier: Tier, rng: &mut NetRandom) {
        // Every modifier draws its roll and its coin, used or not.
        #[expect(clippy::cast_possible_truncation, reason = "the game narrows the draw to a float too")]
        let roll = 0.75f32 + rng.next_double() as f32 * 0.5;
        let coin = tier >= Tier::Nightmare && rng.next(2) == 0;
        let x = intensity * roll;
        self.mods.push(id);
        if let Some(text) = id.fixed_text() {
            self.restrict(id);
            self.describe(text);
            return;
        }
        let text = match id {
            Mod::MoreBasics => format!("+{} basic spawns", pct(0.75 * x)),
            Mod::MoreElites => format!("+{} elite spawns", pct(0.75 * x)),
            Mod::Faster => format!("enemies +{} faster", pct(0.4 * x)),
            Mod::LessResources => format!("-{} resources per node", pct((0.2 * x).min(0.5))),
            Mod::TougherElites => format!("+{} tougher elites & minibosses", pct(0.75 * x)),
            Mod::TougherBosses => format!("+{} tougher bosses", pct(0.6 * x)),
            Mod::ArmorPerRound => {
                format!("+{} enemy armor, scaling per wave", round_to_int(2.0 * x).max(1))
            }
            Mod::HealPerTick => {
                format!("enemies heal {}/s, scaling per wave", round_to_int((3.0 * x).max(1.0)))
            }
            Mod::LetterCurse => {
                let chance = (0.15 * x).clamp(0.05, 0.3);
                let letters: &[u8] = if tier < Tier::Hard {
                    b"DGLNRST"
                } else if tier < Tier::Abyssal {
                    b"BCFHMPVWY"
                } else {
                    b"JKQXZ"
                };
                self.curse = rng.choose(letters);
                let letter = self.curse.map_or('?', char::from);
                format!("{} of drawn tiles become '{letter}'", pct(chance))
            }
            Mod::MinWordLen => {
                self.rules.min_len = (3 + tier.index() / 2).clamp(3, 6);
                format!("only words {}+ letters allowed", self.rules.min_len)
            }
            Mod::MinScrabble => {
                let extra = round_to_int(5.0 * tier.index() as f32 / 7.0);
                self.rules.min_points = 6 + u32::try_from(extra).unwrap_or(0);
                format!("words must total {}+ letter points", self.rules.min_points)
            }
            Mod::ValuableLetter => {
                self.rules.valuable_count = 1;
                self.rules.valuable_points = if coin { 3 } else { 2 };
                format!("words need a letter worth {}+ points", self.rules.valuable_points)
            }
            Mod::RequiredLetter => {
                let letter = rng.choose(b"AEIOULNSTR").unwrap_or(b'A');
                self.rules.required = Some(letter.to_ascii_lowercase());
                format!("every word you make must include the letter '{}'", char::from(letter))
            }
            Mod::StartersFirstLetter => {
                let picked = rng.choose(b"ABCDEFGHLMPRST");
                self.starters.first_letter = picked;
                let letter = picked.map_or('?', char::from);
                format!("your starting buildings must start with the letter '{letter}'")
            }
            // Everything else has a fixed text and was handled above.
            _ => return,
        };
        self.describe(&text);
    }

    /// The level a word makes. Does not check that the word is a valid level name.
    pub(crate) fn of(word: &str) -> Level {
        let word: String = word.chars().filter(char::is_ascii_alphabetic).collect::<String>().to_uppercase();
        let tier = Tier::of_word(&word);
        let spec = tier.spec();
        let intensity = spec.intensity;
        let seed = stable_seed(&word);
        // Enemy faction: its own generator, so it doesn't disturb the modifier rolls.
        let faction = rng(seed, 99_854_273).choose(&Faction::ALL).unwrap_or(Faction::Chess);
        let mut level = Level {
            difficulty: tier,
            waves: display_wave(spec.waves),
            faction,
            descriptions: Vec::new(),
            rules: Rules::default(),
            unique: Unique::default(),
            starters: Starters::default(),
            ones: Ones::default(),
            mods: Vec::new(),
            curse: None,
            word,
        };
        let mut random = rng(seed, 0x02C7_B93A);

        let spawn = Spawn::roll(tier, &mut random);
        if let Some(text) = spawn.description() {
            level.describe(text);
        }
        let eligible = ALL_MODS.iter().copied().filter(|m| tier >= m.min_tier).collect();
        let shuffled = weighted_shuffle(eligible, &mut random);

        // The top tiers always cap starting towers' mods, at the cost of a slot.
        let mut forced = 0;
        if tier >= Tier::Abyssal {
            level.apply(Mod::StarterModCap, intensity, tier, &mut random);
            forced = 1;
        }
        let mut picks = Picks {
            room: (spec.mod_slots - spawn.cost() - forced).max(0),
            mutexes: Vec::new(),
            picked: Vec::new(),
        };
        // They also get a restriction on the starting buildings, more often than not.
        if tier >= Tier::Abyssal {
            let mut loadout = rng(seed, 0x010A_D0E7);
            if loadout.next_double() < f64::from(0.6_f32) {
                let options: Vec<Spec> =
                    LOADOUT_MODS.iter().copied().filter(|m| m.cost <= picks.room).collect();
                if let Some(m) = loadout.choose(&options) {
                    level.apply(m.id, intensity, tier, &mut loadout);
                    picks.take(m);
                }
            }
        }
        let is_loadout = |id: Mod| LOADOUT_MODS.iter().any(|m| m.id == id);
        for m in shuffled {
            if picks.room <= 0 {
                break;
            }
            let excluded = is_loadout(m.id)
                || matches!(m.id, Mod::HarvesterStartersOnly | Mod::TowerStartersOnly)
                // The Math faction never gets extra elites.
                || (faction == Faction::Math && m.id == Mod::MoreElites);
            if m.cost <= picks.room && !excluded && !picks.conflicts_with(&m) {
                level.apply(m.id, intensity, tier, &mut random);
                picks.take(m);
            }
        }
        // Not a modifier it rolls: the hardest tier always has it, and the game lists it last.
        if tier >= Tier::Void {
            level.mods.push(Mod::Deterministic);
            level.describe(Mod::Deterministic.fixed_text().unwrap_or_default());
        }
        level
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn difficulty_tiers() {
        assert_eq!(Level::of("cat").difficulty, Tier::VeryEasy);
        let hard = Level::of("nonachievement");
        assert_eq!(hard.word, "NONACHIEVEMENT");
        assert_eq!(hard.difficulty, Tier::Void);
        assert_eq!(hard.waves, 16);
        // The game's own preview of this level: Abyssal, 14 waves, Symbols.
        let seen = Level::of("drillabilities");
        assert_eq!((seen.difficulty, seen.waves, seen.faction), (Tier::Abyssal, 14, Faction::Symbols));
        assert_eq!(seen.descriptions.len(), 4);
        assert_eq!(seen.rules.summary(), "ends with vowel");
        assert!(hard.descriptions.contains(&"Starting towers can only hold one mod".to_string()));
    }
}
