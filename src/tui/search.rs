//! The advanced search form: its fields, and how keys and clicks change them.
//!
//! The form's cursor runs over the fields first and then over the grid of
//! stat tick boxes, so a cursor of `SEARCH_ROWS + n` is on the `n`th stat.

use super::{App, SearchForm, Step};
use crate::filter::{Choice, Double, Edge, Resource, Search, Status, Tick, Tri, WordKind};
use crate::level::{Faction, Group, Mod, Tier};
use crate::store::search_sql;

/// The tabs of the form: what a word must be, what the level it makes must be, and in
/// rack mode what a split of the rack must be.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum Tab {
    #[default]
    Unit,
    Level,
    Rack,
}

/// One field of the form.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Field {
    /// The Rack tab's, like the five after it: what a split as a whole must be.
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
    Cursed,
    /// A semantic bonus on a used word.
    Bonus,
    /// Whether the level in play would let it start, and let it be played.
    MeetsStarting,
    MeetsLevel,
    MinLen,
    MaxLen,
    MinPoints,
    ValuableCount,
    ValuablePoints,
    MaxConsonants,
    MaxVowels,
    Start,
    End,
    SameEnds,
    Palindrome,
    Required,
    /// The same letter twice in a row.
    Adjacent,
    /// How many letters are repeated, and under it how many times each.
    Repeated,
    RepeatTimes,
    Unique,
    /// The Level tab's, like the three after it: the difficulties, in two rows of tick boxes.
    LevelTier,
    LevelTierMore,
    LevelFaction,
    LevelStarts,
    LevelCurse,
}

/// How many fields, the first ones, are the Rack tab's.
pub(super) const SPLIT_ROWS: usize = 6;

/// The fields in the order the form shows them: what a split is, what a word is and what
/// the save says of it, then how it is spelled: how much of what, and which letters where.
pub(super) const FIELDS: [Field; 35] = [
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
    Field::Cursed,
    Field::Bonus,
    Field::MeetsStarting,
    Field::MeetsLevel,
    Field::MinLen,
    Field::MaxLen,
    Field::MinPoints,
    Field::ValuableCount,
    Field::ValuablePoints,
    Field::MaxConsonants,
    Field::MaxVowels,
    Field::Start,
    Field::End,
    Field::SameEnds,
    Field::Palindrome,
    Field::Required,
    Field::Adjacent,
    Field::Repeated,
    Field::RepeatTimes,
    Field::Unique,
    Field::LevelTier,
    Field::LevelTierMore,
    Field::LevelFaction,
    Field::LevelStarts,
    Field::LevelCurse,
];

/// How many fields, the last ones, are the Level tab's.
pub(super) const LEVEL_ROWS: usize = 5;

/// A line of a tab.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Row {
    Blank,
    Heading(&'static str),
    /// The field of that number.
    Field(usize),
    /// The tick box of that modifier, as `Mod::all` numbers them.
    Mod(usize),
}

impl Row {
    /// Where the form's cursor is when it is on this line; `None` for a line it skips.
    pub(super) fn cursor(self) -> Option<usize> {
        match self {
            Row::Field(row) => Some(row),
            Row::Mod(n) => Some(SEARCH_ROWS + n),
            Row::Blank | Row::Heading(_) => None,
        }
    }
}

/// The Unit tab's fields, top to bottom, a gap between one sort and the next: a
/// word's own, and the two halves of its spelling.
pub(super) fn unit_rows() -> Vec<Row> {
    let mut rows = Vec::new();
    for (n, field) in FIELDS.iter().enumerate().take(SEARCH_ROWS - LEVEL_ROWS).skip(SPLIT_ROWS) {
        match field {
            Field::MinLen => rows.extend([Row::Blank, Row::Heading("Spelling")]),
            Field::Start => rows.push(Row::Blank),
            _ => {}
        }
        rows.push(Row::Field(n));
    }
    rows
}

