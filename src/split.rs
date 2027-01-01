//! Rack splits: the sets of words a rack can spell together.
//!
//! A split is a set of words, the same one more than once if the rack spells it
//! so, whose letters all come off the rack
//! at once, to which no further word could be added. It need not use every
//! letter; one that does is perfect.
//!
//! The search walks the sets depth first, taking words in a fixed order so
//! that each set is met once, and carries down the list of words the letters
//! left can still spell. Only the best few are kept, but all are counted.

use crate::data::{Db, LetterCounts, UnitId};
use crate::filter::{Order, Unique, WordKind};
use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// The orders splits can be listed in.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum SplitSort {
    /// Letter points of all the words together, highest first.
    #[default]
    Points,
    /// Most towers first.
    Towers,
    /// Longest word first.
    Longest,
}

impl SplitSort {
    pub(crate) const ALL: [SplitSort; 3] = [SplitSort::Points, SplitSort::Towers, SplitSort::Longest];

    pub(crate) fn label(self) -> &'static str {
        match self {
            SplitSort::Points => "Total points",
            SplitSort::Towers => "Towers",
            SplitSort::Longest => "Longest word",
        }
    }
}

/// What a split as a whole must be, on top of what each of its words must be.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SplitSearch {
    /// Only splits that use every letter.
    pub(crate) perfect: bool,
    pub(crate) min_words: u32,
    pub(crate) max_words: Option<u32>,
    pub(crate) min_towers: u32,
    pub(crate) min_harvesters: u32,
    pub(crate) min_mods: u32,
}

impl SplitSearch {
    /// The criteria that are set, each in a few words.
    pub(crate) fn parts(&self) -> Vec<String> {
        let mut parts = Vec::new();
        if self.perfect {
            parts.push("every letter used".to_string());
        }
        if self.min_words > 1 {
            parts.push(format!("{}+ words", self.min_words));
        }
        if let Some(n) = self.max_words {
            parts.push(format!("up to {n} words"));
        }
        for (n, name) in
            [(self.min_towers, "towers"), (self.min_harvesters, "harvesters"), (self.min_mods, "mods")]
        {
            if n > 0 {
                parts.push(format!("{n}+ {name}"));
            }
        }
        parts
    }
}

/// What holds between the words of a split, and what the split must hold.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Limits {
    /// The level's rules between the words built together.
    pub(crate) unique: Unique,
    /// Whether a split is searched for a word: one of its words must be
    /// `Candidate::sought`.
    pub(crate) seek: bool,
    /// How many patterns a split must match, each with a word of its own, so
    /// that the same pattern twice asks for two words.
    pub(crate) patterns: u32,
    /// The words every split must hold. They must be among the candidates.
    pub(crate) with: Vec<UnitId>,
}

/// A word a split may use, which must fit the rack, and what it has of what
/// is asked of a split.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Candidate {
    pub(crate) id: UnitId,
    /// Whether it is a word splits are searched for: it meets the whole search.
    pub(crate) sought: bool,
    /// Which of the patterns it matches, a bit each.
    pub(crate) patterns: u16,
}

impl Candidate {
    /// A word with nothing that is asked of a split.
    #[cfg(test)]
    pub(crate) fn plain(id: UnitId) -> Candidate {
        Candidate { id, sought: false, patterns: 0 }
    }
}

/// One way to spend the rack.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Split {
    /// Towers, then harvesters, then mods; within each, highest letter points first.
    pub(crate) words: Vec<UnitId>,
    /// Letter points of all the words together.
    pub(crate) points: u32,
    pub(crate) towers: u32,
    pub(crate) harvesters: u32,
    pub(crate) mods: u32,
    pub(crate) longest: u32,
    /// The letters of the rack no word uses, uppercase; empty for a perfect split.
    pub(crate) left: String,
}

impl Split {
    pub(crate) fn perfect(&self) -> bool {
        self.left.is_empty()
    }
}

pub(crate) struct Splits {
    /// The best splits, in order.
    pub(crate) rows: Vec<Split>,
    /// How many there are in all, or were found before the search was cut short.
    pub(crate) total: usize,
    /// The search gave up before it had seen every split.
    pub(crate) cut: bool,
}

/// How many letter comparisons a search may make before it gives up.
const BUDGET: u64 = 60_000_000;

/// Letter counts packed a byte per letter, so that a word is tried against a
/// rack in four operations.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
struct Packed([u64; 4]);

