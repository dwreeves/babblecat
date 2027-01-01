//! Word filters: rack letters, kind, glob, stat and the per-level word rules.
//! These only describe a search; `store` turns them into SQL.

use crate::data::{Kind, LetterCounts};
use crate::level::{Faction, Mod, Starters, Tier};
use crate::split::SplitSearch;
#[cfg(feature = "native")]
use clap::ValueEnum;
use std::collections::{BTreeMap, BTreeSet};

/// The kinds of word a search can ask for. Both modifier kinds count as `Mod`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum WordKind {
    Tower,
    Harvester,
    Mod,
}

impl WordKind {
    pub(crate) const ALL: [WordKind; 3] = [WordKind::Tower, WordKind::Harvester, WordKind::Mod];

    /// The kind a search files a word under; `None` for a word that makes nothing known.
    pub(crate) fn of(kind: Kind) -> Option<WordKind> {
        match kind {
            Kind::Tower => Some(WordKind::Tower),
            Kind::Harvester => Some(WordKind::Harvester),
            Kind::Action | Kind::Quality => Some(WordKind::Mod),
            Kind::Other => None,
        }
    }

    /// As the `kind` column spells it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            WordKind::Tower => "tower",
            WordKind::Harvester => "harvester",
            WordKind::Mod => "mod",
        }
    }
}

/// A resource a harvester can gather.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Resource {
    Wood,
    Ore,
    Crystal,
}

impl Resource {
    pub(crate) const ALL: [Resource; 3] = [Resource::Wood, Resource::Ore, Resource::Crystal];

    /// As the game data spells it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Resource::Wood => "wood",
            Resource::Ore => "ore",
            Resource::Crystal => "crystal",
        }
    }
}

/// What the player's save can say about a word.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum Status {
    /// It has been played. Ruled out, this finds the words never played.
    Known,
    Unlocked,
    Favorite,
    Mastered,
    /// Some of its mastery goals are done, not all.
    Partial,
}

impl Status {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Status::Known => "known",
            Status::Unlocked => "unlocked",
            Status::Favorite => "favorite",
            Status::Mastered => "mastered",
            Status::Partial => "partially mastered",
        }
    }
}

/// A setting with a fixed list of choices, which keys and clicks step through.
pub(crate) trait Choice: Copy + PartialEq + 'static {
    /// Every choice in the order they are stepped through, the default first.
    const ALL: &'static [Self];

    fn label(self) -> &'static str;

    /// Where the choice is in `ALL`.
    fn index(self) -> usize {
        Self::ALL.iter().position(|choice| *choice == self).unwrap_or(0)
    }

    /// The next choice, or the previous one going backwards. They loop.
    fn step(self, forward: bool) -> Self {
        let len = Self::ALL.len().max(1);
        let to = (self.index() + if forward { 1 } else { len - 1 }) % len;
        Self::ALL.get(to).copied().unwrap_or(self)
    }
}

/// Whether a search asks for something, rules it out, or lets it be: the
/// three states of a tick box that can also forbid, in the order a click
/// steps through them.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum Tri {
    #[default]
    Any,
    Yes,
    No,
}

impl Tri {
    /// Whether it must be so (true) or must not (false); `None` for either.
    pub(crate) fn must(self) -> Option<bool> {
        match self {
            Tri::Any => None,
            Tri::Yes => Some(true),
            Tri::No => Some(false),
        }
    }
}

impl From<Option<bool>> for Tri {
    fn from(must: Option<bool>) -> Tri {
        match must {
            None => Tri::Any,
            Some(true) => Tri::Yes,
            Some(false) => Tri::No,
        }
    }
}

impl Choice for Tri {
    const ALL: &'static [Tri] = &[Tri::Any, Tri::Yes, Tri::No];

    fn label(self) -> &'static str {
        match self {
            Tri::Any => "Any",
            Tri::Yes => "Yes",
            Tri::No => "No",
        }
    }
}

/// Something a search can ask a word to be, or not to be: a tick box of the
/// advanced search.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Tick {
    Kind(WordKind),
    Harvests(Resource),
    Status(Status),
    /// Of the level a word makes.
    Tier(Tier),
    Faction(Faction),
}

impl Tick {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Tick::Kind(WordKind::Tower) => "Tower",
            Tick::Kind(WordKind::Harvester) => "Harvester",
            Tick::Kind(WordKind::Mod) => "Mod",
            Tick::Harvests(Resource::Wood) => "Wood",
            Tick::Harvests(Resource::Ore) => "Ore",
            Tick::Harvests(Resource::Crystal) => "Crystal",
            Tick::Status(Status::Known) => "Known",
            Tick::Status(Status::Unlocked) => "Unlocked",
            Tick::Status(Status::Favorite) => "Favorite",
            Tick::Status(Status::Mastered) => "Mastered",
            Tick::Status(Status::Partial) => "Partially mastered",
            Tick::Tier(tier) => tier.name(),
            Tick::Faction(faction) => faction.name(),
        }
    }
}

