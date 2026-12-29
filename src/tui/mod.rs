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
mod index;
mod input;
mod layout;
mod modals;
mod partners;
mod search;
mod split;
mod table;
mod theme;
mod word;

#[cfg(feature = "native")]
use crate::data::GamePaths;
use crate::data::{Db, Kind, LOADOUT_MAX, LetterCounts, Unit, UnitId};
use crate::filter::{self, Filter, Rules, Search, Sort};
use crate::level::{Goal, Level, Mastery};
use crate::semantic::Semantic;
use crate::split::SplitSort;
use crate::store::{PartnerKey, Store};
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
    /// What the box under Details shows: the splits that use the word (true), or its bonuses.
    Side(bool),
    ToggleBuiltOnly,
    SearchRow(usize),
    SearchAdjust(usize, bool),
    SearchReset,
    /// A tick box or radio button on an advanced search row.
    SearchPick(usize, usize),
    /// Copy the advanced search's SQL to the clipboard.
    CopySearch,
    StatToggle(usize),
    ToggleBudget,
    LevelLoad,
    LevelClear,
    UsedRow(usize),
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
    /// The same for a rack split: the row of that number in one of the tables of splits.
    Rack(word::Rows, usize),
    /// Back (false) or forward through what the modal has shown.
    History(bool),
    /// Open one of a word's tables on its own, larger.
    Table(word::TableKind, UnitId),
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
    UsedModal,
    LevelModal,
    SearchModal,
    HelpModal,
}

/// Rows fetched per search; the match count shown is always the full total.
const MAX_ROWS: usize = 5000;

/// The orders the Sort modal offers.
const SORTS: [Sort; 5] = [Sort::Rating, Sort::Budget, Sort::Points, Sort::Length, Sort::Alpha];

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
        self.areas.iter().rev().find(|(area, _)| area.contains(position)).map(|&(_, value)| value)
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

/// The word list: what the filters select, and where the cursor is in it.
struct WordList {
    ids: Vec<UnitId>,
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

struct UsedModal {
    /// The word being typed in.
    input: TextField,
    cursor: usize,
}

/// The scroll position of the Details pane, and the word it is for.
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
    /// The player's own criteria; the level's rules come from `level`.
    search: Search,
    form: SearchForm,
    level: Option<Level>,
    built: Built,
    /// Options: show the Budget column.
    show_budget: bool,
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
    used_modal: UsedModal,
    /// The loadout's modal: the same list and box as the used words'.
    loadout_modal: UsedModal,
    /// The modal to return to when this one closes.
    back: Option<Popup>,
    /// The word whose modal is open, and what is known of it.
    word: Option<word::WordModal>,
    /// The levels mastery goals are picked from.
    mastery: Mastery,
    /// The mastery goals worked out so far; `None` for a word that has none.
    goals: std::collections::HashMap<UnitId, Option<[Goal; 3]>>,
    /// What was last copied to the clipboard, until the next key or click.
    copied: Option<String>,
    /// The words built from the list, newest last, each with the letters it
    /// took off the rack: what Undo puts back.
    undo: Vec<(UnitId, String)>,
    /// First row of the help shown.
    help_offset: usize,
    /// ^C was pressed: asking whether to quit.
    confirm_quit: bool,
    hits: Regions<Action>,
    scrolls: Regions<Pane>,
    quit: bool,
}

impl App {
    fn new(db: Arc<Db>, store: Store, sem: Result<Semantic>) -> App {
        let mut app = App {
            mastery: Mastery::new(&db),
            goals: std::collections::HashMap::new(),
            db,
            store,
            index: SemanticIndex::new(sem),
            inputs: Inputs {
                letters: TextField::default(),
                missing: TextField::default(),
                glob: TextField::default(),
                condition: TextField::default(),
                focus: Focus::Letters,
            },
            sort: Sort::default(),
            search: Search::default(),
            form: SearchForm {
                cursor: search::SPLIT_ROWS,
                typed_row: 0,
                digits: String::new(),
                offset: 0,
                shown: None,
            },
            level: None,
            built: Built::default(),
            show_budget: false,
            list: WordList { ids: Vec::new(), total: 0, error: None, selected: 0, offset: 0, page: 10 },
            split: split::SplitView::default(),
            detail: Detail { offset: 0, unit: None },
            partners: None,
            bonus_box_offset: 0,
            popup: None,
            level_modal: LevelModal { input: TextField::default(), offset: 0 },
            sort_cursor: 0,
            used_modal: UsedModal { input: TextField::default(), cursor: 0 },
            loadout_modal: UsedModal { input: TextField::default(), cursor: 0 },
            back: None,
            word: None,
            copied: None,
            undo: Vec::new(),
            help_offset: 0,
            confirm_quit: false,
            hits: Regions::new(),
            scrolls: Regions::new(),
            quit: false,
        };
        // The loadout starts as the game last had it, like the rest of the save.
        let last = app.db.save.loadout.clone();
        let buildings =
            last.iter().filter_map(|word| app.db.get(word)).filter(|(_, u)| u.kind().is_building());
        app.built.loadout = buildings.map(|(id, _)| id).take(LOADOUT_MAX).collect();
        app.used_changed();
        app.refresh();
        app
    }