/// The Level tab, top to bottom: what kind of level, then the modifiers a
/// group at a time, each letter a modifier rolls with its group.
pub(super) fn level_rows() -> Vec<Row> {
    let field = |field: Field| FIELDS.iter().position(|f| *f == field).map(Row::Field);
    let mut rows: Vec<Row> =
        [Field::LevelTier, Field::LevelTierMore, Field::LevelFaction].into_iter().filter_map(field).collect();
    let all = Mod::all();
    for group in Group::ALL {
        rows.extend([Row::Blank, Row::Heading(group.label())]);
        match group {
            Group::Starters => rows.extend(field(Field::LevelStarts)),
            Group::Rack => rows.extend(field(Field::LevelCurse)),
            _ => {}
        }
        rows.extend(
            (0..all.len()).filter(|&n| all.get(n).is_some_and(|id| id.group() == group)).map(Row::Mod),
        );
    }
    rows
}

pub(super) const SEARCH_ROWS: usize = FIELDS.len();

/// How many stats the form shows per line.
pub(super) const STAT_COLUMNS: usize = 4;

impl Field {
    fn label(self) -> &'static str {
        match self {
            Field::Perfect => "Every letter used",
            Field::MinWords => "Min words",
            Field::MaxWords => "Max words",
            Field::MinTowers => "Min towers",
            Field::MinHarvesters => "Min harvesters",
            Field::MinMods => "Min mods",
            Field::Kind => "Kind",
            Field::Harvests => "Harvests",
            Field::Status => "Status",
            Field::StatusMore | Field::LevelTierMore => "",
            Field::MinLen => "Min length",
            Field::MaxLen => "Max length",
            Field::MinPoints => "Min letter points",
            Field::ValuableCount => "Valuable letters",
            Field::ValuablePoints => "  each worth at least",
            Field::Adjacent => "Double letter (like LL)",
            Field::Repeated => "Repeated letters",
            Field::RepeatTimes => "  times each, at least",
            Field::Unique => "All unique letters",
            Field::Start => "Starts with",
            Field::End => "Ends with",
            Field::SameEnds => "Same first and last letter",
            Field::Palindrome => "Palindrome",
            Field::Required => "Includes letter",
            Field::MaxConsonants => "Max consonants",
            Field::MaxVowels => "Max vowels",
            Field::Cursed => "Cursed",
            Field::Bonus => "Bonus with a used word",
            Field::MeetsStarting => "Meets starting restrictions",
            Field::MeetsLevel => "Meets level restrictions",
            Field::LevelTier => "Difficulty",
            Field::LevelFaction => "Faction",
            Field::LevelStarts => "Your starting buildings must start with the letter",
            Field::LevelCurse => "X% of drawn tiles become",
        }
    }

    /// Bounds of a numeric field, lowest and highest; nothing for the others.
    fn range(self) -> (u32, u32) {
        match self {
            Field::MinWords | Field::MaxWords => (1, 8),
            Field::MinTowers | Field::MinHarvesters | Field::MinMods => (0, 8),
            Field::MinLen | Field::MaxLen => (3, 15),
            Field::MinPoints => (0, 60),
            Field::ValuableCount => (0, 5),
            Field::ValuablePoints => (2, 10),
            Field::Repeated => (0, 4),
            Field::RepeatTimes => (2, 4),
            Field::MaxConsonants | Field::MaxVowels => (0, 10),
            _ => (0, 0),
        }
    }

    /// The tick boxes of a field that is a row of them; none for the others.
    fn ticks(self) -> Vec<Tick> {
        match self {
            Field::Kind => WordKind::ALL.map(Tick::Kind).to_vec(),
            Field::Harvests => Resource::ALL.map(Tick::Harvests).to_vec(),
            Field::Status => [Status::Known, Status::Unlocked, Status::Favorite].map(Tick::Status).to_vec(),
            Field::StatusMore => [Status::Mastered, Status::Partial].map(Tick::Status).to_vec(),
            Field::LevelTier => Tier::ALL.into_iter().take(4).map(Tick::Tier).collect(),
            Field::LevelTierMore => Tier::ALL.into_iter().skip(4).map(Tick::Tier).collect(),
            Field::LevelFaction => Faction::ALL.map(Tick::Faction).to_vec(),
            _ => Vec::new(),
        }
    }
}

