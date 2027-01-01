//! A level's quests: a port of the game's `Quests`.
//!
//! A level has one major quest and two minor ones at a time. All come from
//! the level's word: the major quest is the first it can have of a shuffle
//! of the major kinds, and the minor ones follow a shuffle of theirs, the
//! next coming up as each is claimed.
//!
//! One thing is not the game's: it leaves out a quest to hold a resource on
//! a map that has too little of it, and the map is not worked out here.

use super::random::{NetRandom, rng, stable_seed};
use super::{Level, Mod, Tier};
use crate::data::{Db, letter_value, word_points};
use crate::filter::{Double, Edge, Rules, Search, Tri};

/// What a quest asks for (the game's `Quests.Kind`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    BuildingsDestroyed,
    UseLetterRare,
    UseLetterHigh,
    UseLetterMid,
    UseLetterCommon,
    Words7Plus,
    Words8Plus,
    WordsExactly(usize),
    MineNodes,
    HoldWood,
    HoldOre,
    HoldCrystal,
    Word8Plus,
    TripleLetterWords,
    QuadLetterWord,
    TwoPairWords,
    Word15Score,
    YOnlyVowel,
    OneConsonant6,
    BeginEndSame,
    Palindromes,
    SpecificWord,
    AllBuildings2Mods,
    ControlThreeSame,
    DefinitionWord,
    RackClears,
    MetaWord8Plus,
    Word12Plus,
    ThreeClassBuildings,
    CursedWordsMade,
}

/// In the game's order: the shuffles start from it.
const MAJOR: [Kind; 21] = [
    Kind::BuildingsDestroyed,
    Kind::UseLetterRare,
    Kind::UseLetterHigh,
    Kind::UseLetterMid,
    Kind::UseLetterCommon,
    Kind::Words7Plus,
    Kind::Words8Plus,
    Kind::WordsExactly(3),
    Kind::WordsExactly(4),
    Kind::WordsExactly(5),
    Kind::WordsExactly(6),
    Kind::WordsExactly(7),
    Kind::MineNodes,
    Kind::HoldWood,
    Kind::HoldOre,
    Kind::HoldCrystal,
    Kind::RackClears,
    Kind::MetaWord8Plus,
    Kind::Word12Plus,
    Kind::ThreeClassBuildings,
    Kind::CursedWordsMade,
];

const MINOR: [Kind; 13] = [
    Kind::Word8Plus,
    Kind::TripleLetterWords,
    Kind::QuadLetterWord,
    Kind::TwoPairWords,
    Kind::Word15Score,
    Kind::YOnlyVowel,
    Kind::OneConsonant6,
    Kind::BeginEndSame,
    Kind::Palindromes,
    Kind::SpecificWord,
    Kind::AllBuildings2Mods,
    Kind::ControlThreeSame,
    Kind::DefinitionWord,
];

/// The words a quest to make one word picks from.
const EIGHT_LETTER_WORDS: [&str; 24] = [
    "elephant", "sandwich", "computer", "mountain", "treasure", "dinosaur", "umbrella", "hospital",
    "building", "children", "birthday", "keyboard", "painting", "vacation", "daughter", "shoulder",
    "magazine", "princess", "tomorrow", "football", "sunshine", "airplane", "notebook", "lighting",
];

/// The letter points a word needs for the quest of a valuable word.
const HIGH_SCORE: u32 = 14;

/// The waves of the first difficulty whose major quests are at full count.
const FULL_WAVES: f32 = 25.0;

fn is_vowel(letter: u8) -> bool {
    b"AEIOU".contains(&letter.to_ascii_uppercase())
}

/// How many times each letter is in a word.
fn letter_counts(word: &str) -> [u32; 26] {
    let mut counts = [0; 26];
    for letter in word.bytes().filter(u8::is_ascii_alphabetic) {
        if let Some(count) = counts.get_mut(usize::from(letter.to_ascii_uppercase() - b'A')) {
            *count += 1;
        }
    }
    counts
}

fn max_repeat(word: &str) -> u32 {
    letter_counts(word).into_iter().max().unwrap_or(0)
}

fn is_palindrome(word: &str) -> bool {
    word.len() >= 3 && word.bytes().eq(word.bytes().rev())
}

