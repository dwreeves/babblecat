//! The advanced search form: its fields, and how keys and clicks change them.
//!
//! The form's cursor runs over the fields first and then over the grid of
//! stat tick boxes, so a cursor of `SEARCH_ROWS + n` is on the `n`th stat.

use super::App;
use crate::filter::{Double, Edge, Resource, Rules, Status, WordKind, next_state};
use crate::store::search_sql;

/// One field of the form.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Field {
    /// Rack mode only, like the five after it: what a split as a whole must be.
    Perfect,
    MinWords,
    MaxWords,
    MinTowers,
    MinHarvesters,
    MinMods,
    Kind,
    Harvests,
    /// What the save says: the first row of tick boxes.
    Status,
    /// The second row of the same.
    StatusMore,
    MinLen,
    MaxLen,
    MinPoints,
    ValuableCount,
    ValuablePoints,
    Double,
    Repeated,
    Start,
    End,
    SameEnds,
    Palindrome,
    Required,
    MaxConsonants,
    MaxVowels,
    Cursed,
}

/// How many fields, the first ones, are about a split and shown only in rack mode.
pub(super) const SPLIT_ROWS: usize = 6;

/// The fields in the order the form shows them: what a split is, what a word is, what the
/// save says of it, how it is spelled, and last whether it is cursed.
pub(super) const FIELDS: [Field; 25] = [
    Field::Perfect,
    Field::MinWords,
    Field::MaxWords,
    Field::MinTowers,
    Field::MinHarvesters,
    Field::MinMods,
    Field::Kind,
    Field::Harvests,
    Field::Status,
    Field::StatusMore,
    Field::MinLen,
    Field::MaxLen,
    Field::MinPoints,
    Field::ValuableCount,
    Field::ValuablePoints,
    Field::Double,
    Field::Repeated,
    Field::Start,
    Field::End,
    Field::SameEnds,
    Field::Palindrome,
    Field::Required,
    Field::MaxConsonants,
    Field::MaxVowels,
    Field::Cursed,
];

/// The statuses on each of the two status rows.
const STATUS_ROWS: [&[Status]; 2] =
    [&[Status::Known, Status::Unlocked, Status::Favorite], &[Status::Mastered, Status::Partial]];

impl Field {
    /// The statuses a status row holds; none for the other fields.
    fn statuses(self) -> &'static [Status] {
        match self {
            Field::Status => STATUS_ROWS[0],
            Field::StatusMore => STATUS_ROWS[1],
            _ => &[],
        }
    }
}

pub(super) const SEARCH_ROWS: usize = FIELDS.len();

/// How many stats the form shows per line.
pub(super) const STAT_COLUMNS: usize = 4;

/// The values of an any / yes / no field, in the order they cycle.
const TRISTATE: [Option<bool>; 3] = [None, Some(true), Some(false)];

const EDGES: [Edge; 3] = [Edge::Any, Edge::Vowel, Edge::Consonant];
const DOUBLES: [Double; 3] = [Double::Any, Double::Require, Double::Forbid];

impl Field {
    /// Bounds of a numeric field; `None` for the others.
    fn range(self) -> Option<(u32, u32)> {
        match self {
            Field::MinWords | Field::MaxWords => Some((1, 8)),
            Field::MinTowers | Field::MinHarvesters | Field::MinMods => Some((0, 8)),
            Field::MinLen | Field::MaxLen => Some((3, 15)),
            Field::MinPoints => Some((0, 60)),
            Field::ValuableCount => Some((0, 5)),
            Field::ValuablePoints => Some((2, 10)),
            Field::Repeated => Some((0, 4)),
            Field::MaxConsonants | Field::MaxVowels => Some((0, 10)),
            _ => None,
        }
    }
}

/// What a field's row shows.
pub(super) struct FieldView {
    pub(super) label: &'static str,
    pub(super) value: String,
    /// The field is off its default.
    pub(super) changed: bool,
}