/// What a field holds. Keys and clicks work on this, whichever field it is of.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Value {
    /// A minimum or a count: "any" is the lowest it can be.
    Least(u32),
    /// A maximum: `None` is "any".
    Most(Option<u32>),
    /// A lowercase letter, or any.
    Letter(Option<u8>),
    /// Any, or yes.
    Flag(bool),
    Edge(Edge),
    Tri(Tri),
    /// A row of tick boxes holds a value for each: see `Field::ticks`.
    Ticks,
}

/// The choice whose label starts with a typed letter.
fn by_initial<T: Choice>(c: char) -> Option<T> {
    T::ALL.iter().copied().find(|choice| choice.label().to_lowercase().starts_with(c))
}

/// A setting's choices as radio buttons: their labels, and which is on.
fn radio_of<T: Choice>(on: T) -> (Vec<&'static str>, usize) {
    (T::ALL.iter().map(|choice| choice.label()).collect(), on.index())
}

impl Value {
    /// The next value, or the previous one; a number stays within `lo..=hi`.
    fn stepped(self, up: bool, (lo, hi): (u32, u32)) -> Value {
        // Values loop: past the highest comes the lowest again, and back.
        let step = |v: u32| match up {
            true if v >= hi => lo,
            true => v + 1,
            false if v <= lo => hi,
            false => v - 1,
        };
        match self {
            Value::Least(v) => Value::Least(step(v.max(lo))),
            // "Any" sits between the highest value and the lowest.
            Value::Most(None) => Value::Most(Some(if up { lo } else { hi })),
            Value::Most(Some(n)) if (up && n >= hi) || (!up && n <= lo) => Value::Most(None),
            Value::Most(Some(n)) => Value::Most(Some(step(n))),
            Value::Letter(letter) => {
                // none, A, B, ... Z, none
                let n = letter.map_or(0, |c| c - b'a' + 1);
                let n = (n + if up { 1 } else { 26 }) % 27;
                Value::Letter((n > 0).then(|| b'a' + n - 1))
            }
            Value::Flag(on) => Value::Flag(!on),
            Value::Edge(edge) => Value::Edge(edge.step(up)),
            Value::Tri(tri) => Value::Tri(tri.step(up)),
            Value::Ticks => self,
        }
    }

    /// The value a typed letter gives: the choice it is the first letter of.
    /// `None` if it means nothing here, as in a number, whose digits build up.
    fn typed(self, c: char) -> Option<Value> {
        Some(match self {
            Value::Flag(_) => Value::Flag(match c {
                'a' | 'n' => false,
                'y' => true,
                _ => return None,
            }),
            Value::Edge(_) => Value::Edge(by_initial(c)?),
            Value::Tri(_) => Value::Tri(by_initial(c)?),
            // Every letter is a value here, so Backspace is "any".
            Value::Letter(_) => Value::Letter(Some(u8::try_from(c).ok().filter(u8::is_ascii_lowercase)?)),
            Value::Least(_) | Value::Most(_) | Value::Ticks => return None,
        })
    }

    /// The value a click on the `n`th of its radio buttons gives.
    fn picked(self, n: usize) -> Option<Value> {
        Some(match self {
            Value::Flag(_) => Value::Flag(n == 1),
            Value::Edge(_) => Value::Edge(*Edge::ALL.get(n)?),
            Value::Tri(_) => Value::Tri(*Tri::ALL.get(n)?),
            // Its tick box: a click on it is any letter again.
            Value::Letter(_) => Value::Letter(None),
            _ => return None,
        })
    }

    /// Its radio buttons, if that is how it is shown: their labels, and which is on.
    fn radio(self) -> Option<(Vec<&'static str>, usize)> {
        Some(match self {
            Value::Flag(on) => (vec!["Any", "Yes"], usize::from(on)),
            Value::Edge(edge) => radio_of(edge),
            Value::Tri(tri) => radio_of(tri),
            _ => return None,
        })
    }

    /// As the form writes it between its arrows; `lo` is the lowest a number can be.
    fn text(self, lo: u32) -> String {
        match self {
            Value::Least(v) => v.max(lo).to_string(),
            Value::Most(Some(n)) => n.to_string(),
            Value::Letter(Some(letter)) => char::from(letter.to_ascii_uppercase()).to_string(),
            Value::Most(None) | Value::Letter(None) => "Any".to_string(),
            _ => String::new(),
        }
    }