/// The game's own shuffle, which draws from the last place down.
fn shuffle(kinds: &mut [Kind], random: &mut NetRandom) {
    for last in (1..kinds.len()).rev() {
        let pick = random.next(i32::try_from(last + 1).unwrap_or(i32::MAX));
        kinds.swap(last, usize::try_from(pick).unwrap_or(0));
    }
}

/// What of a level decides its quests.
struct Limits {
    tier: Tier,
    waves: u32,
    rules: Rules,
    /// A letter used five times is never drawn again.
    exhaustion: bool,
    /// No L, N, S, T or R tiles.
    no_one_point: bool,
    /// The rack never holds two of a letter.
    unique_rack: bool,
    one_vowel: bool,
    /// Towers hold one mod, or only some hold any.
    few_mods: bool,
}

impl Limits {
    fn of(level: &Level) -> Limits {
        let has = |id: Mod| level.mods.contains(&id);
        Limits {
            tier: level.difficulty,
            waves: level.difficulty.spec().waves,
            rules: level.rules.clone(),
            exhaustion: has(Mod::LetterLimit),
            no_one_point: has(Mod::ValuableConsonantsOnly),
            unique_rack: has(Mod::UniqueLetters),
            one_vowel: has(Mod::OneVowel),
            few_mods: has(Mod::OneModPerTower) || has(Mod::ModdedTowerCap),
        }
    }

    /// Whether the level can have a quest of this kind (the game's `EligibleKind`).
    fn eligible(&self, kind: Kind, db: &Db) -> bool {
        let rules = &self.rules;
        let mixed_ends = (rules.start == Edge::Vowel && rules.end == Edge::Consonant)
            || (rules.start == Edge::Consonant && rules.end == Edge::Vowel);
        let no_repeats = rules.double == Double::Forbid || self.unique_rack;
        let required = rules.required.map(|letter| letter.to_ascii_uppercase());
        match kind {
            Kind::UseLetterRare => false,
            Kind::UseLetterHigh | Kind::UseLetterMid | Kind::UseLetterCommon | Kind::WordsExactly(6) => {
                !self.exhaustion
            }
            Kind::WordsExactly(len @ 3..=5) => {
                rules.min_len <= len && rules.min_points == 0 && !self.exhaustion
            }
            Kind::WordsExactly(_) | Kind::Words7Plus | Kind::Words8Plus | Kind::Word12Plus => {
                !self.exhaustion && !self.no_one_point
            }
            Kind::CursedWordsMade => !self.exhaustion && !db.cursed.is_empty(),
            Kind::Word8Plus => !self.no_one_point,
            Kind::TripleLetterWords | Kind::QuadLetterWord | Kind::TwoPairWords => !no_repeats,
            Kind::YOnlyVowel => {
                rules.start != Edge::Vowel && rules.end != Edge::Vowel && !required.is_some_and(is_vowel)
            }
            Kind::OneConsonant6 => {
                rules.min_points == 0
                    && rules.valuable_count == 0
                    && !(rules.start == Edge::Consonant && rules.end == Edge::Consonant)
                    && required.is_none_or(|letter| is_vowel(letter) || letter == b'Y')
            }
            Kind::BeginEndSame => !no_repeats && !mixed_ends,
            Kind::Palindromes => !no_repeats && !mixed_ends && rules.min_len <= 3,
            Kind::AllBuildings2Mods => !self.few_mods,
            _ => true,
        }
    }

    /// A major quest's count on this level: fewer the fewer its waves.
    fn scaled(&self, kind: Kind, target: u32) -> u32 {
        if self.tier >= Tier::VeryHard || kind == Kind::ThreeClassBuildings {
            return target;
        }
        let scaled = target as f32 * (self.waves as f32 / FULL_WAVES) - 0.001;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a small count, rounded up"
        )]
        let count = scaled.ceil().max(1.0) as u32;
        count
    }

    /// The word a quest to make one word asks for (the game's `PickGoalWord`).
    fn goal_word<'a>(
        &self,
        candidates: impl Iterator<Item = &'a str>,
        defined: bool,
        lens: std::ops::RangeInclusive<usize>,
        db: &Db,
        random: &mut NetRandom,
    ) -> Option<String> {
        if self.exhaustion {
            return None;
        }
        let fits = |word: &&str| {
            let vowels = letter_counts(word);
            let distinct_vowels =
                b"AEIOU".iter().filter(|&&v| vowels.get(usize::from(v - b'A')).is_some_and(|n| *n > 0));
            lens.contains(&word.len())
                && db.get(word).is_some_and(|(_, unit)| !defined || !unit.definition.is_empty())
                && self.rules.allow(word)
                && !(self.no_one_point && word.bytes().any(|b| b"LNSTR".contains(&b.to_ascii_uppercase())))
                && !(self.unique_rack && max_repeat(word) >= 2)
                && !(self.one_vowel && distinct_vowels.count() > 1)
        };
        let fitting: Vec<&str> = candidates.filter(fits).collect();
        random.choose(&fitting).map(str::to_string)
    }
}