/// The top bit of every byte.
const TOPS: u64 = 0x8080_8080_8080_8080;

impl Packed {
    fn of(counts: &LetterCounts) -> Packed {
        let mut packed = [0u64; 4];
        for (slot, n) in counts.counts().enumerate() {
            // The top bit is kept free for the comparison.
            if let Some(part) = packed.get_mut(slot / 8) {
                *part |= u64::from(n.min(127)) << (8 * (slot % 8));
            }
        }
        Packed(packed)
    }

    /// Whether `rack` has every letter this needs. A byte of the rack that is
    /// too small borrows its top bit away.
    fn fits(self, rack: Packed) -> bool {
        self.0.iter().zip(rack.0).all(|(need, have)| ((have | TOPS).wrapping_sub(*need)) & TOPS == TOPS)
    }

    /// The rack without the letters of `word`, which must fit it.
    fn minus(self, word: Packed) -> Packed {
        let mut rest = self.0;
        for (have, need) in rest.iter_mut().zip(word.0) {
            *have = have.wrapping_sub(need);
        }
        Packed(rest)
    }
}

/// What the search needs to know of a word.
#[derive(Clone, Copy)]
struct Word {
    id: UnitId,
    need: Packed,
    len: u32,
    points: u32,
    kind: WordKind,
    initial: u8,
    sought: bool,
    /// The patterns it matches, a bit each.
    patterns: u16,
}

/// True if each of the first `count` patterns can have a word of its own
/// among `words`, given as the patterns each matches.
fn each_matched(words: &[u16], count: u32, from: u32, taken: u64) -> bool {
    if from >= count {
        return true;
    }
    words.iter().enumerate().take(64).any(|(at, has)| {
        has >> from & 1 == 1 && taken >> at & 1 == 0 && each_matched(words, count, from + 1, taken | 1 << at)
    })
}

impl Word {
    /// Whether the level forbids building both words.
    fn clashes(&self, other: &Word, limits: &Limits) -> bool {
        match (self.kind, other.kind) {
            (WordKind::Tower, WordKind::Tower) => {
                (limits.unique.tower_letter && self.initial == other.initial)
                    || (limits.unique.tower_len && self.len == other.len)
            }
            (WordKind::Mod, WordKind::Mod) => limits.unique.mod_len && self.len == other.len,
            _ => false,
        }
    }
}

/// The sums over the words taken so far.
#[derive(Clone, Copy, Default)]
struct Sums {
    words: u32,
    letters: u32,
    points: u32,
    towers: u32,
    harvesters: u32,
    mods: u32,
    longest: u32,
    /// Whether some word is one the splits are searched for.
    sought: bool,
    /// The squares of the words' lengths, summed: more for fewer, longer words.
    len_squares: u32,
    /// The same of their letter points.
    point_squares: u32,
}

impl Sums {
    fn with(mut self, word: &Word) -> Sums {
        self.words += 1;
        self.letters += word.len;
        self.points += word.points;
        self.sought |= word.sought;
        self.len_squares += word.len * word.len;
        self.point_squares += word.points * word.points;
        self.longest = self.longest.max(word.len);
        match word.kind {
            WordKind::Tower => self.towers += 1,
            WordKind::Harvester => self.harvesters += 1,
            WordKind::Mod => self.mods += 1,
        }
        self
    }
}

/// A split in the running for the list: the better one is the greater.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Ranked {
    key: [u32; 4],
    /// Ties go to the split whose words come first.
    words: Reverse<Vec<usize>>,
    points: u32,
    towers: u32,
    longest: u32,
}

struct Walk<'a> {
    words: &'a [Word],
    search: &'a SplitSearch,
    sort: Order<SplitSort>,
    limits: &'a Limits,
    /// The patterns each of the words every split holds matches.
    held: Vec<u16>,
    keep: usize,
    rack_len: u32,
    budget: u64,
    chosen: Vec<usize>,
    best: BinaryHeap<Reverse<Ranked>>,
    total: usize,
    cut: bool,
}

