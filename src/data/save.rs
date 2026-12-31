//! What the player has done in the game: favorites, unlocks, known words and
//! mastery, read from the game's save folder. It changes with every session,
//! so it is read afresh on every start and never cached.

use super::talents::{Communal, Talents};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// `save.json`: two lists side by side, the names and what each holds.
#[derive(Deserialize, Default)]
#[serde(default)]
struct RawSave {
    keys: Vec<String>,
    values: Vec<String>,
}

/// How many buildings the game lets into a level.
pub(crate) const LOADOUT_MAX: usize = 5;

/// What the save says about one word.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) struct Marks {
    pub(crate) favorite: bool,
    /// Its level is beaten, so it can be brought along as a starting word.
    pub(crate) unlocked: bool,
    /// It has been played.
    pub(crate) known: bool,
    /// 0 when it has none.
    pub(crate) mastery: u8,
}

/// The player's save. Words are lowercase. Empty when there is no save.
#[derive(Clone, Default)]
pub(crate) struct Save {
    favorites: HashSet<String>,
    unlocked: HashSet<String>,
    known: HashSet<String>,
    mastery: HashMap<String, u8>,
    /// The buildings last brought into a level, in order.
    pub(crate) loadout: Vec<String>,
    /// The talents picked, of the rows the player's rank has opened.
    pub(crate) talents: Talents,
    /// The communal talents picked.
    pub(crate) communal: Communal,
}

/// The words of a list, whichever of comma or line break separates them.
fn words(list: &str) -> impl Iterator<Item = String> + '_ {
    list.split([',', '\n', '\r']).map(str::trim).filter(|w| !w.is_empty()).map(str::to_lowercase)
}

impl Save {
    /// Reads the save folder. Whatever is missing or unreadable is left empty.
    pub(crate) fn load(dir: &Path) -> Save {
        let json = std::fs::read(dir.join("save.json")).unwrap_or_default();
        let known = std::fs::read_to_string(dir.join("known_words.txt")).unwrap_or_default();
        Save::parse(&json, &known)
    }

    /// A save from what it says of each word, the loadout and the talents.
    pub(crate) fn from_marks(
        marks: impl IntoIterator<Item = (String, Marks)>,
        loadout: Vec<String>,
        talents: Talents,
        communal: Communal,
    ) -> Save {
        let mut save = Save { loadout, talents, communal, ..Save::default() };
        for (word, m) in marks {
            if m.favorite {
                save.favorites.insert(word.clone());
            }
            if m.unlocked {
                save.unlocked.insert(word.clone());
            }
            if m.known {
                save.known.insert(word.clone());
            }
            if m.mastery > 0 {
                save.mastery.insert(word, m.mastery);
            }
        }
        save
    }

    /// The same from the text of `save.json` and of `known_words.txt`.
    pub(crate) fn parse(json: &[u8], known: &str) -> Save {
        let raw: RawSave = serde_json::from_slice(json).unwrap_or_default();
        let value = |key: &str| {
            let at = raw.keys.iter().position(|k| k == key);
            at.and_then(|at| raw.values.get(at)).map_or("", String::as_str)
        };
        // The dictionary and the inventory each keep their own favorites.
        let favorites = words(value("fav_dictionary")).chain(words(value("fav_inventory"))).collect();
        let mastery = words(value("sns_mastery_v3"))
            .filter_map(|entry| {
                let (word, level) = entry.split_once(':')?;
                Some((word.to_string(), level.parse().ok()?))
            })
            .collect();
        Save {
            favorites,
            unlocked: words(value("sns_unlocked_v1")).collect(),
            known: words(known).collect(),
            mastery,
            loadout: words(value("sns_last_loadout_v1")).collect(),
            // A save that doesn't say the rank is taken at its word on the picks.
            talents: Talents::parse(
                value("sns_talents_v3"),
                value("sns_rank_v2").parse().unwrap_or(usize::MAX),
            ),
            communal: Communal::parse(value("sns_communal_picks_v1")),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.favorites.is_empty()
            && self.unlocked.is_empty()
            && self.known.is_empty()
            && self.mastery.is_empty()
    }

    /// What the save says about a word, given in lowercase.
    pub(crate) fn marks(&self, word: &str) -> Marks {
        Marks {
            favorite: self.favorites.contains(word),
            unlocked: self.unlocked.contains(word),
            known: self.known.contains(word),
            mastery: self.mastery.get(word).copied().unwrap_or(0),
        }
    }

    /// Every word the save says anything about.
    pub(crate) fn marked(&self) -> impl Iterator<Item = (&str, Marks)> {
        let all: HashSet<&str> = [&self.favorites, &self.unlocked, &self.known]
            .into_iter()
            .flatten()
            .chain(self.mastery.keys())
            .map(String::as_str)
            .collect();
        all.into_iter().map(|word| (word, self.marks(word)))
    }

    /// How much of each there is, in a line.
    pub(crate) fn summary(&self) -> String {
        format!(
            "{} favorites, {} unlocked, {} known, {} with mastery",
            self.favorites.len(),
            self.unlocked.len(),
            self.known.len(),
            self.mastery.len()
        )
    }
}

#[cfg(test)]
mod tests {
    use crate::testing::fixture;

    #[test]
    fn reads_the_save() {
        let db = fixture();
        let marks = |word: &str| db.save.marks(word);
        let soup = marks("soup");
        assert!(soup.favorite && soup.unlocked && soup.known && soup.mastery == 7);
        let fry = marks("fry");
        assert!(fry.favorite && !fry.unlocked && fry.known && fry.mastery == 0);
        assert_eq!((marks("stone").unlocked, marks("stone").mastery), (true, 2));
        assert_eq!(marks("tin"), super::Marks::default());
        assert_eq!(db.save.summary(), "2 favorites, 3 unlocked, 4 known, 2 with mastery");
        assert_eq!(db.save.marked().count(), 5);
    }

    #[test]
    fn no_save_is_an_empty_one() {
        let save = super::Save::load(std::path::Path::new("/nowhere/at/all"));
        assert!(save.is_empty() && save.marked().next().is_none());
    }
}