/// One quest of a level.
pub(crate) struct Quest {
    pub(crate) kind: Kind,
    pub(crate) major: bool,
    /// How many it asks for.
    pub(crate) target: u32,
    /// The letter to use, uppercase, of a quest that asks for one.
    letter: u8,
    /// The word to make, lowercase, of a quest that asks for one.
    word: String,
    /// The words made towards it, each with what it counted for.
    credit: Vec<(String, u32)>,
    /// Said to be done, whatever was made.
    marked: bool,
}

/// The search that finds the words a quest asks for.
pub(crate) struct Hunt {
    pub(crate) search: Search,
    pub(crate) glob: String,
}

impl Quest {
    fn new(kind: Kind, major: bool, limits: &Limits, db: &Db, random: &mut NetRandom) -> Option<Quest> {
        let mut pick = |pool: &[u8]| random.choose(pool).unwrap_or(0);
        let (mut letter, mut word) = (0, String::new());
        let target = match kind {
            Kind::BuildingsDestroyed => 13,
            Kind::UseLetterRare => {
                letter = pick(b"QXJZ");
                3
            }
            Kind::UseLetterHigh => {
                letter = pick(b"FHVWYK");
                5
            }
            Kind::UseLetterMid => {
                letter = pick(b"DGBCMP");
                7
            }
            Kind::UseLetterCommon => {
                letter = pick(if limits.no_one_point { b"AEIOU" } else { b"AEIOULNSTR" });
                12
            }
            Kind::Words7Plus | Kind::RackClears => 5,
            Kind::Words8Plus | Kind::MineNodes | Kind::BeginEndSame | Kind::ControlThreeSame => 3,
            Kind::WordsExactly(3) => 15,
            Kind::WordsExactly(4) => 12,
            Kind::WordsExactly(5) => 10,
            Kind::WordsExactly(6) => 7,
            Kind::WordsExactly(_) | Kind::AllBuildings2Mods => 4,
            Kind::HoldWood | Kind::HoldOre => 1250,
            Kind::HoldCrystal => 1000,
            Kind::CursedWordsMade => 6,
            Kind::TripleLetterWords | Kind::TwoPairWords | Kind::Palindromes => 2,
            Kind::SpecificWord => {
                let words = EIGHT_LETTER_WORDS.into_iter();
                word = limits.goal_word(words, false, 0..=usize::MAX, db, random)?;
                1
            }
            Kind::DefinitionWord => {
                let words = db.quest_words.iter().map(String::as_str);
                word = limits.goal_word(words, true, 4..=5, db, random)?;
                1
            }
            _ => 1,
        };
        let target = if major { limits.scaled(kind, target) } else { target };
        Some(Quest { kind, major, target, letter, word, credit: Vec::new(), marked: false })
    }

