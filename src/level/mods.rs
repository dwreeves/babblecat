//! The difficulty tiers and the table of modifiers a level can roll.

use crate::data::{rating_of, word_points};
use std::fmt;

/// A level's difficulty, easiest first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum Tier {
    VeryEasy,
    Easy,
    Normal,
    Hard,
    VeryHard,
    Nightmare,
    Abyssal,
    Void,
}

/// What a difficulty tier sets.
pub(super) struct TierSpec {
    /// Waves as the game counts them internally; it shows fewer.
    pub(super) waves: u32,
    /// How many modifier slots the level has to fill.
    pub(super) mod_slots: i32,
    /// Scales the strength of every rolled modifier.
    pub(super) intensity: f32,
}

impl Tier {
    pub(crate) const ALL: [Tier; 8] = [
        Tier::VeryEasy,
        Tier::Easy,
        Tier::Normal,
        Tier::Hard,
        Tier::VeryHard,
        Tier::Nightmare,
        Tier::Abyssal,
        Tier::Void,
    ];

    /// The tier of a level word with this rating (letter points plus 1.5 per letter).
    pub(super) fn of_score(score: f32) -> Tier {
        const FLOORS: [f32; 7] = [13.0, 17.0, 21.0, 26.0, 31.0, 36.0, 42.0];
        let passed = FLOORS.iter().filter(|&&floor| score >= floor).count();
        Tier::ALL.get(passed).copied().unwrap_or(Tier::Void)
    }

    /// The tier of the level a word makes.
    pub(super) fn of_word(word: &str) -> Tier {
        Tier::of_score(rating_of(word_points(word), word.len()))
    }

    /// 0 for the easiest tier up to 7 for the hardest.
    pub(super) fn index(self) -> usize {
        self as usize
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Tier::VeryEasy => "Very Easy",
            Tier::Easy => "Easy",
            Tier::Normal => "Normal",
            Tier::Hard => "Hard",
            Tier::VeryHard => "Very Hard",
            Tier::Nightmare => "Nightmare",
            Tier::Abyssal => "Abyssal",
            Tier::Void => "Void",
        }
    }

    pub(super) fn spec(self) -> TierSpec {
        let (waves, mod_slots, intensity) = match self {
            Tier::VeryEasy => (8, 0, 0.07),
            Tier::Easy => (12, 0, 0.18),
            Tier::Normal => (15, 0, 0.35),
            Tier::Hard => (20, 0, 0.65),
            Tier::VeryHard => (25, 1, 0.99),
            Tier::Nightmare => (30, 3, 1.5),
            Tier::Abyssal => (33, 5, 2.0),
            Tier::Void => (39, 7, 3.0),
        };
        TierSpec { waves, mod_slots, intensity }
    }
}

impl fmt::Display for Tier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The enemies a level sends.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum Faction {
    Chess,
    Poker,
    Symbols,
    Math,
}

impl Faction {
    /// In the order the game numbers them.
    pub(crate) const ALL: [Faction; 4] = [Faction::Chess, Faction::Poker, Faction::Symbols, Faction::Math];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Faction::Chess => "Chess",
            Faction::Poker => "Poker",
            Faction::Symbols => "Symbols",
            Faction::Math => "Math",
        }
    }
}

