//! Semantic bonus partners of the selected word, and of everything built.

use super::App;
use crate::data::UnitId;
use crate::filter::{Filter, Rules, Sort};
use crate::store::PartnerKey;
use anyhow::Result;
use std::collections::{HashMap, HashSet};

/// The semantic bonus partners of the selected word: mods for a building,
/// buildings for a mod.
pub(super) struct Partners {
    pub(super) unit: UnitId,
    // What the list was worked out for; when any of it changes the list is stale.
    letters: String,
    rules: Rules,
    built_version: u32,
    /// `None` while the semantic index needed for a mod is still being built,
    /// or if working the list out failed.
    pub(super) data: Option<PartnerData>,
    /// Why working the list out failed, if it did.
    pub(super) error: Option<String>,
}

pub(super) struct PartnerData {
    /// Partner -> fraction of the full bonus.
    fractions: HashMap<UnitId, f32>,
    /// Already-built buildings first, then partners you can play now, then the rest.
    pub(super) order: Vec<UnitId>,
    pub(super) built: usize,
    pub(super) playable: usize,
    unplayable: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Status {
    Built,
    /// The rack spells it and the level allows it.
    Playable,
    /// The level allows it but the rack can't spell it.
    Unplayable,
    /// The level's rules forbid it.
    Restricted,
}

impl Partners {
    /// Still waiting for the semantic index a mod's list needs.
    pub(super) fn waiting(&self) -> bool {
        self.data.is_none() && self.error.is_none()
    }
}

impl PartnerData {
    pub(super) fn counts(&self) -> String {
        let restricted = self.order.len() - self.built - self.playable - self.unplayable;
        let built = if self.built > 0 { format!("Built: {}  ", self.built) } else { String::new() };
        format!(
            " {built}Playable: {}  Unplayable: {}  Restricted: {}  Total: {} ",
            self.playable,
            self.unplayable,
            restricted,
            self.order.len()
        )
    }

    /// The fraction of the full bonus a partner gets.
    pub(super) fn fraction(&self, id: UnitId) -> f32 {
        self.fractions.get(&id).copied().unwrap_or(0.0)
    }

    /// The status of the partner at `index` of `order`.
    pub(super) fn status(&self, index: usize) -> Status {
        if index < self.built {
            Status::Built
        } else if index < self.built + self.playable {
            Status::Playable
        } else if index < self.built + self.playable + self.unplayable {
            Status::Unplayable
        } else {
            Status::Restricted
        }
    }
}

/// A semantic bonus between a listed word and something built.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Fit {
    /// The built word.
    pub(super) partner: UnitId,
    /// Fraction of the full bonus.
    pub(super) fraction: f32,
}

/// The words built so far this level, and the bonuses they offer.
#[derive(Default)]
pub(super) struct Built {
    /// The buildings brought into the level: there before anything is built.
    pub(super) loadout: Vec<UnitId>,
    /// In the order they were built. May repeat.
    pub(super) used: Vec<UnitId>,
    /// Goes up with every change to `used`.
    pub(super) version: u32,
    /// For each word, the built words it has a semantic bonus with, best first.
    pub(super) fits: HashMap<UnitId, Vec<Fit>>,
    /// Best bonus per word across everything built.
    pub(super) best: HashMap<UnitId, f32>,
    /// A built mod is still waiting for the semantic index.
    pub(super) pending: bool,
    /// Only list words with a bonus on something built.
    pub(super) only: bool,
}

impl Built {
    /// Everything standing: the loadout, then what was built.
    pub(super) fn all(&self) -> impl Iterator<Item = UnitId> + '_ {
        self.loadout.iter().chain(&self.used).copied()
    }
}

impl App {
    /// True when the partner box no longer matches the selection or the rack.
    pub(super) fn partners_stale(&self) -> bool {
        let Some(id) = self.selected_id() else { return self.partners.is_some() };
        match &self.partners {
            Some(p) => {
                p.unit != id
                    || p.letters != self.inputs.letters.as_str()
                    || p.rules != self.level_rules()
                    || p.built_version != self.built.version
                    || (p.data.is_none() && p.error.is_none() && self.index.thresholds().is_some())
            }
            None => self.index.sem.is_some(),
        }
    }

    /// The partner list being shown, once it has been worked out.
    pub(super) fn partner_data(&self) -> Option<&PartnerData> {
        self.partners.as_ref().and_then(|p| p.data.as_ref())
    }

    /// Recomputes the partner box. Called when the keyboard is idle, because
    /// the reverse lookup for a mod takes a moment.
    pub(super) fn update_partners(&mut self) {
        self.update_word_splits();
        self.update_word_modal();
        if self.built.pending && self.index.thresholds().is_some() {
            self.used_changed();
        }
        if !self.partners_stale() {
            return;
        }
        self.partners = self.selected_id().and_then(|id| self.partners_of(id));
        self.bonus_box_offset = 0;
    }

