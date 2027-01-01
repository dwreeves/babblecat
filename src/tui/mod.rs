//! The interactive browser.
//!
//! The word list always shows what the filters select. Everything else is a
//! button that opens a modal; each button also has a keyboard shortcut.
//! Every clickable region is recorded in `hits` while drawing, so mouse
//! handling is one lookup.
//!
//! `App` holds the state; its methods are spread over the submodules by
//! concern: `input` (keys and mouse), `search` (the advanced search form),
//! `partners` (semantic bonuses), `draw` (the main screen) and `modals`.

mod draw;
mod field;
mod glyph;
mod help;
mod index;
mod input;
mod layout;
mod loadout;
mod modals;
mod partners;
mod quests;
mod search;
mod split;
mod strip;
mod table;
mod theme;
mod tiles;
mod word;

#[cfg(feature = "native")]
use crate::data::GamePaths;
use crate::data::{
    Boost, Communal, Db, Kind, LOADOUT_MAX, LetterCounts, MasteryStats, Talents, Unit, UnitId,
};
use crate::filter::{self, Filter, Meets, Order, Rules, Search, Sort, Status, Tri, Unique};
use crate::level::{Goal, Level, Mastery, Quests};
use crate::semantic::Semantic;
use crate::split::{Split, SplitSort};
use crate::store::Store;
use anyhow::Result;
use field::TextField;
use index::SemanticIndex;
use partners::{Built, Partners};
#[cfg(feature = "native")]
use ratatui::DefaultTerminal;
#[cfg(feature = "native")]
use ratatui::crossterm::event::{self, DisableMouseCapture, EnableMouseCapture, Event, KeyEventKind};
#[cfg(feature = "native")]
use ratatui::crossterm::execute;
use ratatui::layout::{Position, Rect};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
#[cfg(feature = "native")]
use std::time::Duration;

/// The text boxes of the main screen.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Focus {
    Letters,
    Missing,
    Glob,
    Condition,
}

/// The modals. At most one is open.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Popup {
    Level,
    Search,
    Options,
    View,
    Used,
    Loadout,
    /// One word (its details, bonuses and rack splits) or one rack split.
    Word,
    Help,
}

/// Everything a click or a key can do.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Action {
    /// Swallows a click (the body of a modal).
    Nothing,
    Close,
    Quit,
    /// Take back the last word built.
    Undo,
    Open(Popup),
    Focus(Focus),
    SelectRow(usize),
    /// Build the selected word: add it to the used list and spend its letters.
    Build,
    SetSort(Sort),
    SetSplitSort(SplitSort),
    /// Into rack mode, or back out of it.
    ToggleSplit,
    /// What the box under Details shows: the word's bonuses, or the splits that use it.
    Side(word::TableKind),
    /// The list from its other end: the order's worst first.
    ToggleReverse,
    SearchRow(usize),
    SearchAdjust(usize, Step),
    /// Put the search of that view back as it began.
    SearchReset(Scope),
    /// A tick box or radio button on an advanced search row.
    SearchPick(usize, usize),
    /// Copy the advanced search's SQL to the clipboard.
    CopySearch,
    StatToggle(usize),
    /// Options: the loadout as tiles (true), or as a table.
    LoadoutGrid(bool),
    /// Options: the same for the used words.
    UsedGrid(bool),
    /// Options: how the rack is drawn.
    Look(RackLook),
    /// Options: which buildings have their mastered stats.
    Mastery(MasteryStats),
    /// Options: whether the stats count the talents.
    TalentsStats(bool),
    /// A tile of the loadout's grid or the used words': the cursor goes to it and its word opens.
    Tile(usize),
    LevelLoad,
    LevelClear,
    /// The answer to the question a level asks: start it afresh, or keep the used words.
    LevelFresh,
    LevelKeep,
    /// Load the level without the buildings it won't let start.
    LevelProceed,
    /// The open modal's words as tiles if they were a table, or the other way round.
    SwapView,
    /// Open the loadout's modal on its talents.
    Talents,
    /// Turn the advanced search to that tab.
    SearchTab(search::Tab),
    /// Turn the loadout's modal to that tab.
    LoadoutTab(loadout::Tab),
    /// Pick that talent of that row, or none of it.
    Talent(usize, Option<u8>),
    /// Stats with the talents, or without.
    ToggleTalents,
    TalentsClear,
    /// The talents as the game has them.
    TalentsReset,
    /// Pick that communal talent, or drop it.
    Communal(usize),
    CommunalClear,
    CommunalReset,
    UsedRow(usize),
    /// Open the used words with the cursor on that one.
    UsedAt(usize),
    UsedRemove,
    UsedClear,
    /// Add the word typed in the used-words modal, whatever the filters say.
    UsedAdd,
    /// Build this word, whichever is selected.
    BuildWord(UnitId),
    /// Rack mode: only the splits with this word, or no longer.
    Lock(UnitId),
    /// Open the modal of a word, or turn the open one to it.
    Word(UnitId),
    /// Turn Help to that tab.
    HelpTab(help::Tab),
    /// The loadout's modal: put the building of that row in, or take it out.
    Pick(usize),
    /// Open the level modal on the level this word makes.
    LevelOf(UnitId),
    /// The same for a rack split: the row of that number in one of the tables of splits.
    Rack(word::Rows, usize),
    /// Back or forward through what the modal has shown.
    History(Step),
    /// Open one of a word's tables on its own, larger.
    Table(word::TableKind, UnitId),
    /// Turns the word's modal to another of the word's tabs.
    WordTab(word::Tab),
    /// Open the popup of that quest of the level in play.
    Quest(usize),
    /// Search for the words that count towards the quest whose popup is open.
    QuestSearch,
    /// Say that quest is done.
    QuestDone,
}

