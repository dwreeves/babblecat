//! The game's talents: eight rows, one pick to a row, and what the picks add
//! to every building. The names, the wording and the numbers are the game's.

/// One talent: its name and what the game says it does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Talent {
    pub(crate) name: &'static str,
    pub(crate) effect: &'static str,
}

const fn talent(name: &'static str, effect: &'static str) -> Talent {
    Talent { name, effect }
}

/// The rows, in the game's order: row `n` opens at rank `n + 1`.
pub(crate) const TALENTS: [&[Talent]; 8] = [
    &[talent("ANGRY", "+10% damage on all towers"), talent("GREEDY", "+1 harvest amount on all harvesters")],
    &[
        talent("NATURAL", "Start with 75 wood"),
        talent("RUGGED", "Start with 50 ore"),
        talent("FANCY", "Start with 25 crystal"),
    ],
    &[talent("CLEVER", "+2 starting rack size"), talent("SWIFT", "+25% attack & harvesting speed")],
    &[talent("BRILLIANT", "+2 starting rack size"), talent("VICIOUS", "+10 base damage on all towers")],
    &[talent("ELOQUENT", "+25% meta-word effect"), talent("HEROIC", "+25% damage to minibosses and bosses")],
    &[
        talent("FURIOUS", "+20% damage on all towers"),
        talent("GLUTTONOUS", "+100% harvest speed on all harvesters"),
    ],
    &[talent("INFLUENTIAL", "+40% aura range"), talent("CHARISMATIC", "+25% aura effect")],
    &[talent("MERCILESS", "+25% damage on all towers"), talent("VISIONARY", "+2.5 range on all buildings")],
];

/// The communal talents, in the game's order, each under the name the save
/// has for it. What one adds goes by its level, which only the game's server
/// knows: every level is told.
pub(crate) const COMMUNAL: [(&str, Talent); 7] = [
    ("build_limit", talent("EXPANSIVE", "+5/8/12/16/20 building limit")),
    ("node_bounty", talent("BOUNTIFUL", "resource nodes hold +10/15/20/25/30% resources")),
    ("hint_discount", talent("STUDIOUS", "hints cost 20/30/40/50/60% less")),
    ("minor_quests", talent("DILIGENT", "+25/50/75/100/125% stats from minor quests")),
    ("thorns", talent("PRICKLY", "+50/100/150/200/250% thorns damage")),
    ("burn_aura", talent("SCORCHING", "+15/20/25/30/35% burn aura damage")),
    ("poison", talent("VENOMOUS", "+10/13/16/20/25% poison damage")),
];

/// The most communal talents the game lets be picked at once.
pub(crate) const COMMUNAL_MAX: usize = 5;

/// The communal talents picked. They are only shown: nothing counts them.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct Communal {
    pub(crate) picks: [bool; COMMUNAL.len()],
}

impl Communal {
    /// The picks as the save lists them, by name; no more than the game allows.
    pub(crate) fn parse(text: &str) -> Communal {
        let mut communal = Communal::default();
        for at in text.split(',').filter_map(|id| COMMUNAL.iter().position(|(known, _)| *known == id.trim()))
        {
            communal.toggle(at);
        }
        communal
    }

    /// The picks as `parse` reads them.
    pub(crate) fn listed(&self) -> String {
        let picked = COMMUNAL.iter().zip(self.picks).filter(|(_, picked)| *picked);
        picked.map(|((id, _), _)| *id).collect::<Vec<_>>().join(",")
    }

    pub(crate) fn count(&self) -> usize {
        self.picks.iter().filter(|picked| **picked).count()
    }

    /// Picks that talent, where there is room for one more, or drops it.
    pub(crate) fn toggle(&mut self, at: usize) {
        let room = self.count() < COMMUNAL_MAX;
        if let Some(picked) = self.picks.get_mut(at) {
            *picked = !*picked && room;
        }
    }
}

/// The specials that are auras, as the game lists them.
const AURAS: [&str; 7] = [
    "heal_aura",
    "slow_aura",
    "burn_aura",
    "dmg_buff_aura",
    "firerate_buff_aura",
    "armor_buff_aura",
    "harvest_aura",
];

/// The pick of each row; `None` where nothing is picked.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct Talents {
    pub(crate) picks: [Option<u8>; 8],
}