    /// The partners of a word; `None` without semantic data.
    pub(super) fn partners_of(&mut self, id: UnitId) -> Option<Partners> {
        let sem = self.index.sem.clone()?;
        let unit = self.unit(id);
        let fractions = if unit.kind().is_mod() {
            self.index.thresholds().map(|t| sem.hosts_for(&self.db, t, &unit.word))
        } else {
            Some(sem.mods_for(&self.db, &unit.word))
        };
        let (data, error) = match fractions.map(|fractions| self.rank_partners(id, fractions)) {
            Some(Ok(data)) => (Some(data), None),
            Some(Err(e)) => (None, Some(format!("{e:#}"))),
            None => (None, None),
        };
        Some(Partners {
            unit: id,
            letters: self.inputs.letters.to_string(),
            rules: self.level_rules(),
            built_version: self.built.version,
            data,
            error,
        })
    }

    /// Orders the partners of word `id`: what is built, then what can be
    /// played now, then what the rack can't spell, then what the level forbids.
    fn rank_partners(&mut self, id: UnitId, fractions: HashMap<UnitId, f32>) -> Result<PartnerData> {
        let key = PartnerKey::Word(id);
        self.store.set_partners(key, &fractions)?;
        let fraction = |id: &UnitId| fractions.get(id).copied().unwrap_or(0.0);
        // Biggest bonus first, then the stronger word.
        let rank = |a: &UnitId, b: &UnitId| {
            fraction(b).total_cmp(&fraction(a)).then(self.unit(*b).budget.total_cmp(&self.unit(*a).budget))
        };
        let search = |filter: &Filter| -> Result<Vec<UnitId>> {
            Ok(self.store.search(&self.db, filter, Sort::Budget, Some(key), usize::MAX >> 2)?.ids)
        };

        // For a mod, the buildings already built come first.
        let mut built: Vec<UnitId> = Vec::new();
        if self.unit(id).kind().is_mod() {
            for used in &self.built.all().collect::<Vec<_>>() {
                if fractions.contains_key(used) && !built.contains(used) {
                    built.push(*used);
                }
            }
            built.sort_by(rank);
        }
        let mut seen: HashSet<UnitId> = built.iter().copied().collect();
        // Playable: the rack spells it and the level allows it.
        let playable_filter = self.playable_filter();
        let playable: Vec<UnitId> =
            search(&playable_filter)?.into_iter().filter(|i| seen.insert(*i)).collect();
        // Unplayable: the level allows it but the rack can't spell it.
        // Fewest missing letters first, so near misses lead.
        let allowed = Filter { rack: None, ..playable_filter };
        let mut unplayable: Vec<UnitId> = search(&allowed)?.into_iter().filter(|i| seen.insert(*i)).collect();
        let rack = self.rack();
        let short =
            |id: &UnitId| rack.as_ref().map_or(0, |rack| self.unit(*id).counts.missing_from(rack).len());
        unplayable.sort_by(|a, b| short(a).cmp(&short(b)).then(rank(a, b)));
        // Restricted: the level rules it out.
        let mut restricted: Vec<UnitId> = fractions
            .keys()
            .copied()
            .filter(|i| !seen.contains(i) && self.store.shows(&self.db, *i))
            .collect();
        restricted.sort_by(rank);

        let counts = (built.len(), playable.len(), unplayable.len());
        let mut order = built;
        order.extend(playable);
        order.extend(unplayable);
        order.extend(restricted);
        Ok(PartnerData { fractions, order, built: counts.0, playable: counts.1, unplayable: counts.2 })
    }

    /// Recomputes which words get a bonus with the built ones. Call after any
    /// change to the built list.
    pub(super) fn used_changed(&mut self) {
        let built = &mut self.built;
        built.version += 1;
        built.fits.clear();
        built.best.clear();
        built.pending = false;
        if let Some(sem) = &self.index.sem {
            let mut done = HashSet::new();
            for word in built.all().collect::<Vec<_>>() {
                if !done.insert(word) {
                    continue;
                }
                // Both ways: mods for a building in use, buildings for a mod in use.
                let unit = &self.db[word];
                let partners = if unit.kind().is_building() {
                    sem.mods_for(&self.db, &unit.word)
                } else if let Some(t) = self.index.thresholds() {
                    sem.hosts_for(&self.db, t, &unit.word)
                } else {
                    // The index a mod needs is still being built; try again when it is.
                    built.pending = true;
                    continue;
                };
                for (partner, fraction) in partners {
                    built.fits.entry(partner).or_default().push(Fit { partner: word, fraction });
                    let best = built.best.entry(partner).or_insert(0.0);
                    *best = best.max(fraction);
                }
            }
            for fits in built.fits.values_mut() {
                fits.sort_by(|a, b| b.fraction.total_cmp(&a.fraction));
            }
        }
        if built.best.is_empty() {
            built.only = false;
        }
        self.used_modal.cursor = self.used_modal.cursor.min(built.used.len().saturating_sub(1));
        self.loadout_modal.cursor = self.loadout_modal.cursor.min(built.loadout.len().saturating_sub(1));
    }
}