/// A tick box or radio button on a field's row.
pub(super) struct Choice {
    pub(super) label: &'static str,
    pub(super) mark: Mark,
}

/// How a choice is set.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Mark {
    /// One of a group, of which exactly one is on.
    Radio(bool),
    /// A tick box: must be (true), must not be (false), or blank for either.
    Tick(Option<bool>),
}

fn tristate_index(value: Option<bool>) -> usize {
    TRISTATE.iter().position(|v| *v == value).unwrap_or(0)
}

fn tristate_step(value: Option<bool>, forward: bool) -> Option<bool> {
    let next = (tristate_index(value) + if forward { 1 } else { 2 }) % TRISTATE.len();
    nth(&TRISTATE, next)
}

/// The choice at `index`; the last one if `index` is past the end.
fn nth<T: Copy + Default>(choices: &[T], index: usize) -> T {
    choices.get(index).or(choices.last()).copied().unwrap_or_default()
}

fn tristate_label(value: Option<bool>) -> &'static str {
    match value {
        None => "any",
        Some(true) => "yes",
        Some(false) => "no",
    }
}

impl App {
    /// The first row of the form shown: the split's fields are left out of word mode.
    pub(super) fn first_search_row(&self) -> usize {
        if self.split.on { 0 } else { SPLIT_ROWS }
    }

    /// Steps the field on `row` to its next or previous value.
    pub(super) fn adjust_search(&mut self, row: usize, up: bool) {
        let Some(&field) = FIELDS.get(row) else { return };
        let (lo, hi) = field.range().unwrap_or_default();
        // Values loop: past the highest comes the lowest again, and back.
        let step = |v: u32| match up {
            true if v >= hi => lo,
            true => v + 1,
            false if v <= lo => hi,
            false => v - 1,
        };
        // A maximum: "any" sits between the highest value and the lowest.
        let cap = |v: Option<u32>| match (v, up) {
            (None, true) => Some(lo),
            (None, false) => Some(hi),
            (Some(n), true) if n >= hi => None,
            (Some(n), false) if n <= lo => None,
            (Some(n), _) => Some(step(n)),
        };
        let split = &mut self.split.search;
        let s = &mut self.search;
        let r = &mut s.rules;
        match field {
            Field::Perfect => split.perfect = !split.perfect,
            Field::MinWords => split.min_words = step(split.min_words.max(lo)),
            Field::MaxWords => split.max_words = cap(split.max_words),
            Field::MinTowers => split.min_towers = step(split.min_towers),
            Field::MinHarvesters => split.min_harvesters = step(split.min_harvesters),
            Field::MinMods => split.min_mods = step(split.min_mods),
            Field::MinLen => r.min_len = step(u32::try_from(r.min_len).unwrap_or(hi)) as usize,
            Field::MaxLen => s.max_len = cap(s.max_len),
            Field::MinPoints => r.min_points = step(r.min_points),
            Field::ValuableCount => r.valuable_count = step(r.valuable_count),
            Field::ValuablePoints => r.valuable_points = step(r.valuable_points),
            Field::Double => r.double = r.double.step(up),
            Field::Repeated => s.repeated = step(s.repeated),
            Field::Start => r.start = r.start.step(up),
            Field::End => r.end = r.end.step(up),
            Field::SameEnds => s.same_ends = !s.same_ends,
            Field::Required => {
                // none, A, B, ... Z, none
                let n = r.required.map_or(0, |c| c - b'a' + 1);
                let n = (n + if up { 1 } else { 26 }) % 27;
                r.required = (n > 0).then(|| b'a' + n - 1);
            }
            Field::MaxConsonants => s.max_consonants = cap(s.max_consonants),
            Field::MaxVowels => s.max_vowels = cap(s.max_vowels),
            // Tick boxes: nothing to step through.
            Field::Kind | Field::Harvests | Field::Status | Field::StatusMore => {}
            Field::Cursed => s.cursed = tristate_step(s.cursed, up),
            Field::Palindrome => s.palindrome = tristate_step(s.palindrome, up),
        }
        self.form.cursor = row;
        self.refresh();
    }