    /// Works the bonuses out again after a change to the loadout.
    fn loadout_changed(&mut self) {
        self.used_changed();
        self.refresh();
    }

    /// Whether the loadout's modal is the one open, not the used words'.
    fn on_loadout(&self) -> bool {
        self.popup == Some(Popup::Loadout)
    }

    /// Why a word can't join the loadout; `None` if it can.
    fn loadout_problem(&self, word: &str) -> Option<&'static str> {
        let Some((id, unit)) = self.db.get(word) else { return Some("not a word") };
        if !unit.kind().is_building() {
            Some("not a building")
        } else if self.built.loadout.contains(&id) {
            Some("already in")
        } else if self.built.loadout.len() >= LOADOUT_MAX {
            Some("full")
        } else {
            None
        }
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
        let level = self.level.as_ref();
        let rule = |on: fn(&Level) -> bool| level.is_some_and(on);
        let lens = |pred: fn(Kind) -> bool| self.used_of(pred).map(|u| u.word.len()).collect();
        let is_tower = |k| k == Kind::Tower;
        let mut filter = Filter { rack: self.rack(), rules: self.level_rules(), ..Filter::default() };
        if rule(|l| l.unique_tower_letter) {
            filter.taken_tower_initials =
                self.used_of(is_tower).filter_map(|u| u.word.bytes().next()).collect();
        }
        if rule(|l| l.unique_tower_len) {
            filter.taken_tower_lens = lens(is_tower);
        }
        if rule(|l| l.unique_mod_len) {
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

    /// Runs the search again and puts the cursor back at the top.
    fn refresh(&mut self) {
        if self.split.on {
            return self.refresh_splits();
        }
        self.split.beside = None;
        let filter = self.filter();
        // "Bonus only" narrows the list to the mods with a bonus on something built.
        let bonus_only = self.built.only && !self.built.best.is_empty();
        let key = bonus_only.then_some(PartnerKey::Built(self.built.version));
        let found = match key {
            Some(key) => self.store.set_partners(key, &self.built.best),
            None => Ok(()),
        }
        .and_then(|()| self.store.search(&self.db, &filter, self.sort, key, MAX_ROWS));
        match found {
            Ok(found) => {
                self.list.ids = found.ids;
                self.list.total = found.total;
                self.list.error = None;
            }
            Err(e) => {
                // The list keeps what the last good search found.
                let text = format!("{e:#}");
                self.list.error = Some(text.lines().next().unwrap_or("").to_string());
                return;
            }
        }
        self.list.selected = 0;
        self.list.offset = 0;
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

    /// The orders the Sort modal offers now, and after them the bonus-only
    /// tick box of the word list.
    fn view_rows(&self) -> usize {
        if self.split.on { SplitSort::ALL.len() } else { SORTS.len() + 1 }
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

    fn load_level(&mut self, word: &str) {
        self.level = (!word.trim().is_empty()).then(|| Level::of(word));
        self.popup = None;
        // A level starts with the loadout and nothing built.
        self.built.used.clear();
        self.undo.clear();
        self.used_changed();
        self.refresh();
    }

    /// Draws and handles input until the player quits.
    #[cfg(feature = "native")]
    fn event_loop(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        while !self.quit {
            terminal.draw(|f| self.draw(f))?;
            // Catch the bonus box up as soon as the keys pause.
            let wait = if self.partners_stale() || self.word_splits_stale() || self.word_modal_stale() {
                10
            } else {
                250
            };
            if !event::poll(Duration::from_millis(wait))? {
                self.update_partners();
                continue;
            }
            match event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => self.on_key(key),
                Event::Mouse(mouse) => self.on_mouse(mouse),
                _ => {}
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
    let mut store = Store::new(&db)?;
    store.known_only = known_only;
    let sem = Semantic::load(&db);
    let mut app = App::new(Arc::clone(&db), store, sem);
    app.index.start(db);

    let mut terminal = ratatui::init();
    let _guard = TerminalGuard;
    execute!(std::io::stdout(), EnableMouseCapture)?;
    app.event_loop(&mut terminal)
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

    pub(crate) fn draw(&mut self, f: &mut ratatui::Frame) {
        // What waits for the keys to pause in a terminal is done before each frame here.
        self.0.update_partners();
        self.0.draw(f);
    }

    pub(crate) fn key(&mut self, key: crate::term::KeyEvent) {
        self.0.on_key(key);
        // There is nothing to quit to: the tab is closed instead.
        (self.0.quit, self.0.confirm_quit) = (false, false);
    }

    pub(crate) fn mouse(&mut self, mouse: crate::term::MouseEvent) {
        self.0.on_mouse(mouse);
        self.0.quit = false;
    }
}

#[cfg(test)]
mod svg;
#[cfg(test)]
mod tests;