/// The `--kind` choices of the command line.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[cfg_attr(feature = "native", derive(ValueEnum))]
pub(crate) enum KindFilter {
    #[default]
    All,
    Tower,
    Harvester,
    Mod,
}

impl KindFilter {
    pub(crate) fn kind(self) -> Option<WordKind> {
        match self {
            KindFilter::All => None,
            KindFilter::Tower => Some(WordKind::Tower),
            KindFilter::Harvester => Some(WordKind::Harvester),
            KindFilter::Mod => Some(WordKind::Mod),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[cfg_attr(feature = "native", derive(ValueEnum))]
pub(crate) enum Edge {
    #[default]
    Any,
    /// The game lets Y count as a vowel here
    Vowel,
    /// The game lets Y count as a consonant here too
    Consonant,
}

impl Choice for Edge {
    const ALL: &'static [Edge] = &[Edge::Any, Edge::Vowel, Edge::Consonant];

    fn label(self) -> &'static str {
        match self {
            Edge::Any => "Any",
            Edge::Vowel => "Vowel",
            Edge::Consonant => "Consonant",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[cfg_attr(feature = "native", derive(ValueEnum))]
pub(crate) enum Double {
    #[default]
    Any,
    /// Some letter must appear twice
    Require,
    /// No letter may appear twice
    Forbid,
}

impl Choice for Double {
    const ALL: &'static [Double] = &[Double::Any, Double::Require, Double::Forbid];

    fn label(self) -> &'static str {
        match self {
            Double::Any => "Any",
            Double::Require => "Required",
            Double::Forbid => "Forbidden",
        }
    }
}

/// The word rules a level can impose (the game's `WordRuleFail`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Rules {
    pub(crate) min_len: usize,
    /// Minimum total of letter points.
    pub(crate) min_points: u32,
    /// How many letters must be worth at least `valuable_points`.
    pub(crate) valuable_count: u32,
    pub(crate) valuable_points: u32,
    pub(crate) double: Double,
    pub(crate) start: Edge,
    pub(crate) end: Edge,
    pub(crate) required: Option<u8>,
}

impl Default for Rules {
    fn default() -> Self {
        Rules {
            min_len: 3,
            min_points: 0,
            valuable_count: 0,
            valuable_points: 2,
            double: Double::Any,
            start: Edge::Any,
            end: Edge::Any,
            required: None,
        }
    }
}

impl Rules {
    /// The rules that differ from the defaults, each described in a few words.
    pub(crate) fn parts(&self) -> Vec<String> {
        let mut parts = Vec::new();
        if self.min_len != Rules::default().min_len {
            parts.push(format!("{}+ letters", self.min_len));
        }
        if self.min_points > 0 {
            parts.push(format!("{}+ points", self.min_points));
        }
        if self.valuable_count > 0 {
            parts.push(format!(
                "{} letter{} worth {}+",
                self.valuable_count,
                if self.valuable_count == 1 { "" } else { "s" },
                self.valuable_points
            ));
        }
        match self.double {
            Double::Require => parts.push("double letter".into()),
            Double::Forbid => parts.push("no double letter".into()),
            Double::Any => {}
        }
        if self.start != Edge::Any {
            parts.push(format!("starts with {}", self.start.label().to_lowercase()));
        }
        if self.end != Edge::Any {
            parts.push(format!("ends with {}", self.end.label().to_lowercase()));
        }
        if let Some(c) = self.required {
            parts.push(format!("includes {}", (c as char).to_ascii_uppercase()));
        }
        parts
    }

    /// `parts` as one line; "none" when the rules are the defaults.
    pub(crate) fn summary(&self) -> String {
        let parts = self.parts();
        if parts.is_empty() { "none".into() } else { parts.join(", ") }
    }
}

/// The level rules that hold between the words built in one level.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Unique {
    /// Towers must all start with different letters.
    pub(crate) tower_letter: bool,
    /// Each new tower needs a word length no other tower has.
    pub(crate) tower_len: bool,
    /// Each new mod needs a word length no other mod has.
    pub(crate) mod_len: bool,
}

/// What a search asks of the level a word makes. Asking anything leaves only words that make one.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct LevelSearch {
    /// Difficulties it must be one of (true), or must not be (false).
    pub(crate) tiers: BTreeMap<Tier, bool>,
    pub(crate) factions: BTreeMap<Faction, bool>,
    /// Modifiers it must have, or must not.
    pub(crate) mods: BTreeMap<Mod, bool>,
    /// The letter its starting buildings must start with, lowercase.
    pub(crate) starts: Option<u8>,
    /// The letter some of its drawn tiles become, lowercase.
    pub(crate) curse: Option<u8>,
}

impl LevelSearch {
    /// How many things it asks of a level.
    pub(crate) fn asked(&self) -> usize {
        let letters = usize::from(self.starts.is_some()) + usize::from(self.curse.is_some());
        self.tiers.len() + self.factions.len() + self.mods.len() + letters
    }
}

/// Whether a word must meet what the level in play asks of words, each of
/// its two sets of restrictions on its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Meets {
    /// What the level asks of the buildings brought into it.
    pub(crate) starting: Tri,
    /// What it asks of the words played in it.
    pub(crate) level: Tri,
}

