//! The shapes of the game's JSON files, as serde reads them.

use super::unit::{Delta, Special};
use serde::Deserialize;

/// An entry of `units.json`: a word, or the standard building of a kind.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct RawUnit {
    pub(super) word: String,
    pub(super) kind: String,
    pub(super) budget: f32,
    pub(super) damage: f32,
    pub(super) range: f32,
    pub(super) attack_interval: f32,
    pub(super) health: f32,
    pub(super) armor: f32,
    pub(super) harvest_amount: f32,
    pub(super) harvest_interval: f32,
    pub(super) harvest_range: f32,
    pub(super) harvest_resources: Vec<String>,
    pub(super) specials: Vec<Special>,
    pub(super) deltas: Vec<Delta>,
}

/// `units.json`.
#[derive(Deserialize)]
pub(super) struct RawCatalog {
    pub(super) units: Vec<RawUnit>,
    #[serde(default)]
    pub(super) defaults: Vec<RawUnit>,
}

/// `balance.json`.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct RawBalance {
    pub(super) tower_damage_baseline_scale: f32,
    pub(super) tower_range_baseline_scale: f32,
    pub(super) harvester_range_bonus_scale: f32,
    pub(super) cost: Vec<RawCost>,
}

/// What one point of a stat costs out of a word's budget.
#[derive(Deserialize)]
pub(super) struct RawCost {
    pub(super) stat: String,
    pub(super) value: f32,
}

/// An entry of `definitions.json`: word, part of speech, definition.
#[derive(Deserialize)]
pub(super) struct RawDefinition {
    pub(super) w: String,
    pub(super) p: String,
    pub(super) d: String,
}

/// `definitions.json`.
#[derive(Deserialize)]
pub(super) struct RawDefinitions {
    pub(super) defs: Vec<RawDefinition>,
}