    /// As the game names it.
    pub(crate) fn title(&self) -> String {
        let n = self.target;
        match self.kind {
            Kind::BuildingsDestroyed => format!("{n} BUILDINGS DESTROYED"),
            Kind::UseLetterRare | Kind::UseLetterHigh | Kind::UseLetterMid | Kind::UseLetterCommon => {
                format!("USE {n} {}s", char::from(self.letter))
            }
            Kind::Words7Plus => format!("{n} WORDS OF 7+ LETTERS"),
            Kind::Words8Plus => format!("{n} WORDS OF 8+ LETTERS"),
            Kind::WordsExactly(len) => {
                let len = ["THREE", "FOUR", "FIVE", "SIX", "SEVEN"].get(len.wrapping_sub(3)).copied();
                format!("{n} {}-LETTER WORDS", len.unwrap_or_default())
            }
            Kind::MineNodes => format!("MINE OUT {n} NODES"),
            Kind::HoldWood => format!("HOLD {n} WOOD"),
            Kind::HoldOre => format!("HOLD {n} ORE"),
            Kind::HoldCrystal => format!("HOLD {n} CRYSTAL"),
            Kind::RackClears => format!("{n} RACK CLEARS"),
            Kind::MetaWord8Plus => "AN 8+ LETTER META WORD".into(),
            Kind::Word12Plus => "A 12+ LETTER WORD".into(),
            Kind::ThreeClassBuildings if n == 1 => "1 TRIPLE-CLASS BUILDING".into(),
            Kind::ThreeClassBuildings => format!("{n} TRIPLE-CLASS BUILDINGS"),
            Kind::CursedWordsMade => format!("{n} CURSED WORDS"),
            Kind::Word8Plus => "AN 8+ LETTER WORD".into(),
            Kind::TripleLetterWords => "2 TRIPLE-LETTER WORDS".into(),
            Kind::QuadLetterWord => "A QUADRUPLE LETTER".into(),
            Kind::TwoPairWords => "2 DOUBLE-PAIR WORDS".into(),
            Kind::Word15Score => format!("A {HIGH_SCORE}+ POINT WORD"),
            Kind::YOnlyVowel => "Y AS THE ONLY VOWEL".into(),
            Kind::OneConsonant6 => "A VOWEL-HEAVY WORD".into(),
            Kind::BeginEndSame => "3 BOOKENDED WORDS".into(),
            Kind::Palindromes => "2 PALINDROMES".into(),
            Kind::SpecificWord => format!("MAKE '{}'", self.word.to_uppercase()),
            Kind::AllBuildings2Mods => "FULLY MODDED".into(),
            Kind::ControlThreeSame => "3 OF A KIND".into(),
            Kind::DefinitionWord => "MYSTERY WORD".into(),
        }
    }

    /// What it asks for, in the game's words.
    pub(crate) fn tooltip(&self, db: &Db) -> String {
        let n = self.target;
        match self.kind {
            Kind::BuildingsDestroyed => format!(
                "Have {n} of your buildings be destroyed by the enemy (doesn't count deleted buildings)."
            ),
            Kind::UseLetterRare | Kind::UseLetterHigh | Kind::UseLetterMid | Kind::UseLetterCommon => {
                format!("Use {n} '{}' tiles in completed words.", char::from(self.letter))
            }
            Kind::Words7Plus => format!("Make {n} words of 7 or more letters."),
            Kind::Words8Plus => format!("Make {n} words of 8 or more letters."),
            Kind::WordsExactly(len) => format!("Make {n} words of exactly {len} letters."),
            Kind::MineNodes => format!("Mine {n} resource nodes to 0."),
            Kind::HoldWood => format!("Have {n} wood at one time."),
            Kind::HoldOre => format!("Have {n} ore at one time."),
            Kind::HoldCrystal => format!("Have {n} crystal at one time."),
            Kind::RackClears => format!("Use every letter on your rack {n} times (Rack Clear)."),
            Kind::MetaWord8Plus => "Spell a meta word of 8 or more letters with your buildings.".into(),
            Kind::Word12Plus => "Make a word of 12 or more letters.".into(),
            Kind::ThreeClassBuildings if n == 1 => {
                "Control a building that has at least 3 secret classes.".into()
            }
            Kind::ThreeClassBuildings => {
                format!("Control {n} buildings that each have at least 3 secret classes.")
            }
            Kind::CursedWordsMade => format!("Make {n} cursed words."),
            Kind::Word8Plus => "Make a word with 8 or more letters.".into(),
            Kind::TripleLetterWords => {
                "Make 2 words that each contain the same letter 3 or more times.".into()
            }
            Kind::QuadLetterWord => "Make a word that contains the same letter 4 or more times.".into(),
            Kind::TwoPairWords => "Make 2 words that each contain two different letters twice.".into(),
            Kind::Word15Score => {
                format!("Make a word worth {HIGH_SCORE} or more points across all its tiles.")
            }
            Kind::YOnlyVowel => "Make a word with no A/E/I/O/U that uses a Y.".into(),
            Kind::OneConsonant6 => "Make a word of 6+ letters with at most two consonants.".into(),
            Kind::BeginEndSame => "Make 3 words that begin and end with the same letter.".into(),
            Kind::Palindromes => "Make 2 palindromes (words that read the same backwards).".into(),
            Kind::SpecificWord => format!("Make the word '{}'.", self.word.to_uppercase()),
            Kind::AllBuildings2Mods => "Control 4 buildings that each hold 2 modifiers.".into(),
            Kind::ControlThreeSame => "Control 3 copies of the exact same tower or harvester.".into(),
            Kind::DefinitionWord => {
                let definition = db.get(&self.word).map_or_default(|(_, unit)| unit.definition.as_str());
                format!("Make the {}-letter word whose definition is: \"{definition}\"", self.word.len())
            }
        }
    }