impl Walk<'_> {
    /// Extends the chosen words with each of `fitting` that comes after the
    /// last one: the words `left` can still spell, in order.
    fn walk(&mut self, left: Packed, fitting: &[usize], sums: Sums) {
        let full = self.search.max_words.is_some_and(|max| sums.words >= max);
        if fitting.is_empty() || full {
            if sums.words > 0 {
                self.found(sums);
            }
            return;
        }
        let last = self.chosen.last().copied();
        for &at in fitting {
            // In order only: a set whose words can still be joined by an
            // earlier one is met on the path that takes that one first.
            // The same word again is in order: a rack can spell a word twice.
            if last.is_some_and(|last| at < last) {
                continue;
            }
            let Some(word) = self.words.get(at).copied() else { continue };
            let cost = u64::try_from(fitting.len()).unwrap_or(u64::MAX);
            if self.budget < cost {
                self.cut = true;
                return;
            }
            self.budget -= cost;
            let rest = left.minus(word.need);
            let (words, limits) = (self.words, self.limits);
            let still = |&other: &usize| {
                words.get(other).is_some_and(|w| w.need.fits(rest) && !w.clashes(&word, limits))
            };
            let next: Vec<usize> = fitting.iter().copied().filter(still).collect();
            self.chosen.push(at);
            self.walk(rest, &next, sums.with(&word));
            self.chosen.pop();
            if self.cut {
                return;
            }
        }
    }

    /// Counts a finished split, and keeps it if it is among the best.
    fn found(&mut self, sums: Sums) {
        let s = self.search;
        if (s.perfect && sums.letters != self.rack_len)
            || sums.words < s.min_words
            || sums.towers < s.min_towers
            || (self.limits.seek && !sums.sought)
            || sums.harvesters < s.min_harvesters
            || sums.mods < s.min_mods
        {
            return;
        }
        if self.limits.patterns > 0 {
            let chosen = self.chosen.iter().filter_map(|&at| self.words.get(at));
            let has: Vec<u16> = self.held.iter().copied().chain(chosen.map(|word| word.patterns)).collect();
            if !each_matched(&has, self.limits.patterns, 0, 0) {
                return;
            }
        }
        self.total += 1;
        // Ties in points go to the bigger words, then to the more valuable ones.
        let key = match self.sort.by {
            SplitSort::Points => [sums.points, sums.len_squares, sums.point_squares, 0],
            SplitSort::Towers => [sums.towers, sums.points, sums.len_squares, sums.point_squares],
            SplitSort::Longest => [sums.longest, sums.points, sums.len_squares, sums.point_squares],
        };
        // Turned round, the least of each is the best.
        let key = if self.sort.reverse { key.map(|n| u32::MAX - n) } else { key };
        // Most never make the list: those are turned away before anything is copied.
        let worst = self.best.peek().filter(|_| self.best.len() >= self.keep);
        if worst.is_some_and(|worst| key < worst.0.key) {
            return;
        }
        self.best.push(Reverse(Ranked {
            key,
            words: Reverse(self.chosen.clone()),
            points: sums.points,
            towers: sums.towers,
            longest: sums.longest,
        }));
        if self.best.len() > self.keep {
            self.best.pop();
        }
    }
}

/// The letters of `rack` that `words` leave over, uppercase.
fn left_over(db: &Db, rack: &LetterCounts, words: &[UnitId]) -> String {
    let used: String = words.iter().map(|&id| db[id].word.as_str()).collect();
    rack.missing_from(&LetterCounts::of(&used))
}