/// The things the scroll wheel can act on; it acts on whichever is under the pointer.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Pane {
    List,
    Detail,
    BonusBox,
    WordDetail,
    WordBonuses,
    WordSplits,
    Table,
    WordsModal,
    UsedDetail,
    /// A text box: the wheel turned sideways scrolls it, `step` characters at
    /// a time. `room` is how many it shows.
    Field {
        of: Typed,
        room: u16,
        step: isize,
    },
    LevelModal,
    SearchModal,
    HelpModal,
    /// A row of one line, cut off: the wheel turned sideways scrolls it.
    Strip(strip::StripId),
}

/// The text boxes there are, wherever they are.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Typed {
    Main(Focus),
    Level,
    Used,
    Loadout,
}

/// Whose search the advanced search's modal is editing: each view has its own.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Scope {
    /// The word list's.
    #[default]
    Main,
    /// The loadout's list of buildings to pick from.
    Loadout,
    /// The page of a word's modal that is showing.
    Page,
}

/// What a level asks before it loads.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ask {
    /// It won't let all of the loadout start: go on without those?
    Loadout,
    /// More is in use than the loadout: clear it?
    Used,
}

/// Which way a key or a click steps through what there is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    Back,
    Forward,
}

impl Step {
    fn forward(self) -> bool {
        self == Step::Forward
    }
}

/// How the rack is drawn: a tile to a letter, or a text box like the rest.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum RackLook {
    Wide,
    Skinny,
    Text,
}

impl RackLook {
    fn label(self) -> &'static str {
        match self {
            RackLook::Wide => "Wide tiles",
            RackLook::Skinny => "Skinny tiles",
            RackLook::Text => "Text box",
        }
    }

    /// The width of a tile, where there are tiles.
    fn tile(self) -> Option<u16> {
        match self {
            RackLook::Wide => Some(5),
            RackLook::Skinny => Some(3),
            RackLook::Text => None,
        }
    }
}

/// The rows of Options, top to bottom: what Enter or a click on each does.
const OPTIONS: [Action; 12] = [
    Action::LoadoutGrid(true),
    Action::LoadoutGrid(false),
    Action::UsedGrid(true),
    Action::UsedGrid(false),
    Action::Look(RackLook::Wide),
    Action::Look(RackLook::Skinny),
    Action::Look(RackLook::Text),
    Action::Mastery(MasteryStats::Auto),
    Action::Mastery(MasteryStats::All),
    Action::Mastery(MasteryStats::None),
    Action::TalentsStats(true),
    Action::TalentsStats(false),
];

/// Rows fetched per search; the match count shown is always the full total.
const MAX_ROWS: usize = 5000;

/// The orders the Sort modal offers.
const SORTS: [Sort; 4] = [Sort::Rating, Sort::Points, Sort::Length, Sort::Alpha];

/// An error in the one line there is room to show it in.
fn brief(e: &anyhow::Error) -> String {
    format!("{e:#}").lines().next().unwrap_or_default().to_string()
}

/// Screen areas and what each stands for, recorded while drawing.
struct Regions<T> {
    areas: Vec<(Rect, T)>,
}

impl<T: Copy> Regions<T> {
    fn new() -> Regions<T> {
        Regions { areas: Vec::new() }
    }

    fn clear(&mut self) {
        self.areas.clear();
    }

    fn add(&mut self, area: Rect, value: T) {
        self.areas.push((area, value));
    }

    /// What is at a position. Where areas overlap, the one drawn last is on top.
    fn at(&self, position: Position) -> Option<T> {
        self.at_where(position, |_| true)
    }

    /// The topmost thing at a position that `wanted` picks.
    fn at_where(&self, position: Position, wanted: impl Fn(&T) -> bool) -> Option<T> {
        let there = self.areas.iter().rev().filter(|(area, _)| area.contains(position));
        there.map(|&(_, value)| value).find(wanted)
    }
}

/// The text boxes of the main screen.
struct Inputs {
    /// The rack, uppercase.
    letters: TextField,
    /// Digits: how many letters short of the rack a listed word may be.
    missing: TextField,
    glob: TextField,
    condition: TextField,
    focus: Focus,
}

impl Inputs {
    fn field_mut(&mut self) -> &mut TextField {
        match self.focus {
            Focus::Letters => &mut self.letters,
            Focus::Missing => &mut self.missing,
            Focus::Glob => &mut self.glob,
            Focus::Condition => &mut self.condition,
        }
    }
}