    /// Sets the field under the cursor from a typed key: digits for a number,
    /// `a` for any, the first letter of a choice.
    pub(super) fn type_search(&mut self, c: char) {
        let row = self.form.cursor;
        if self.form.typed_row != row {
            self.form.typed_row = row;
            self.form.digits.clear();
        }
        let c = c.to_ascii_lowercase();
        let Some(&field) = FIELDS.get(row) else { return };
        let split = &mut self.split.search;
        let s = &mut self.search;
        let r = &mut s.rules;
        if let Some((lo, hi)) = field.range() {
            let value = if c == 'a' {
                self.form.digits.clear();
                None
            } else if c.is_ascii_digit() {
                // Digits build up a number; one that would overshoot starts afresh.
                let mut text = format!("{}{c}", self.form.digits);
                if text.parse::<u32>().map_or(true, |n| n > hi) {
                    text = c.to_string();
                }
                let n = text.parse::<u32>().unwrap_or(lo).clamp(lo, hi);
                self.form.digits = text;
                Some(n)
            } else {
                return;
            };
            // "Any" is no maximum, or the lowest minimum.
            match field {
                Field::MinWords => split.min_words = value.unwrap_or(lo),
                Field::MaxWords => split.max_words = value,
                Field::MinTowers => split.min_towers = value.unwrap_or(lo),
                Field::MinHarvesters => split.min_harvesters = value.unwrap_or(lo),
                Field::MinMods => split.min_mods = value.unwrap_or(lo),
                Field::MinLen => r.min_len = value.unwrap_or(lo) as usize,
                Field::MaxLen => s.max_len = value,
                Field::MinPoints => r.min_points = value.unwrap_or(lo),
                Field::ValuableCount => r.valuable_count = value.unwrap_or(lo),
                Field::ValuablePoints => r.valuable_points = value.unwrap_or(lo),
                Field::Repeated => s.repeated = value.unwrap_or(lo),
                Field::MaxConsonants => s.max_consonants = value,
                _ => s.max_vowels = value,
            }
        } else {
            match (field, c) {
                (Field::Double, 'a') => r.double = Double::Any,
                (Field::Double, 'r') => r.double = Double::Require,
                (Field::Double, 'f') => r.double = Double::Forbid,
                (Field::Start, 'a') => r.start = Edge::Any,
                (Field::Start, 'v') => r.start = Edge::Vowel,
                (Field::Start, 'c') => r.start = Edge::Consonant,
                (Field::End, 'a') => r.end = Edge::Any,
                (Field::End, 'v') => r.end = Edge::Vowel,
                (Field::End, 'c') => r.end = Edge::Consonant,
                (Field::Perfect, 'a' | 'n') => split.perfect = false,
                (Field::Perfect, 'y') => split.perfect = true,
                (Field::SameEnds, 'a' | 'n') => s.same_ends = false,
                (Field::SameEnds, 'y') => s.same_ends = true,
                (Field::Kind, 'a') => {
                    s.kinds.clear();
                    s.kinds_not.clear();
                }
                (Field::Kind, 't' | 'h' | 'm') => {
                    let kind = match c {
                        't' => WordKind::Tower,
                        'h' => WordKind::Harvester,
                        _ => WordKind::Mod,
                    };
                    s.set_kind(kind, next_state(s.kind_state(kind)));
                }
                (Field::Harvests, 'a') => {
                    s.harvests.clear();
                    s.harvests_not.clear();
                }
                (Field::Harvests, 'w' | 'o' | 'c') => {
                    let resource = match c {
                        'w' => Resource::Wood,
                        'o' => Resource::Ore,
                        _ => Resource::Crystal,
                    };
                    s.set_harvest(resource, next_state(s.harvest_state(resource)));
                }
                (Field::Status | Field::StatusMore, 'a') => {
                    for status in field.statuses() {
                        s.set_status(*status, None);
                    }
                }
                // Known, Unlocked, Favorite; Mastered, Partially mastered.
                (Field::Status, 'k' | 'u' | 'f') | (Field::StatusMore, 'm' | 'p') => {
                    let status = match c {
                        'k' => Status::Known,
                        'u' => Status::Unlocked,
                        'f' => Status::Favorite,
                        'm' => Status::Mastered,
                        _ => Status::Partial,
                    };
                    s.set_status(status, next_state(s.status.get(&status).copied()));
                }
                (Field::Palindrome, 'a') => s.palindrome = None,
                (Field::Palindrome, 'y') => s.palindrome = Some(true),
                (Field::Palindrome, 'n') => s.palindrome = Some(false),
                (Field::Cursed, 'a') => s.cursed = None,
                (Field::Cursed, 'y') => s.cursed = Some(true),
                (Field::Cursed, 'n') => s.cursed = Some(false),
                // Every letter is a value here, so Backspace is "any".
                (Field::Required, 'a'..='z') => r.required = u8::try_from(c).ok(),
                _ => return,
            }
        }
        self.refresh();
    }