impl Meets {
    /// Either way, for both.
    pub(crate) const ANY: Meets = Meets { starting: Tri::Any, level: Tri::Any };
}

/// A word list is of what can be played: whether it could have started is no matter.
impl Default for Meets {
    fn default() -> Meets {
        Meets { level: Tri::Yes, ..Meets::ANY }
    }
}

/// The advanced search: everything a level rule can ask for, and more.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Search {
    pub(crate) rules: Rules,
    pub(crate) max_len: Option<u32>,
    pub(crate) max_consonants: Option<u32>,
    pub(crate) max_vowels: Option<u32>,
    /// How many different letters must be repeated.
    pub(crate) repeated: u32,
    /// How many times each of them must appear, at least; twice if it is less.
    pub(crate) repeat_times: u32,
    /// The same letter twice in a row: only words with it, or only those without.
    pub(crate) adjacent: Tri,
    /// First and last letter must match.
    pub(crate) same_ends: bool,
    /// Only cursed words, or only uncursed ones.
    pub(crate) cursed: Tri,
    /// Only words with a semantic bonus on a used word.
    pub(crate) bonus: bool,
    /// What the save must say of a word (true) or must not (false).
    pub(crate) status: BTreeMap<Status, bool>,
    /// Only palindromes, or only words that aren't.
    pub(crate) palindrome: Tri,
    /// Kinds to show. Empty means all.
    pub(crate) kinds: BTreeSet<WordKind>,
    /// Kinds to leave out.
    pub(crate) kinds_not: BTreeSet<WordKind>,
    /// Resources the word must not harvest.
    pub(crate) harvests_not: Vec<Resource>,
    /// Resources the word must harvest, in the order they were asked for.
    pub(crate) harvests: Vec<Resource>,
    /// Stats the word must have, by column name.
    pub(crate) stats: Vec<String>,
    pub(crate) level: LevelSearch,
    pub(crate) meets: Meets,
    /// What a split of the rack must be as a whole. Only a list of splits asks it.
    pub(crate) split: SplitSearch,
}

impl Search {
    /// What the search asks of a tick box.
    pub(crate) fn asks(&self, tick: Tick) -> Tri {
        let must = match tick {
            Tick::Kind(kind) if self.kinds.contains(&kind) => Some(true),
            Tick::Kind(kind) => self.kinds_not.contains(&kind).then_some(false),
            Tick::Harvests(resource) if self.harvests.contains(&resource) => Some(true),
            Tick::Harvests(resource) => self.harvests_not.contains(&resource).then_some(false),
            Tick::Status(status) => self.status.get(&status).copied(),
            Tick::Tier(tier) => self.level.tiers.get(&tier).copied(),
            Tick::Faction(faction) => self.level.factions.get(&faction).copied(),
        };
        must.into()
    }

    /// Sets a tick box: what it stands for must be so, must not, or either.
    pub(crate) fn ask(&mut self, tick: Tick, state: Tri) {
        match tick {
            Tick::Kind(kind) => {
                self.kinds.remove(&kind);
                self.kinds_not.remove(&kind);
                match state.must() {
                    Some(true) => self.kinds.insert(kind),
                    Some(false) => self.kinds_not.insert(kind),
                    None => false,
                };
            }
            Tick::Harvests(resource) => {
                self.harvests.retain(|r| *r != resource);
                self.harvests_not.retain(|r| *r != resource);
                match state.must() {
                    Some(true) => self.harvests.push(resource),
                    Some(false) => self.harvests_not.push(resource),
                    None => {}
                }
            }
            Tick::Status(status) => {
                match state.must() {
                    Some(must) => self.status.insert(status, must),
                    None => self.status.remove(&status),
                };
            }
            Tick::Tier(tier) => {
                match state.must() {
                    Some(must) => self.level.tiers.insert(tier, must),
                    None => self.level.tiers.remove(&tier),
                };
            }
            Tick::Faction(faction) => {
                match state.must() {
                    Some(must) => self.level.factions.insert(faction, must),
                    None => self.level.factions.remove(&faction),
                };
            }
        }
    }