/// What the list is asked for: all that the main screen's own controls say,
/// and the level. While it is the same the list is the same list, and its
/// cursor keeps its row whatever else changes; a new one starts from the top.
#[derive(PartialEq)]
struct Asked {
    letters: String,
    missing: u32,
    glob: String,
    condition: String,
    search: Search,
    level: Option<String>,
    mode: Mode,
}

/// Which list it is, words or splits of the rack, and what is asked of that one alone.
#[derive(PartialEq)]
enum Mode {
    Words { sort: Order<Sort> },
    Splits { sort: Order<SplitSort>, locked: Vec<UnitId> },
}

/// The row the cursor is on, to find again in a list found anew.
enum Row {
    Word(UnitId),
    Split(Split),
}

/// The word list: what the filters select, and where the cursor is in it.
struct WordList {
    /// What it was last found for.
    asked: Option<Asked>,
    ids: Vec<UnitId>,
    /// Those of them the level in play won't let be played.
    barred: HashSet<UnitId>,
    /// How many words match; `ids` holds at most `MAX_ROWS` of them.
    total: usize,
    /// Why the last search failed, if it did.
    error: Option<String>,
    selected: usize,
    offset: usize,
    /// Rows visible when last drawn.
    page: usize,
}

/// Where the advanced search form's cursor is, and the number being typed there.
struct SearchForm {
    /// What the tab showing asks about: a word, or the level it makes.
    tab: search::Tab,
    cursor: usize,
    /// The row `digits` were typed into.
    typed_row: usize,
    digits: String,
    /// First row of the form shown.
    offset: usize,
    /// Where the cursor was when the form last scrolled to it.
    shown: Option<usize>,
}

struct LevelModal {
    input: TextField,
    /// First row of the preview shown.
    offset: u16,
}

/// A modal that lists words, the used ones or the loadout's, with a box to
/// type another into.
#[derive(Default)]
struct WordsModal {
    /// The word being typed in.
    input: TextField,
    cursor: usize,
    /// How many tiles a row of the grid had when last drawn, and how many rows a page.
    across: usize,
    down: usize,
    /// How far the details beside the words are scrolled, and the word they are of.
    detail: Detail,
}

/// The scroll position of the Details pane, and the word it is for.
#[derive(Default)]
struct Detail {
    offset: usize,
    unit: Option<UnitId>,
}

/// All the state of the browser: the filters, the results and what is open.
struct App {
    db: Arc<Db>,
    store: Store,
    index: SemanticIndex,
    inputs: Inputs,
    sort: Sort,
    /// The word list from its other end.
    reverse: bool,
    /// How far each row that scrolls sideways is scrolled.
    strips: HashMap<strip::StripId, u16>,
    /// The player's own criteria; the level's rules come from `level`.
    search: Search,
    form: SearchForm,
    level: Option<Level>,
    /// The quests of the level in play.
    quests: Option<Quests>,
    /// The quest whose popup is open, by its place among them.
    quest_open: Option<usize>,
    /// The used words as the quests last counted them.
    made: Vec<UnitId>,
    built: Built,
    /// Options: the loadout as tiles, not a table.
    grid: bool,
    /// Options: the used words as tiles, not a table.
    grid_used: bool,
    /// Keys are coming in a run, a paste say: the search waits for the last of them.
    held: bool,
    /// A search was put off, and is owed.
    stale: bool,
    /// Options: how the rack is drawn.
    rack_look: RackLook,
    /// Options: which buildings have their mastered stats.
    mastery_stats: MasteryStats,
    /// The row of Options the cursor is on.
    options_cursor: usize,
    list: WordList,
    /// Rack mode: the list shows splits of the rack, not words.
    split: split::SplitView,
    detail: Detail,
    partners: Option<Partners>,
    /// First partner row shown in the bonus box.
    bonus_box_offset: usize,
    popup: Option<Popup>,
    level_modal: LevelModal,
    sort_cursor: usize,
    used_modal: WordsModal,
    /// The loadout's modal: what is typed to find a building, and the slot the cursor is on.
    loadout_modal: WordsModal,
    /// The buildings it offers.
    picks: loadout::Picks,
    /// The modal to return to when this one closes.
    back: Vec<Popup>,
    /// The word whose modal is open, and what is known of it.
    word: Option<word::WordModal>,
    /// The levels mastery goals are picked from.
    mastery: Mastery,
    /// The mastery goals worked out so far; `None` for a word that has none.
    goals: HashMap<UnitId, Option<[Goal; 3]>>,
    /// Whether the store's `goals` table has every word's goals, which say
    /// whose goals a level is: from the start, or once they are worked out.
    goals_kept: bool,
    /// The words with a goal on a level, as the store has answered so far.
    goals_on: HashMap<UnitId, Vec<(UnitId, usize)>>,
    /// What was last copied to the clipboard, until the next key or click.
    copied: Option<String>,
    /// The words built from the list, newest last, each with the letters it
    /// took off the rack: what Undo puts back.
    undo: Vec<(UnitId, String)>,
    /// First row of the help shown.
    help_offset: usize,
    /// Which of Help's tabs is showing.
    help_tab: help::Tab,
    /// ^C was pressed: asking whether to quit.
    confirm_quit: bool,
    /// Whose search the advanced search's modal is editing.
    scope: Scope,
    /// The search of the loadout's list of buildings.
    loadout_search: Search,
    /// The level waiting to load: asking what becomes of the used words.
    confirm_level: Option<(String, Ask)>,
    /// The talents picked: the game's to begin with.
    talents: Talents,
    /// Whether the stats shown count them.
    talents_on: bool,
    /// Which tab of the loadout's modal is showing, and the row of talents the cursor is on.
    loadout_tab: loadout::Tab,
    talent_cursor: usize,
    /// The communal talents picked, the game's to begin with: shown, and counted nowhere.
    communal: Communal,
    communal_cursor: usize,
    /// An option has changed since the options were last saved.
    options_changed: bool,
    hits: Regions<Action>,
    scrolls: Regions<Pane>,
    quit: bool,
}