    /// The advanced search as one SQL condition.
    pub(super) fn search_text(&self) -> String {
        search_sql(&self.search)
    }

    /// The tick boxes and radio buttons of a field, if it has them.
    pub(super) fn search_choices(&self, field: Field) -> Vec<Choice> {
        let s = &self.search;
        let r = &s.rules;
        let radio = |labels: &[&'static str], on: usize| -> Vec<Choice> {
            let choice = |(i, &label)| Choice { label, mark: Mark::Radio(i == on) };
            labels.iter().enumerate().map(choice).collect()
        };
        let tick = |label, state| Choice { label, mark: Mark::Tick(state) };
        let edge = |e: Edge| radio(&["any", "vowel", "consonant"], e as usize);
        match field {
            Field::Double => radio(&["any", "required", "forbidden"], r.double as usize),
            Field::Start => edge(r.start),
            Field::End => edge(r.end),
            Field::SameEnds => radio(&["any", "yes"], usize::from(s.same_ends)),
            Field::Perfect => radio(&["any", "yes"], usize::from(self.split.search.perfect)),
            Field::Kind => WordKind::ALL.into_iter().map(|k| tick(k.name(), s.kind_state(k))).collect(),
            Field::Status | Field::StatusMore => {
                field.statuses().iter().map(|st| tick(st.name(), s.status.get(st).copied())).collect()
            }
            Field::Harvests => {
                Resource::ALL.into_iter().map(|r| tick(r.name(), s.harvest_state(r))).collect()
            }
            Field::Palindrome => radio(&["any", "yes", "no"], tristate_index(s.palindrome)),
            Field::Cursed => radio(&["any", "yes", "no"], tristate_index(s.cursed)),
            _ => Vec::new(),
        }
    }

    /// A click on one of a row's tick boxes or radio buttons.
    pub(super) fn pick(&mut self, row: usize, choice: usize) {
        let s = &mut self.search;
        let r = &mut s.rules;
        let Some(&field) = FIELDS.get(row) else { return };
        match field {
            Field::Double => r.double = nth(&DOUBLES, choice),
            Field::Start => r.start = nth(&EDGES, choice),
            Field::End => r.end = nth(&EDGES, choice),
            Field::SameEnds => s.same_ends = choice == 1,
            Field::Perfect => self.split.search.perfect = choice == 1,
            Field::Kind => {
                let Some(&kind) = WordKind::ALL.get(choice) else { return };
                s.set_kind(kind, next_state(s.kind_state(kind)));
            }
            Field::Harvests => {
                let Some(&resource) = Resource::ALL.get(choice) else { return };
                s.set_harvest(resource, next_state(s.harvest_state(resource)));
            }
            Field::Cursed => s.cursed = nth(&TRISTATE, choice),
            Field::Status | Field::StatusMore => {
                let Some(&status) = field.statuses().get(choice) else { return };
                s.set_status(status, next_state(s.status.get(&status).copied()));
            }
            Field::Palindrome => s.palindrome = nth(&TRISTATE, choice),
            _ => return,
        }
        self.form.cursor = row;
        self.refresh();
    }