impl fmt::Display for Faction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A level modifier (the game's `LevelMod`).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum Mod {
    MoreBasics,
    MoreElites,
    Faster,
    LessResources,
    TougherElites,
    ArmorPerRound,
    HealPerTick,
    ExtraMiniboss,
    TougherBosses,
    TwoBosses,
    ExtraBossRound,
    ExtraMinibossRounds,
    ImmunePoisonBurn,
    ImmuneCc,
    EnemiesExplode,
    LetterCurse,
    MinWordLen,
    MinScrabble,
    ValuableLetter,
    TwoValuableLetters,
    DoubleLetter,
    NoDoubleLetter,
    StartVowel,
    EndVowel,
    StartConsonant,
    EndConsonant,
    RequiredLetter,
    Civilians,
    BuildLimit15,
    TowersLeqHarvesters,
    TowerLifespan,
    RackReroll,
    OneWordInventory,
    OneModPerTower,
    Dmg1Towers,
    Range1Towers,
    Hp1Buildings,
    BuildingsExplode,
    UniqueTowerLetter,
    ExpensiveRerolls,
    LoadoutTwo,
    LoadoutOne,
    ModdedTowerCap,
    UniqueTowerLen,
    UniqueModLen,
    TowerStartersOnly,
    HarvesterStartersOnly,
    SmallRack,
    WeakRackUpgrades,
    ValuableConsonantsOnly,
    OneRelicOffer,
    NoUpgradeReroll,
    SilenceTop,
    DestroyWorst,
    DestroyBest,
    KillRecoil,
    NoRoundHeal,
    LetterLimit,
    NonMetaWeak,
    NoSemanticWeak,
    OneVowel,
    RackScramble,
    UniqueLetters,
    StarterModCap,
    StartersSameEnds,
    StartersStartVowel,
    StartersDoubleLetter,
    StartersMaxLen6,
    StartersUniqueLetters,
    StartersFirstLetter,
    /// Not one the game rolls: every level of the hardest tier has it.
    Deterministic,
}

/// What a modifier is about: how a search for levels sorts them.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum Group {
    Starters,
    Words,
    Mods,
    Units,
    Enemies,
    Rack,
    Other,
}

impl Group {
    pub(crate) const ALL: [Group; 7] =
        [Group::Starters, Group::Words, Group::Mods, Group::Units, Group::Enemies, Group::Rack, Group::Other];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Group::Starters => "Starting word restrictions",
            Group::Words => "In-game word restrictions",
            Group::Mods => "Mod restrictions",
            Group::Units => "Unit debuffs",
            Group::Enemies => "Enemy buffs",
            Group::Rack => "Rack debuffs",
            Group::Other => "Other",
        }
    }
}

impl Mod {
    /// Every modifier a level ever has, a group at a time.
    pub(crate) fn all() -> Vec<Mod> {
        let mut all: Vec<Mod> = LOADOUT_MODS.iter().map(|spec| spec.id).collect();
        all.extend([Mod::StarterModCap, Mod::Deterministic]);
        for spec in ALL_MODS {
            if !all.contains(&spec.id) {
                all.push(spec.id);
            }
        }
        // In the game's table, but no level ever rolls them.
        all.retain(|id| !matches!(id, Mod::TowerStartersOnly | Mod::HarvesterStartersOnly));
        // Stable: within a group they stay in the game's order.
        all.sort_by_key(|id| id.group());
        all
    }

    pub(crate) fn group(self) -> Group {
        match self {
            Mod::LoadoutTwo
            | Mod::LoadoutOne
            | Mod::StartersSameEnds
            | Mod::StartersStartVowel
            | Mod::StartersDoubleLetter
            | Mod::StartersMaxLen6
            | Mod::StartersUniqueLetters
            | Mod::StartersFirstLetter
            | Mod::TowerStartersOnly
            | Mod::HarvesterStartersOnly => Group::Starters,
            Mod::MinWordLen
            | Mod::MinScrabble
            | Mod::ValuableLetter
            | Mod::TwoValuableLetters
            | Mod::DoubleLetter
            | Mod::NoDoubleLetter
            | Mod::StartVowel
            | Mod::EndVowel
            | Mod::StartConsonant
            | Mod::EndConsonant
            | Mod::RequiredLetter
            | Mod::UniqueTowerLetter
            | Mod::UniqueTowerLen => Group::Words,
            Mod::OneModPerTower | Mod::ModdedTowerCap | Mod::StarterModCap | Mod::UniqueModLen => Group::Mods,
            Mod::Dmg1Towers
            | Mod::Range1Towers
            | Mod::Hp1Buildings
            | Mod::BuildingsExplode
            | Mod::TowerLifespan
            | Mod::SilenceTop
            | Mod::DestroyWorst
            | Mod::DestroyBest
            | Mod::KillRecoil
            | Mod::NoRoundHeal
            | Mod::NonMetaWeak
            | Mod::NoSemanticWeak
            | Mod::BuildLimit15
            | Mod::TowersLeqHarvesters => Group::Units,
            Mod::MoreBasics
            | Mod::MoreElites
            | Mod::Faster
            | Mod::TougherElites
            | Mod::ArmorPerRound
            | Mod::HealPerTick
            | Mod::ExtraMiniboss
            | Mod::TougherBosses
            | Mod::TwoBosses
            | Mod::ExtraBossRound
            | Mod::ExtraMinibossRounds
            | Mod::ImmunePoisonBurn
            | Mod::ImmuneCc
            | Mod::EnemiesExplode => Group::Enemies,
            Mod::LetterCurse
            | Mod::RackReroll
            | Mod::ExpensiveRerolls
            | Mod::SmallRack
            | Mod::WeakRackUpgrades
            | Mod::ValuableConsonantsOnly
            | Mod::OneVowel
            | Mod::RackScramble
            | Mod::UniqueLetters
            | Mod::LetterLimit
            | Mod::OneWordInventory => Group::Rack,
            _ => Group::Other,
        }
    }