impl App {
    fn new(db: Arc<Db>, store: Store, sem: Result<Semantic>) -> App {
        let index = SemanticIndex::new(sem);
        let mut app = App {
            mastery: Mastery::new(&db, index.sem.clone()),
            goals: HashMap::new(),
            goals_kept: false,
            goals_on: HashMap::new(),
            db,
            store,
            index,
            inputs: Inputs {
                letters: TextField::default(),
                missing: TextField::default(),
                glob: TextField::default(),
                condition: TextField::default(),
                focus: Focus::Letters,
            },
            sort: Sort::default(),
            reverse: false,
            strips: HashMap::new(),
            search: Search::default(),
            form: SearchForm {
                tab: search::Tab::default(),
                cursor: search::SPLIT_ROWS,
                typed_row: 0,
                digits: String::new(),
                offset: 0,
                shown: None,
            },
            level: None,
            quests: None,
            quest_open: None,
            made: Vec::new(),
            built: Built::default(),
            grid: true,
            grid_used: true,
            held: false,
            stale: false,
            rack_look: RackLook::Wide,
            mastery_stats: MasteryStats::Auto,
            options_cursor: 0,
            list: WordList {
                asked: None,
                ids: Vec::new(),
                barred: HashSet::new(),
                total: 0,
                error: None,
                selected: 0,
                offset: 0,
                page: 10,
            },
            split: split::SplitView::default(),
            detail: Detail::default(),
            partners: None,
            bonus_box_offset: 0,
            popup: None,
            level_modal: LevelModal { input: TextField::default(), offset: 0 },
            sort_cursor: 0,
            used_modal: WordsModal::default(),
            loadout_modal: WordsModal::default(),
            picks: loadout::Picks::default(),
            back: Vec::new(),
            word: None,
            copied: None,
            undo: Vec::new(),
            help_offset: 0,
            help_tab: help::Tab::default(),
            confirm_quit: false,
            scope: Scope::default(),
            loadout_search: Search::default(),
            confirm_level: None,
            talents: Talents::default(),
            talents_on: true,
            loadout_tab: loadout::Tab::default(),
            talent_cursor: 0,
            communal: Communal::default(),
            communal_cursor: 0,
            options_changed: false,
            hits: Regions::new(),
            scrolls: Regions::new(),
            quit: false,
        };
        app.loadout_search = app.default_search(Scope::Loadout);
        // The loadout starts as the game last had it, like the rest of the save.
        let last = app.db.save.loadout.clone();
        let buildings =
            last.iter().filter_map(|word| app.db.get(word)).filter(|(_, u)| u.kind().is_building());
        app.built.loadout = buildings.map(|(id, _)| id).take(LOADOUT_MAX).collect();
        app.talents = app.db.save.talents;
        app.communal = app.db.save.communal;
        // The loadout is standing before anything is built.
        app.bring();
        app.used_changed();
        app.goals_kept = app.store.has_goals();
        app.refresh();
        app
    }

    /// The level typed in the level modal, if the word makes one.
    fn typed_level(&self) -> Option<Level> {
        let typed = self.level_modal.input.to_string();
        (!typed.is_empty() && self.db.level_problem(&typed).is_none()).then(|| Level::of(&typed))
    }

    /// The level the loadout is picked for: opened from the level modal, the
    /// one typed there, loaded or not; else the one loaded.
    fn loadout_level(&self) -> Option<Level> {
        if self.back.contains(&Popup::Level) {
            self.typed_level()
        } else {
            // A level is all in its word.
            self.level.as_ref().map(|level| Level::of(&level.word))
        }
    }

    /// What `level` starts with: the loadout, less what it won't let start.
    fn starting(&self, level: Option<&Level>) -> Vec<UnitId> {
        let loadout = &self.built.loadout;
        let Some(level) = level else { return loadout.clone() };
        let brought = level.starters.bring(loadout.iter().map(|&id| self.unit(id).word.as_str()));
        loadout.iter().zip(brought).filter_map(|(&id, brought)| brought.then_some(id)).collect()
    }

