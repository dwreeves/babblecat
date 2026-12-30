//! Card text: a word's stats and effects, worded and toned as the game's own card.

use super::talents::Boost;
use super::unit::{Body, Measure, Op, Unit};

/// How a piece of card text is shown, following the game's own card.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Tone {
    Label,
    Plain,
    /// Better than standard: the game's bold orange.
    Buffed,
    Worse,
    Good,
}

/// A run of card text in one tone.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Piece {
    pub(crate) text: String,
    pub(crate) tone: Tone,
}

impl Piece {
    fn new(text: impl Into<String>, tone: Tone) -> Piece {
        Piece { text: text.into(), tone }
    }
}

/// A line of card text.
pub(crate) type Styled = Vec<Piece>;

/// At most two decimals, trailing zeros dropped.
fn num(v: f32) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The game's number format: at most two decimals, no leading zero.
fn fmt(v: f32) -> String {
    let s = num(v);
    if let Some(rest) = s.strip_prefix("0.") {
        format!(".{rest}")
    } else if let Some(rest) = s.strip_prefix("-0.") {
        format!("-.{rest}")
    } else {
        s
    }
}

fn signed(v: f32) -> String {
    format!("{}{}", if v >= 0.0 { "+" } else { "" }, fmt(v))
}

/// A stat as the game's cards name it.
pub(crate) fn stat_name(key: &str) -> String {
    let name = match key {
        "hp" | "toughness" | "health" => "HP",
        "armor" => "Armor",
        "damage" => "Dmg",
        "range" | "harvest_range" => "Range",
        "attack_speed" => "Atk Spd",
        "harvest_amount" => "Harvest",
        "harvest_reduce" | "harvest_speed" => "Hrv Spd",
        "harvest_breadth" => "Hrv Types",
        "production_speed" => "Prod Spd",
        "armor_shred" => "Shred",
        "heal_aura" => "Heal Aura",
        "dmg_buff_aura" => "Dmg Aura",
        "firerate_buff_aura" => "Atk Spd Aura",
        "armor_buff_aura" => "Armor Aura",
        "slow_aura" => "Slow Aura",
        "burn_aura" => "Burn Aura",
        "harvest_aura" => "Harvest Aura",
        "multi_harvest" => "Multi-Harvest",
        _ => return capitalized(key),
    };
    name.to_string()
}

/// Text with its first letter a capital.
pub(crate) fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

fn ease_to_slow_cap(v: f32, knee: f32, knee_frac: f32, full: f32, cap: f32) -> f32 {
    let t = ((v - knee) / (full - knee)).clamp(0.0, 1.0);
    lerp(knee_frac, cap, 1.0 - (1.0 - t) * (1.0 - t))
}

/// A special ability as the game's card words it.
fn special_text(name: &str, v: f32) -> String {
    let label = stat_name(name);
    if name.ends_with("_buff_aura") || name == "harvest_aura" {
        return format!("+{} {label}", fmt(v));
    }
    match name {
        "slow_aura" => {
            let e = if v <= 12.0 { 0.4 * v / 12.0 } else { ease_to_slow_cap(v, 12.0, 0.4, 50.0, 0.66) };
            format!("{label} {} ({:.0}%)", fmt(v), e.clamp(0.05, 0.66) * 100.0)
        }
        "slow" => {
            let e = if v <= 40.0 { v.max(0.0) / 100.0 } else { ease_to_slow_cap(v, 40.0, 0.4, 300.0, 0.8) };
            format!("{label} {} ({:.0}%)", fmt(v), e * 100.0)
        }
        "crit" => {
            let chance = lerp(0.1, 0.5, v / 1000.0);
            let mult = 1.0 + (0.1 + 7.0 * (v / 1000.0)) / chance;
            format!("{label} {} ({:.0}% x{})", fmt(v), chance * 100.0, num((mult * 10.0).round() / 10.0))
        }
        _ => format!("{label} {}", fmt(v)),
    }
}