    /// Its name in the `level_mods` column: `starters_first_letter`, say.
    pub(crate) fn key(self) -> String {
        let mut key = String::new();
        for c in format!("{self:?}").chars() {
            if c.is_ascii_uppercase() && !key.is_empty() {
                key.push('_');
            }
            key.push(c.to_ascii_lowercase());
        }
        key
    }

    /// What it does, in the game's words, with X or N for what the roll decides.
    pub(crate) fn label(self) -> String {
        let rolled = match self {
            Mod::MoreBasics => "+X% basic spawns",
            Mod::MoreElites => "+X% elite spawns",
            Mod::Faster => "enemies +X% faster",
            Mod::LessResources => "-X% resources per node",
            Mod::TougherElites => "+X% tougher elites & minibosses",
            Mod::TougherBosses => "+X% tougher bosses",
            Mod::ArmorPerRound => "+N enemy armor, scaling per wave",
            Mod::HealPerTick => "enemies heal N/s, scaling per wave",
            Mod::LetterCurse => "X% of drawn tiles become a letter",
            Mod::MinWordLen => "only words N+ letters allowed",
            Mod::MinScrabble => "words must total N+ letter points",
            Mod::ValuableLetter => "words need a letter worth N+ points",
            Mod::RequiredLetter => "every word you make must include a letter",
            Mod::StartersFirstLetter => "your starting buildings must start with a letter",
            _ => "",
        };
        match self.fixed_text() {
            Some(text) => text.to_string(),
            None if rolled.is_empty() => self.key().replace('_', " "),
            None => rolled.to_string(),
        }
    }