    /// The buildings of the loadout that `level` leaves behind.
    fn left_behind(&self, level: Option<&Level>) -> HashSet<UnitId> {
        let starting = self.starting(level);
        self.built.loadout.iter().copied().filter(|id| !starting.contains(id)).collect()
    }

    /// The search a view begins with, and goes back to when it is reset. The
    /// loadout is picked from what is unlocked, whatever the level says of it.
    fn default_search(&self, scope: Scope) -> Search {
        match scope {
            Scope::Main | Scope::Page => Search::default(),
            Scope::Loadout => {
                // With no save, nothing is unlocked to pick from.
                let unlocked = (!self.db.save.is_empty()).then_some((Status::Unlocked, true));
                Search { meets: Meets::ANY, status: unlocked.into_iter().collect(), ..Search::default() }
            }
        }
    }

    /// Puts the loadout among the used words, in place of whatever was.
    fn bring(&mut self) {
        let starting = self.starting(self.level.as_ref());
        (self.built.used, self.built.brought) = (starting.clone(), starting);
        // What a level starts with was not made in it: no quest counts it.
        self.made.clone_from(&self.built.used);
        self.undo.clear();
    }

    /// Whether every used word is one the loadout put there.
    fn untouched(&self) -> bool {
        let mut brought = self.built.brought.clone();
        self.built.used.iter().all(|id| {
            let at = brought.iter().position(|held| held == id);
            at.map(|at| brought.swap_remove(at)).is_some()
        })
    }

    /// Changes the loadout. Used words that were only the loadout follow it.
    fn edit_loadout(&mut self, edit: impl FnOnce(&mut Vec<UnitId>)) {
        let follow = self.untouched();
        edit(&mut self.built.loadout);
        if follow {
            self.bring();
        }
        self.used_changed();
        self.refresh();
    }

    /// The search the advanced search's modal is editing.
    fn scoped(&self) -> &Search {
        match self.scope {
            Scope::Main => &self.search,
            Scope::Loadout => &self.loadout_search,
            Scope::Page => self.word.as_ref().and_then(word::WordModal::search).unwrap_or(&self.search),
        }
    }

    fn scoped_mut(&mut self) -> &mut Search {
        match self.scope {
            Scope::Loadout => &mut self.loadout_search,
            Scope::Page => match self.word.as_mut().and_then(word::WordModal::search_mut) {
                Some(search) => search,
                None => &mut self.search,
            },
            Scope::Main => &mut self.search,
        }
    }

    /// True when the search of `scope` is over splits of the rack, somewhere
    /// in its view: there it asks them what it asks of a split as a whole.
    fn over_splits(&self, scope: Scope) -> bool {
        match scope {
            Scope::Main => self.split.on || self.split.side == word::TableKind::Splits,
            Scope::Loadout => false,
            Scope::Page => self.word.as_ref().is_some_and(word::WordModal::lists_splits),
        }
    }

    /// Finds again whatever the search just edited is over.
    fn search_changed(&mut self) {
        match self.scope {
            Scope::Main => self.refresh(),
            // Its list is found again when it is next drawn.
            Scope::Loadout => {}
            Scope::Page => self.load_shown(),
        }
    }

    /// What the talents add to the stats shown, and what the level takes from them.
    fn boost(&self) -> Boost {
        let ones = self.level.as_ref().map_or_default(|level| level.ones);
        Boost {
            health_one: ones.health,
            damage_one: ones.damage,
            range_one: ones.range,
            ..if self.talents_on { self.talents.boost() } else { Boost::default() }
        }
    }

    /// The options, to be kept for the next time.
    fn options(&self) -> String {
        let rack = match self.rack_look {
            RackLook::Wide => "wide",
            RackLook::Skinny => "skinny",
            RackLook::Text => "text",
        };
        let mastery = self.mastery_stats.label().to_lowercase();
        serde_json::json!({
            "loadout_grid": self.grid,
            "used_grid": self.grid_used,
            "rack": rack,
            "mastery_stats": mastery,
            "talents_stats": self.talents_on,
        })
        .to_string()
    }

    /// Gives the buildings `which` says their mastered stats, on the cards and in the searches.
    fn set_mastery_stats(&mut self, which: MasteryStats) {
        if which == self.mastery_stats {
            return;
        }
        self.mastery_stats = which;
        // Anything else still reading the words keeps them as they were.
        let changed = Arc::make_mut(&mut self.db).set_mastery(which);
        let restated = self.store.restate(&self.db, &changed);
        self.refresh();
        if let Err(e) = restated {
            self.list.error = Some(brief(&e));
        }
    }