/// One stat row of a tower's or harvester's card.
struct Row {
    /// As the card heads it.
    label: &'static str,
    /// The stat it is, as `stat_name` names stats.
    name: &'static str,
    value: String,
    /// Difference from the standard building.
    delta: f32,
    lower_better: bool,
    /// Unit shown after the delta.
    suffix: &'static str,
}

impl Row {
    fn new(label: &'static str, name: &'static str, value: String, delta: f32) -> Row {
        Row { label, name, value, delta, lower_better: false, suffix: "" }
    }

    /// A row whose value is shown in the game's number format.
    fn plain(label: &'static str, name: &'static str, stat: Measure) -> Row {
        Row::new(label, name, fmt(stat.value), stat.delta)
    }

    fn health(stat: Measure) -> Row {
        Row::new("HP", "HP", format!("{:.0}", stat.value), stat.delta)
    }

    fn standard(&self) -> bool {
        self.delta.abs() <= 0.01
    }

    fn buffed(&self) -> bool {
        !self.standard() && (self.delta > 0.0) != self.lower_better
    }

    /// `LABEL value`, orange when better than standard, with the shortfall in red when worse.
    fn write(&self, out: &mut Styled, sep: &str) {
        out.push(Piece::new(format!("{}{sep}", self.label), Tone::Label));
        out.push(Piece::new(self.value.clone(), if self.buffed() { Tone::Buffed } else { Tone::Plain }));
        if !self.standard() && !self.buffed() {
            out.push(Piece::new(format!(" ({}{})", signed(self.delta), self.suffix), Tone::Worse));
        }
    }
}

impl Unit {
    /// The stat rows under `boost`. The talents raise the values the way the
    /// game's own card does; what is told apart from the standard building
    /// is still the word's own.
    fn rows(&self, boost: &Boost) -> Vec<Row> {
        let raised = |stat: Measure, by: f32| Measure { value: stat.value + by, ..stat };
        // A base the level has at 1: the word keeps what it has over the standard building.
        let based = |stat: Measure, one: bool| {
            let over = stat.delta.max(0.0);
            if one { Measure { value: 1.0 + over, delta: over } } else { stat }
        };
        match &self.body {
            Body::Tower(t) => {
                // The game's attack speed stat: 2 is one shot a second.
                let speed = (2.0 + t.speed_bonus()) * (1.0 + boost.attack_speed);
                let rate = (speed.max(0.01) / 2.0).powf(0.78);
                let shots = format!("{} ({}/sec)", fmt(speed), num(rate));
                let base = based(t.damage, boost.damage_one);
                let damage = (base.value + boost.flat_damage) * (1.0 + boost.damage);
                vec![
                    Row::health(based(t.health, boost.health_one)),
                    Row::plain("ARMOR", "Armor", t.armor),
                    Row::plain("DMG", "Dmg", Measure { value: damage, ..base }),
                    Row::new("ATK SPD", "Atk Spd", shots, t.speed_bonus()),
                    Row::plain("RANGE", "Range", raised(based(t.range, boost.range_one), boost.range)),
                ]
            }
            Body::Harvester(h) => {
                let interval = if boost.harvest_speed > 0.0 {
                    h.interval.value.max(0.3) / (1.0 + boost.harvest_speed)
                } else {
                    h.interval.value
                };
                let every = format!("{}s", num(interval));
                vec![
                    Row::health(based(h.health, boost.health_one)),
                    Row::plain("ARMOR", "Armor", h.armor),
                    Row::plain("HARVEST", "Harvest", raised(h.amount, boost.harvest)),
                    Row {
                        lower_better: true,
                        suffix: "s",
                        ..Row::new("INTERVAL", "Hrv Spd", every, h.interval.delta)
                    },
                    Row::plain("RANGE", "Range", raised(h.range, boost.range)),
                ]
            }
            _ => Vec::new(),
        }
    }