    /// The description of a modifier that always reads the same. `None` for
    /// the ones whose wording depends on the roll.
    pub(super) fn fixed_text(self) -> Option<&'static str> {
        Some(match self {
            Mod::TwoValuableLetters => "words need two letters worth 2+ points",
            Mod::DoubleLetter => "words must use the same letter twice",
            Mod::NoDoubleLetter => "words cannot repeat a letter",
            Mod::StartVowel => "words must start with a vowel",
            Mod::EndVowel => "words must end with a vowel",
            Mod::StartConsonant => "words must start with a consonant",
            Mod::EndConsonant => "words must end with a consonant",
            Mod::UniqueTowerLetter => "towers must all start with different letters",
            Mod::UniqueTowerLen => "each new tower needs a unique word length",
            Mod::UniqueModLen => "each new modifier needs a unique word length",
            Mod::StartersDoubleLetter => "your starting buildings must have the same letter twice in a row",
            Mod::StartersUniqueLetters => {
                "your starting buildings can't have more than one of the same letter"
            }
            Mod::DestroyWorst => {
                "at the end of each wave, your lowest-damage tower is destroyed (mods return)"
            }
            Mod::DestroyBest => "after waves 4, 8 and 12, your top-damage tower is destroyed (mods return)",
            Mod::ExtraMiniboss => "+1 miniboss on miniboss waves",
            Mod::TwoBosses => "double bosses on boss waves",
            Mod::ExtraBossRound => "extra boss wave at the halfway point",
            Mod::ExtraMinibossRounds => "extra minibosses every wave after wave 5",
            Mod::ImmunePoisonBurn => "enemies are immune to poison & burn",
            Mod::ImmuneCc => "enemies are immune to stun, knockback, slow & dizzy",
            Mod::EnemiesExplode => "enemies explode on death (2 dmg to nearby buildings)",
            Mod::Civilians => "protect 2 helpless civilians",
            Mod::BuildLimit15 => "your building limit is 15",
            Mod::TowersLeqHarvesters => "you cannot have more towers than harvesters",
            Mod::TowerLifespan => "towers expire after 6 waves (mods are returned)",
            Mod::RackReroll => "rack rerolls also reroll your active word's letters",
            Mod::OneWordInventory => "you can hold only 1 word in your inventory",
            Mod::OneModPerTower => "towers can hold only 1 modifier",
            Mod::Dmg1Towers => "your towers have 1 base damage",
            Mod::Range1Towers => "your towers have 1 base range",
            Mod::Hp1Buildings => "your buildings have 1 base HP",
            Mod::BuildingsExplode => "buildings explode on death (200 dmg to nearby buildings)",
            Mod::ExpensiveRerolls => "rack reroll prices rise faster",
            Mod::LoadoutTwo => "you can only bring in 3 starting buildings",
            Mod::LoadoutOne => "you can only bring in 2 starting buildings",
            Mod::StartersSameEnds => "your starting buildings must begin and end with the same letter",
            Mod::StartersStartVowel => "your starting buildings must start with a vowel",
            Mod::StartersMaxLen6 => "your starting buildings must be 6 letters or less",
            Mod::StarterModCap => "starting towers can only hold one mod",
            Mod::ModdedTowerCap => "only 4 of your towers can hold modifiers",
            Mod::TowerStartersOnly => "starting units that aren't towers are removed",
            Mod::HarvesterStartersOnly => "starting units that aren't harvesters are removed",
            Mod::SmallRack => "your starting rack is 2 slots smaller",
            Mod::WeakRackUpgrades => "rack upgrades give +1 slot instead of +2",
            Mod::ValuableConsonantsOnly => "you never receive L, N, S, T or R tiles",
            Mod::OneRelicOffer => "relic drafts offer only 1 choice",
            Mod::Deterministic => "deterministic relics + starting letters",
            Mod::NoUpgradeReroll => "letter upgrades cannot be rerolled",
            Mod::SilenceTop => "each wave, last wave's top-damage tower can't attack",
            Mod::KillRecoil => "towers take 2 damage for each kill",
            Mod::NoRoundHeal => "towers don't heal between waves",
            Mod::NonMetaWeak => "towers that aren't part of a meta-word deal 50% less damage",
            Mod::NoSemanticWeak => "towers without a semantic bonus deal 50% less damage",
            Mod::OneVowel => "each wave only one vowel is offered (A, E, I, O or U)",
            Mod::RackScramble => "every word you make rerolls the rest of your rack",
            Mod::UniqueLetters => "your rack never holds two of the same letter",
            Mod::LetterLimit => "a letter used 5 times in words is never drawn again",
            _ => return None,
        })
    }
}

/// How a modifier is rolled.
#[derive(Clone, Copy)]
pub(super) struct Spec {
    pub(super) id: Mod,
    /// Mod slots it takes up.
    pub(super) cost: i32,
    /// Lowest difficulty tier it can appear at.
    pub(super) min_tier: Tier,
    /// Mods sharing a non-zero group exclude each other.
    pub(super) mutex: u8,
    /// Its share of the weighted shuffle.
    pub(super) weight: f32,
    /// Mods it cannot appear with.
    pub(super) conflicts: &'static [Mod],
}