    /// Takes up options kept by `options`. Whatever is missing or unreadable is left as it is.
    pub(crate) fn set_options(&mut self, kept: &str) {
        let kept: serde_json::Value = serde_json::from_str(kept).unwrap_or_default();
        let flag = |name: &str| kept.get(name).and_then(serde_json::Value::as_bool);
        self.grid = flag("loadout_grid").unwrap_or(self.grid);
        self.grid_used = flag("used_grid").unwrap_or(self.grid_used);
        self.talents_on = flag("talents_stats").unwrap_or(self.talents_on);
        self.rack_look = match kept.get("rack").and_then(serde_json::Value::as_str) {
            Some("wide") => RackLook::Wide,
            Some("skinny") => RackLook::Skinny,
            Some("text") => RackLook::Text,
            _ => self.rack_look,
        };
        let mastery = kept.get("mastery_stats").and_then(serde_json::Value::as_str);
        let mastery = MasteryStats::ALL
            .into_iter()
            .find(|which| Some(which.label().to_lowercase().as_str()) == mastery);
        self.set_mastery_stats(mastery.unwrap_or(self.mastery_stats));
    }

    /// The options to keep, if any has changed since they were last taken.
    pub(crate) fn take_options(&mut self) -> Option<String> {
        std::mem::take(&mut self.options_changed).then(|| self.options())
    }

    /// Whether the loadout's modal is the one open, not the used words'.
    fn on_loadout(&self) -> bool {
        self.popup == Some(Popup::Loadout)
    }

    fn unit(&self, id: UnitId) -> &Unit {
        &self.db[id]
    }

    /// The built words of the kinds `pred` picks.
    fn used_of(&self, pred: impl Fn(Kind) -> bool) -> impl Iterator<Item = &Unit> {
        self.built.all().map(|id| self.unit(id)).filter(move |u| pred(u.kind()))
    }

    /// The letters, word rules and level rules, without the search fields:
    /// what decides whether a word can be played right now.
    fn playable_filter(&self) -> Filter {
        let unique = self.unique();
        let lens = |pred: fn(Kind) -> bool| self.used_of(pred).map(|u| u.word.len()).collect();
        let is_tower = |k| k == Kind::Tower;
        let mut filter = Filter {
            rack: self.rack(),
            rules: self.level_rules(),
            starters: self.level.as_ref().map_or_default(|level| level.starters),
            ..Filter::default()
        };
        if unique.tower_letter {
            filter.taken_tower_initials =
                self.used_of(is_tower).filter_map(|u| u.word.bytes().next()).collect();
        }
        if unique.tower_len {
            filter.taken_tower_lens = lens(is_tower);
        }
        if unique.mod_len {
            filter.taken_mod_lens = lens(Kind::is_mod);
        }
        filter
    }

    /// Letters a listed word may need beyond the rack.
    fn allowance(&self) -> u32 {
        self.inputs.missing.parse().unwrap_or(0)
    }

    /// The rack; `None` when it is empty.
    fn rack(&self) -> Option<LetterCounts> {
        filter::rack(&self.inputs.letters)
    }

    /// The level's rules between the words built together; none without a level.
    fn unique(&self) -> Unique {
        self.level.as_ref().map_or_default(|l| l.unique)
    }

    fn level_rules(&self) -> Rules {
        self.level.as_ref().map_or_default(|l| l.rules.clone())
    }

    fn filter(&self) -> Filter {
        Filter {
            search: self.search.clone(),
            missing: self.allowance(),
            glob: self.inputs.glob.to_lowercase(),
            condition: self.inputs.condition.to_string(),
            ..self.playable_filter()
        }
    }

    /// Puts the searches off while a run of keys comes in.
    fn hold(&mut self) {
        self.held = true;
    }

    /// Runs the search that was put off, if one was.
    fn settle(&mut self) {
        self.held = false;
        if std::mem::take(&mut self.stale) {
            self.refresh();
        }
    }

    /// What the list is asked for now.
    fn asked(&self) -> Asked {
        let mode = if self.split.on {
            Mode::Splits { sort: self.split.order(), locked: self.split.locked.clone() }
        } else {
            Mode::Words { sort: self.order() }
        };
        Asked {
            letters: self.inputs.letters.to_string(),
            missing: self.allowance(),
            glob: self.inputs.glob.to_string(),
            condition: self.inputs.condition.to_string(),
            search: self.search.clone(),
            level: self.level.as_ref().map(|level| level.word.clone()),
            mode,
        }
    }

    /// The row the cursor is on.
    fn selected_row(&self) -> Option<Row> {
        match self.selected_split() {
            Some(split) => Some(Row::Split(split.clone())),
            None => self.selected_id().map(Row::Word),
        }
    }

    /// Where a row is in the list.
    fn position(&self, row: &Row) -> Option<usize> {
        match row {
            Row::Word(id) => self.list.ids.iter().position(|listed| listed == id),
            Row::Split(split) => self.split.rows.iter().position(|listed| listed == split),
        }
    }