    /// What making `word` counts for towards it (the game's `OnWordFormed`).
    fn counts(&self, word: &str, cursed: bool) -> u32 {
        let len = word.len();
        let letters = letter_counts(word);
        let of = |letter: u8| letters.get(usize::from(letter.wrapping_sub(b'A'))).copied().unwrap_or(0);
        let met = match self.kind {
            Kind::UseLetterRare | Kind::UseLetterHigh | Kind::UseLetterMid | Kind::UseLetterCommon => {
                return of(self.letter);
            }
            Kind::Words7Plus => len >= 7,
            Kind::Words8Plus | Kind::Word8Plus => len >= 8,
            Kind::WordsExactly(exactly) => len == exactly,
            Kind::Word12Plus => len >= 12,
            Kind::CursedWordsMade => cursed,
            Kind::TripleLetterWords => max_repeat(word) >= 3,
            Kind::QuadLetterWord => max_repeat(word) >= 4,
            Kind::TwoPairWords => letters.iter().filter(|&&n| n >= 2).count() >= 2,
            Kind::Word15Score => word_points(word) >= HIGH_SCORE,
            Kind::YOnlyVowel => of(b'Y') > 0 && !word.bytes().any(is_vowel),
            Kind::OneConsonant6 => {
                let consonants = word.bytes().filter(|&b| !is_vowel(b) && !b.eq_ignore_ascii_case(&b'y'));
                len >= 6 && consonants.count() <= 2
            }
            Kind::BeginEndSame => word.bytes().next() == word.bytes().last(),
            Kind::Palindromes => is_palindrome(word),
            Kind::SpecificWord | Kind::DefinitionWord => word.eq_ignore_ascii_case(&self.word),
            _ => false,
        };
        u32::from(met)
    }

    /// How far along it is, up to what it asks for.
    pub(crate) fn progress(&self) -> u32 {
        if self.marked {
            return self.target;
        }
        self.credit.iter().map(|(_, counted)| counted).sum::<u32>().min(self.target)
    }

    pub(crate) fn done(&self) -> bool {
        self.progress() >= self.target
    }

    /// Done because it was said to be, not by the words made.
    pub(crate) fn marked(&self) -> bool {
        self.marked
    }

    /// The search for the words that count towards it; `None` for a quest no word does.
    pub(crate) fn hunt(&self) -> Option<Hunt> {
        let mut search = Search::default();
        let mut glob = String::new();
        let lens = |search: &mut Search, least: usize, most: Option<usize>| {
            search.rules.min_len = least;
            search.max_len = most.and_then(|most| u32::try_from(most).ok());
        };
        match self.kind {
            Kind::UseLetterRare | Kind::UseLetterHigh | Kind::UseLetterMid | Kind::UseLetterCommon => {
                search.rules.required = Some(self.letter.to_ascii_lowercase());
            }
            Kind::Words7Plus => lens(&mut search, 7, None),
            Kind::Words8Plus | Kind::Word8Plus => lens(&mut search, 8, None),
            Kind::WordsExactly(len) => lens(&mut search, len, Some(len)),
            Kind::Word12Plus => lens(&mut search, 12, None),
            Kind::CursedWordsMade => search.cursed = Tri::Yes,
            Kind::TripleLetterWords => (search.repeated, search.repeat_times) = (1, 3),
            Kind::QuadLetterWord => (search.repeated, search.repeat_times) = (1, 4),
            Kind::TwoPairWords => search.repeated = 2,
            Kind::Word15Score => search.rules.min_points = HIGH_SCORE,
            Kind::YOnlyVowel => {
                search.rules.required = Some(b'y');
                search.max_vowels = Some(0);
            }
            Kind::OneConsonant6 => {
                lens(&mut search, 6, None);
                search.max_consonants = Some(2);
            }
            Kind::BeginEndSame => search.same_ends = true,
            Kind::Palindromes => search.palindrome = Tri::Yes,
            Kind::SpecificWord | Kind::DefinitionWord => {
                // The pattern finds the word inside longer ones too: the length leaves only it.
                lens(&mut search, self.word.len(), Some(self.word.len()));
                glob.clone_from(&self.word);
            }
            _ => return None,
        }
        Some(Hunt { search, glob })
    }
}

