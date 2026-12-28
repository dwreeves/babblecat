//! The colour the game paints a building's letter (its `TowerFinish`).

use super::unit::{Body, Rgb, Unit};

/// The game's highlight for damage, and for any stat that beats the standard building.
pub(crate) const ORANGE: Rgb = Rgb(255, 151, 17);

const CURSED: Rgb = Rgb(176, 79, 224);
const PLAIN_TOWER: Rgb = Rgb(168, 173, 181);
const PLAIN_HARVESTER: Rgb = Rgb(77, 179, 102);
pub(super) const NO_BODY: Rgb = Rgb(128, 128, 128);

/// Below this share of the way from `floor` to `full` a stat doesn't colour the letter.
const MIN_SIGNIFICANCE: f32 = 0.003;

fn special_color(name: &str) -> Option<Rgb> {
    Some(match name {
        "crit" => Rgb(255, 224, 48),
        "poison" => Rgb(88, 214, 46),
        "slow" => Rgb(110, 219, 255),
        "stun" => Rgb(185, 122, 255),
        "heal_aura" => Rgb(63, 232, 192),
        "slow_aura" => Rgb(79, 168, 216),
        "burn_aura" => Rgb(255, 105, 82),
        "dmg_buff_aura" => Rgb(255, 164, 110),
        "firerate_buff_aura" => Rgb(244, 95, 211),
        "armor_buff_aura" => Rgb(181, 166, 255),
        "harvest_aura" => Rgb(185, 213, 76),
        _ => return None,
    })
}

/// The game's body colour for a tower or harvester: its strongest special if
/// that is worth enough, else the stat a tower most exceeds the standard in,
/// else the plain colour of its kind. `cost` prices a point of a stat.
pub(super) fn body_color(u: &Unit, cursed: bool, cost: impl Fn(&str) -> f32) -> Rgb {
    if cursed {
        return CURSED;
    }
    let plain = match u.body {
        Body::Tower(_) => PLAIN_TOWER,
        Body::Harvester(_) => PLAIN_HARVESTER,
        _ => return NO_BODY,
    };
    let (floor, full) = (50.0 * cost("crit"), 500.0 * cost("crit"));
    let significance = |worth: f32| ((worth - floor) / (full - floor).max(1.0)).clamp(0.0, 1.0);

    let mut totals: Vec<(&str, f32)> = Vec::new();
    for s in &u.specials {
        match totals.iter_mut().find(|t| t.0 == s.name) {
            Some(t) => t.1 += s.value,
            None => totals.push((&s.name, s.value)),
        }
    }
    let mut best: Option<(f32, Rgb)> = None;
    for (name, v) in totals {
        let worth = v.max(0.0) * cost(name);
        if let Some(color) = special_color(name).filter(|_| significance(worth) > MIN_SIGNIFICANCE)
            && best.is_none_or(|b| worth > b.0)
        {
            best = Some((worth, color));
        }
    }
    if let Some((_, color)) = best {
        return color;
    }
    let Body::Tower(tower) = &u.body else { return plain };
    let worth = |delta: f32, stat: &str| delta.max(0.0) * cost(stat);
    let claims = [
        (worth(tower.damage.delta, "damage"), ORANGE),
        (worth(tower.speed_bonus(), "attack_speed"), Rgb(217, 35, 46)),
        (worth(tower.range.delta, "range"), Rgb(0, 224, 224)),
        (worth(tower.armor.delta, "armor"), Rgb(140, 160, 184)),
    ];
    let top = claims.iter().map(|c| c.0).fold(worth(tower.health.delta, "toughness"), f32::max);
    if top < floor {
        return plain;
    }
    let mut pick = (MIN_SIGNIFICANCE, plain);
    for (w, color) in claims {
        if significance(w) > pick.0 {
            pick = (significance(w), color);
        }
    }
    pick.1
}
