//! A word of the game and the building or modifier it makes.

use serde::Deserialize;

/// A colour as red, green, blue.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct Rgb(pub(crate) u8, pub(crate) u8, pub(crate) u8);

/// Identifies a word: its position in `Db::units`. Only `Db` makes these, so
/// one always names a word that exists.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub(crate) struct UnitId(u32);

impl UnitId {
    pub(super) fn from_index(index: usize) -> Option<UnitId> {
        u32::try_from(index).ok().map(UnitId)
    }

    pub(crate) fn index(self) -> usize {
        self.0 as usize
    }

    /// The id as the store's `id` column holds it.
    pub(crate) fn raw(self) -> u32 {
        self.0
    }
}

/// Position of an ASCII letter in the alphabet, either case.
fn letter_index(letter: u8) -> Option<usize> {
    letter.is_ascii_alphabetic().then(|| usize::from(letter.to_ascii_lowercase() - b'a'))
}

/// Scrabble point value of a letter, as the game's `Letters.Value` defines it.
pub(crate) fn letter_value(c: u8) -> u32 {
    match c.to_ascii_lowercase() {
        b'a' | b'e' | b'i' | b'o' | b'u' | b'l' | b'n' | b's' | b't' | b'r' => 1,
        b'd' | b'g' => 2,
        b'b' | b'c' | b'm' | b'p' => 3,
        b'f' | b'h' | b'v' | b'w' | b'y' => 4,
        b'k' => 5,
        b'j' | b'x' => 8,
        b'q' | b'z' => 10,
        _ => 0,
    }
}

/// Letter points of a word: the sum of its letters' values.
pub(crate) fn word_points(word: &str) -> u32 {
    word.bytes().map(letter_value).sum()
}

/// The game's power rating of a word with these letter points and this many
/// letters: the points plus 1.5 per letter. It ranks words and sets a level's difficulty.
pub(crate) fn rating_of(points: u32, letters: usize) -> f32 {
    points as f32 + 1.5 * letters as f32
}

/// How many of each letter a word or a rack holds.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct LetterCounts([u8; 26]);

impl LetterCounts {
    /// Counts the letters of `text`, ignoring case and anything that isn't a letter.
    pub(crate) fn of(text: &str) -> LetterCounts {
        let mut counts = LetterCounts::default();
        for letter in text.bytes() {
            counts.add(letter);
        }
        counts
    }

    /// Counts one more of `letter` and returns how many that makes; 0 for what isn't a letter.
    fn add(&mut self, letter: u8) -> u8 {
        let Some(n) = letter_index(letter).and_then(|slot| self.0.get_mut(slot)) else { return 0 };
        *n = n.saturating_add(1);
        *n
    }

    /// Each letter of `text` with whether these counts cover it: the letters
    /// are taken off the counts in turn, from the left, and those left over
    /// are not covered. Nor is anything that isn't a letter.
    pub(crate) fn cover<'a>(&'a self, text: &'a str) -> impl Iterator<Item = (u8, bool)> + 'a {
        let mut taken = LetterCounts::default();
        text.bytes().map(move |letter| {
            let n = taken.add(letter);
            (letter, n > 0 && n <= self.get(letter))
        })
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.iter().all(|&n| n == 0)
    }

    /// How many of `letter` there are.
    pub(crate) fn get(&self, letter: u8) -> u8 {
        letter_index(letter).and_then(|i| self.0.get(i)).copied().unwrap_or(0)
    }

    /// Each letter, lowercase, with its count, from `a` to `z`.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (char, u8)> + '_ {
        ('a'..='z').zip(self.0)
    }

    /// The counts alone, from `a` to `z`.
    pub(crate) fn counts(&self) -> impl Iterator<Item = u8> + '_ {
        self.0.iter().copied()
    }

    /// How many letters this needs that `rack` lacks.
    pub(crate) fn short_of(&self, rack: &LetterCounts) -> usize {
        self.0.iter().zip(rack.0).map(|(&need, have)| usize::from(need.saturating_sub(have))).sum()
    }

    /// The letters this needs that `rack` lacks, uppercase, in alphabetical order.
    pub(crate) fn missing_from(&self, rack: &LetterCounts) -> String {
        let mut out = String::new();
        for ((letter, need), have) in self.iter().zip(rack.counts()) {
            for _ in have..need {
                out.push(letter.to_ascii_uppercase());
            }
        }
        out
    }
}

/// What a word makes, as the `kind` of a `units.json` entry spells it. The two
/// modifier kinds are both shown as "mod".
#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum Kind {
    Tower,
    Harvester,
    #[serde(rename = "MODIFIER_ACTION")]
    Action,
    #[serde(rename = "MODIFIER_QUALITY")]
    Quality,
    /// A kind this version doesn't know, or none.
    #[default]
    #[serde(other)]
    Other,
}

impl Kind {
    /// As it is shown, and as the store's `kind` column spells it.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Kind::Tower => "tower",
            Kind::Harvester => "harvester",
            Kind::Action | Kind::Quality => "mod",
            Kind::Other => "other",
        }
    }

    pub(crate) fn short(self) -> &'static str {
        match self {
            Kind::Tower => "TWR",
            Kind::Harvester => "HRV",
            Kind::Action | Kind::Quality => "MOD",
            Kind::Other => "???",
        }
    }

    pub(crate) fn is_building(self) -> bool {
        matches!(self, Kind::Tower | Kind::Harvester)
    }

    pub(crate) fn is_mod(self) -> bool {
        matches!(self, Kind::Action | Kind::Quality)
    }
}

