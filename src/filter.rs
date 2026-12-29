//! Word filters: rack letters, kind, glob, stat and the per-level word rules.
//! These only describe a search; `store` turns them into SQL.

use crate::data::LetterCounts;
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

/// The three states of a tick box that can also forbid: blank, must, must
/// not, in the order a click steps through them.
pub(crate) fn next_state(state: Option<bool>) -> Option<bool> {
    match state {
        None => Some(true),
        Some(true) => Some(false),
        Some(false) => None,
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

impl Edge {
    fn next(self) -> Self {
        match self {
            Edge::Any => Edge::Vowel,
            Edge::Vowel => Edge::Consonant,
            Edge::Consonant => Edge::Any,
        }
    }

    /// The next choice, or the previous one going backwards.
    pub(crate) fn step(self, forward: bool) -> Self {
        if forward { self.next() } else { self.next().next() }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Edge::Any => "any",
            Edge::Vowel => "vowel",
            Edge::Consonant => "consonant",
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

impl Double {
    fn next(self) -> Self {
        match self {
            Double::Any => Double::Require,
            Double::Require => Double::Forbid,
            Double::Forbid => Double::Any,
        }
    }

    /// The next choice, or the previous one going backwards.
    pub(crate) fn step(self, forward: bool) -> Self {
        if forward { self.next() } else { self.next().next() }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Double::Any => "any",
            Double::Require => "required",
            Double::Forbid => "forbidden",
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
            parts.push(format!("starts with {}", self.start.label()));
        }
        if self.end != Edge::Any {
            parts.push(format!("ends with {}", self.end.label()));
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

/// The advanced search: everything a level rule can ask for, and more.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Search {
    pub(crate) rules: Rules,
    pub(crate) max_len: Option<u32>,
    pub(crate) max_consonants: Option<u32>,
    pub(crate) max_vowels: Option<u32>,
    /// How many different letters must appear at least twice.
    pub(crate) repeated: u32,
    /// First and last letter must match.
    pub(crate) same_ends: bool,
    /// Only cursed words, or only uncursed ones.
    pub(crate) cursed: Option<bool>,
    /// What the save must say of a word (true) or must not (false).
    pub(crate) status: BTreeMap<Status, bool>,
    /// Only palindromes, or only words that aren't.
    pub(crate) palindrome: Option<bool>,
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
}

impl Search {
    /// The kinds asked for, as the `kind` column spells them.
    pub(crate) fn kind_names(&self) -> Vec<String> {
        let shown = self.kinds.iter().map(|k| k.name().to_string());
        shown.chain(self.kinds_not.iter().map(|k| format!("not {}", k.name()))).collect()
    }

    /// Whether a kind must be shown, must not be, or neither.
    pub(crate) fn kind_state(&self, kind: WordKind) -> Option<bool> {
        if self.kinds.contains(&kind) { Some(true) } else { self.kinds_not.contains(&kind).then_some(false) }
    }

    pub(crate) fn set_kind(&mut self, kind: WordKind, state: Option<bool>) {
        self.kinds.remove(&kind);
        self.kinds_not.remove(&kind);
        match state {
            Some(true) => self.kinds.insert(kind),
            Some(false) => self.kinds_not.insert(kind),
            None => false,
        };
    }

    /// Whether a resource must be harvested, must not be, or neither.
    pub(crate) fn harvest_state(&self, resource: Resource) -> Option<bool> {
        if self.harvests.contains(&resource) {
            Some(true)
        } else {
            self.harvests_not.contains(&resource).then_some(false)
        }
    }

    pub(crate) fn set_harvest(&mut self, resource: Resource, state: Option<bool>) {
        self.harvests.retain(|r| *r != resource);
        self.harvests_not.retain(|r| *r != resource);
        match state {
            Some(true) => self.harvests.push(resource),
            Some(false) => self.harvests_not.push(resource),
            None => {}
        }
    }

    pub(crate) fn set_status(&mut self, status: Status, state: Option<bool>) {
        match state {
            Some(must) => self.status.insert(status, must),
            None => self.status.remove(&status),
        };
    }

    pub(crate) fn summary(&self) -> String {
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
            parts.push(format!("{} repeated", self.repeated));
        }
        if self.same_ends {
            parts.push("same first and last".into());
        }
        match self.palindrome {
            Some(true) => parts.push("palindrome".into()),
            Some(false) => parts.push("not palindrome".into()),
            None => {}
        }
        match self.cursed {
            Some(true) => parts.push("cursed".into()),
            Some(false) => parts.push("not cursed".into()),
            None => {}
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
        if parts.is_empty() { "none".into() } else { parts.join(", ") }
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
    /// The player's own criteria, on top of the level's.
    pub(crate) search: Search,
    /// First letters towers may no longer start with (level rule).
    pub(crate) taken_tower_initials: Vec<u8>,
    /// Word lengths new towers may no longer have (level rule).
    pub(crate) taken_tower_lens: Vec<usize>,
    /// Word lengths new mods may no longer have (level rule).
    pub(crate) taken_mod_lens: Vec<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[cfg_attr(feature = "native", derive(ValueEnum))]
pub(crate) enum Sort {
    /// Rating (letter points + 1.5 x length), highest first
    #[default]
    Rating,
    /// Word strength budget, strongest first
    Budget,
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
            Sort::Rating => "rating",
            Sort::Budget => "budget",
            Sort::Stat => "stat value",
            Sort::Points => "points",
            Sort::Length => "length",
            Sort::Alpha => "a-z",
        }
    }
}