    pub(super) fn toggle_stat(&mut self, index: usize) {
        let Some(name) = self.store.search_stats.get(index) else { return };
        let name = name.clone();
        match self.search.stats.iter().position(|stat| *stat == name) {
            Some(at) => {
                self.search.stats.remove(at);
            }
            None => self.search.stats.push(name),
        }
        self.form.cursor = SEARCH_ROWS + index;
        self.refresh();
    }

    /// What a field's row shows: its label, its value, and whether it is off its default.
    pub(super) fn search_field(&self, field: Field) -> FieldView {
        let s = &self.search;
        let (r, d) = (&s.rules, Rules::default());
        let cap = |v: Option<u32>| v.map_or("any".to_string(), |n| n.to_string());
        let split = &self.split.search;
        let least = |n: u32| (n.to_string(), n != 0);
        let (label, value, changed) = match field {
            Field::Perfect => {
                ("Every letter used", if split.perfect { "yes" } else { "any" }.into(), split.perfect)
            }
            Field::MinWords => ("Min words", split.min_words.max(1).to_string(), split.min_words > 1),
            Field::MaxWords => ("Max words", cap(split.max_words), split.max_words.is_some()),
            Field::MinTowers => ("Min towers", least(split.min_towers).0, least(split.min_towers).1),
            Field::MinHarvesters => {
                ("Min harvesters", least(split.min_harvesters).0, least(split.min_harvesters).1)
            }
            Field::MinMods => ("Min mods", least(split.min_mods).0, least(split.min_mods).1),
            Field::MinLen => ("Min length", r.min_len.to_string(), r.min_len != d.min_len),
            Field::MaxLen => ("Max length", cap(s.max_len), s.max_len.is_some()),
            Field::MinPoints => ("Min letter points", r.min_points.to_string(), r.min_points != 0),
            Field::ValuableCount => ("Valuable letters", r.valuable_count.to_string(), r.valuable_count != 0),
            Field::ValuablePoints => (
                "  each worth at least",
                r.valuable_points.to_string(),
                r.valuable_points != d.valuable_points,
            ),
            Field::Double => ("Double letter", r.double.label().into(), r.double != d.double),
            Field::Repeated => ("Repeated letters", s.repeated.to_string(), s.repeated != 0),
            Field::Start => ("Starts with", r.start.label().into(), r.start != d.start),
            Field::End => ("Ends with", r.end.label().into(), r.end != d.end),
            Field::SameEnds => {
                ("Same first and last letter", if s.same_ends { "yes" } else { "any" }.into(), s.same_ends)
            }
            Field::Required => (
                "Includes letter",
                r.required.map_or("any".into(), |c| (c as char).to_ascii_uppercase().to_string()),
                r.required.is_some(),
            ),
            Field::MaxConsonants => ("Max consonants", cap(s.max_consonants), s.max_consonants.is_some()),
            Field::MaxVowels => ("Max vowels", cap(s.max_vowels), s.max_vowels.is_some()),
            Field::Kind => ("Kind", String::new(), false),
            Field::Harvests => ("Harvests", String::new(), false),
            Field::Cursed => ("Cursed", tristate_label(s.cursed).into(), s.cursed.is_some()),
            Field::Status => ("Status", String::new(), false),
            Field::StatusMore => ("", String::new(), false),
            Field::Palindrome => ("Palindrome", tristate_label(s.palindrome).into(), s.palindrome.is_some()),
        };
        FieldView { label, value, changed }
    }
}