/// A special ability of a building, e.g. pierce 3.
#[derive(Deserialize, Clone, Debug)]
pub(crate) struct Special {
    pub(crate) name: String,
    pub(crate) value: f32,
}

/// How a modifier changes a stat.
#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Op {
    Add,
    Mult,
    Grant,
    /// An operation this version doesn't know; shown like `Add`.
    #[serde(other)]
    Other,
}

/// A change a modifier makes to the building it is put on.
#[derive(Deserialize, Clone, Debug)]
pub(crate) struct Delta {
    pub(crate) stat: String,
    pub(crate) op: Op,
    pub(crate) value: f32,
}

/// A building stat: its value, and how far that is from the standard building's.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Measure {
    pub(crate) value: f32,
    pub(crate) delta: f32,
}

impl Measure {
    /// The same stat at another distance from the standard.
    fn moved(self, delta: f32) -> Measure {
        Measure { value: self.value - self.delta + delta, delta }
    }
}

#[derive(Clone)]
pub(crate) struct Tower {
    pub(crate) health: Measure,
    pub(crate) armor: Measure,
    pub(crate) damage: Measure,
    pub(crate) range: Measure,
    /// Seconds between shots.
    pub(crate) attack_interval: f32,
}

impl Tower {
    /// How much faster than the standard tower it shoots, as the
    /// `attack_speed` stat counts it: 0 is standard, 1 is twice as fast.
    pub(crate) fn speed_bonus(&self) -> f32 {
        1.0 / self.attack_interval.max(0.01) - 1.0
    }
}

#[derive(Clone)]
pub(crate) struct Harvester {
    pub(crate) health: Measure,
    pub(crate) armor: Measure,
    pub(crate) amount: Measure,
    /// Seconds between harvests; a negative delta is faster than standard.
    pub(crate) interval: Measure,
    pub(crate) range: Measure,
    pub(crate) resources: Vec<String>,
}

impl Harvester {
    /// How much faster than the standard harvester it works, counted like
    /// `Tower::speed_bonus`.
    pub(crate) fn speed_bonus(&self) -> f32 {
        let standard = self.interval.value - self.interval.delta;
        standard / self.interval.value.max(0.01) - 1.0
    }
}

/// What a word makes, with the stats only that kind of thing has.
#[derive(Clone)]
pub(crate) enum Body {
    Tower(Tower),
    Harvester(Harvester),
    Action,
    Quality,
    Other,
}

#[derive(Clone)]
pub(crate) struct Unit {
    /// Lowercase.
    pub(crate) word: String,
    /// Sum of the letter point values.
    pub(crate) points: u32,
    pub(crate) counts: LetterCounts,
    pub(crate) body: Body,
    pub(crate) specials: Vec<Special>,
    pub(crate) deltas: Vec<Delta>,
    /// Part of speech.
    pub(crate) pos: String,
    pub(crate) definition: String,
    /// The colour the game paints this building's letter (`TowerFinish`).
    pub(crate) color: Rgb,
}

impl Unit {
    pub(crate) fn kind(&self) -> Kind {
        match self.body {
            Body::Tower(_) => Kind::Tower,
            Body::Harvester(_) => Kind::Harvester,
            Body::Action => Kind::Action,
            Body::Quality => Kind::Quality,
            Body::Other => Kind::Other,
        }
    }

    /// How much faster than the standard building of its kind this one works.
    /// `None` for a modifier.
    pub(crate) fn speed_bonus(&self) -> Option<f32> {
        match &self.body {
            Body::Tower(t) => Some(t.speed_bonus()),
            Body::Harvester(h) => Some(h.speed_bonus()),
            _ => None,
        }
    }

    /// The building as it is once mastered (the game's `WordMastery.Apply`):
    /// what each stat has over the standard building grows by 40%, what it
    /// lacks stays, and every special is worth 40% more. `None` for a modifier.
    pub(crate) fn mastered(&self) -> Option<Unit> {
        const BONUS: f32 = 1.4;
        let up = |m: Measure| if m.delta > 0.0 { m.moved(m.delta * BONUS) } else { m };
        // An interval is better shorter, and never under a twentieth of a second.
        let floor = 0.05;
        let down = |m: Measure| {
            if m.delta < 0.0 { m.moved((m.delta * BONUS).max(floor - (m.value - m.delta))) } else { m }
        };
        let body = match &self.body {
            Body::Tower(t) => {
                // The standard tower shoots once a second.
                let interval = down(Measure { value: t.attack_interval, delta: t.attack_interval - 1.0 });
                Body::Tower(Tower {
                    health: up(t.health),
                    armor: up(t.armor),
                    damage: up(t.damage),
                    range: up(t.range),
                    attack_interval: interval.value,
                })
            }
            Body::Harvester(h) => Body::Harvester(Harvester {
                health: up(h.health),
                armor: up(h.armor),
                amount: up(h.amount),
                interval: down(h.interval),
                range: up(h.range),
                resources: h.resources.clone(),
            }),
            _ => return None,
        };
        let specials =
            self.specials.iter().map(|s| Special { name: s.name.clone(), value: s.value * BONUS }).collect();
        Some(Unit { body, specials, ..self.clone() })
    }

    /// The game's power rating of the word.
    pub(crate) fn rating(&self) -> f32 {
        rating_of(self.points, self.word.len())
    }
}