    fn resources(&self) -> &[String] {
        match &self.body {
            Body::Harvester(h) => &h.resources,
            _ => &[],
        }
    }

    fn delta_text(&self) -> Vec<Styled> {
        self.deltas
            .iter()
            .map(|d| {
                let amount = if d.op == Op::Mult { format!("x{}", fmt(d.value)) } else { signed(d.value) };
                vec![
                    Piece::new(amount, Tone::Good),
                    Piece::new(format!(" {}", stat_name(&d.stat)), Tone::Plain),
                ]
            })
            .collect()
    }

    /// The body of the game's card for this word, one entry per line, before any talents.
    pub(crate) fn card(&self) -> Vec<Styled> {
        self.card_with(&Boost::default())
    }

    /// The card with what the talents add.
    pub(crate) fn card_with(&self, boost: &Boost) -> Vec<Styled> {
        if self.kind().is_mod() {
            let mut lines = self.delta_text();
            if lines.is_empty() {
                lines.push(vec![Piece::new("(no effect)", Tone::Label)]);
            }
            return lines;
        }
        let mut lines = Vec::new();
        if !self.resources().is_empty() {
            lines.push(vec![
                Piece::new("HARVESTS: ", Tone::Label),
                Piece::new(self.resources().join(", "), Tone::Plain),
            ]);
        }
        for row in self.rows(boost) {
            let mut line = Vec::new();
            row.write(&mut line, ": ");
            lines.push(line);
        }
        if !self.specials.is_empty() {
            let special = |s: &super::unit::Special| special_text(&s.name, boost.special(&s.name, s.value));
            let text: Vec<String> = self.specials.iter().map(special).collect();
            lines.push(vec![Piece::new("SPECIAL: ", Tone::Label), Piece::new(text.join(", "), Tone::Plain)]);
        }
        // Pad the labels so the values line up.
        let width = lines.iter().filter_map(|l| l.first()).map(|label| label.text.len()).max().unwrap_or(0);
        for label in lines.iter_mut().filter_map(|l| l.first_mut()) {
            label.text = format!("{:<width$}", label.text);
        }
        lines
    }

    /// One line for tables: what a harvester gathers, the stats that differ
    /// from the standard building, the specials, and a mod's effects.
    pub(crate) fn summary(&self) -> Styled {
        self.summary_with(&Boost::default())
    }

    /// The same with what the talents add.
    pub(crate) fn summary_with(&self, boost: &Boost) -> Styled {
        let mut parts: Vec<Styled> = Vec::new();
        if !self.resources().is_empty() {
            parts.push(vec![Piece::new(self.resources().join("+"), Tone::Plain)]);
        }
        for row in self.rows(boost).iter().filter(|r| !r.standard()) {
            let mut part = Vec::new();
            row.write(&mut part, " ");
            parts.push(part);
        }
        for s in &self.specials {
            let value = boost.special(&s.name, s.value);
            parts.push(vec![Piece::new(special_text(&s.name, value), Tone::Plain)]);
        }
        parts.extend(self.delta_text());
        parts.join(&Piece::new(", ", Tone::Label))
    }

    /// What the word is good for, by name alone: the stats it has over the
    /// standard building, its specials and what it adds as a modifier.
    pub(crate) fn stat_names(&self) -> Vec<String> {
        let rows = self.rows(&Boost::default());
        let mut names: Vec<String> =
            rows.iter().filter(|row| row.buffed()).map(|row| row.name.to_string()).collect();
        names.extend(self.specials.iter().map(|s| stat_name(&s.name)));
        names.extend(self.deltas.iter().map(|d| stat_name(&d.stat)));
        names
    }

    /// `summary` as plain text.
    pub(crate) fn effects(&self) -> String {
        self.summary().into_iter().map(|piece| piece.text).collect()
    }
}