    /// Whether a value written between arrows is off its default.
    fn changed(self, lo: u32) -> bool {
        match self {
            Value::Least(v) => v > lo,
            Value::Most(set) => set.is_some(),
            Value::Letter(set) => set.is_some(),
            _ => false,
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
pub(super) struct Pick {
    pub(super) label: &'static str,
    pub(super) mark: Mark,
}

/// How a pick is set.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Mark {
    /// One of a group, of which exactly one is on, and one is the view's default.
    Radio { on: bool, default: bool },
    /// A tick box: must be, must not be, or blank for either.
    Tick(Tri),
}

impl SearchForm {
    /// The number the digits typed into a row make with one more: they build
    /// up, and one that would overshoot starts afresh.
    fn type_digit(&mut self, digit: char, (lo, hi): (u32, u32)) -> u32 {
        let mut text = format!("{}{digit}", self.digits);
        if text.parse::<u32>().map_or(true, |n| n > hi) {
            text = digit.to_string();
        }
        let n = text.parse::<u32>().unwrap_or(lo).clamp(lo, hi);
        self.digits = text;
        n
    }
}

impl App {
    /// The form's tabs, in order: the Rack tab is there for a search over splits.
    pub(super) fn search_tabs(&self) -> Vec<Tab> {
        let rack = self.over_splits(self.scope);
        [Tab::Unit, Tab::Level].into_iter().chain(rack.then_some(Tab::Rack)).collect()
    }

    /// What a field holds now.
    fn value(&self, field: Field) -> Value {
        Value::of(self.scoped(), field)
    }
}

impl Value {
    /// What a field holds in a search.
    fn of(s: &Search, field: Field) -> Value {
        let split = &s.split;
        let r = &s.rules;
        match field {
            Field::Perfect => Value::Flag(split.perfect),
            Field::MinWords => Value::Least(split.min_words),
            Field::MaxWords => Value::Most(split.max_words),
            Field::MinTowers => Value::Least(split.min_towers),
            Field::MinHarvesters => Value::Least(split.min_harvesters),
            Field::MinMods => Value::Least(split.min_mods),
            Field::MinLen => Value::Least(u32::try_from(r.min_len).unwrap_or(u32::MAX)),
            Field::MaxLen => Value::Most(s.max_len),
            Field::MinPoints => Value::Least(r.min_points),
            Field::ValuableCount => Value::Least(r.valuable_count),
            Field::ValuablePoints => Value::Least(r.valuable_points),
            Field::Adjacent => Value::Tri(s.adjacent),
            Field::Repeated => Value::Least(s.repeated),
            Field::RepeatTimes => Value::Least(s.repeat_times),
            // The level rule that forbids a repeat asks the same.
            Field::Unique => Value::Flag(r.double == Double::Forbid),
            Field::Start => Value::Edge(r.start),
            Field::End => Value::Edge(r.end),
            Field::SameEnds => Value::Flag(s.same_ends),
            Field::Palindrome => Value::Tri(s.palindrome),
            Field::Required => Value::Letter(r.required),
            Field::MaxConsonants => Value::Most(s.max_consonants),
            Field::MaxVowels => Value::Most(s.max_vowels),
            Field::Cursed => Value::Tri(s.cursed),
            Field::Bonus => Value::Flag(s.bonus),
            Field::MeetsStarting => Value::Tri(s.meets.starting),
            Field::MeetsLevel => Value::Tri(s.meets.level),
            Field::LevelStarts => Value::Letter(s.level.starts),
            Field::LevelCurse => Value::Letter(s.level.curse),
            Field::Kind
            | Field::Harvests
            | Field::Status
            | Field::StatusMore
            | Field::LevelTier
            | Field::LevelTierMore
            | Field::LevelFaction => Value::Ticks,
        }
    }
}

impl App {
    /// Gives a field a value of the kind it holds.
    fn set_value(&mut self, field: Field, value: Value) {
        let s = self.scoped_mut();
        let split = &mut s.split;
        let r = &mut s.rules;
        match (field, value) {
            (Field::Perfect, Value::Flag(on)) => split.perfect = on,
            (Field::MinWords, Value::Least(n)) => split.min_words = n,
            (Field::MaxWords, Value::Most(n)) => split.max_words = n,
            (Field::MinTowers, Value::Least(n)) => split.min_towers = n,
            (Field::MinHarvesters, Value::Least(n)) => split.min_harvesters = n,
            (Field::MinMods, Value::Least(n)) => split.min_mods = n,
            (Field::MinLen, Value::Least(n)) => r.min_len = usize::try_from(n).unwrap_or(usize::MAX),
            (Field::MaxLen, Value::Most(n)) => s.max_len = n,
            (Field::MinPoints, Value::Least(n)) => r.min_points = n,
            (Field::ValuableCount, Value::Least(n)) => r.valuable_count = n,
            (Field::ValuablePoints, Value::Least(n)) => r.valuable_points = n,
            (Field::Adjacent, Value::Tri(tri)) => s.adjacent = tri,
            (Field::Repeated, Value::Least(n)) => s.repeated = n,
            // Left at the fewest, it is as it began.
            (Field::RepeatTimes, Value::Least(n)) => s.repeat_times = if n > 2 { n } else { 0 },
            (Field::Unique, Value::Flag(on)) => r.double = if on { Double::Forbid } else { Double::Any },
            (Field::Start, Value::Edge(edge)) => r.start = edge,
            (Field::End, Value::Edge(edge)) => r.end = edge,
            (Field::SameEnds, Value::Flag(on)) => s.same_ends = on,
            (Field::Palindrome, Value::Tri(tri)) => s.palindrome = tri,
            (Field::Required, Value::Letter(letter)) => r.required = letter,
            (Field::MaxConsonants, Value::Most(n)) => s.max_consonants = n,
            (Field::MaxVowels, Value::Most(n)) => s.max_vowels = n,
            (Field::Cursed, Value::Tri(tri)) => s.cursed = tri,
            (Field::Bonus, Value::Flag(on)) => s.bonus = on,
            (Field::MeetsStarting, Value::Tri(tri)) => s.meets.starting = tri,
            (Field::MeetsLevel, Value::Tri(tri)) => s.meets.level = tri,
            (Field::LevelStarts, Value::Letter(letter)) => s.level.starts = letter,
            (Field::LevelCurse, Value::Letter(letter)) => s.level.curse = letter,
            // A value of another kind than the field holds: nothing to give it.
            _ => {}
        }
    }

    /// Steps a tick box to its next state.
    fn cycle(&mut self, tick: Tick) {
        let next = self.scoped().asks(tick).step(true);
        self.scoped_mut().ask(tick, next);
    }

    /// Steps the field on `row` to its next or previous value.
    pub(super) fn adjust_search(&mut self, row: usize, step: Step) {
        let Some(&field) = FIELDS.get(row) else { return };
        // Tick boxes have nothing to step through.
        self.set_value(field, self.value(field).stepped(step.forward(), field.range()));
        self.form.cursor = row;
        self.search_changed();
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
        let (lo, _) = field.range();
        let value = match self.value(field) {
            Value::Ticks => {
                let ticks = field.ticks();
                if c == 'a' {
                    ticks.into_iter().for_each(|tick| self.scoped_mut().ask(tick, Tri::Any));
                } else if let Some(&tick) =
                    ticks.iter().find(|tick| tick.label().to_lowercase().starts_with(c))
                {
                    self.cycle(tick);
                } else {
                    return;
                }
                Value::Ticks
            }
            number @ (Value::Least(_) | Value::Most(_)) => {
                let typed = match c {
                    'a' => {
                        self.form.digits.clear();
                        None
                    }
                    '0'..='9' => Some(self.form.type_digit(c, field.range())),
                    _ => return,
                };
                // "Any" is no maximum, or the lowest minimum.
                if matches!(number, Value::Most(_)) {
                    Value::Most(typed)
                } else {
                    Value::Least(typed.unwrap_or(lo))
                }
            }
            choice => {
                let Some(typed) = choice.typed(c) else { return };
                typed
            }
        };
        self.set_value(field, value);
        self.search_changed();
    }

    /// The advanced search as one SQL condition.
    pub(super) fn search_text(&self) -> String {
        search_sql(self.scoped())
    }

    /// The tick boxes and radio buttons of a field, if it has them.
    pub(super) fn search_choices(&self, field: Field) -> Vec<Pick> {
        let ticks = field.ticks().into_iter();
        let mut picks: Vec<Pick> = ticks
            .map(|tick| Pick { label: tick.label(), mark: Mark::Tick(self.scoped().asks(tick)) })
            .collect();
        if let Some((labels, on)) = self.value(field).radio() {
            // Where this view's search begins.
            let begins = Value::of(&self.default_search(self.scope), field).radio().map(|(_, on)| on);
            let radio =
                |(n, label)| Pick { label, mark: Mark::Radio { on: n == on, default: Some(n) == begins } };
            picks.extend(labels.into_iter().enumerate().map(radio));
        }
        picks
    }

    /// A click on one of a row's tick boxes or radio buttons.
    pub(super) fn pick(&mut self, row: usize, choice: usize) {
        let Some(&field) = FIELDS.get(row) else { return };
        match self.value(field) {
            Value::Ticks => {
                let Some(&tick) = field.ticks().get(choice) else { return };
                self.cycle(tick);
            }
            value => {
                let Some(picked) = value.picked(choice) else { return };
                self.set_value(field, picked);
            }
        }
        self.form.cursor = row;
        self.search_changed();
    }

    /// The fields of the tab showing: the first, and one past the last.
    pub(super) fn search_rows(&self) -> (usize, usize) {
        match self.form.tab {
            Tab::Unit => (SPLIT_ROWS, SEARCH_ROWS - LEVEL_ROWS),
            Tab::Level => (SEARCH_ROWS - LEVEL_ROWS, SEARCH_ROWS),
            Tab::Rack => (0, SPLIT_ROWS),
        }
    }

    /// The grid of tick boxes under them: how many there are, and how many to a line.
    pub(super) fn search_grid(&self) -> (usize, usize) {
        match self.form.tab {
            Tab::Unit => (self.store.search_stats.len(), STAT_COLUMNS),
            Tab::Level => (Mod::all().len(), 1),
            Tab::Rack => (0, 1),
        }
    }

    /// Keeps the cursor on the tab showing, and that a tab there is.
    pub(super) fn keep_search_cursor(&mut self) {
        if !self.search_tabs().contains(&self.form.tab) {
            self.form.tab = Tab::Unit;
        }
        let ((first, end), (cells, _)) = (self.search_rows(), self.search_grid());
        let at = self.form.cursor;
        if !(first..end).contains(&at) && !(SEARCH_ROWS..SEARCH_ROWS + cells).contains(&at) {
            self.form.cursor = first;
        }
    }

    /// Steps the tick box of a level modifier: must have, must not, either.
    fn toggle_level_mod(&mut self, index: usize) {
        let Some(&id) = Mod::all().get(index) else { return };
        let mods = &mut self.scoped_mut().level.mods;
        match mods.get(&id).copied() {
            None => mods.insert(id, true),
            Some(true) => mods.insert(id, false),
            Some(false) => mods.remove(&id),
        };
        self.form.cursor = SEARCH_ROWS + index;
        self.search_changed();
    }

    /// A tick box of the grid under the fields: a stat's, or a level modifier's.
    pub(super) fn toggle_stat(&mut self, index: usize) {
        if self.form.tab == Tab::Level {
            return self.toggle_level_mod(index);
        }
        let Some(name) = self.store.search_stats.get(index) else { return };
        let name = name.clone();
        let stats = &mut self.scoped_mut().stats;
        match stats.iter().position(|stat| *stat == name) {
            Some(at) => {
                stats.remove(at);
            }
            None => stats.push(name),
        }
        self.form.cursor = SEARCH_ROWS + index;
        self.search_changed();
    }

    /// What a field's row shows: its label, its value, and whether it is off its default.
    pub(super) fn search_field(&self, field: Field) -> FieldView {
        let (value, (lo, _)) = (self.value(field), field.range());
        FieldView { label: field.label(), value: value.text(lo), changed: value.changed(lo) }
    }
}