    /// Runs the search again. Asked what it was before, the list keeps its
    /// cursor on its row, or where the row was; asked anything new, it starts
    /// from the top.
    fn refresh(&mut self) {
        if self.held {
            self.stale = true;
            return;
        }
        let asked = self.asked();
        let same = self.list.asked.as_ref() == Some(&asked);
        let (row, was) = (self.selected_row().filter(|_| same), self.list.selected);
        let found = if self.split.on { self.find_rows() } else { self.find_words() };
        if let Err(e) = found {
            // The list keeps what the last good search found.
            self.list.error = Some(brief(&e));
            return;
        }
        (self.list.error, self.list.asked) = (None, Some(asked));
        if !same {
            (self.list.selected, self.list.offset) = (0, 0);
            return;
        }
        let at = row.and_then(|row| self.position(&row)).unwrap_or(was);
        let to = at.min(self.list_len().saturating_sub(1));
        // The row stays where it was on the screen.
        self.list.offset = (self.list.offset + to).saturating_sub(was);
        self.list.selected = to;
    }

    /// Finds the words the filters select.
    fn find_words(&mut self) -> Result<()> {
        self.split.beside = None;
        let filter = self.filter();
        let found = self.store.search(&self.db, &filter, self.order(), None, MAX_ROWS)?;
        // Listed whether the level lets them be played or not: which it doesn't.
        self.list.barred = HashSet::new();
        if filter.search.meets.level != Tri::Yes {
            let mut allowed = filter;
            allowed.search.meets.level = Tri::Yes;
            let allowed: HashSet<UnitId> = self
                .store
                .search(&self.db, &allowed, self.order(), None, usize::MAX >> 2)?
                .ids
                .into_iter()
                .collect();
            self.list.barred = found.ids.iter().copied().filter(|id| !allowed.contains(id)).collect();
        }
        (self.list.ids, self.list.total) = (found.ids, found.total);
        Ok(())
    }

    /// The text of one of the boxes.
    fn typed_mut(&mut self, of: Typed) -> &mut TextField {
        match of {
            Typed::Main(Focus::Letters) => &mut self.inputs.letters,
            Typed::Main(Focus::Missing) => &mut self.inputs.missing,
            Typed::Main(Focus::Glob) => &mut self.inputs.glob,
            Typed::Main(Focus::Condition) => &mut self.inputs.condition,
            Typed::Level => &mut self.level_modal.input,
            Typed::Used => &mut self.used_modal.input,
            Typed::Loadout => &mut self.loadout_modal.input,
        }
    }

    fn selected_id(&self) -> Option<UnitId> {
        self.list.ids.get(self.list.selected).copied()
    }

    fn move_by(&mut self, delta: isize) {
        self.list.selected = layout::stepped(self.list.selected, delta, self.list_len());
    }

    /// Adds a word to the used list and takes its letters off the rack.
    fn build(&mut self, id: UnitId) {
        self.spend(id);
        self.used_changed();
        self.refresh();
    }

    /// Puts a word in the used list and takes its letters off the rack,
    /// without yet working out what that changes.
    fn spend(&mut self, id: UnitId) {
        let word = self.db[id].word.to_uppercase();
        let taken: String = word.chars().filter(|&c| self.inputs.letters.take(c)).collect();
        self.built.used.push(id);
        self.split.locked.retain(|locked| *locked != id);
        self.undo.push((id, taken));
    }

    /// The orders the Sort modal offers now, and after them the tick box that turns one round.
    fn view_rows(&self) -> usize {
        1 + if self.split.on { SplitSort::ALL.len() } else { SORTS.len() }
    }

    /// The order of the word list.
    fn order(&self) -> Order<Sort> {
        Order { by: self.sort, reverse: self.reverse }
    }

    /// Takes back the last word built that is still in the used list: it
    /// leaves the list and its letters return to the rack.
    fn undo_build(&mut self) {
        while let Some((id, letters)) = self.undo.pop() {
            let Some(at) = self.built.used.iter().rposition(|&used| used == id) else { continue };
            self.built.used.remove(at);
            self.inputs.letters.append(&letters);
            self.used_changed();
            self.refresh();
            return;
        }
    }

    /// Loads a level, asking first when it won't let all of the loadout start.
    fn ask_level(&mut self, word: &str) {
        let level = (!word.trim().is_empty()).then(|| Level::of(word));
        if self.starting(level.as_ref()).len() < self.built.loadout.len() {
            self.confirm_level = Some((word.to_string(), Ask::Loadout));
        } else {
            self.ask_used(word);
        }
    }

    /// And then when more is in use than the loadout put there.
    fn ask_used(&mut self, word: &str) {
        if self.untouched() {
            self.load_level(word, false);
        } else {
            self.confirm_level = Some((word.to_string(), Ask::Used));
        }
    }

    fn load_level(&mut self, word: &str, keep: bool) {
        self.level = (!word.trim().is_empty()).then(|| Level::of(word));
        (self.popup, self.confirm_level) = (None, None);
        // A level starts with the loadout and nothing else built.
        if !keep {
            self.bring();
        }
        self.start_quests();
        self.used_changed();
        self.refresh();
    }

    /// Whether something waits for the keys to pause: `update_partners` then works it out.
    fn behind(&self) -> bool {
        self.partners_stale()
            || self.word_splits_stale()
            || self.word_modal_stale()
            || (self.built.pending && self.index.thresholds().is_some())
    }