/// The quests of a level in play: the three there are now, and what follows them.
pub(crate) struct Quests {
    /// The major quest, if the level has one, then the minor ones, oldest first.
    active: Vec<Quest>,
    limits: Limits,
    /// Picks the words of the minor quests.
    random: NetRandom,
    /// The minor kinds, in the order they come up: round and round.
    order: Vec<Kind>,
    cursor: usize,
}

impl Quests {
    /// The quests `level` starts with (the game's `Quests.Init`).
    pub(crate) fn new(level: &Level, db: &Db) -> Quests {
        let seed = stable_seed(&level.word);
        let limits = Limits::of(level);
        let mut active = Vec::new();
        let mut random = rng(seed, 0x002A_7D91);
        let mut major = MAJOR.to_vec();
        shuffle(&mut major, &mut random);
        let mut major = major.into_iter().filter(|&kind| limits.eligible(kind, db));
        active.extend(major.find_map(|kind| Quest::new(kind, true, &limits, db, &mut random)));

        let mut random = rng(seed, 0x0051_E57A);
        let mut order: Vec<Kind> = MINOR.into_iter().filter(|&kind| limits.eligible(kind, db)).collect();
        shuffle(&mut order, &mut random);
        let mut quests = Quests { active, limits, random, order, cursor: 0 };
        quests.spawn(db);
        quests.spawn(db);
        quests
    }

    /// Brings up the next minor quest: the next kind in turn that isn't up already.
    fn spawn(&mut self, db: &Db) {
        for _ in 0..self.order.len() {
            let Some(&kind) = self.order.get(self.cursor % self.order.len()) else { return };
            self.cursor += 1;
            if self.active.iter().any(|quest| !quest.major && quest.kind == kind) {
                continue;
            }
            if let Some(quest) = Quest::new(kind, false, &self.limits, db, &mut self.random) {
                self.active.push(quest);
                return;
            }
        }
    }

    /// The major quest of `level`, if it has one.
    pub(crate) fn major(level: &Level, db: &Db) -> Option<Quest> {
        Quests::new(level, db).active.into_iter().find(|quest| quest.major)
    }

    pub(crate) fn active(&self) -> &[Quest] {
        &self.active
    }

    /// Says the quest at `at` is done. A minor one makes way for the next; the
    /// major one, which nothing follows, stays, and said again is not done after all.
    pub(crate) fn finish(&mut self, at: usize, db: &Db) {
        match self.active.get_mut(at) {
            Some(quest) if quest.major => quest.marked = !quest.marked,
            Some(_) => {
                self.active.remove(at);
                self.spawn(db);
            }
            None => {}
        }
    }

    /// A word was made: it counts towards the quests it meets.
    pub(crate) fn made(&mut self, word: &str, cursed: bool) {
        for quest in &mut self.active {
            let counted = quest.counts(word, cursed);
            if counted > 0 {
                quest.credit.push((word.to_string(), counted));
            }
        }
    }

    /// A word made was taken back: it no longer counts.
    pub(crate) fn unmade(&mut self, word: &str) {
        for quest in &mut self.active {
            if let Some(at) = quest.credit.iter().rposition(|(made, _)| made == word) {
                quest.credit.remove(at);
            }
        }
    }
}