    /// What is asked of a word, each thing in a few words.
    pub(crate) fn parts(&self) -> Vec<String> {
        let mut parts = self.rules.parts();
        if let Some(n) = self.max_len {
            parts.push(format!("up to {n} letters"));
        }
        if let Some(n) = self.max_consonants {
            parts.push(format!("up to {n} consonants"));
        }
        if let Some(n) = self.max_vowels {
            parts.push(format!("up to {n} vowels"));
        }
        if self.repeated > 0 {
            let times =
                if self.repeat_times > 2 { format!(" x{}", self.repeat_times) } else { String::new() };
            parts.push(format!("{} repeated{times}", self.repeated));
        }
        if self.same_ends {
            parts.push("same first and last".into());
        }
        let states =
            [(self.adjacent, "double letter"), (self.palindrome, "palindrome"), (self.cursed, "cursed")];
        for (state, name) in states {
            match state {
                Tri::Any => {}
                Tri::Yes => parts.push(name.into()),
                Tri::No => parts.push(format!("not {name}")),
            }
        }
        if self.bonus {
            parts.push("bonus with a used word".into());
        }
        for (status, must) in &self.status {
            parts.push(format!("{}{}", if *must { "" } else { "not " }, status.name()));
        }
        if !self.kinds.is_empty() {
            let names: Vec<&str> = self.kinds.iter().map(|k| k.name()).collect();
            parts.push(names.join(" or "));
        }
        parts.extend(self.kinds_not.iter().map(|k| format!("not {}", k.name())));
        parts.extend(self.harvests_not.iter().map(|r| format!("no {}", r.name())));
        if !self.harvests.is_empty() {
            let names: Vec<&str> = self.harvests.iter().map(|r| r.name()).collect();
            parts.push(format!("harvests {}", names.join(" and ")));
        }
        parts.extend(self.stats.iter().cloned());
        let level = self.level.asked();
        if level > 0 {
            parts.push(format!("{level} level mod{}", if level == 1 { "" } else { "s" }));
        }
        match self.meets.starting {
            Tri::Any => {}
            Tri::Yes => parts.push("can start".into()),
            Tri::No => parts.push("can't start".into()),
        }
        match self.meets.level {
            Tri::Any => parts.push("restricted too".into()),
            Tri::Yes => {}
            Tri::No => parts.push("restricted only".into()),
        }
        parts
    }
}

/// The letters of a rack; `None` if there are none, which searches the whole dictionary.
pub(crate) fn rack(letters: &str) -> Option<LetterCounts> {
    Some(LetterCounts::of(letters)).filter(|counts| !counts.is_empty())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Filter {
    /// Letters on screen; `None` means search the whole dictionary.
    pub(crate) rack: Option<LetterCounts>,
    /// How many letters a word may need beyond the rack.
    pub(crate) missing: u32,
    /// Only this kind of word.
    pub(crate) kind: Option<WordKind>,
    /// Lowercase patterns, separated by commas or spaces: a word need match
    /// only one. `*` is any run of letters, `?` one letter; with neither, the
    /// pattern matches anywhere in the word.
    pub(crate) glob: String,
    /// Lowercase, space-separated stat names that must all be present.
    pub(crate) stat: String,
    /// A raw SQL condition over the `words` table, e.g. `doubled >= 2`.
    pub(crate) condition: String,
    /// The level's word rules.
    pub(crate) rules: Rules,
    /// What the level asks of the buildings brought into it.
    pub(crate) starters: Starters,
    /// The player's own criteria, on top of the level's.
    pub(crate) search: Search,
    /// First letters towers may no longer start with (level rule).
    pub(crate) taken_tower_initials: Vec<u8>,
    /// Word lengths new towers may no longer have (level rule).
    pub(crate) taken_tower_lens: Vec<usize>,
    /// Word lengths new mods may no longer have (level rule).
    pub(crate) taken_mod_lens: Vec<usize>,
}

/// An order to list things in: the best by it first, or turned round, the worst.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct Order<S> {
    pub(crate) by: S,
    pub(crate) reverse: bool,
}

impl<S> From<S> for Order<S> {
    fn from(by: S) -> Order<S> {
        Order { by, reverse: false }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[cfg_attr(feature = "native", derive(ValueEnum))]
pub(crate) enum Sort {
    /// Rating (letter points + 1.5 x length), highest first
    #[default]
    Rating,
    /// Value of the filtered stat, highest first
    Stat,
    /// Letter points, highest first
    Points,
    /// Longest first
    Length,
    Alpha,
}

impl Sort {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Sort::Rating => "Rating",
            Sort::Stat => "Stat value",
            Sort::Points => "Points",
            Sort::Length => "Length",
            Sort::Alpha => "A-Z",
        }
    }
}