    /// Draws and handles input until the player quits.
    #[cfg(feature = "native")]
    fn event_loop(
        &mut self,
        terminal: &mut DefaultTerminal,
        options: Option<&std::path::Path>,
    ) -> Result<()> {
        while !self.quit {
            terminal.draw(|f| self.draw(f))?;
            // Catch the bonus box up as soon as the keys pause.
            let wait = if self.behind() { 10 } else { 250 };
            if !event::poll(Duration::from_millis(wait))? {
                self.update_partners();
                continue;
            }
            // A paste comes as a run of keys: one search and one frame for all of it.
            let mut events = vec![event::read()?];
            while event::poll(Duration::ZERO)? {
                events.push(event::read()?);
            }
            self.hold();
            for event in crate::term::meta_arrows(&events) {
                match event {
                    Event::Key(key) if key.kind == KeyEventKind::Press => self.on_key(key),
                    Event::Mouse(mouse) => self.on_mouse(mouse),
                    _ => {}
                }
                if self.quit {
                    break;
                }
            }
            self.settle();
            if let (Some(kept), Some(file)) = (self.take_options(), options) {
                // Options that can't be kept are only this session's.
                file.parent().map(std::fs::create_dir_all);
                std::fs::write(file, kept).ok();
            }
        }
        Ok(())
    }
}

/// Puts the terminal back as it was, however the browser ends.
#[cfg(feature = "native")]
struct TerminalGuard;

#[cfg(feature = "native")]
impl Drop for TerminalGuard {
    fn drop(&mut self) {
        // Nothing useful can be done if this fails: the terminal is being left anyway.
        execute!(std::io::stdout(), DisableMouseCapture).ok();
        ratatui::restore();
    }
}

#[cfg(feature = "native")]
pub(crate) fn run(paths: GamePaths, known_only: bool) -> Result<()> {
    let db = Arc::new(Db::load(paths)?);
    // The semantic data is read while the store is opened: neither needs the other.
    let (store, sem) = std::thread::scope(|scope| {
        let sem = scope.spawn(|| Semantic::load(&db));
        let store = Store::new(&db);
        (store, sem.join().unwrap_or_else(|_| Err(anyhow::anyhow!("reading the semantic data failed"))))
    });
    let mut store = store?;
    store.known_only = known_only;
    let mut app = App::new(Arc::clone(&db), store, sem);
    let find_goals = !app.goals_kept;
    app.index.start(db, find_goals);
    let options = dirs::config_dir().map(|dir| dir.join("babblecat").join("options.json"));
    if let Some(kept) = options.as_ref().and_then(|file| std::fs::read_to_string(file).ok()) {
        app.set_options(&kept);
    }

    let mut terminal = ratatui::init();
    let _guard = TerminalGuard;
    execute!(std::io::stdout(), EnableMouseCapture)?;
    app.event_loop(&mut terminal, options.as_deref())
}

/// The browser for a page to drive: the page draws it and hands it the keys and the mouse.
#[cfg(not(feature = "native"))]
pub(crate) struct Hosted(App);

#[cfg(not(feature = "native"))]
impl Hosted {
    /// `thresholds` are the semantic index's, worked out beforehand: a page has no thread to build them on.
    pub(crate) fn new(db: Db, store: Store, sem: Result<Semantic>, thresholds: &[u8]) -> Hosted {
        let app = App::new(Arc::new(db), store, sem);
        if let Some(thresholds) = app.index.sem.as_ref().and_then(|sem| sem.thresholds_from(thresholds)) {
            app.index.set(thresholds);
        }
        Hosted(app)
    }

    /// Takes up options kept from the last visit.
    pub(crate) fn set_options(&mut self, kept: &str) {
        self.0.set_options(kept);
    }

    /// The options to keep for the next visit, if any has changed.
    pub(crate) fn take_options(&mut self) -> Option<String> {
        self.0.take_options()
    }

    /// Whether a frame drawn once the keys have paused would show more than the last one did.
    pub(crate) fn behind(&self) -> bool {
        self.0.stale || self.0.behind()
    }

    /// Draws a frame. What waits for the keys to pause in a terminal waits
    /// for it here too: `paused` says that they have.
    pub(crate) fn draw(&mut self, f: &mut ratatui::Frame, paused: bool) {
        self.0.settle();
        if paused {
            self.0.update_partners();
        }
        self.0.draw(f);
    }

    pub(crate) fn key(&mut self, key: crate::term::KeyEvent) {
        // The search waits for the frame: keys that come faster share one.
        self.0.hold();
        self.0.on_key(key);
        // There is nothing to quit to: the tab is closed instead.
        (self.0.quit, self.0.confirm_quit) = (false, false);
    }

    /// Hands the mouse over. False if it did nothing a new frame would show.
    pub(crate) fn mouse(&mut self, mouse: crate::term::MouseEvent) -> bool {
        // The pointer's wandering only matters over the advanced search, where it moves the cursor.
        let idle = mouse.kind == crate::term::MouseEventKind::Moved && self.0.popup != Some(Popup::Search);
        self.0.on_mouse(mouse);
        self.0.quit = false;
        !idle
    }
}

#[cfg(test)]
mod svg;
#[cfg(test)]
mod tests;