impl Rules {
    /// Whether the rules let `word` be played (the game's `WordRuleFail`).
    pub(crate) fn allow(&self, word: &str) -> bool {
        let letters = word.as_bytes();
        let (Some(&first), Some(&last)) = (letters.first(), letters.last()) else { return false };
        let valuable = letters.iter().filter(|&&b| letter_value(b) >= self.valuable_points).count();
        let doubled = max_repeat(word) >= 2;
        let edge = |edge: Edge, letter: u8| match edge {
            Edge::Any => true,
            Edge::Vowel => is_vowel(letter) || letter.eq_ignore_ascii_case(&b'y'),
            Edge::Consonant => !is_vowel(letter),
        };
        letters.len() >= self.min_len.max(3)
            && self.required.is_none_or(|needed| letters.iter().any(|b| b.eq_ignore_ascii_case(&needed)))
            && word_points(word) >= self.min_points
            && valuable >= usize::try_from(self.valuable_count).unwrap_or(usize::MAX)
            && match self.double {
                Double::Any => true,
                Double::Require => doubled,
                Double::Forbid => !doubled,
            }
            && edge(self.start, first)
            && edge(self.end, last)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{fixture, game};

    fn titles(quests: &Quests) -> Vec<String> {
        quests.active().iter().map(Quest::title).collect()
    }

    #[test]
    fn a_level_has_a_major_quest_and_two_minor() {
        let db = fixture();
        let mut quests = Quests::new(&Level::of("stone"), &db);
        let kinds: Vec<bool> = quests.active().iter().map(|quest| quest.major).collect();
        assert_eq!(kinds, [true, false, false]);
        // The same word, the same quests.
        assert_eq!(titles(&quests), titles(&Quests::new(&Level::of("STONE"), &db)));

        // A minor quest makes way for one that wasn't up; the major one stays.
        let was = titles(&quests);
        quests.finish(1, &db);
        let now = titles(&quests);
        assert_eq!((now.len(), &now[..2]), (3, &[was[0].clone(), was[2].clone()][..]));
        assert!(!was.contains(&now[2]));
        quests.finish(0, &db);
        assert_eq!(titles(&quests), now);
        assert!(quests.active()[0].done() && quests.active()[0].marked());
        quests.finish(0, &db);
        assert!(!quests.active()[0].done());
    }

    /// Every minor kind comes round again, and never two of a kind at once.
    #[test]
    fn minor_quests_go_round() {
        let db = fixture();
        let mut quests = Quests::new(&Level::of("fire"), &db);
        let mut seen = Vec::new();
        for _ in 0..40 {
            let [_, a, b] = quests.active() else { panic!("not three quests") };
            assert_ne!(a.kind, b.kind);
            seen.push(a.kind);
            quests.finish(1, &db);
        }
        // The fixture has none of the eight-letter words to ask for.
        assert!(!seen.contains(&Kind::SpecificWord));
        for kind in quests.order.iter().filter(|kind| **kind != Kind::SpecificWord) {
            assert!(seen.iter().filter(|seen| *seen == kind).count() >= 2, "{kind:?}");
        }
    }

    fn quest(kind: Kind, letter: u8, word: &str) -> Quest {
        Quest { kind, major: false, target: 2, letter, word: word.into(), credit: Vec::new(), marked: false }
    }

    #[test]
    fn words_count_towards_quests() {
        let counts = |kind: Kind, word: &str| quest(kind, b'A', "soup").counts(word, word == "dire");
        assert_eq!(counts(Kind::UseLetterCommon, "banana"), 3);
        assert_eq!(counts(Kind::TripleLetterWords, "banana"), 1);
        assert_eq!(counts(Kind::QuadLetterWord, "banana"), 0);
        assert_eq!(counts(Kind::TwoPairWords, "banana"), 1);
        assert_eq!(counts(Kind::TwoPairWords, "retina"), 0);
        assert_eq!((counts(Kind::YOnlyVowel, "fry"), counts(Kind::YOnlyVowel, "yes")), (1, 0));
        assert_eq!((counts(Kind::OneConsonant6, "aeonia"), counts(Kind::OneConsonant6, "banana")), (1, 0));
        assert_eq!((counts(Kind::BeginEndSame, "stones"), counts(Kind::Palindromes, "level")), (1, 1));
        assert_eq!((counts(Kind::Palindromes, "stones"), counts(Kind::WordsExactly(4), "soup")), (0, 1));
        assert_eq!((counts(Kind::DefinitionWord, "SOUP"), counts(Kind::SpecificWord, "soups")), (1, 0));
        assert_eq!((counts(Kind::CursedWordsMade, "dire"), counts(Kind::CursedWordsMade, "fire")), (1, 0));
        assert_eq!((counts(Kind::Word15Score, "jazz"), counts(Kind::Word15Score, "fire")), (1, 0));
        assert_eq!(counts(Kind::ControlThreeSame, "soup"), 0);
    }

    #[test]
    fn progress_follows_the_words_made() {
        let db = fixture();
        let limits = Limits::of(&Level::of("fire"));
        let mut quests = Quests {
            active: vec![quest(Kind::TripleLetterWords, 0, "")],
            limits,
            random: rng(0, 0),
            order: Vec::new(),
            cursor: 0,
        };
        quests.made("banana", false);
        quests.made("fire", false);
        assert_eq!((quests.active()[0].progress(), quests.active()[0].done()), (1, false));
        quests.made("banana", false);
        quests.made("banana", false);
        assert_eq!((quests.active()[0].progress(), quests.active()[0].done()), (2, true));
        quests.unmade("banana");
        quests.unmade("banana");
        quests.unmade("fire");
        assert_eq!(quests.active()[0].progress(), 1);
        // With no other kind to follow it, nothing does.
        quests.finish(0, &db);
        assert!(quests.active().is_empty());
    }

    #[test]
    fn a_quest_searches_for_its_words() {
        let hunt = |kind: Kind| quest(kind, b'K', "soup").hunt();
        assert!(hunt(Kind::ControlThreeSame).is_none() && hunt(Kind::HoldOre).is_none());
        let found = hunt(Kind::UseLetterHigh).unwrap();
        assert_eq!((found.search.parts(), found.glob.as_str()), (vec!["includes K".to_string()], ""));
        let found = hunt(Kind::DefinitionWord).unwrap();
        assert_eq!(
            (found.search.parts(), found.glob.as_str()),
            (vec!["4+ letters".to_string(), "up to 4 letters".to_string()], "soup")
        );
        assert_eq!(hunt(Kind::TripleLetterWords).unwrap().search.parts(), ["1 repeated x3"]);
        assert_eq!(hunt(Kind::OneConsonant6).unwrap().search.parts(), ["6+ letters", "up to 2 consonants"]);
    }

    #[test]
    fn the_mystery_word_is_one_the_level_allows() {
        let db = fixture();
        let limits = Limits::of(&Level::of("fire"));
        let mut random = rng(1, 2);
        // Of the fixture's list, FARM has no definition.
        for _ in 0..20 {
            let quest = Quest::new(Kind::DefinitionWord, false, &limits, &db, &mut random).unwrap();
            assert!(["soup", "fire", "stone"].contains(&quest.word.as_str()), "{}", quest.word);
            assert_eq!(quest.title(), "MYSTERY WORD");
            let asks = format!("Make the {}-letter word whose definition is: \"", quest.word.len());
            assert!(quest.tooltip(&db).starts_with(&asks));
        }
        let rules = Rules { required: Some(b'u'), ..Rules::default() };
        let quest = Quest::new(Kind::DefinitionWord, false, &Limits { rules, ..limits }, &db, &mut random);
        assert_eq!(quest.unwrap().word, "soup");
    }

    #[test]
    fn rules_allow_what_the_game_does() {
        let allow = |rules: Rules, word: &str| rules.allow(word);
        let plain = Rules::default;
        assert!(allow(plain(), "fire") && !allow(plain(), "ax"));
        assert!(!allow(Rules { min_len: 5, ..plain() }, "fire"));
        assert!(
            !allow(Rules { min_points: 8, ..plain() }, "fire")
                && allow(Rules { min_points: 7, ..plain() }, "fire")
        );
        assert!(allow(Rules { valuable_count: 1, valuable_points: 4, ..plain() }, "fire"));
        assert!(!allow(Rules { valuable_count: 2, valuable_points: 2, ..plain() }, "fire"));
        assert!(allow(Rules { double: Double::Require, ..plain() }, "banana"));
        assert!(!allow(Rules { double: Double::Forbid, ..plain() }, "banana"));
        // Y starts or ends a word as either.
        assert!(allow(Rules { start: Edge::Vowel, end: Edge::Consonant, ..plain() }, "yay"));
        assert!(!allow(Rules { start: Edge::Vowel, ..plain() }, "fire"));
        assert!(!allow(Rules { end: Edge::Consonant, ..plain() }, "fire"));
    }

    /// What the levels of a few words start with, to set beside the game's own.
    #[test]
    #[ignore = "needs the game installed"]
    fn quests_of_the_game() {
        let db = game();
        for word in ["cat", "perfection", "underhandedness", "quizzicalities"] {
            let mut quests = Quests::new(&Level::of(word), &db);
            println!("{word}: {:?}", titles(&quests));
            for _ in 0..6 {
                quests.finish(1, &db);
            }
            println!("  then: {:?}", titles(&quests));
            assert_eq!(quests.active().len(), 3);
        }
    }
}