/// A modifier with no conflicts.
const fn s(id: Mod, cost: i32, min_tier: Tier, mutex: u8, weight: f32) -> Spec {
    Spec { id, cost, min_tier, mutex, weight, conflicts: &[] }
}

/// A modifier that conflicts with others and has no exclusion group.
const fn sc(id: Mod, cost: i32, min_tier: Tier, weight: f32, conflicts: &'static [Mod]) -> Spec {
    Spec { id, cost, min_tier, mutex: 0, weight, conflicts }
}

/// The game's `AllMods` table, in its order (the order matters to the roll).
pub(super) const ALL_MODS: &[Spec] = &[
    s(Mod::MoreBasics, 1, Tier::VeryEasy, 0, 1.0),
    s(Mod::MoreElites, 1, Tier::VeryEasy, 0, 1.0),
    s(Mod::Faster, 1, Tier::VeryEasy, 0, 1.0),
    s(Mod::LessResources, 1, Tier::VeryEasy, 0, 1.0),
    s(Mod::TougherElites, 1, Tier::VeryEasy, 0, 1.0),
    s(Mod::ArmorPerRound, 1, Tier::VeryEasy, 0, 1.0),
    s(Mod::HealPerTick, 2, Tier::VeryEasy, 0, 1.0),
    s(Mod::ExtraMiniboss, 1, Tier::Normal, 0, 1.0),
    s(Mod::LetterCurse, 1, Tier::VeryEasy, 0, 1.0),
    s(Mod::MinWordLen, 1, Tier::VeryEasy, 0, 0.4),
    s(Mod::TougherBosses, 1, Tier::Hard, 0, 1.0),
    s(Mod::TwoBosses, 1, Tier::Hard, 0, 1.0),
    s(Mod::ExtraBossRound, 1, Tier::Hard, 0, 1.0),
    s(Mod::ExtraMinibossRounds, 1, Tier::Hard, 0, 1.0),
    s(Mod::ImmunePoisonBurn, 2, Tier::Nightmare, 0, 1.0),
    s(Mod::ImmuneCc, 2, Tier::Nightmare, 0, 1.0),
    s(Mod::EnemiesExplode, 2, Tier::VeryEasy, 0, 1.0),
    s(Mod::MinScrabble, 2, Tier::VeryEasy, 0, 0.4),
    s(Mod::ValuableLetter, 1, Tier::VeryEasy, 4, 0.4),
    s(Mod::TwoValuableLetters, 2, Tier::VeryEasy, 4, 0.4),
    s(Mod::DoubleLetter, 1, Tier::VeryEasy, 3, 0.4),
    s(Mod::NoDoubleLetter, 1, Tier::Nightmare, 3, 0.4),
    s(Mod::StartVowel, 2, Tier::Nightmare, 1, 0.4),
    s(Mod::EndVowel, 2, Tier::Nightmare, 2, 0.4),
    s(Mod::StartConsonant, 1, Tier::Nightmare, 1, 0.4),
    s(Mod::EndConsonant, 1, Tier::Nightmare, 2, 0.4),
    s(Mod::RequiredLetter, 2, Tier::Nightmare, 0, 0.4),
    s(Mod::Civilians, 2, Tier::VeryEasy, 0, 1.0),
    s(Mod::BuildLimit15, 2, Tier::VeryEasy, 0, 1.0),
    s(Mod::TowersLeqHarvesters, 1, Tier::Nightmare, 0, 1.0),
    s(Mod::TowerLifespan, 2, Tier::VeryEasy, 0, 0.2),
    s(Mod::RackReroll, 1, Tier::VeryEasy, 0, 0.4),
    s(Mod::OneWordInventory, 2, Tier::Nightmare, 0, 0.4),
    s(Mod::OneModPerTower, 2, Tier::Nightmare, 0, 1.0),
    s(Mod::Dmg1Towers, 2, Tier::Nightmare, 0, 1.0),
    s(Mod::Range1Towers, 1, Tier::Nightmare, 0, 1.0),
    s(Mod::Hp1Buildings, 2, Tier::Nightmare, 0, 1.0),
    s(Mod::BuildingsExplode, 1, Tier::VeryEasy, 0, 0.4),
    sc(Mod::UniqueTowerLetter, 1, Tier::VeryEasy, 0.4, &[Mod::StartVowel]),
    s(Mod::ExpensiveRerolls, 1, Tier::VeryEasy, 0, 0.4),
    s(Mod::LoadoutTwo, 2, Tier::Nightmare, 5, 0.4),
    s(Mod::LoadoutOne, 3, Tier::Nightmare, 5, 0.4),
    s(Mod::ModdedTowerCap, 1, Tier::Nightmare, 0, 1.0),
    s(Mod::UniqueTowerLen, 2, Tier::Nightmare, 0, 0.4),
    s(Mod::UniqueModLen, 3, Tier::Nightmare, 0, 0.4),
    s(Mod::TowerStartersOnly, 1, Tier::Nightmare, 5, 1.0),
    s(Mod::HarvesterStartersOnly, 3, Tier::Nightmare, 5, 1.0),
    s(Mod::SmallRack, 2, Tier::Nightmare, 0, 0.4),
    s(Mod::WeakRackUpgrades, 1, Tier::Nightmare, 0, 0.4),
    sc(Mod::ValuableConsonantsOnly, 3, Tier::Nightmare, 0.4, &[Mod::RequiredLetter, Mod::LetterCurse]),
    s(Mod::OneRelicOffer, 1, Tier::Nightmare, 0, 0.4),
    s(Mod::NoUpgradeReroll, 1, Tier::Nightmare, 0, 0.4),
    s(Mod::SilenceTop, 1, Tier::Nightmare, 6, 1.0),
    s(Mod::DestroyWorst, 1, Tier::Nightmare, 6, 0.2),
    s(Mod::DestroyBest, 3, Tier::Nightmare, 6, 0.2),
    s(Mod::KillRecoil, 2, Tier::Nightmare, 0, 0.4),
    s(Mod::NoRoundHeal, 1, Tier::VeryEasy, 0, 1.0),
    sc(Mod::LetterLimit, 2, Tier::Nightmare, 0.4, &[Mod::RequiredLetter]),
    s(Mod::NonMetaWeak, 1, Tier::Nightmare, 0, 1.0),
    s(Mod::NoSemanticWeak, 2, Tier::Nightmare, 0, 1.0),
    sc(Mod::OneVowel, 1, Tier::Nightmare, 1.0, &[Mod::LetterLimit]),
    s(Mod::RackScramble, 1, Tier::VeryEasy, 0, 1.0),
    sc(
        Mod::UniqueLetters,
        2,
        Tier::Nightmare,
        1.0,
        &[Mod::LetterCurse, Mod::DoubleLetter, Mod::OneVowel, Mod::ValuableConsonantsOnly, Mod::LetterLimit],
    ),
];

/// Restrictions on the starting buildings, rolled separately at the top tiers.
pub(super) const LOADOUT_MODS: &[Spec] = &[
    s(Mod::LoadoutTwo, 2, Tier::VeryEasy, 5, 1.0),
    s(Mod::LoadoutOne, 3, Tier::VeryEasy, 5, 1.0),
    s(Mod::StartersSameEnds, 1, Tier::VeryEasy, 0, 1.0),
    s(Mod::StartersStartVowel, 1, Tier::VeryEasy, 0, 1.0),
    s(Mod::StartersDoubleLetter, 1, Tier::VeryEasy, 0, 1.0),
    s(Mod::StartersMaxLen6, 2, Tier::VeryEasy, 0, 1.0),
    s(Mod::StartersUniqueLetters, 1, Tier::VeryEasy, 0, 1.0),
    s(Mod::StartersFirstLetter, 1, Tier::VeryEasy, 0, 1.0),
];