/// What the talents add to a building's card, and what the level takes from it.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(crate) struct Boost {
    /// Added to a tower's damage, before `damage`.
    pub(crate) flat_damage: f32,
    /// A fraction more damage on towers.
    pub(crate) damage: f32,
    /// A fraction more attack speed.
    pub(crate) attack_speed: f32,
    /// Added to every building's range.
    pub(crate) range: f32,
    /// Added to what a harvester gathers.
    pub(crate) harvest: f32,
    /// A fraction faster harvests.
    pub(crate) harvest_speed: f32,
    /// A fraction more of every aura.
    pub(crate) aura: f32,
    /// The level has every building's base HP at 1.
    pub(crate) health_one: bool,
    /// The level has every tower's base damage at 1.
    pub(crate) damage_one: bool,
    /// The level has every tower's base range at 1.
    pub(crate) range_one: bool,
}

impl Boost {
    /// A special's value under these talents.
    pub(crate) fn special(&self, name: &str, value: f32) -> f32 {
        if AURAS.contains(&name) { value * (1.0 + self.aura) } else { value }
    }
}

impl Talents {
    /// The picks as the save lists them, one number to a row. A row the
    /// player's rank has not opened counts for nothing, as in the game.
    pub(crate) fn parse(text: &str, rank: usize) -> Talents {
        let mut talents = Talents::default();
        let listed = text.split(',').map(|pick| pick.trim().parse::<u8>().ok());
        for (((slot, row), pick), at) in talents.picks.iter_mut().zip(TALENTS).zip(listed).zip(0..) {
            *slot = pick.filter(|&pick| usize::from(pick) < row.len() && rank > at);
        }
        talents
    }

    /// The picks as `parse` reads them, -1 where a row has none.
    pub(crate) fn listed(&self) -> String {
        let picks: Vec<String> =
            self.picks.iter().map(|pick| pick.map_or(-1, i16::from).to_string()).collect();
        picks.join(",")
    }

    fn is(&self, row: usize, pick: u8) -> bool {
        self.picks.get(row).copied().flatten() == Some(pick)
    }

    /// Each row's pick, in the rows' order: `None` for a row with nothing picked.
    pub(crate) fn picks(&self) -> impl Iterator<Item = Option<Talent>> + '_ {
        let of = |(row, pick): (&&[Talent], &Option<u8>)| row.get(usize::from((*pick)?)).copied();
        TALENTS.iter().zip(&self.picks).map(of)
    }

    /// The talents picked, in the rows' order.
    pub(crate) fn picked(&self) -> impl Iterator<Item = Talent> + '_ {
        self.picks().flatten()
    }

    /// What the picks add to a card, as the game adds it up.
    pub(crate) fn boost(&self) -> Boost {
        let when = |row, pick, amount: f32| if self.is(row, pick) { amount } else { 0.0 };
        Boost {
            flat_damage: when(3, 1, 10.0),
            damage: when(0, 0, 0.1) + when(5, 0, 0.2) + when(7, 0, 0.25),
            attack_speed: when(2, 1, 0.25),
            range: when(7, 1, 2.5),
            harvest: when(0, 1, 1.0),
            harvest_speed: when(2, 1, 0.25) + when(5, 1, 1.0),
            aura: when(6, 1, 0.25),
            ..Boost::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_as_the_save_lists_them() {
        let talents = Talents::parse("0,0,0,0,0,0,1,1", 8);
        let names: Vec<&str> = talents.picked().map(|talent| talent.name).collect();
        assert_eq!(
            names,
            ["ANGRY", "NATURAL", "CLEVER", "BRILLIANT", "ELOQUENT", "FURIOUS", "CHARISMATIC", "VISIONARY"]
        );
        let boost = talents.boost();
        assert_eq!((boost.damage, boost.range, boost.aura, boost.flat_damage), (0.3, 2.5, 0.25, 0.0));
        // A row not yet opened, a row left alone and a pick the row doesn't have count for nothing.
        let few = Talents::parse("0,-1,1,7,0", 3);
        assert_eq!(few.picks, [Some(0), None, Some(1), None, None, None, None, None]);
        assert_eq!(few.boost().attack_speed, 0.25);
        assert_eq!(Talents::parse("", 8), Talents::default());
        assert_eq!(Talents::parse(&few.listed(), usize::MAX), few);
        assert_eq!(Talents::default().boost(), Boost::default());
    }

    #[test]
    fn communal_picks_as_the_save_lists_them() {
        let communal = Communal::parse("build_limit,minor_quests,burn_aura,hint_discount");
        assert_eq!(communal.picks, [true, false, true, true, false, true, false]);
        assert_eq!(communal.listed(), "build_limit,hint_discount,minor_quests,burn_aura");
        assert_eq!(Communal::parse(&communal.listed()), communal);
        // A name the game doesn't have counts for nothing, and five is the most.
        assert_eq!(Communal::parse("nothing,,poison").listed(), "poison");
        let all = COMMUNAL.map(|(id, _)| id).join(",");
        assert_eq!(Communal::parse(&all).count(), COMMUNAL_MAX);
    }
}