/// Every split of `rack` into words of `candidates`: the best `keep` of them
/// by `sort`, and how many there are.
pub(crate) fn splits(
    db: &Db,
    candidates: &[Candidate],
    rack: &LetterCounts,
    search: &SplitSearch,
    sort: impl Into<Order<SplitSort>>,
    limits: &Limits,
    keep: usize,
) -> Splits {
    let mut words: Vec<Word> = candidates
        .iter()
        .map(|&Candidate { id, sought, patterns }| {
            let u = &db[id];
            Word {
                sought,
                patterns,
                id,
                need: Packed::of(&u.counts),
                len: u32::try_from(u.word.len()).unwrap_or(u32::MAX),
                points: u.points,
                // Whatever is no building is spent like a mod.
                kind: WordKind::of(u.kind()).unwrap_or(WordKind::Mod),
                initial: u.word.bytes().next().unwrap_or(0),
            }
        })
        .collect();
    // The most valuable words first, so that the best splits are met early.
    words.sort_by(|a, b| b.points.cmp(&a.points).then_with(|| db[a.id].word.cmp(&db[b.id].word)));
    let (mut left, mut sums) = (Packed::of(rack), Sums::default());
    // The words every split must hold are taken first; the walk may take them again.
    let mut held: Vec<Word> = Vec::new();
    for &id in &limits.with {
        if held.iter().any(|word| word.id == id) {
            continue;
        }
        let word = words.iter().find(|w| w.id == id).copied();
        let Some(word) = word.filter(|w| w.need.fits(left) && !held.iter().any(|h| w.clashes(h, limits)))
        else {
            return Splits { rows: Vec::new(), total: 0, cut: false };
        };
        left = left.minus(word.need);
        sums = sums.with(&word);
        held.push(word);
    }
    let fits = |w: &Word| w.need.fits(left) && !held.iter().any(|held| w.clashes(held, limits));
    let fitting: Vec<usize> = (0..words.len()).filter(|&at| words.get(at).is_some_and(fits)).collect();
    let mut walk = Walk {
        words: &words,
        search,
        sort: sort.into(),
        limits,
        held: held.iter().map(|word| word.patterns).collect(),
        keep: keep.max(1),
        rack_len: rack.counts().map(u32::from).sum(),
        budget: BUDGET,
        chosen: Vec::new(),
        best: BinaryHeap::new(),
        total: 0,
        cut: false,
    };
    walk.walk(left, &fitting, sums);
    let (total, cut) = (walk.total, walk.cut);
    let mut best: Vec<Ranked> = walk.best.into_iter().map(|Reverse(ranked)| ranked).collect();
    best.sort_by(|a, b| b.cmp(a));
    let rows = best
        .into_iter()
        .map(|ranked| {
            let mut of: Vec<&Word> = held.iter().collect();
            of.extend(ranked.words.0.iter().filter_map(|&at| words.get(at)));
            of.sort_by(|a, b| {
                let by_points = b.points.cmp(&a.points);
                a.kind.cmp(&b.kind).then(by_points).then_with(|| db[a.id].word.cmp(&db[b.id].word))
            });
            let ids: Vec<UnitId> = of.iter().map(|w| w.id).collect();
            let left = left_over(db, rack, &ids);
            let count = |kind| u32::try_from(of.iter().filter(|w| w.kind == kind).count()).unwrap_or(0);
            Split {
                words: ids,
                points: ranked.points,
                towers: ranked.towers,
                harvesters: count(WordKind::Harvester),
                mods: count(WordKind::Mod),
                longest: ranked.longest,
                left,
            }
        })
        .collect();
    Splits { rows, total, cut }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::fixture;
    use std::collections::BTreeSet;

    fn all_words(db: &Db, rack: &LetterCounts) -> Vec<Candidate> {
        let fits = |(_, u): &(UnitId, &crate::data::Unit)| u.counts.missing_from(rack).is_empty();
        db.iter().filter(fits).map(|(id, _)| Candidate::plain(id)).collect()
    }

    fn names(db: &Db, split: &Split) -> Vec<String> {
        let mut names: Vec<String> = split.words.iter().map(|&id| db[id].word.clone()).collect();
        names.sort();
        names
    }

    /// Every set of words the rack spells at once that no other word can
    /// join, found the slow way: by trying every subset.
    fn brute(db: &Db, rack: &LetterCounts, words: &[UnitId]) -> BTreeSet<Vec<String>> {
        let spells = |set: &[UnitId]| {
            let all: String = set.iter().map(|&id| db[id].word.as_str()).collect();
            LetterCounts::of(&all).missing_from(rack).is_empty()
        };
        // A word as many times as the rack spells it.
        let copies = |&id: &UnitId| (1..).take_while(move |&n| spells(&vec![id; n])).map(move |_| id);
        let unique = words;
        let words: Vec<UnitId> = words.iter().flat_map(copies).collect();
        assert!(words.len() < 20, "too many words to try every subset");
        let mut found = BTreeSet::new();
        for mask in 1u32..(1 << words.len()) {
            let set: Vec<UnitId> =
                words.iter().enumerate().filter(|(n, _)| mask & (1 << n) != 0).map(|(_, &id)| id).collect();
            let grows = || {
                unique.iter().any(|&id| {
                    let mut more = set.clone();
                    more.push(id);
                    spells(&more)
                })
            };
            if spells(&set) && !grows() {
                let mut names: Vec<String> = set.iter().map(|&id| db[id].word.clone()).collect();
                names.sort();
                found.insert(names);
            }
        }
        found
    }

    #[test]
    fn packed_letters() {
        let rack = Packed::of(&LetterCounts::of("PAZZ"));
        assert!(Packed::of(&LetterCounts::of("zap")).fits(rack));
        assert!(Packed::of(&LetterCounts::of("zzap")).fits(rack));
        assert!(!Packed::of(&LetterCounts::of("jazz")).fits(rack));
        assert!(!Packed::of(&LetterCounts::of("zzz")).fits(rack));
        let rest = rack.minus(Packed::of(&LetterCounts::of("zap")));
        assert_eq!(rest, Packed::of(&LetterCounts::of("z")));
    }

    #[test]
    fn same_as_trying_every_subset() {
        let db = fixture();
        for letters in ["SOUPFIREHOT", "STONEMINEAXE", "NEWOLDFRYBURN", "AXE", "QQ", "NEWNEWAXE", "TINTINTIN"]
        {
            let rack = LetterCounts::of(letters);
            let words = all_words(&db, &rack);
            assert!(words.len() < 20, "{letters}: too many words to try every subset");
            let found = splits(
                &db,
                &words,
                &rack,
                &SplitSearch::default(),
                SplitSort::Points,
                &Limits::default(),
                1000,
            );
            assert!(!found.cut);
            assert_eq!(found.total, found.rows.len());
            let sets: BTreeSet<Vec<String>> = found.rows.iter().map(|s| names(&db, s)).collect();
            // Each split once, and the same ones.
            assert_eq!(sets.len(), found.rows.len(), "{letters}");
            let ids: Vec<UnitId> = words.iter().map(|word| word.id).collect();
            assert_eq!(sets, brute(&db, &rack, &ids), "{letters}");
            // Best first, with the sums right.
            assert!(found.rows.windows(2).all(|pair| pair[0].points >= pair[1].points));
            for split in &found.rows {
                let spelled: usize = split.words.iter().map(|&id| db[id].word.len()).sum();
                assert_eq!(spelled + split.left.len(), letters.len());
                assert_eq!(split.points, split.words.iter().map(|&id| db[id].points).sum::<u32>());
            }
        }
    }

    #[test]
    fn criteria_and_orders() {
        let db = fixture();
        let rack = LetterCounts::of("SOUPFIREHOT");
        let words = all_words(&db, &rack);
        let run = |search: &SplitSearch, sort, keep| {
            splits(&db, &words, &rack, search, sort, &Limits::default(), keep)
        };
        let all = run(&SplitSearch::default(), SplitSort::Points, 1000);
        // Turned round, the order starts from its other end.
        let order = |reverse| Order { by: SplitSort::Points, reverse };
        let points = |reverse| {
            let found =
                splits(&db, &words, &rack, &SplitSearch::default(), order(reverse), &Limits::default(), 1000);
            found.rows.iter().map(|split| split.points).collect::<Vec<_>>()
        };
        assert!(points(false).is_sorted_by(|a, b| a >= b) && points(true).is_sorted_by(|a, b| a <= b));
        assert_eq!(points(true).first(), points(false).last());
        // Only the best are kept, but all are counted.
        let top = run(&SplitSearch::default(), SplitSort::Points, 1);
        assert_eq!((top.rows.len(), top.total), (1, all.total));
        assert_eq!(top.rows.first(), all.rows.first());
        let perfect = run(&SplitSearch { perfect: true, ..SplitSearch::default() }, SplitSort::Points, 1000);
        assert_eq!(perfect.total, all.rows.iter().filter(|s| s.perfect()).count());
        assert!(perfect.rows.iter().all(Split::perfect));
        // A cap on the words stops a split short of all it could hold.
        let pairs =
            run(&SplitSearch { max_words: Some(1), ..SplitSearch::default() }, SplitSort::Points, 1000);
        assert_eq!(pairs.total, words.len());
        let towers = run(&SplitSearch::default(), SplitSort::Towers, 1000);
        assert!(towers.rows.windows(2).all(|pair| pair[0].towers >= pair[1].towers));
        // Asked to hold a word, it finds the splits that do, and no others.
        let soup = db.get("soup").unwrap().0;
        let with = Limits { with: vec![soup], ..Limits::default() };
        let held = splits(&db, &words, &rack, &SplitSearch::default(), SplitSort::Points, &with, 1000);
        let holding: Vec<&Split> = all.rows.iter().filter(|s| s.words.contains(&soup)).collect();
        assert!(!holding.is_empty());
        assert_eq!(held.rows.iter().collect::<Vec<_>>(), holding);
        let longest = run(&SplitSearch::default(), SplitSort::Longest, 1000);
        assert!(longest.rows.windows(2).all(|pair| pair[0].longest >= pair[1].longest));
    }
}
