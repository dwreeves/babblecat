use super::partners::{Fit, Status};
use super::*;
use crate::filter::{Double, Edge, Filter, Resource, Rules, Search, Sort, WordKind};
use crate::store::{PartnerKey, search_sql};
use crate::term::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use crate::testing::{fixture, fixture_semantic, game};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use std::collections::{BTreeSet, HashMap};

fn app_over(db: Db, sem: impl FnOnce(&Db) -> Result<Semantic>) -> App {
    let db = Arc::new(db);
    App::new(Arc::clone(&db), Store::new(&db).unwrap(), sem(&db))
}

/// The browser over the fixture's words, with the semantic index built.
fn fixture_app() -> App {
    let app = app_over(fixture(), |db| Ok(fixture_semantic(db)));
    app.index.build_now(&app.db, false);
    app
}

/// The browser over the installed game. Its semantic index is not built.
fn game_app() -> App {
    app_over(game(), Semantic::load)
}

fn press(app: &mut App, code: KeyCode) {
    app.on_key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn ctrl(app: &mut App, c: char) {
    app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
}

fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        press(app, KeyCode::Char(c));
    }
}

fn mouse(app: &mut App, kind: MouseEventKind, column: usize, row: usize) {
    let (column, row) = (u16::try_from(column).unwrap(), u16::try_from(row).unwrap());
    app.on_mouse(MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE });
}

/// The words listed, in order.
fn listed(app: &App) -> Vec<&str> {
    app.list.ids.iter().map(|&id| app.db[id].word.as_str()).collect()
}

fn word_of(app: &App, id: UnitId) -> &str {
    &app.db[id].word
}

fn id_of(app: &App, word: &str) -> UnitId {
    app.db.get(word).unwrap_or_else(|| panic!("{word} is not a word")).0
}

/// Moves the list's cursor to `word`.
fn select(app: &mut App, word: &str) {
    let at = listed(app).iter().position(|w| *w == word).unwrap_or_else(|| panic!("{word} not listed"));
    press(app, KeyCode::Home);
    for _ in 0..at {
        press(app, KeyCode::Down);
    }
}

/// Draws the screen at a given size and returns it as text.
fn screen_sized(app: &mut App, width: u16, height: u16) -> String {
    app.update_partners();
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|f| app.draw(f)).unwrap();
    let buffer = terminal.backend().buffer();
    let mut out = String::new();
    for y in 0..height {
        let row: String = (0..width).map(|x| buffer[(x, y)].symbol()).collect();
        out.push_str(row.trim_end());
        out.push('\n');
    }
    out
}

/// Draws the screen (which also records the clickable regions) and returns it as text.
fn screen(app: &mut App) -> String {
    screen_sized(app, 150, 36)
}

/// Column and row of each place `text` starts a match on screen, top to bottom.
fn find_all(app: &mut App, text: &str) -> Vec<(usize, usize)> {
    let shown = screen(app);
    let places: Vec<(usize, usize)> = shown
        .lines()
        .enumerate()
        .filter(|(_, line)| line.contains(text))
        .map(|(row, line)| (line.split(text).next().unwrap().chars().count(), row))
        .collect();
    assert!(!places.is_empty(), "{text:?} is not on screen:\n{shown}");
    places
}

/// Column and row of the first place `text` appears on screen.
fn find(app: &mut App, text: &str) -> (usize, usize) {
    find_all(app, text).remove(0)
}

/// The column headings of the word list.
fn list_headings(app: &mut App) -> String {
    let shown = screen(app);
    let line = shown.lines().find(|line| line.contains("Pts Rating")).unwrap();
    line.chars().take(75).collect()
}

/// Clicks the first place `text` appears on screen.
fn click(app: &mut App, text: &str) {
    let (column, row) = find(app, text);
    mouse(app, MouseEventKind::Down(MouseButton::Left), column + 1, row);
}

/// Points at a field of the advanced search, so that typing sets it.
fn hover(app: &mut App, label: &str) {
    let (column, row) = find(app, &format!(" {label:<30}"));
    mouse(app, MouseEventKind::Moved, column + 1, row);
}

#[test]
fn typing_narrows_the_list() {
    let mut app = fixture_app();
    assert_eq!(app.list.total, app.db.len());
    type_text(&mut app, "soupnewfry");
    assert_eq!(app.inputs.letters, "SOUPNEWFRY");
    // By rating: letter points plus 1.5 a letter.
    assert_eq!(listed(&app), ["fry", "fore", "soup", "new"]);

    click(&mut app, "Pattern");
    assert_eq!(app.inputs.focus, Focus::Glob);
    type_text(&mut app, "S*P");
    assert_eq!((app.inputs.glob.as_str(), listed(&app)), ("s*p", vec!["soup"]));
    ctrl(&mut app, 'u');
    assert_eq!((app.inputs.glob.as_str(), listed(&app).len()), ("", 4));
    // Each box only takes what it can use.
    type_text(&mut app, "f1!?");
    assert_eq!(app.inputs.glob, "f?");
    press(&mut app, KeyCode::BackTab);
    assert_eq!(app.inputs.focus, Focus::Missing);
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Tab);
    assert_eq!(app.inputs.focus, Focus::Condition);
}

#[test]
fn main_screen() {
    let mut app = fixture_app();
    type_text(&mut app, "soupnewfry");
    // Clicking a row selects it.
    click(&mut app, "SOUP ");
    assert_eq!(app.selected_id().map(|id| word_of(&app, id)), Some("soup"));
    insta::assert_snapshot!(screen(&mut app));
}

#[test]
fn moving_through_the_list() {
    let mut app = fixture_app();
    let last = app.list.ids.len() - 1;
    press(&mut app, KeyCode::Up);
    assert_eq!(app.list.selected, 0);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Down);
    assert_eq!(app.list.selected, 2);
    press(&mut app, KeyCode::End);
    press(&mut app, KeyCode::Down);
    assert_eq!(app.list.selected, last);
    press(&mut app, KeyCode::PageUp);
    assert_eq!(app.list.selected, last.saturating_sub(app.list.page));
    // The wheel moves the list when the pointer is over it.
    press(&mut app, KeyCode::Home);
    screen(&mut app);
    mouse(&mut app, MouseEventKind::ScrollDown, 20, 12);
    assert_eq!(app.list.selected, 3);
    mouse(&mut app, MouseEventKind::ScrollUp, 20, 12);
    mouse(&mut app, MouseEventKind::ScrollUp, 20, 12);
    assert_eq!(app.list.selected, 0);
}

/// A building's partners: what the rack spells, then the near misses.
#[test]
fn partners_of_a_building() {
    let mut app = fixture_app();
    type_text(&mut app, "soupnewfry");
    select(&mut app, "soup");
    app.update_partners();
    let partners = app.partner_data().unwrap();
    let order: Vec<&str> = partners.order.iter().map(|&id| word_of(&app, id)).collect();
    // FRY outranks NEW on rating; BURN lacks one letter, HOT two.
    assert_eq!(order, ["fry", "new", "burn", "hot"]);
    let status: Vec<Status> = (0..4).map(|n| partners.status(n)).collect();
    assert_eq!(status, [Status::Playable, Status::Playable, Status::Unplayable, Status::Unplayable]);
    assert_eq!(partners.counts(), " Playable: 2  Unplayable: 2  Restricted: 0  Total: 4 ");
    assert_eq!(partners.fraction(id_of(&app, "fry")), 1.0);

    // A word without partners has an empty box, not a stale one.
    ctrl(&mut app, 'u');
    select(&mut app, "tin");
    app.update_partners();
    assert!(app.partner_data().unwrap().order.is_empty());
}

/// A level's rules move partners it forbids to the end.
#[test]
fn partners_a_level_forbids() {
    let mut app = fixture_app();
    app.load_level("drillabilities", false);
    type_text(&mut app, "minefry");
    select(&mut app, "mine");
    app.update_partners();
    let partners = app.partner_data().unwrap();
    let order: Vec<&str> = partners.order.iter().map(|&id| word_of(&app, id)).collect();
    // Neither OLD nor RETAIN ends with a vowel.
    assert_eq!(order, ["retain", "old"]);
    assert_eq!((partners.status(0), partners.status(1)), (Status::Restricted, Status::Restricted));
}

#[test]
fn building_a_word() {
    let mut app = fixture_app();
    type_text(&mut app, "soupnewfry");
    select(&mut app, "soup");
    click(&mut app, "Enter Build");
    assert_eq!(app.built.used, [id_of(&app, "soup")]);
    // Its letters leave the rack.
    assert_eq!((app.inputs.letters.as_str(), listed(&app)), ("NEWFRY", vec!["fry", "new"]));

    // Mods now show the bonus they get on what's built.
    select(&mut app, "fry");
    let shown = screen(&mut app);
    assert!(shown.contains("Bonus") && shown.contains('\u{2b51}'), "{shown}");
    assert!(shown.contains("SEMANTIC BONUSES: FRY \u{2192} SOUP (+50%)"), "{shown}");
    // A mod's partners are buildings, with the built one first.
    let partners = app.partner_data().unwrap();
    assert_eq!((partners.built, partners.status(0)), (1, Status::Built));
    assert_eq!(partners.order.first(), Some(&id_of(&app, "soup")));

    // And the other way: with a mod built, the buildings it would boost are starred.
    press(&mut app, KeyCode::Enter);
    let (fry, soup, fire) = (id_of(&app, "fry"), id_of(&app, "soup"), id_of(&app, "fire"));
    assert_eq!(app.built.used, [soup, fry]);
    assert_eq!(app.built.fits[&fire], [Fit { partner: fry, fraction: 1.0 }]);
    assert_eq!(app.built.fits[&soup], [Fit { partner: fry, fraction: 1.0 }]);
    assert_eq!(app.built.fits[&fry], [Fit { partner: soup, fraction: 1.0 }]);
    assert!(!app.built.fits.contains_key(&id_of(&app, "tin")));
}

#[test]
fn sort_modal() {
    let mut app = fixture_app();
    ctrl(&mut app, 'k');
    assert_eq!(app.popup, Some(Popup::View));
    insta::assert_snapshot!(screen(&mut app));
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    assert_eq!((app.popup, Some(app.sort)), (None, SORTS.get(1).copied()));

    // The order turns round: the list is the same one, from its other end.
    let was: Vec<String> = listed(&app).into_iter().map(str::to_string).collect();
    ctrl(&mut app, 'k');
    click(&mut app, "[ ] Reverse order");
    assert!(app.reverse && screen(&mut app).contains("[\u{2713}] Reverse order"));
    press(&mut app, KeyCode::Esc);
    assert!(screen(&mut app).contains("(reversed)"));
    let mut now: Vec<String> = listed(&app).into_iter().map(str::to_string).collect();
    now.reverse();
    assert_eq!(now, was);
    ctrl(&mut app, 'k');
    press(&mut app, KeyCode::End);
    for _ in 0..SORTS.len() {
        press(&mut app, KeyCode::Down);
    }
    press(&mut app, KeyCode::Enter);
    assert!(!app.reverse && app.popup.is_none());

    // Words with a bonus on a used word are the search's to ask for, not the order's.
    ctrl(&mut app, 'k');
    assert!(!screen(&mut app).contains("with a bonus"));
    press(&mut app, KeyCode::Esc);
    app.search.bonus = true;
    app.refresh();
    assert_eq!(app.list.total, 0);
    let soup = id_of(&app, "soup");
    app.build(soup);
    assert!(screen(&mut app).contains("Search: Bonus with a used word"));
    app.perform(Action::SetSort(Sort::Alpha));
    let mut got = listed(&app);
    got.sort_unstable();
    assert_eq!(got, ["burn", "fry", "hot", "new"]);
}

#[test]
fn word_modal() {
    let mut app = fixture_app();
    type_text(&mut app, "soupnewfry");
    select(&mut app, "soup");
    fn open(app: &App) -> Option<&str> {
        app.word
            .as_ref()
            .filter(|_| app.popup == Some(Popup::Word))
            .and_then(word::WordModal::unit)
            .map(|id| word_of(app, id))
    }
    // A partner in the box under Details opens that word's modal.
    let (column, row) = find_all(&mut app, &format!("{:<16} MOD", "NEW")).pop().unwrap();
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), column + 1, row);
    assert_eq!(open(&app), Some("new"));
    let shown = screen(&mut app);
    insta::assert_snapshot!(shown);
    assert!(
        shown.contains(" NEW ") && shown.contains(" Rack splits ") && shown.contains(" Semantic Bonuses "),
        "{shown}"
    );
    // A split in the modal turns the modal to it, and a word of the split to that word; no second one opens.
    click(&mut app, "SOUP FRY NEW");
    assert!(open(&app).is_none() && screen(&mut app).contains(" Rack split "));
    click(&mut app, "FRY (mod)");
    assert_eq!(open(&app), Some("fry"));
    // A partner does the same.
    click(&mut app, "STONE");
    assert_eq!(open(&app), Some("stone"));
    assert!(screen(&mut app).contains("No splits."));
    // Nothing is built from here: the modal is for looking.
    press(&mut app, KeyCode::Enter);
    assert!(app.built.used.is_empty() && app.popup.is_none());

    // The word in Details opens it too, though it is the one selected.
    click(&mut app, "SOUP (harvester)");
    assert_eq!(open(&app), Some("soup"));
    press(&mut app, KeyCode::Esc);
    // A click on the word list only selects.
    click(&mut app, "FORE ");
    assert_eq!((app.popup, app.selected_id().map(|id| word_of(&app, id))), (None, Some("fore")));
    select(&mut app, "soup");

    // The splits under Details: a row opens its split, on a word of it too.
    app.on_key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
    let (column, row) = find_all(&mut app, "SOUP FRY NEW").pop().unwrap();
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), column + 9, row);
    assert!(open(&app).is_none() && screen(&mut app).contains(" Rack split "));
    press(&mut app, KeyCode::Esc);

    // Rack mode: the list selects, the words in Details open.
    ctrl(&mut app, 's');
    click(&mut app, "SOUP FRY NEW");
    assert_eq!(app.popup, None);
    click(&mut app, "FRY (mod)");
    assert_eq!(open(&app), Some("fry"));
}

#[test]
fn used_words_modal() {
    let mut app = fixture_app();
    type_text(&mut app, "newfry");
    ctrl(&mut app, 't');
    // Starting words are typed straight in, whatever the filters say. Unknown words are not added.
    type_text(&mut app, "qqqq");
    press(&mut app, KeyCode::Enter);
    assert!(app.built.used.is_empty() && app.popup == Some(Popup::Used));
    ctrl(&mut app, 'u');
    type_text(&mut app, "stone");
    press(&mut app, KeyCode::Enter);
    type_text(&mut app, "soup");
    press(&mut app, KeyCode::Enter);
    let (stone, soup) = (id_of(&app, "stone"), id_of(&app, "soup"));
    assert_eq!((app.built.used.as_slice(), app.used_modal.cursor), ([stone, soup].as_slice(), 1));
    // They take nothing off the rack.
    assert_eq!(app.inputs.letters, "NEWFRY");
    insta::assert_snapshot!(screen(&mut app));

    // Backspace only edits the box: with the box empty it leaves the list alone.
    type_text(&mut app, "ax");
    for _ in 0..4 {
        press(&mut app, KeyCode::Backspace);
    }
    assert_eq!((app.used_modal.input.as_str(), app.built.used.len()), ("", 2));
    press(&mut app, KeyCode::Left);
    press(&mut app, KeyCode::Delete);
    assert_eq!(app.built.used, [soup]);
    click(&mut app, "Close Esc");
    // A level starts with nothing built.
    app.load_level("banana", false);
    assert!(app.built.used.is_empty() && app.undo.is_empty());
    ctrl(&mut app, 't');
    type_text(&mut app, "soup");
    press(&mut app, KeyCode::Enter);
    ctrl(&mut app, 'x');
    assert!(app.built.used.is_empty() && app.built.fits.is_empty());
}

#[test]
fn loadout() {
    let mut app = fixture_app();
    assert!(!screen(&mut app).contains("Loadout ("));
    ctrl(&mut app, 'd');
    assert_eq!(app.popup, Some(Popup::Loadout));
    // What is typed narrows the list to pick from: only buildings, and of
    // those only the unlocked ones, since the save says which they are.
    for word in ["fry", "qqq", "banana", "soup", "stone"] {
        ctrl(&mut app, 'u');
        type_text(&mut app, word);
        screen(&mut app);
        press(&mut app, KeyCode::Enter);
    }
    let (soup, stone) = (id_of(&app, "soup"), id_of(&app, "stone"));
    assert_eq!(app.built.loadout, [soup, stone]);
    // Used words that are only the loadout follow it.
    assert_eq!(app.built.used, [soup, stone]);
    // Enter on one already in takes it out again; a click does the same.
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.built.loadout, [soup]);
    let shown = screen(&mut app);
    assert!(shown.contains("Loadout (1/5)") && shown.contains("Buildings: 1"), "{shown}");
    // The one in the modal's list, not the word list's behind it.
    let (column, row) = find_all(&mut app, "STONE").into_iter().max_by_key(|at| at.0).unwrap();
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), column + 1, row);
    assert_eq!(app.built.loadout, [soup, stone]);
    ctrl(&mut app, 'u');
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.popup, None);
    assert!(screen(&mut app).contains("Used (2): SOUP  STONE"));
    // It gives bonuses like anything built, and starts the next level.
    assert!(!app.built.best.is_empty());
    type_text(&mut app, "fry");
    select(&mut app, "fry");
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.built.used.len(), 3);
    // More is in use than the loadout: a level asks before it clears that.
    let load = |app: &mut App, answer: KeyCode| {
        ctrl(app, 'l');
        ctrl(app, 'u');
        type_text(app, "banana");
        press(app, KeyCode::Enter);
        assert!(screen(app).contains("Clear used words?"));
        press(app, answer);
    };
    load(&mut app, KeyCode::Esc);
    assert_eq!((app.level.is_some(), app.popup, app.built.used.len()), (false, Some(Popup::Level), 3));
    press(&mut app, KeyCode::Esc);
    load(&mut app, KeyCode::Char('k'));
    assert_eq!((app.level.is_some(), app.popup, app.built.used.len()), (true, None, 3));
    load(&mut app, KeyCode::Enter);
    assert_eq!((app.built.loadout.len(), app.built.used.clone()), (2, app.starting(app.level.as_ref())));
    // Nothing but the loadout in use: no question.
    ctrl(&mut app, 'l');
    ctrl(&mut app, 'x');
    assert_eq!((app.level.is_some(), app.popup, app.confirm_level.is_some()), (false, None, false));
    app.load_level("banana", false);

    // From the level's modal, and back to it.
    ctrl(&mut app, 'l');
    assert!(screen(&mut app).contains("Loadout (2/5): SOUP  STONE"));
    ctrl(&mut app, 'd');
    // Left and right step through the slots; Delete empties the one it is on.
    press(&mut app, KeyCode::Left);
    press(&mut app, KeyCode::Delete);
    assert_eq!(app.built.loadout, [stone]);
    // The advanced search narrows the list too, and comes back here.
    ctrl(&mut app, 'r');
    assert_eq!(app.popup, Some(Popup::Search));
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.popup, Some(Popup::Loadout));
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.popup, Some(Popup::Level));
    press(&mut app, KeyCode::Esc);
    ctrl(&mut app, 'd');
    ctrl(&mut app, 'x');
    assert!(app.built.loadout.is_empty() && app.built.best.is_empty());
}

/// The list's cursor is the list's: what a modal does to the loadout or the
/// used words leaves it on its word. Only a new question takes it to the top.
#[test]
fn the_cursor_stays_through_what_modals_do() {
    let mut app = fixture_app();
    for _ in 0..3 {
        press(&mut app, KeyCode::Down);
    }
    let on = app.selected_id();
    ctrl(&mut app, 'd');
    type_text(&mut app, "soup");
    screen(&mut app);
    // In, and out again.
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.built.loadout, [id_of(&app, "soup")]);
    assert_eq!((app.list.selected, app.selected_id()), (3, on));
    press(&mut app, KeyCode::Enter);
    assert!(app.built.loadout.is_empty());
    assert_eq!((app.list.selected, app.selected_id()), (3, on));
    press(&mut app, KeyCode::Esc);
    // The used words' modal: one added, then all cleared.
    ctrl(&mut app, 't');
    type_text(&mut app, "stone");
    press(&mut app, KeyCode::Enter);
    ctrl(&mut app, 'x');
    press(&mut app, KeyCode::Esc);
    assert_eq!((app.list.selected, app.selected_id()), (3, on));
    // A new order is a new list.
    app.perform(Action::SetSort(Sort::Alpha));
    assert_eq!(app.list.selected, 0);
}

#[test]
fn undoing_a_build() {
    let mut app = fixture_app();
    type_text(&mut app, "soupnewfry");
    select(&mut app, "soup");
    press(&mut app, KeyCode::Enter);
    select(&mut app, "fry");
    press(&mut app, KeyCode::Enter);
    assert_eq!((app.inputs.letters.as_str(), app.built.used.len()), ("NEW", 2));
    // Letters typed since stay; the word's own come back.
    type_text(&mut app, "x");
    ctrl(&mut app, 'z');
    assert_eq!(
        (app.inputs.letters.as_str(), app.built.used.as_slice()),
        ("NEWXFRY", [id_of(&app, "soup")].as_slice())
    );
    ctrl(&mut app, 'z');
    assert_eq!((app.inputs.letters.as_str(), app.built.used.len()), ("NEWXFRYSOUP", 0));
    assert!(app.built.fits.is_empty());
    // Nothing left to undo.
    ctrl(&mut app, 'z');
    assert_eq!(app.inputs.letters, "NEWXFRYSOUP");

    // A word removed by hand is not Undo's to take back.
    select(&mut app, "soup");
    press(&mut app, KeyCode::Enter);
    ctrl(&mut app, 't');
    press(&mut app, KeyCode::Delete);
    press(&mut app, KeyCode::Esc);
    ctrl(&mut app, 'z');
    assert_eq!((app.inputs.letters.as_str(), app.built.used.len()), ("NEWXFRY", 0));
}

#[test]
fn ctrl_c_asks_before_quitting() {
    let mut app = fixture_app();
    ctrl(&mut app, 'l');
    ctrl(&mut app, 'c');
    assert!(app.confirm_quit && !app.quit);
    assert!(screen(&mut app).contains("Are you sure?"));
    // Anything but yes carries on, with what was open still open.
    press(&mut app, KeyCode::Esc);
    assert!(!app.confirm_quit && !app.quit && app.popup == Some(Popup::Level));
    ctrl(&mut app, 'c');
    click(&mut app, "Cancel Esc");
    assert!(!app.confirm_quit && !app.quit);
    ctrl(&mut app, 'c');
    click(&mut app, "Quit Enter");
    assert!(app.quit);

    let mut app = fixture_app();
    ctrl(&mut app, 'c');
    press(&mut app, KeyCode::Enter);
    assert!(app.quit);
}

#[test]
fn editing_inside_a_text_box() {
    let alt = |app: &mut App, code| app.on_key(KeyEvent::new(code, KeyModifiers::ALT));
    let mut app = fixture_app();
    click(&mut app, "Condition");
    type_text(&mut app, "len >= 9 and doubled >= 2");
    assert_eq!(listed(&app), ["drillabilities"]);
    // Back three words, fix the number, and the list follows.
    for _ in 0..3 {
        alt(&mut app, KeyCode::Left);
    }
    press(&mut app, KeyCode::Left);
    press(&mut app, KeyCode::Backspace);
    type_text(&mut app, "6");
    assert_eq!(app.inputs.condition, "len >= 6 and doubled >= 2");
    assert_eq!(listed(&app), ["drillabilities", "banana"]);
    // Option-Backspace takes a word; Home and End still belong to the list.
    ctrl(&mut app, 'e');
    alt(&mut app, KeyCode::Backspace);
    alt(&mut app, KeyCode::Char('b'));
    type_text(&mut app, "<");
    assert_eq!(app.inputs.condition, "len >= 6 and <doubled >= ");
    press(&mut app, KeyCode::End);
    assert_eq!(app.list.selected, 1);
    // An Option letter that isn't an editing key types nothing.
    alt(&mut app, KeyCode::Char('q'));
    assert_eq!(app.inputs.condition, "len >= 6 and <doubled >= ");

    // The word boxes of the modals edit the same way.
    ctrl(&mut app, 'u');
    ctrl(&mut app, 'l');
    type_text(&mut app, "sop");
    press(&mut app, KeyCode::Left);
    type_text(&mut app, "u");
    assert_eq!(app.level_modal.input, "SOUP");
    ctrl(&mut app, 'x');
    assert!(app.level.is_none() && app.popup.is_none());
}

#[test]
fn help_scrolls() {
    let mut app = fixture_app();
    ctrl(&mut app, 'g');
    let top = screen_sized(&mut app, 100, 14);
    assert!(top.contains("Boxes") && top.contains("\u{25bc}") && top.contains("Close Esc"));
    assert!(!top.contains("Loadout ("));
    press(&mut app, KeyCode::End);
    let end = screen_sized(&mut app, 100, 14);
    // The tabs stay where they are while the text under them scrolls.
    assert!(end.contains("brought into each level") && !end.contains("Boxes"), "{end}");
    assert!(end.contains("Overview   Navigation   Search   About") && end.contains("Close Esc"));
    press(&mut app, KeyCode::PageUp);
    mouse(&mut app, MouseEventKind::ScrollUp, 40, 6);
    for _ in 0..40 {
        press(&mut app, KeyCode::Up);
    }
    assert_eq!(screen_sized(&mut app, 100, 14), top);
    assert_eq!(app.popup, Some(Popup::Help));

    // The arrows and a click turn the tabs.
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Right);
    assert!(screen(&mut app).contains("Stat columns"));
    click(&mut app, "About");
    assert!(screen(&mut app).contains("Please use responsibly"));
    // A row of Navigation does what its key does.
    click(&mut app, "Navigation");
    click(&mut app, "Used words");
    assert_eq!(app.popup, Some(Popup::Used));
}

/// Shift and the arrows scroll the Details pane from the keyboard.
#[test]
fn details_scroll_by_keyboard() {
    let shift = |app: &mut App, code| app.on_key(KeyEvent::new(code, KeyModifiers::SHIFT));
    let mut app = fixture_app();
    select(&mut app, "soup");
    let top = screen_sized(&mut app, 100, 21);
    assert!(top.contains("\u{25bc}") && top.contains("HARVESTS"), "{top}");
    shift(&mut app, KeyCode::Down);
    shift(&mut app, KeyCode::Down);
    let down = screen_sized(&mut app, 100, 21);
    assert!(
        !down.contains("HARVESTS")
            && app.list.selected == listed(&app).iter().position(|w| *w == "soup").unwrap()
    );
    shift(&mut app, KeyCode::Up);
    shift(&mut app, KeyCode::Up);
    assert_eq!(screen_sized(&mut app, 100, 21), top);
    // At the end of the text there is no more to say there is.
    for _ in 0..40 {
        shift(&mut app, KeyCode::Down);
    }
    let end = screen_sized(&mut app, 100, 30);
    assert!(end.contains("\u{25b2}") && !end.contains("\u{25bc}"), "{end}");
}

/// Option with up or down is a page of the list, Command either end of it.
#[test]
fn option_and_command_move_far() {
    let with = |app: &mut App, code, modifiers| app.on_key(KeyEvent::new(code, modifiers));
    let mut app = fixture_app();
    screen_sized(&mut app, 100, 16);
    let (page, last) = (app.list.page, app.list.ids.len() - 1);
    assert!(page < last);
    with(&mut app, KeyCode::Down, KeyModifiers::ALT);
    assert_eq!(app.list.selected, page);
    with(&mut app, KeyCode::Down, KeyModifiers::SUPER);
    assert_eq!(app.list.selected, last);
    with(&mut app, KeyCode::Up, KeyModifiers::ALT);
    assert_eq!(app.list.selected, last - page);
    with(&mut app, KeyCode::Up, KeyModifiers::SUPER);
    assert_eq!((app.list.selected, app.inputs.letters.as_str()), (0, ""));
}

/// Without a rack the list is the same after a build: its cursor stays put.
#[test]
fn building_without_a_rack_keeps_the_cursor() {
    let mut app = fixture_app();
    for _ in 0..3 {
        press(&mut app, KeyCode::Down);
    }
    press(&mut app, KeyCode::Enter);
    assert_eq!((app.list.selected, app.built.used.len()), (3, 1));
    // The same when the search waits for a run of keys to end.
    app.hold();
    press(&mut app, KeyCode::Enter);
    app.settle();
    assert_eq!((app.list.selected, app.built.used.len()), (3, 2));
    // With a rack the letters are spent, and the list starts again from its top.
    type_text(&mut app, "soupnewfry");
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.list.selected, 0);
}

/// A rack too long for its row of tiles says so at the end that is cut off,
/// in orange when a letter the selected word takes is out of sight there. The
/// wheel, turned sideways, shows the rest and leaves the cursor where it was.
#[test]
fn a_long_rack_is_cut_off() {
    let mut app = fixture_app();
    type_text(&mut app, &format!("soup{}", "z".repeat(20)));
    select(&mut app, "soup");
    let draw = |app: &mut App| {
        let mut terminal = Terminal::new(TestBackend::new(80, 30)).unwrap();
        terminal.draw(|f| app.draw(f)).unwrap();
        let buffer = terminal.backend().buffer().clone();
        let edge = |x: u16| (buffer[(x, 1)].symbol().to_string(), buffer[(x, 1)].bg);
        (edge(0), edge(74), terminal.get_cursor_position().unwrap())
    };
    // Fifteen tiles of five, and the cursor on the place after the last.
    let (left, right, cursor) = draw(&mut app);
    assert_eq!(left, ("\u{25c0}".to_string(), super::theme::ORANGE));
    assert_eq!((right.0.as_str(), cursor), ("\u{2502}", ratatui::layout::Position::new(77, 1)));
    for _ in 0..30 {
        mouse(&mut app, MouseEventKind::ScrollLeft, 10, 1);
    }
    let (left, right, _) = draw(&mut app);
    assert_eq!(
        (left.0.as_str(), right),
        ("\u{2502}", ("\u{25b6}".to_string(), ratatui::style::Color::DarkGray))
    );
    assert_eq!(app.inputs.letters.view(15).cursor, None);
    // Typing brings the cursor, and the end it is at, back into view.
    type_text(&mut app, "q");
    let (left, _, cursor) = draw(&mut app);
    assert_eq!((left.0.as_str(), cursor.x), ("\u{25c0}", 77));
    // A text box turns the same way, with Shift where the wheel only goes up and down.
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Tab);
    type_text(&mut app, &format!("len > 3 {}", "and len > 3 ".repeat(12)));
    let (column, row) = find(&mut app, " Condition ");
    let shown = |app: &mut App| screen(app).lines().nth(row + 1).unwrap().to_string();
    assert!(!shown(&mut app).contains("\u{2502}len > 3 and len"), "{}", shown(&mut app));
    for _ in 0..80 {
        let (column, row) = (u16::try_from(column + 5).unwrap(), u16::try_from(row + 1).unwrap());
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::ScrollUp,
            column,
            row,
            modifiers: KeyModifiers::SHIFT,
        });
    }
    assert!(shown(&mut app).contains("\u{2502}len > 3 and len"), "{}", shown(&mut app));
}

#[test]
fn condition_box() {
    let mut app = fixture_app();
    click(&mut app, "Condition");
    type_text(&mut app, "doubled >= 2");
    assert_eq!(listed(&app), ["drillabilities", "banana"]);
    // A half-typed condition says so on its box, and the list keeps the last good search.
    type_text(&mut app, " and");
    assert!(app.list.error.is_some());
    assert_eq!(listed(&app), ["drillabilities", "banana"]);
    let shown = screen(&mut app);
    let under_box = shown.lines().nth(5).unwrap();
    assert!(under_box.contains("rror") && !shown.contains("Search failed"), "{shown}");
    type_text(&mut app, " len > 6");
    assert!(app.list.error.is_none() && listed(&app) == ["drillabilities"]);
    ctrl(&mut app, 'u');
    assert!(app.list.error.is_none() && app.list.total == app.db.len());
}

#[test]
fn missing_letters() {
    let mut app = fixture_app();
    type_text(&mut app, "retin");
    assert_eq!(listed(&app), ["tin"]);
    assert!(!list_headings(&mut app).contains("Need"));
    click(&mut app, "Off by");
    type_text(&mut app, "1");
    assert!(listed(&app).contains(&"retina") && !listed(&app).contains(&"stone"));
    // The Need column says which letter.
    assert!(list_headings(&mut app).contains("Need"));
    let shown = screen(&mut app);
    assert!(shown.lines().any(|line| line.contains("RETINA") && line.contains(" A ")), "{shown}");
    // The allowance is one digit: typing another replaces it.
    type_text(&mut app, "2");
    assert_eq!(app.inputs.missing, "2");
    assert!(listed(&app).contains(&"stone"));
}

#[test]
fn details_open_the_words_level() {
    let mut app = fixture_app();
    let word = app.unit(app.selected_id().unwrap()).word.to_uppercase();
    // The first on screen is the one under Details; the footer's is below it.
    let (column, row) = find_all(&mut app, " Level ")[0];
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), column + 1, row);
    assert_eq!((app.popup, app.level_modal.input.as_str()), (Some(Popup::Level), word.as_str()));
    // Nothing is loaded until asked for.
    assert!(app.level.is_none());
}

/// A building's letter in a split's details has the building's color.
#[test]
fn split_details_color_the_letters() {
    let mut app = fixture_app();
    type_text(&mut app, "stonefry");
    ctrl(&mut app, 's');
    app.update_partners();
    let mut terminal = Terminal::new(TestBackend::new(150, 36)).unwrap();
    terminal.draw(|f| app.draw(f)).unwrap();
    let buffer = terminal.backend().buffer();
    let colors: std::collections::HashSet<_> = (0..36)
        .flat_map(|y| (78..150).map(move |x| (x, y)))
        .filter(|&at| ["\u{2580}", "\u{2584}", "\u{2588}"].contains(&buffer[at].symbol()))
        .map(|at| buffer[at].fg)
        .collect();
    assert!(
        !colors.is_empty() && colors.iter().all(|c| matches!(c, ratatui::style::Color::Rgb(..))),
        "{colors:?}"
    );
}

/// The used words and the loadout are tiles, or tables once Options says so.
#[test]
fn grid_view() {
    let mut app = fixture_app();
    for word in ["stone", "fry"] {
        ctrl(&mut app, 'u');
        type_text(&mut app, word);
        select(&mut app, word);
        press(&mut app, KeyCode::Enter);
    }
    // The used words are tiles: a building's letter, a modifier's dot, and no table.
    ctrl(&mut app, 't');
    let tiles = screen(&mut app);
    assert!(
        tiles.contains(" Used words (2) ") && tiles.contains("\u{2584}\u{2588}\u{2588}\u{2584}"),
        "{tiles}"
    );
    // The word under the cursor is told in full beside them.
    press(&mut app, KeyCode::Right);
    let beside = screen(&mut app);
    assert!(beside.contains(" Details \u{2197} ") && beside.contains("+19 Dmg"), "{beside}");
    let (column, row) = find_all(&mut app, "\u{2502} STONE ")[0];
    // A click on a tile puts the cursor on it and opens its word, which closes back here.
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), column + 3, row);
    assert_eq!((app.used_modal.cursor, app.popup), (0, Some(Popup::Word)));
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.popup, Some(Popup::Used));
    // So does Enter, and the button that says so.
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.popup, Some(Popup::Word));
    press(&mut app, KeyCode::Esc);
    click(&mut app, "Details Enter");
    assert_eq!(app.popup, Some(Popup::Word));
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Esc);

    // Options: each is a grid or a table.
    ctrl(&mut app, 'o');
    let options = screen(&mut app);
    assert!(options.contains("Used words") && options.matches("[\u{2713}] Grid").count() == 2, "{options}");
    assert!(!options.contains("Budget"), "{options}");
    for _ in 0..3 {
        press(&mut app, KeyCode::Down);
    }
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Esc);
    assert!(!app.grid_used && app.grid);
    ctrl(&mut app, 't');
    let listed = screen(&mut app);
    assert!(listed.contains("Rating") && !listed.contains("\u{2584}\u{2588}\u{2588}\u{2584}  "), "{listed}");
    assert!(listed.contains(" Details \u{2197} "), "{listed}");
    press(&mut app, KeyCode::Esc);
    ctrl(&mut app, 'o');
    click(&mut app, "] Table");
    press(&mut app, KeyCode::Esc);
    assert!(!app.grid);
    ctrl(&mut app, 'd');
    let table = screen(&mut app);
    assert!(table.contains(" Loadout (0/5) ") && table.contains("\u{2014}"), "{table}");
}

/// The grid is pages of tiles: left and right go through them all, up and down by the row.
#[test]
fn grid_pages() {
    let mut app = fixture_app();
    let all = app.list.ids.clone();
    app.built.used = all.iter().copied().take(11).collect();
    ctrl(&mut app, 't');
    // Room for two tiles by two beside the details, and arrows to turn the pages.
    let first = screen_sized(&mut app, 120, 28);
    let name = |app: &App, n: usize| format!("\u{2502} {} ", app.unit(app.built.used[n]).word.to_uppercase());
    assert_eq!(app.used_modal.across, 2);
    assert!(first.contains(&name(&app, 3)) && !first.contains(&name(&app, 4)), "{first}");
    assert!(first.contains(" \u{25b6} ") && !first.contains(" \u{25c0} "), "{first}");
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Right);
    assert_eq!(app.used_modal.cursor, 3);
    // Past the page's last tile is the next page's first.
    press(&mut app, KeyCode::Right);
    let second = screen_sized(&mut app, 120, 28);
    assert!(second.contains(&name(&app, 4)) && !second.contains(&name(&app, 3)), "{second}");
    assert!(second.contains(" \u{25b6} ") && second.contains(" \u{25c0} "), "{second}");
    assert!(second.contains(" 2/3 "), "{second}");
    // It lands on the row it left, and down from the bottom row goes nowhere.
    press(&mut app, KeyCode::Down);
    assert_eq!(app.used_modal.cursor, 6);
    // Left from the left edge is the page before, at its right edge.
    press(&mut app, KeyCode::Left);
    assert_eq!(app.used_modal.cursor, 3);
    press(&mut app, KeyCode::Left);
    press(&mut app, KeyCode::Left);
    assert_eq!(app.used_modal.cursor, 2);
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Right);
    assert_eq!(app.used_modal.cursor, 6);
    // The arrow turns the page too.
    let (column, row) = {
        let at = second.lines().position(|line| line.contains(" \u{25b6} ")).unwrap();
        let line = second.lines().nth(at).unwrap();
        (line.chars().take_while(|&c| c != '\u{25b6}').count(), at)
    };
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), column, row);
    assert_eq!(app.used_modal.cursor, 8);
    // Down from over a short last row goes to its end; up goes back a row.
    press(&mut app, KeyCode::Down);
    assert_eq!(app.used_modal.cursor, 10);
    press(&mut app, KeyCode::Up);
    assert_eq!(app.used_modal.cursor, 8);
    // With the room for them, all at once and no arrows.
    let whole = screen_sized(&mut app, 200, 50);
    assert_eq!(app.used_modal.across, 4);
    assert!(whole.contains(&name(&app, 0)) && whole.contains(&name(&app, 10)), "{whole}");
    assert!(!whole.contains(" \u{25b6} ") && !whole.contains(" \u{25c0} "), "{whole}");
    // With Option a page at a time, with Command to the first page or the last.
    let with = |app: &mut App, code, modifiers| app.on_key(KeyEvent::new(code, modifiers));
    screen_sized(&mut app, 120, 28);
    app.used_modal.cursor = 1;
    with(&mut app, KeyCode::Right, KeyModifiers::ALT);
    assert_eq!(app.used_modal.cursor, 5);
    with(&mut app, KeyCode::Right, KeyModifiers::SUPER);
    assert_eq!(app.used_modal.cursor, 9);
    with(&mut app, KeyCode::Left, KeyModifiers::ALT);
    assert_eq!(app.used_modal.cursor, 5);
    // Option with left or right as Ghostty sends it: Alt with B or F.
    with(&mut app, KeyCode::Char('b'), KeyModifiers::ALT);
    assert_eq!((app.used_modal.cursor, app.used_modal.input.as_str()), (1, ""));
    with(&mut app, KeyCode::Char('f'), KeyModifiers::ALT);
    assert_eq!(app.used_modal.cursor, 5);
    with(&mut app, KeyCode::Left, KeyModifiers::SUPER);
    assert_eq!(app.used_modal.cursor, 1);
    // Squeezed, the details narrow before they go, and the box to type in makes way for them.
    let skinny = screen_sized(&mut app, 70, 30);
    assert!(skinny.contains("\u{2510}\u{250c} Details \u{2197} "), "{skinny}");
    // Without them the word is told in a line, beside the page it is on.
    let bare = screen_sized(&mut app, 50, 30);
    let told = format!(" {}  ", app.unit(app.built.used[app.used_modal.cursor]).word.to_uppercase());
    assert!(!bare.contains(" Details \u{2197} "), "{bare}");
    assert!(bare.lines().any(|line| line.contains(&told) && line.contains("/")), "{bare}");
    press(&mut app, KeyCode::Esc);

    // The loadout's five slots are all in sight, laid out to suit the height.
    let buildings: Vec<UnitId> = all.into_iter().filter(|&id| app.unit(id).kind().is_building()).collect();
    app.built.loadout = buildings.into_iter().take(5).collect();
    ctrl(&mut app, 'd');
    for (width, height) in [(160, 40), (130, 26)] {
        let shown = screen_sized(&mut app, width, height);
        for &id in &app.built.loadout.clone() {
            let name = format!("\u{2502} {} ", app.unit(id).word.to_uppercase());
            assert!(shown.contains(&name), "{width}x{height} {name}\n{shown}");
        }
    }
    // Where they can't be, an arrow says there are more, and the cursor's page is the one shown.
    let cut = screen_sized(&mut app, 200, 20);
    assert!(cut.contains(" \u{25b6} "), "{cut}");
    for _ in 0..4 {
        press(&mut app, KeyCode::Right);
    }
    let last = format!("\u{2502} {} ", app.unit(app.built.loadout[4]).word.to_uppercase());
    let turned = screen_sized(&mut app, 200, 20);
    assert!(turned.contains(&last) && turned.contains(" \u{25c0} "), "{turned}");
}

/// A text box at rest: its border steps back, its name does not.
#[test]
fn resting_boxes_dim_only_the_border() {
    let mut app = fixture_app();
    app.update_partners();
    let mut terminal = Terminal::new(TestBackend::new(150, 36)).unwrap();
    terminal.draw(|f| app.draw(f)).unwrap();
    let buffer = terminal.backend().buffer();
    let dim = |x: u16| buffer[(x, 3)].modifier.contains(ratatui::style::Modifier::DIM);
    let row: String = (0..150).map(|x| buffer[(x, 3)].symbol()).collect();
    let name = u16::try_from(row.chars().position(|c| c == 'P').unwrap()).unwrap();
    assert!(row.contains("\u{250c} Pattern \u{2500}") && !dim(name) && dim(name + 10), "{row}");
}

#[test]
fn narrow_screens_stack_the_panes() {
    let mut app = fixture_app();
    let shown = screen_sized(&mut app, 68, 50);
    let row = |text: &str| shown.lines().position(|line| line.contains(text)).unwrap();
    assert!(row(" Words ") < row(" Details ") && row(" Details ") < row(" Semantic Bonuses "));
    // Every button is there, on as many lines as they take.
    assert!(shown.contains("^Q Quit") && shown.contains("^G Help"));
    // The rack keeps its tiles, skinny ones.
    type_text(&mut app, "soup");
    let tiled = screen_sized(&mut app, 68, 50);
    assert!(tiled.contains("\u{2502}S\u{2502}\u{2502}O\u{2502}"), "{tiled}");
}

#[test]
fn level_modal() {
    let mut app = fixture_app();
    click(&mut app, "^L Level");
    assert_eq!(app.popup, Some(Popup::Level));
    // A mod can't be a level: the game's own refusal, and Load does nothing.
    type_text(&mut app, "fine");
    assert!(screen(&mut app).contains("Sometimes a noun, but this word"));
    press(&mut app, KeyCode::Enter);
    assert!(app.level.is_none() && app.popup == Some(Popup::Level));

    // The preview follows the typing.
    ctrl(&mut app, 'u');
    type_text(&mut app, "drillabilities");
    let shown = screen(&mut app);
    for text in ["Abyssal", "Waves: 14", "Faction: Symbols", "Words must end with a vowel"] {
        assert!(shown.contains(text), "{text}");
    }
    insta::assert_snapshot!(shown);

    click(&mut app, "Load Enter");
    assert_eq!(app.popup, None);
    assert_eq!(app.level.as_ref().map(|l| l.word.as_str()), Some("DRILLABILITIES"));
    assert!(!app.list.ids.is_empty());
    assert!(listed(&app).iter().all(|word| word.ends_with(['a', 'e', 'i', 'o', 'u', 'y'])));
    // Clicking the level line reopens it with the current level showing.
    click(&mut app, "Level: DRILLABILITIES");
    assert_eq!((app.popup, app.level_modal.input.as_str()), (Some(Popup::Level), "DRILLABILITIES"));
    click(&mut app, "Clear level");
    assert!(app.level.is_none() && app.list.total == app.db.len());
}

#[test]
fn status_line_opens_modals() {
    let mut app = fixture_app();
    for (text, popup) in [("Sort: ", Popup::View), ("Search: ", Popup::Search)] {
        click(&mut app, text);
        assert_eq!(app.popup, Some(popup), "{text}");
        // A click outside a modal closes it.
        screen(&mut app);
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), 0, 0);
        assert_eq!(app.popup, None, "{text}");
    }
    ctrl(&mut app, 'g');
    assert_eq!(app.popup, Some(Popup::Help));
    insta::assert_snapshot!(screen(&mut app));
    press(&mut app, KeyCode::Char('x'));
    assert_eq!(app.popup, None);
    ctrl(&mut app, 'q');
    assert!(app.quit);
}

#[test]
fn advanced_search_by_mouse() {
    let mut app = fixture_app();
    click(&mut app, "^R Search");
    assert_eq!(app.popup, Some(Popup::Search));
    // The arrow to the right of a value raises it.
    let (_, row) = find(&mut app, "Min length");
    let column = screen(&mut app).lines().nth(row).unwrap().split('>').next().unwrap().chars().count();
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), column, row);
    assert_eq!(app.search.rules.min_len, 4);
    click(&mut app, "] Pierce");
    assert_eq!(app.search.stats, ["pierce"]);
    assert_eq!(app.search_text(), "len >= 4 AND \"pierce\" > 0");
    assert_eq!(listed(&app), ["fine", "fore"]);

    // Tick boxes and radio buttons.
    // A tick box steps from blank to must, to must not, and back.
    click(&mut app, "] Mod");
    assert_eq!(app.search.kinds, BTreeSet::from([WordKind::Mod]));
    click(&mut app, "] Mod");
    assert_eq!((app.search.kinds.len(), &app.search.kinds_not), (0, &BTreeSet::from([WordKind::Mod])));
    assert!(screen(&mut app).contains("[\u{2717}] Mod") && listed(&app).iter().all(|w| *w != "fine"));
    click(&mut app, "] Mod");
    assert!(app.search.kinds.is_empty() && app.search.kinds_not.is_empty());
    click(&mut app, ") Consonant");
    assert_eq!(app.search.rules.start, Edge::Consonant);
    click(&mut app, "] Wood");
    click(&mut app, "] Ore");
    assert_eq!(app.search.harvests, [Resource::Wood, Resource::Ore]);
    click(&mut app, "All unique letters");
    press(&mut app, KeyCode::Right);
    assert_eq!(app.search.rules.double, Double::Forbid);
    insta::assert_snapshot!(screen(&mut app));

    click(&mut app, "Copy ^Y");
    assert_eq!(app.copied, Some(app.search_text()));
    assert!(screen(&mut app).contains("Copied ^Y"));
    click(&mut app, "Reset");
    assert_eq!(app.search, Search::default());
    assert!(app.copied.is_none());
    click(&mut app, "Close Esc");
    assert_eq!((app.popup, app.list.total), (None, app.db.len()));
}

/// Pointing at a field and typing sets it: digits, a choice's first letter, or "a" for any.
#[test]
fn advanced_search_by_keyboard() {
    let mut app = fixture_app();
    ctrl(&mut app, 'r');
    hover(&mut app, "Max consonants");
    type_text(&mut app, "2");
    assert_eq!(app.search.max_consonants, Some(2));
    type_text(&mut app, "a");
    assert_eq!(app.search.max_consonants, None);
    hover(&mut app, "Min letter points");
    type_text(&mut app, "12");
    assert_eq!(app.search.rules.min_points, 12);
    type_text(&mut app, "a");
    assert_eq!(app.search.rules.min_points, 0);
    hover(&mut app, "Ends with");
    type_text(&mut app, "v");
    assert_eq!(app.search.rules.end, Edge::Vowel);
    type_text(&mut app, "a");
    assert_eq!(app.search.rules.end, Edge::Any);
    hover(&mut app, "Kind");
    type_text(&mut app, "tm");
    assert_eq!(app.search_text(), "kind IN ('tower', 'mod')");
    type_text(&mut app, "a");
    hover(&mut app, "Cursed");
    type_text(&mut app, "y");
    assert_eq!((app.search_text().as_str(), listed(&app)), ("cursed", vec!["dire"]));
    type_text(&mut app, "a");
    hover(&mut app, "Includes letter");
    type_text(&mut app, "x");
    assert_eq!((app.search.rules.required, listed(&app)), (Some(b'x'), vec!["axe"]));
    press(&mut app, KeyCode::Backspace);
    assert_eq!(app.search, Search::default());

    // The arrow keys walk the fields, then the grid of stats below them.
    for _ in 0..40 {
        press(&mut app, KeyCode::Up);
    }
    assert_eq!(app.form.cursor, search::SPLIT_ROWS);
    for _ in search::SPLIT_ROWS..search::SEARCH_ROWS - search::LEVEL_ROWS {
        press(&mut app, KeyCode::Down);
    }
    press(&mut app, KeyCode::Char(' '));
    assert_eq!(app.search.stats, app.store.search_stats.iter().take(1).cloned().collect::<Vec<_>>());
    press(&mut app, KeyCode::Left);
    press(&mut app, KeyCode::Up);
    assert_eq!(app.form.cursor, search::SEARCH_ROWS - search::LEVEL_ROWS - 1);
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.popup, None);
}

/// A level's rules show above the player's own, which are searched on top of them.
#[test]
fn advanced_search_under_a_level() {
    let mut app = fixture_app();
    app.load_level("drillabilities", false);
    app.search = Search { rules: Rules { min_len: 5, ..Rules::default() }, ..Search::default() };
    app.refresh();
    assert!(
        listed(&app).iter().all(|word| word.len() >= 5 && word.ends_with(['a', 'e', 'i', 'o', 'u', 'y']))
    );
    assert!(listed(&app).contains(&"retina"));
    ctrl(&mut app, 'r');
    let shown = screen(&mut app);
    assert!(shown.contains(" Level: ends with vowel") && shown.contains("<  5 "), "{shown}");
    assert_eq!(search_sql(&app.search), "len >= 5");
}

/// The Details letter shrinks, then goes, as the box narrows; text wraps around it.
#[test]
fn details_letter_sizes() {
    let mut app = fixture_app();
    type_text(&mut app, "stone");
    select(&mut app, "stone");
    let blocks = |app: &mut App, width: u16| {
        let shown = screen_sized(app, width, 36);
        let right = usize::from(width) * 52 / 100;
        let pane = shown
            .lines()
            .skip(if width < 70 { 7 } else { 10 })
            .take(13)
            .flat_map(|line| line.chars().skip(right));
        pane.filter(|&c| c == '\u{2588}').count()
    };
    let (wide, medium, narrow) = (blocks(&mut app, 150), blocks(&mut app, 84), blocks(&mut app, 70));
    assert!(wide > medium && medium > 0 && narrow == 0, "{wide} {medium} {narrow}");
}

/// Nothing panics when there is no room to draw in.
#[test]
fn tiny_terminals() {
    let mut app = fixture_app();
    type_text(&mut app, "soupnewfry");
    for (width, height) in [(1, 1), (10, 3), (20, 8), (40, 12), (150, 5)] {
        screen_sized(&mut app, width, height);
        // Each modal by its shortcut.
        for shortcut in "lroktdg".chars() {
            ctrl(&mut app, shortcut);
            assert!(app.popup.is_some(), "^{shortcut}");
            screen_sized(&mut app, width, height);
            press(&mut app, KeyCode::Esc);
        }
        // And a word's own, which has none.
        let soup = id_of(&app, "soup");
        app.open_word(soup);
        screen_sized(&mut app, width, height);
        press(&mut app, KeyCode::Esc);
    }
}

/// Without the semantic data the browser still works, and says what is missing.
#[test]
fn no_semantic_data() {
    let mut app = app_over(fixture(), Semantic::load);
    type_text(&mut app, "soup");
    select(&mut app, "soup");
    let shown = screen(&mut app);
    assert!(shown.contains("Semantic bonuses unavailable") && shown.contains("Unavailable"), "{shown}");
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.built.used.len(), 1);
    assert!(app.built.fits.is_empty());
}

/// The real dictionary: SOUP's partners, and FRY's once SOUP is built.
#[test]
#[ignore = "needs the installed game"]
fn game_partners() {
    let mut app = game_app();
    // Through the cache, as the browser does: from scratch takes minutes unoptimized.
    app.index.build_now(&app.db, true);
    type_text(&mut app, "soupnewfry");
    select(&mut app, "soup");
    app.update_partners();
    // Everything is listed; only what the rack can spell is playable.
    let partners = app.partner_data().unwrap();
    assert!(partners.order.len() > 300 && partners.playable > 0 && partners.playable < 40);
    let rack = app.rack().unwrap();
    for (n, &id) in partners.order.iter().enumerate() {
        let fits = app.db[id].counts.missing_from(&rack).is_empty();
        assert_eq!(partners.status(n) == Status::Playable, fits, "{}", word_of(&app, id));
    }
    let playable: Vec<&str> =
        partners.order.iter().take(partners.playable).map(|&id| word_of(&app, id)).collect();
    assert!(playable.contains(&"new") || playable.contains(&"fry"));

    // The wheel scrolls the pane under the pointer: the bonus box, not the word list.
    let (_, row) = find(&mut app, " Semantic Bonuses ");
    let before = app.list.selected;
    mouse(&mut app, MouseEventKind::ScrollDown, 120, row + 3);
    assert_eq!((app.bonus_box_offset, app.list.selected), (3, before));
    screen(&mut app);
    mouse(&mut app, MouseEventKind::ScrollUp, 120, row + 3);
    assert_eq!(app.bonus_box_offset, 0);
    mouse(&mut app, MouseEventKind::ScrollDown, 20, row);
    assert_eq!((app.bonus_box_offset, app.list.selected), (0, (before + 3).min(app.list.ids.len() - 1)));

    select(&mut app, "soup");
    press(&mut app, KeyCode::Enter);
    select(&mut app, "fry");
    assert!(screen(&mut app).contains("SEMANTIC BONUSES: FRY \u{2192} SOUP (+50%)"));
    press(&mut app, KeyCode::Enter);
    let (fry, rye, soup) = (id_of(&app, "fry"), id_of(&app, "rye"), id_of(&app, "soup"));
    assert_eq!(app.built.fits[&rye], [Fit { partner: fry, fraction: 1.0 }]);
    assert_eq!(app.built.fits[&soup], [Fit { partner: fry, fraction: 1.0 }]);
}

/// The level preview of DRILLABILITIES, checked against the game's own screen.
#[test]
#[ignore = "needs the installed game"]
fn game_level_preview() {
    let mut app = game_app();
    ctrl(&mut app, 'l');
    type_text(&mut app, "drillabilities");
    let shown = screen(&mut app);
    for text in ["Abyssal", "Waves: 14", "Faction: Symbols", "Words must end with a vowel", "848", "42.6"] {
        assert!(shown.contains(text), "{text}\n{shown}");
    }
    press(&mut app, KeyCode::Enter);
    // The save's loadout may not all be let in: go on without what isn't.
    if app.confirm_level.is_some() {
        assert!(screen(&mut app).contains("Loadout affected by mods"));
        press(&mut app, KeyCode::Enter);
    }
    assert!(app.level.is_some() && app.untouched());
    assert!(listed(&app).iter().all(|word| word.ends_with(['a', 'e', 'i', 'o', 'u', 'y'])));

    // One letter short of FINASTERIDE.
    app.load_level("", false);
    type_text(&mut app, "finastride");
    assert!(!listed(&app).contains(&"finasteride"));
    click(&mut app, "Off by");
    type_text(&mut app, "1");
    select(&mut app, "finasteride");
    assert!(screen(&mut app).lines().any(|line| line.contains("FINASTERIDE") && line.contains(" E ")));
}

/// Prints where the time goes.
#[test]
#[ignore = "a profile, not a check: run with --ignored --nocapture; needs the installed game"]
fn timings() {
    use std::time::Instant;
    let mut app = game_app();
    app.index.build_now(&app.db, true);
    let db = Arc::clone(&app.db);
    let sem = app.index.sem.clone().unwrap();
    let time = |label: &str, f: &mut dyn FnMut()| {
        let t = Instant::now();
        f();
        println!("{label:<40} {:>8.2} ms", t.elapsed().as_secs_f64() * 1000.0);
    };
    type_text(&mut app, "soupnewfryabcdet");
    for _ in 0..3 {
        time("refresh (rack search)", &mut || app.refresh());
    }
    for word in ["soup", "fry", "new", "sup", "soup", "fry"] {
        let id = db.get(word).unwrap().0;
        let mut map = HashMap::new();
        if db[id].kind().is_mod() {
            time(&format!("{word}: hosts_for"), &mut || {
                map = sem.hosts_for(&db, app.index.thresholds().unwrap(), word);
            });
        } else {
            time(&format!("{word}: mods_for"), &mut || map = sem.mods_for(&db, word));
        }
        println!("  {} partners", map.len());
        let filter = app.playable_filter();
        time(&format!("{word}: partner search"), &mut || {
            let key = PartnerKey::Word(id);
            app.store.set_partners(key, &map).unwrap();
            app.store.search(&db, &filter, Sort::Rating, Some(key), 1 << 30).unwrap();
        });
        app.list.ids = vec![id];
        app.list.selected = 0;
        app.partners = None;
        time(&format!("{word}: update_partners total"), &mut || app.update_partners());
    }
}

#[test]
fn short_windows_scroll_the_modals() {
    let mut app = fixture_app();
    let wheel = |app: &mut App, kind| mouse(app, kind, 40, 6);

    // The level preview: the unlocked building is below the fold.
    ctrl(&mut app, 'l');
    type_text(&mut app, "drillabilities");
    let top = screen_sized(&mut app, 100, 16);
    assert!(top.contains("Level Preview") && top.contains("\u{25bc}") && top.contains("Load Enter"));
    assert!(!top.contains("RANGE:"));
    wheel(&mut app, MouseEventKind::ScrollDown);
    assert!(!screen_sized(&mut app, 100, 16).contains("Level Preview"));
    for _ in 0..20 {
        press(&mut app, KeyCode::PageDown);
    }
    let end = screen_sized(&mut app, 100, 16);
    assert!(end.contains("RANGE:") && end.contains("Load Enter"), "{end}");
    press(&mut app, KeyCode::PageUp);
    press(&mut app, KeyCode::PageUp);
    wheel(&mut app, MouseEventKind::ScrollUp);
    press(&mut app, KeyCode::Up);
    assert_eq!(screen_sized(&mut app, 100, 16), top);
    // A tall window shows it all and says nothing of scrolling.
    assert!(!screen(&mut app).contains("\u{25bc}"));
    press(&mut app, KeyCode::Esc);

    // The advanced search: the page follows the cursor, and the wheel moves it too.
    ctrl(&mut app, 'r');
    let top = screen_sized(&mut app, 100, 12);
    assert!(top.contains("\u{25bc}") && top.contains("Reset") && !top.contains("Buffs"));
    let first = search::FIELDS.len() + app.store.search_stats.len();
    for _ in 0..first {
        press(&mut app, KeyCode::Down);
        let shown = screen_sized(&mut app, 100, 12);
        assert!(shown.contains("Reset"), "{shown}");
    }
    let end = screen_sized(&mut app, 100, 12);
    assert!(end.contains("Buffs") && !end.contains("Min length"), "{end}");
    for _ in 0..10 {
        wheel(&mut app, MouseEventKind::ScrollUp);
    }
    assert_eq!(screen_sized(&mut app, 100, 12).replace("Buffs", ""), top.replace("Buffs", ""));
    assert!(!screen_sized(&mut app, 150, 50).contains("\u{25bc}"));
}

/// The save shows in the list, in Details and in the advanced search.
#[test]
fn save_marks() {
    let mut app = fixture_app();
    select(&mut app, "soup");
    let shown = screen_sized(&mut app, 150, 56);
    let row = shown.lines().find(|line| line.contains("SOUP             HRV")).unwrap();
    assert!(row.contains("HRV \u{2665}\u{25cf}\u{2b51}"), "{row}");
    let fry = shown.lines().find(|line| line.contains("FRY              MOD")).unwrap();
    assert!(fry.contains("MOD \u{2665}\u{00b7} "), "{fry}");
    assert!(shown.contains("\u{2665} Favorite  \u{25cf} Unlocked  \u{2b51} Mastered"), "{shown}");
    // Its goals are all ticked; STONE has only its second.
    assert!(
        shown.contains("MASTERY:") && shown.contains("[\u{2713}] ") && !shown.contains("[ ] "),
        "{shown}"
    );
    select(&mut app, "stone");
    let shown = screen_sized(&mut app, 150, 56);
    assert!(shown.contains("\u{2b52} Partially mastered"), "{shown}");
    let ticks: Vec<&str> = shown
        .lines()
        .filter(|line| line.contains("] "))
        .filter(|l| l.contains("[\u{2713}] ") || l.contains("[ ] "))
        .collect();
    assert!(
        ticks.iter().filter(|line| line.contains("[\u{2713}] ")).count() <= 1 && !ticks.is_empty(),
        "{shown}"
    );
    // A mod has no goals.
    select(&mut app, "fry");
    assert!(!screen_sized(&mut app, 150, 56).contains("MASTERY:"));
    select(&mut app, "soup");

    // The Status boxes of the advanced search: a tick for must, a cross for must not.
    ctrl(&mut app, 'r');
    click(&mut app, "] Favorite");
    assert_eq!(listed(&app), ["fry", "soup"]);
    click(&mut app, "] Unlocked");
    click(&mut app, "] Unlocked");
    assert_eq!((app.search_text().as_str(), listed(&app)), ("NOT (unlocked) AND favorite", vec!["fry"]));
    let shown = screen(&mut app);
    assert!(shown.contains("[\u{2713}] Favorite") && shown.contains("[\u{2717}] Unlocked"), "{shown}");
    // By key: pointing at the row, a status's letter steps it.
    hover(&mut app, "Status");
    type_text(&mut app, "u");
    assert_eq!(app.search_text(), "favorite");
    type_text(&mut app, "k");
    assert_eq!(app.search.status.get(&crate::filter::Status::Known), Some(&true));
    click(&mut app, "] Partially mastered");
    assert_eq!(listed(&app).len(), 0);
    click(&mut app, "Reset");
    click(&mut app, "] Mastered");
    assert_eq!(listed(&app), ["soup"]);
    press(&mut app, KeyCode::Esc);
    assert!(screen(&mut app).contains("Search: Mastered"));
}

/// With only known words shown, nothing else appears anywhere: not in the list, not among partners.
#[test]
fn known_only() {
    let mut app = fixture_app();
    app.store.known_only = true;
    app.refresh();
    let mut got = listed(&app);
    got.sort_unstable();
    assert_eq!(got, ["fry", "new", "soup", "stone"]);
    select(&mut app, "soup");
    app.update_partners();
    let partners = app.partner_data().unwrap();
    let order: Vec<&str> = partners.order.iter().map(|&id| word_of(&app, id)).collect();
    // BURN and HOT also get a bonus on SOUP, but have never been played.
    assert_eq!(order, ["fry", "new"]);
    assert!(screen(&mut app).contains("Known only"));
}

/// The arrows of a number loop: right of "any" is the lowest value, left of the lowest is "any".
#[test]
fn advanced_search_values_loop() {
    let mut app = fixture_app();
    ctrl(&mut app, 'r');
    hover(&mut app, "Max vowels");
    press(&mut app, KeyCode::Right);
    assert_eq!(app.search.max_vowels, Some(0));
    press(&mut app, KeyCode::Left);
    assert_eq!(app.search.max_vowels, None);
    press(&mut app, KeyCode::Left);
    assert_eq!(app.search.max_vowels, Some(10));
    press(&mut app, KeyCode::Right);
    assert_eq!(app.search.max_vowels, None);
    hover(&mut app, "Min length");
    press(&mut app, KeyCode::Left);
    assert_eq!(app.search.rules.min_len, 15);
    press(&mut app, KeyCode::Right);
    assert_eq!(app.search.rules.min_len, 3);
}

#[test]
fn loadout_table() {
    let mut app = fixture_app();
    ctrl(&mut app, 'd');
    type_text(&mut app, "soup");
    press(&mut app, KeyCode::Enter);
    insta::assert_snapshot!(screen(&mut app));
}

/// As the window narrows the list gives up its numbers, then the stats; the word stays whole.
#[test]
fn columns_fold() {
    let mut app = fixture_app();
    let list = |app: &mut App, width: u16| -> String {
        let shown = screen_sized(app, width, 40);
        let row = shown.lines().find(|line| line.starts_with("\u{2502}DRILLABILITIES")).unwrap().to_string();
        let header = shown.lines().find(|line| line.starts_with("\u{2502}Word")).unwrap().to_string();
        // Only the list's half of the screen.
        let half = |line: String| line.chars().take(usize::from(width) * 52 / 100).collect::<String>();
        format!("{}\n{}", half(header), half(row))
    };
    let wide = list(&mut app, 150);
    assert!(wide.contains("Pts Rating") && wide.contains("Stats") && wide.contains("HP 140"), "{wide}");
    let narrower = list(&mut app, 80);
    assert!(
        !narrower.contains("Pts") && narrower.contains("Stats") && narrower.contains("TWR"),
        "{narrower}"
    );
    let narrow = list(&mut app, 50);
    assert!(
        !narrow.contains("Stats") && narrow.contains("DRILLABILITIES") && narrow.contains("TWR"),
        "{narrow}"
    );
}

/// Draws the README's pictures into `docs`, over the installed game and a
/// made-up save, so that nothing of the player's own shows.
#[test]
#[ignore = "writes docs/*.svg: run with --ignored; needs the installed game"]
fn readme_pictures() {
    let save = std::env::temp_dir().join(format!("babblecat-readme-{}", std::process::id()));
    std::fs::create_dir_all(&save).unwrap();
    let loadout = "DISHONESTY,FOOL,CLOWN,IMPOSTER,TRICKERY";
    let json = serde_json::json!({
        "keys": ["fav_dictionary", "sns_unlocked_v1", "sns_mastery_v3", "sns_last_loadout_v1"],
        "values": [
            "perfection\ntrickery\nprefect",
            format!("PERFECTION,PERFECTO,PREFECT,{loadout}"),
            "perfection:7,perfecto:3,dishonesty:7,clown:1,",
            loadout,
        ],
    });
    std::fs::write(save.join("save.json"), json.to_string()).unwrap();
    let known = "perfection\nperfecto\nperfect\nprefect\nreceipt\nfierce\npiefort\nprotect\nprice\nfire\n";
    std::fs::write(
        save.join("known_words.txt"),
        format!("{known}{}", loadout.to_lowercase().replace(',', "\n")),
    )
    .unwrap();
    let paths = crate::data::resolve(None).unwrap();
    let db = Db::load(GamePaths { save: Some(save.clone()), ..paths }).unwrap();
    let mut app = app_over(db, Semantic::load);
    app.index.build_now(&app.db, true);
    app.used_changed();

    let docs = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs");
    std::fs::create_dir_all(&docs).unwrap();
    let draw = |app: &mut App, name: &str| {
        app.update_partners();
        let mut terminal = Terminal::new(TestBackend::new(132, 46)).unwrap();
        terminal.draw(|f| app.draw(f)).unwrap();
        std::fs::write(docs.join(name), super::svg::picture(terminal.backend().buffer())).unwrap();
    };

    type_text(&mut app, "imperfectio");
    press(&mut app, KeyCode::Tab);
    type_text(&mut app, "1");
    select(&mut app, "perfection");
    draw(&mut app, "search.svg");

    // The level over an empty rack.
    app.inputs.letters.clear();
    app.inputs.missing.clear();
    app.refresh();
    ctrl(&mut app, 'l');
    type_text(&mut app, "underhandedness");
    draw(&mut app, "level.svg");
    press(&mut app, KeyCode::Esc);

    // Rack mode, on the split CHEATERS WIN, with PLAYER built for WIN to have a bonus on.
    app.built.used.push(id_of(&app, "player"));
    app.used_changed();
    app.inputs.letters.set("RSCEWINETAH");
    app.inputs.missing.clear();
    app.inputs.focus = Focus::Letters;
    ctrl(&mut app, 's');
    let wanted = [id_of(&app, "cheaters"), id_of(&app, "win")];
    let row = app.split.rows.iter().position(|split| {
        split.words.len() == wanted.len() && wanted.iter().all(|id| split.words.contains(id))
    });
    app.list.selected = row.expect("CHEATERS WIN is not among the splits listed");
    draw(&mut app, "rack.svg");
    std::fs::remove_dir_all(&save).ok();
}

/// Prints how long splitting a rack takes.
#[test]
#[ignore = "a profile, not a check: run with --ignored --nocapture; needs the installed game"]
fn split_timings() {
    use std::time::Instant;
    let mut app = game_app();
    app.split.on = true;
    for letters in ["PERFECTIO", "RSCEWINETAH", "SOUPNEWFRYABCDET", "RSCEWINETAHPERFECTIO"] {
        app.inputs.letters.set(letters);
        let t = Instant::now();
        app.refresh();
        let ours = t.elapsed().as_secs_f64() * 1000.0;
        println!(
            "{letters:<22} {ours:>9.1} ms  {} splits{}",
            app.list.total,
            if app.split.cut { " (cut short)" } else { "" }
        );
    }
}

/// Rack mode lists the ways to spend the rack on several words at once.
#[test]
fn rack_mode() {
    let mut app = fixture_app();
    type_text(&mut app, "soupnewfryx");
    ctrl(&mut app, 's');
    let names = |app: &App, row: usize| -> Vec<String> {
        app.split.rows[row].words.iter().map(|&id| word_of(app, id).to_string()).collect()
    };
    // SOUP, NEW and FRY leave the X; FORE takes letters each of them needs.
    assert_eq!((app.split.rows.len(), app.list.total), (2, 2));
    let first = (names(&app, 0), app.split.rows[0].left.as_str());
    assert_eq!(first, (vec!["soup".into(), "fry".into(), "new".into()], "X"));
    assert_eq!((names(&app, 1), app.split.rows[1].left.as_str()), (vec!["fore".into()], "NPSUWXY"));
    let shown = screen(&mut app);
    insta::assert_snapshot!(shown);
    // Both mods get a bonus on the building beside them: each card says with what.
    assert!(
        shown.contains("SEMANTIC BONUSES: FRY \u{2192} SOUP (+50%), NEW \u{2192} SOUP (+50%)"),
        "{shown}"
    );
    assert!(shown.contains("SEMANTIC BONUSES: FRY \u{2192} SOUP (+50%)"), "{shown}");
    assert!(!shown.contains("Semantic Bonuses"), "{shown}");

    // Without the X it uses every letter, which the advanced search can ask for.
    press(&mut app, KeyCode::Backspace);
    assert!(app.split.rows[0].perfect());
    assert!(screen(&mut app).contains("every letter used"));
    type_text(&mut app, "x");
    ctrl(&mut app, 'r');
    click(&mut app, "Rack");
    assert_eq!(app.form.tab, search::Tab::Rack);
    hover(&mut app, "Every letter used");
    type_text(&mut app, "y");
    assert!(app.split.rows.is_empty());
    type_text(&mut app, "a");
    // A cap on the words gives the pairs.
    hover(&mut app, "Max words");
    type_text(&mut app, "2");
    assert_eq!((app.split.rows.len(), app.split.rows[0].words.len()), (4, 2));
    ctrl(&mut app, 'x');
    assert_eq!(app.split.rows.len(), 2);
    press(&mut app, KeyCode::Esc);

    // What is searched for is asked of the split: one of its words must be it, not each.
    app.search.kinds.insert(WordKind::Mod);
    app.refresh();
    assert_eq!(names(&app, 0), ["soup", "fry", "new"]);
    app.search = Search::default();
    app.refresh();

    let soup_only: Vec<String> = app
        .store
        .search_stats
        .iter()
        .filter(|name| {
            let filter = Filter {
                search: Search { stats: vec![(*name).clone()], ..Search::default() },
                ..Filter::default()
            };
            let ids = app.store.search(&app.db, &filter, Sort::Alpha, None, 100).unwrap().ids;
            ids.contains(&id_of(&app, "soup")) && !ids.contains(&id_of(&app, "fry"))
        })
        .cloned()
        .collect();
    assert!(!soup_only.is_empty());
    app.search.stats = soup_only.into_iter().take(1).collect();
    app.refresh();
    assert_eq!(
        (app.split.rows.len(), names(&app, 0)),
        (1, vec!["soup".to_string(), "fry".into(), "new".into()])
    );
    // All of it of the one word: no mod has what only soup has.
    app.search.kinds.insert(WordKind::Mod);
    app.refresh();
    assert!(app.split.rows.is_empty());
    app.search = Search::default();
    app.refresh();

    // A cursed word in a split is counted in the list and named in Details.
    app.inputs.letters.set("DIREFRY");
    app.refresh();
    let shown = screen(&mut app);
    assert!(!shown.contains("Crs") && shown.contains("Cursed: 1") && shown.contains("CURSED"), "{shown}");
    app.inputs.letters.set("SOUPNEWFRYX");
    app.refresh();

    // Its own orders.
    ctrl(&mut app, 'k');
    let shown = screen(&mut app);
    assert!(shown.contains("Total points") && !shown.contains("Only words with a bonus"), "{shown}");
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    assert_eq!((app.split.sort, app.popup), (crate::split::SplitSort::Towers, None));
    assert_eq!(names(&app, 0), ["fore"]);
    press(&mut app, KeyCode::Down);

    // Enter builds every word of the split; each is undone on its own.
    press(&mut app, KeyCode::Enter);
    assert_eq!((app.built.used.len(), app.inputs.letters.as_str()), (3, "X"));
    assert!(app.split.rows.is_empty());
    ctrl(&mut app, 'z');
    assert_eq!(app.built.used.len(), 2);

    // And back to the words.
    ctrl(&mut app, 's');
    assert!(!app.split.on && !listed(&app).is_empty());
    assert!(screen(&mut app).contains("Semantic Bonuses"));
}

/// A run of keys, a paste say, is searched for once, when it ends.
#[test]
fn a_paste_is_one_search() {
    let mut app = fixture_app();
    let before = listed(&app).len();
    app.hold();
    type_text(&mut app, "soupnewfry");
    assert!(app.stale && listed(&app).len() == before);
    // A key that acts on the list has it searched first.
    press(&mut app, KeyCode::Down);
    assert!(!app.stale && listed(&app).len() < before);
    app.settle();
    assert!(!app.held);
}

/// The tiles of the rack's letters the selected word would take have an orange edge.
#[test]
fn rack_letters_in_use() {
    let mut app = fixture_app();
    type_text(&mut app, "soupnewfry");
    select(&mut app, "new");
    let backend = TestBackend::new(150, 36);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| app.draw(f)).unwrap();
    let buffer = terminal.backend().buffer();
    // A letter to a tile: the tile's edge is orange, the letter is not.
    let orange: String = (0..60u16)
        .filter_map(|x| buffer.cell((x, 1)))
        .filter(|cell| cell.fg == theme::ORANGE)
        .map(|cell| cell.symbol().to_string())
        .collect();
    assert_eq!(orange, "\u{2502}  \u{2502}".repeat(3));
    // Options: skinnier tiles, or the text box it was.
    ctrl(&mut app, 'o');
    click(&mut app, "Skinny tiles");
    press(&mut app, KeyCode::Esc);
    assert!(screen(&mut app).contains("\u{2502}S\u{2502}\u{2502}O\u{2502}"));
    ctrl(&mut app, 'o');
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Esc);
    assert!(screen(&mut app).contains("\u{250c} Rack \u{2500}"));
}

/// The box under Details turns over to the splits of the rack that use the selected word.
#[test]
fn splits_that_use_a_word() {
    let mut app = fixture_app();
    type_text(&mut app, "soupnewfryx");
    select(&mut app, "soup");
    let shown = screen(&mut app);
    assert!(shown.contains(" Semantic Bonuses  Splits ") && !shown.contains("SOUP - "), "{shown}");
    app.on_key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
    let shown = screen(&mut app);
    assert!(shown.contains("SOUP FRY NEW") && shown.contains("Total: 1"), "{shown}");
    let words = |app: &App| -> Vec<Vec<String>> {
        let rows = &app.split.beside.as_ref().unwrap().rows;
        rows.iter().map(|s| s.words.iter().map(|&id| word_of(app, id).to_string()).collect()).collect()
    };
    assert_eq!(words(&app), [["soup", "fry", "new"]]);
    // It follows the selection: FORE leaves nothing else to spell.
    select(&mut app, "fore");
    screen(&mut app);
    assert_eq!(words(&app), [["fore"]]);
    // And the rack.
    select(&mut app, "soup");
    type_text(&mut app, "hot");
    select(&mut app, "soup");
    screen(&mut app);
    assert!(words(&app).iter().all(|split| split.contains(&"soup".to_string())));
    assert!(words(&app).len() > 1);
    // A click on its name turns it back.
    click(&mut app, " Semantic Bonuses ");
    assert_eq!(app.split.side, word::TableKind::Bonuses);
}

/// The word modal goes back and forward through what it has shown, a split
/// has a modal of its own, and each table opens larger from its arrow.
#[test]
fn modal_history_racks_and_tables() {
    let mut app = fixture_app();
    type_text(&mut app, "soupnewfry");
    let ids = |app: &App, words: [&str; 3]| words.map(|word| id_of(app, word));
    let [soup, fry, new] = ids(&app, ["soup", "fry", "new"]);
    let shown = |app: &App| app.word.as_ref().and_then(word::WordModal::unit);
    app.open_word(soup);
    app.open_word(fry);
    app.open_word(new);
    // Left and right, or the buttons.
    press(&mut app, KeyCode::Left);
    assert_eq!(shown(&app), Some(fry));
    click(&mut app, "Back");
    assert_eq!(shown(&app), Some(soup));
    // At the oldest there is nowhere back to go: the button stays, and does nothing.
    press(&mut app, KeyCode::Left);
    let screen_now = screen(&mut app);
    assert!(shown(&app) == Some(soup) && screen_now.contains("Back") && screen_now.contains("Forward"));
    click(&mut app, "Back");
    assert_eq!((app.popup, shown(&app)), (Some(Popup::Word), Some(soup)));
    press(&mut app, KeyCode::Right);
    assert_eq!(shown(&app), Some(fry));
    // Something new takes the place of what was ahead.
    app.open_word(soup);
    press(&mut app, KeyCode::Right);
    assert_eq!(shown(&app), Some(soup));
    click(&mut app, "Forward");
    assert_eq!(shown(&app), Some(soup));
    press(&mut app, KeyCode::Left);
    press(&mut app, KeyCode::Left);
    assert_eq!(shown(&app), Some(soup));
    // Only the last hundred are kept.
    let modal = app.word.as_mut().unwrap();
    for _ in 0..120 {
        modal.remember(word::Shown::Word(fry, word::Tab::Details));
        modal.remember(word::Shown::Word(new, word::Tab::Details));
    }
    assert_eq!(modal.place(), (99, 100));
    press(&mut app, KeyCode::Esc);

    // A modal opened afresh remembers nothing of the last time.
    app.open_word(soup);
    assert_eq!(app.word.as_ref().unwrap().place(), (0, 1));
    // A row of splits opens the split, wherever on it the click lands: on a word too.
    let (column, row) = find_all(&mut app, "SOUP FRY NEW").pop().unwrap();
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), column + 6, row);
    let rack = screen(&mut app);
    assert!(shown(&app).is_none() && app.popup == Some(Popup::Word));
    assert!(
        rack.contains(" Rack split ") && rack.contains("3 words") && rack.contains("FRY (mod)"),
        "{rack}"
    );
    // Its words open, and back returns to it.
    click(&mut app, "FRY (mod)");
    assert_eq!(shown(&app), Some(fry));
    press(&mut app, KeyCode::Left);
    assert!(screen(&mut app).contains(" Rack split "));
    press(&mut app, KeyCode::Left);
    assert_eq!(shown(&app), Some(soup));

    // The arrow after a table's name turns the word to that table's tab: the same place been.
    let table = |app: &App| app.word.as_ref().and_then(word::WordModal::table);
    let arrows = find_all(&mut app, "\u{2197}");
    assert_eq!(arrows.len(), 2);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), arrows[0].0, arrows[0].1);
    let larger = screen(&mut app);
    assert!(app.popup == Some(Popup::Word) && larger.contains(" SOUP "), "{larger}");
    assert!(larger.contains("Rating") && larger.contains("Playable:") && larger.contains("Back"), "{larger}");
    // On a short screen its arrow is on the modal's frame, under the buttons.
    let short = screen_sized(&mut app, 150, 9);
    let rows: Vec<&str> = short.lines().collect();
    let buttons = rows.iter().position(|row| row.contains("Close Esc")).unwrap();
    assert!(rows[buttons + 1].contains("\u{2500} \u{25bc} \u{2500}"), "{short}");
    // Its cursor moves with the arrows, and Enter opens the row under it.
    assert_eq!(table(&app), Some((word::TableKind::Bonuses, soup, 0)));
    press(&mut app, KeyCode::Down);
    screen(&mut app);
    let (_, _, cursor) = table(&app).unwrap();
    assert_eq!(cursor, 1);
    for _ in 0..50 {
        press(&mut app, KeyCode::Down);
    }
    screen(&mut app);
    let last = table(&app).unwrap().2;
    assert!((1..50).contains(&last));
    press(&mut app, KeyCode::Home);
    press(&mut app, KeyCode::Enter);
    let first = shown(&app).unwrap();
    assert!(app.unit(first).kind().is_mod());
    // Back is the table, its cursor where it was, and the first place been.
    press(&mut app, KeyCode::Left);
    assert_eq!(table(&app), Some((word::TableKind::Bonuses, soup, 0)));
    assert_eq!(app.word.as_ref().unwrap().place(), (0, 2));
    // The tabs turn the word: by a click, or with Tab round and round.
    click(&mut app, "Rack splits");
    assert_eq!(table(&app), Some((word::TableKind::Splits, soup, 0)));
    press(&mut app, KeyCode::Tab);
    let level = screen(&mut app);
    assert!(level.contains("Level Preview") && level.contains("Load level Enter"), "{level}");
    assert!(!level.contains("Unlocks this building"), "{level}");
    press(&mut app, KeyCode::Tab);
    assert_eq!(shown(&app), Some(soup));
    assert_eq!(app.word.as_ref().unwrap().place(), (0, 2));
    // Too narrow for the tables beside the details, they are in their tabs alone.
    let narrow = screen_sized(&mut app, 60, 40);
    assert!(narrow.contains("Rack splits   Level") && !narrow.contains("\u{2197}"), "{narrow}");
    // The level's tab loads it into the level's own modal.
    press(&mut app, KeyCode::BackTab);
    click(&mut app, "Load level");
    assert_eq!((app.popup, app.level_modal.input.as_str()), (Some(Popup::Level), "SOUP"));
    // There the building it unlocks opens as a word, and closes back onto the level.
    click(&mut app, "Unlocks this building:");
    assert_eq!(shown(&app), Some(soup));
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.popup, Some(Popup::Level));
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.popup, None);

    // From the box under Details: the table, a row of it, and back to the table.
    select(&mut app, "soup");
    app.on_key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
    // Details has one of its own above, which opens the word.
    let arrows = find_all(&mut app, "\u{2197}");
    assert_eq!(arrows.len(), 2);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), arrows[0].0, arrows[0].1);
    assert_eq!(shown(&app), Some(soup));
    press(&mut app, KeyCode::Esc);
    // The cell after the arrow is the arrow's too.
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), arrows[1].0 + 1, arrows[1].1);
    let larger = screen(&mut app);
    assert!(larger.contains(" SOUP ") && larger.contains("Total: 1"), "{larger}");
    assert_eq!(table(&app), Some((word::TableKind::Splits, soup, 0)));
    assert_eq!(app.word.as_ref().unwrap().place(), (0, 1));
    // A click on a word of the row opens the split, not the word.
    let (column, row) = find_all(&mut app, "SOUP FRY NEW").pop().unwrap();
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), column + 9, row);
    assert!(shown(&app).is_none() && screen(&mut app).contains(" Rack split "));
    click(&mut app, "Back");
    assert_eq!(table(&app), Some((word::TableKind::Splits, soup, 0)));
    assert_eq!(app.word.as_ref().unwrap().place(), (0, 2));
    // Enter on the row does the same.
    press(&mut app, KeyCode::Enter);
    assert!(screen(&mut app).contains(" Rack split "));
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.popup, None);

    // A table of splits has the Rack tab in its search, and what is asked there is its own.
    let arrows = find_all(&mut app, "\u{2197}");
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), arrows[1].0, arrows[1].1);
    ctrl(&mut app, 'r');
    click(&mut app, "Rack");
    hover(&mut app, "Min towers");
    type_text(&mut app, "1");
    press(&mut app, KeyCode::Esc);
    assert!(screen(&mut app).contains("No splits."));
    assert_eq!(app.search, Search::default());
    // A table of bonuses has none.
    press(&mut app, KeyCode::Esc);
    app.on_key(KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT));
    let arrows = find_all(&mut app, "\u{2197}");
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), arrows[1].0, arrows[1].1);
    ctrl(&mut app, 'r');
    assert!(!app.search_tabs().contains(&search::Tab::Rack));
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Esc);
    // The word list's search is over splits while the box under Details shows them.
    app.on_key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
    ctrl(&mut app, 'r');
    click(&mut app, "Rack");
    hover(&mut app, "Min towers");
    type_text(&mut app, "1");
    press(&mut app, KeyCode::Esc);
    let asked = screen(&mut app);
    assert!(asked.contains("Search: 1+ towers") && asked.contains("No splits."), "{asked}");
    app.search = Search::default();
    app.refresh();
}

/// Rack mode's boxes ask for a word of the split, a word can be locked into
/// every split, and one word of a split can be built on its own.
#[test]
fn rack_mode_filters_and_locks() {
    let mut app = fixture_app();
    type_text(&mut app, "soupnewfry");
    ctrl(&mut app, 's');
    let splits = |app: &App| -> Vec<String> {
        let name = |id: &UnitId| word_of(app, *id).to_string();
        app.split
            .rows
            .iter()
            .map(|split| split.words.iter().map(name).collect::<Vec<_>>().join(" "))
            .collect()
    };
    assert_eq!(splits(&app), ["soup fry new", "fore"]);
    // No Off by box, and Tab passes over it.
    assert!(!screen(&mut app).contains("Off by"));
    press(&mut app, KeyCode::Tab);
    assert_eq!(app.inputs.focus, Focus::Glob);
    // One word of the split has to match the pattern.
    type_text(&mut app, "ou");
    assert_eq!(splits(&app), ["soup fry new"]);
    // Each pattern wants a word of its own: the same one twice, two words.
    type_text(&mut app, ", f?y");
    assert_eq!(splits(&app), ["soup fry new"]);
    type_text(&mut app, " ou");
    assert!(splits(&app).is_empty());
    for _ in 0..10 {
        press(&mut app, KeyCode::Backspace);
    }
    type_text(&mut app, "e e");
    assert!(splits(&app).is_empty());
    press(&mut app, KeyCode::Backspace);
    press(&mut app, KeyCode::Backspace);
    assert_eq!(splits(&app), ["soup fry new", "fore"]);
    type_text(&mut app, " r");
    assert_eq!(splits(&app), ["soup fry new"]);
    for _ in 0..8 {
        press(&mut app, KeyCode::Backspace);
    }
    // The same of the condition.
    press(&mut app, KeyCode::Tab);
    type_text(&mut app, "kind = 'harvester'");
    assert_eq!(splits(&app), ["soup fry new"]);
    type_text(&mut app, " and len = 9");
    assert!(splits(&app).is_empty());
    for _ in 0..40 {
        press(&mut app, KeyCode::Backspace);
    }
    assert_eq!(splits(&app).len(), 2);

    // Lock, under a word: only the splits with it.
    press(&mut app, KeyCode::Down);
    click(&mut app, " Lock ");
    let fore = id_of(&app, "fore");
    assert_eq!((splits(&app), &app.split.locked), (vec!["fore".to_string()], &vec![fore]));
    let shown = screen(&mut app);
    assert!(shown.contains("Locked: FORE \u{d7}") && shown.contains(" Unlock "), "{shown}");
    // Let go from the list's title.
    click(&mut app, "FORE \u{d7}");
    assert!(app.split.locked.is_empty() && splits(&app).len() == 2);

    // Build, under a word, builds that one; a lock on it goes with it.
    click(&mut app, " Lock ");
    click(&mut app, " Build ");
    let soup = id_of(&app, "soup");
    assert_eq!(app.built.used, [soup]);
    assert!(app.split.locked.is_empty());
    assert_eq!(app.inputs.letters.to_string(), "NEWFRY");
    assert_eq!(splits(&app), ["fry new"]);
}

/// In word mode a word need match only one of the patterns.
#[test]
fn any_pattern() {
    let mut app = fixture_app();
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Tab);
    type_text(&mut app, "sou st?ne");
    let mut found: Vec<&str> = app.list.ids.iter().map(|&id| word_of(&app, id)).collect();
    found.sort_unstable();
    assert_eq!(found, ["soup", "stone"]);
}

/// A rack can spell a word twice, and a pattern twice asks for that.
#[test]
fn the_same_word_twice() {
    let mut app = fixture_app();
    type_text(&mut app, "newnewfry");
    ctrl(&mut app, 's');
    let words = |app: &App, row: usize| -> Vec<String> {
        app.split.rows[row].words.iter().map(|&id| word_of(app, id).to_string()).collect()
    };
    assert_eq!(words(&app, 0), ["fry", "new", "new"]);
    assert!(app.split.rows[0].perfect());
    press(&mut app, KeyCode::Tab);
    type_text(&mut app, "new new");
    assert_eq!(words(&app, 0), ["fry", "new", "new"]);
    type_text(&mut app, " new");
    assert!(app.split.rows.is_empty());
    for _ in 0..12 {
        press(&mut app, KeyCode::Backspace);
    }
    // Building it spends both.
    press(&mut app, KeyCode::Enter);
    assert_eq!((app.built.used.len(), app.inputs.letters.to_string().as_str()), (3, ""));
}

/// Details shows a mastered word without its mastery, and one that could be
/// mastered with it: only the rows that differ.
#[test]
fn mastery_in_details() {
    let mut app = fixture_app();
    let mut details = |word: &str| -> String {
        let id = id_of(&app, word);
        let lines: Vec<String> = app.word_lines(id).lines.iter().map(ToString::to_string).collect();
        lines.join("\n")
    };
    let shown = details("soup");
    let after = shown.split("WITHOUT MASTERY:").nth(1).expect(&shown);
    assert!(shown.contains("SPECIAL:  Multi-Harvest 1.54") && after.contains("Multi-Harvest 1.1"), "{shown}");
    assert!(!after.contains("HP:"), "{shown}");
    let shown = details("stone");
    let after = shown.split("WITH MASTERY:").nth(1).expect(&shown);
    assert!(shown.contains("HP:      180") && after.contains("212") && after.contains("5.2"), "{shown}");
    assert!(!after.contains("DMG:"), "{shown}");
    // Nothing for a word that can't be mastered.
    assert!(!details("fry").contains("MASTERY:"));
}

#[test]
fn talents() {
    let mut app = fixture_app();
    let soup = id_of(&app, "soup");
    let plain = app.unit(soup).card();
    ctrl(&mut app, 'y');
    assert_eq!((app.popup, app.loadout_tab), (Some(Popup::Loadout), loadout::Tab::Talents));
    // Nothing is picked where no save says so. Right picks the row's first, down the next row.
    assert_eq!(app.talents, crate::data::Talents::default());
    press(&mut app, KeyCode::Right);
    let shown = screen(&mut app);
    assert!(shown.contains("(o) ANGRY") && shown.contains("+10% damage on all towers"), "{shown}");
    for _ in 0..7 {
        press(&mut app, KeyCode::Down);
    }
    click(&mut app, "VISIONARY");
    assert_eq!((app.talents.picks[0], app.talents.picks[7]), (Some(0), Some(1)));
    // More range on every building, until the talents are turned off.
    let card = |app: &App| app.unit(soup).card_with(&app.boost());
    assert_ne!(card(&app), plain);
    press(&mut app, KeyCode::Enter);
    assert!(!app.talents_on && card(&app) == plain);
    // Which is one of the options, and kept like them.
    let off = app.take_options().unwrap();
    let mut next = fixture_app();
    next.set_options(&off);
    assert!(!next.talents_on);
    ctrl(&mut next, 'o');
    assert!(screen(&mut next).contains("Talents ") && screen(&mut next).contains("[\u{2713}] Off"));
    click(&mut next, "[ ] On");
    assert!(next.talents_on);
    press(&mut app, KeyCode::Enter);
    assert!(app.talents_on && app.take_options().is_some());
    ctrl(&mut app, 'x');
    assert_eq!(app.talents, crate::data::Talents::default());
    // Tab is the communal talents, picked and dropped and counted nowhere.
    press(&mut app, KeyCode::Tab);
    assert_eq!(app.loadout_tab, loadout::Tab::Communal);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    click(&mut app, "PRICKLY");
    let shown = screen(&mut app);
    assert!(
        shown.contains("[x] BOUNTIFUL") && shown.contains("[x] PRICKLY") && shown.contains("2/5"),
        "{shown}"
    );
    assert_eq!((app.communal.listed().as_str(), card(&app) == plain), ("node_bounty,thorns", true));
    ctrl(&mut app, 'x');
    assert_eq!(app.communal, crate::data::Communal::default());
    press(&mut app, KeyCode::BackTab);
    assert_eq!(app.loadout_tab, loadout::Tab::Talents);
    press(&mut app, KeyCode::Tab);
    // Tab is the loadout again, where ^B swaps tiles for a table, and that is kept.
    press(&mut app, KeyCode::Tab);
    assert_eq!((app.loadout_tab, app.grid, app.take_options()), (loadout::Tab::Loadout, true, None));
    ctrl(&mut app, 'b');
    let kept = app.take_options().unwrap();
    assert!(!app.grid && app.take_options().is_none());
    let mut next = fixture_app();
    next.set_options(&kept);
    assert!(!next.grid && next.grid_used);
    next.set_options("not options");
    assert!(!next.grid);
}

/// Options: the stats are as if every building were mastered, or none, and
/// only the stats: what the save says of a word shows as it did.
#[test]
fn mastery_stats() {
    let mut app = fixture_app();
    let (soup, stone) = (app.db.get("soup").unwrap().0, app.db.get("stone").unwrap().0);
    let card = |app: &mut App, id| {
        app.word_lines(id).lines.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n")
    };
    let (mastered, partly) = (card(&mut app, soup), card(&mut app, stone));
    assert!(
        mastered.contains("WITHOUT MASTERY:") && partly.contains("WITH MASTERY:"),
        "{mastered}\n{partly}"
    );
    ctrl(&mut app, 'o');
    let options = screen(&mut app);
    assert!(options.contains("Mastery stats") && options.contains("[\u{2713}] Auto"), "{options}");
    click(&mut app, "[ ] All");
    assert_eq!((app.mastery_stats, app.list.error.clone()), (MasteryStats::All, None));
    assert!(screen(&mut app).contains("[\u{2713}] All"));
    let (all, kept) = (card(&mut app, stone), app.take_options().unwrap());
    assert!(all.contains("WITHOUT MASTERY:") && all.contains("Partially mastered"), "{all}");
    assert_eq!(card(&mut app, soup), mastered);
    app.perform(Action::Mastery(MasteryStats::None));
    let none = card(&mut app, soup);
    assert!(none.contains("WITH MASTERY:") && none.contains("\u{2b51} Mastered"), "{none}");
    assert_eq!(card(&mut app, stone), partly);
    // A goal's level opens as a word.
    press(&mut app, KeyCode::Esc);
    let goals = app.goals.get(&stone).cloned().flatten().unwrap();
    let level = goals.iter().find_map(|goal| goal.level.clone()).unwrap();
    app.perform(Action::Word(stone));
    click(&mut app, &format!(" {level}  "));
    let opened = app.word.as_ref().and_then(word::WordModal::unit).map(|id| app.db[id].word.to_uppercase());
    assert_eq!((app.popup, opened), (Some(Popup::Word), Some(level)));
    // Kept, and taken up again.
    let mut next = fixture_app();
    next.set_options(&kept);
    assert_eq!((next.mastery_stats, card(&mut next, stone)), (MasteryStats::All, all));
    next.set_options("{}");
    assert_eq!(next.mastery_stats, MasteryStats::All);
}

#[test]
fn a_level_that_bars_the_loadout() {
    let mut app = fixture_app();
    let (soup, stone, fry) = (id_of(&app, "soup"), id_of(&app, "stone"), id_of(&app, "fry"));
    app.edit_loadout(|loadout| loadout.extend([soup, stone]));
    assert_eq!((app.built.used.clone(), app.untouched()), (vec![soup, stone], true));
    // A level that won't let all of it start.
    let levels = ('a'..='z').flat_map(|a| ('a'..='z').map(move |b| format!("zyzzyvaquizzically{a}{b}")));
    let word = levels.into_iter().find(|word| app.starting(Some(&Level::of(word))).len() < 2).unwrap();
    app.built.used.push(fry);
    assert!(!app.untouched());
    app.ask_level(&word);
    assert!(screen(&mut app).contains("Loadout affected by mods"));
    // Back: nothing loaded.
    press(&mut app, KeyCode::Esc);
    assert!(app.level.is_none() && app.confirm_level.is_none());
    // Going on asks of the used words next, and brings only what may start.
    app.ask_level(&word);
    press(&mut app, KeyCode::Enter);
    assert!(screen(&mut app).contains("Clear used words?"));
    press(&mut app, KeyCode::Enter);
    let starting = app.starting(app.level.as_ref());
    assert!(app.level.is_some() && starting.len() < 2);
    assert_eq!((app.built.used.clone(), app.built.loadout.len()), (starting, 2));
}

#[test]
fn a_level_with_bases_of_one() {
    let app = fixture_app();
    let soup = app.unit(id_of(&app, "soup"));
    let ones = crate::data::Boost { health_one: true, ..Default::default() };
    let health =
        |card: Vec<crate::data::Styled>| card.iter().flatten().map(|p| p.text.clone()).collect::<String>();
    assert_ne!(health(soup.card_with(&ones)), health(soup.card()));
}

#[test]
fn searching_for_levels() {
    use crate::level::Mod;
    let mut app = fixture_app();
    let level_of = |app: &App, word: &str| app.db.level_problem(word).is_none().then(|| Level::of(word));
    ctrl(&mut app, 'r');
    press(&mut app, KeyCode::Tab);
    let shown = screen(&mut app);
    assert!(shown.contains("Difficulty") && shown.contains("Starting word restrictions"), "{shown}");
    assert!(shown.contains("[ ] Your starting buildings must start with the letter  <  Any"), "{shown}");
    // A difficulty by its first letter: only the words that make a level of it are left.
    let tier = Level::of("banana").difficulty;
    let row = search::SEARCH_ROWS - search::LEVEL_ROWS + usize::from(tier >= crate::level::Tier::VeryHard);
    app.form.cursor = row;
    press(&mut app, KeyCode::Char(tier.name().chars().next().unwrap()));
    let asked = app.search.level.tiers.clone();
    assert!(asked.values().all(|must| *must) && !asked.is_empty());
    let words: Vec<String> = listed(&app).into_iter().map(str::to_string).collect();
    assert!(words.contains(&"banana".to_string()));
    for word in &words {
        assert!(asked.contains_key(&level_of(&app, word).unwrap().difficulty), "{word}");
    }
    ctrl(&mut app, 'x');
    // The letter the starting buildings must start with sits with their modifiers: down is the first.
    let starts = search::FIELDS.iter().position(|f| *f == search::Field::LevelStarts).unwrap();
    app.form.cursor = starts;
    press(&mut app, KeyCode::Char('b'));
    assert_eq!(app.search.level.starts, Some(b'b'));
    assert!(app.search_text().contains("level_starts = 'B'"));
    press(&mut app, KeyCode::Backspace);
    assert_eq!(app.search, Search::default());
    press(&mut app, KeyCode::Down);
    assert_eq!(app.form.cursor, search::SEARCH_ROWS);
    // Space asks for a modifier, again for none of it.
    press(&mut app, KeyCode::Char(' '));
    let first = Mod::all()[0];
    assert_eq!(app.search.level.mods.get(&first), Some(&true));
    assert!(listed(&app).iter().all(|word| level_of(&app, word).unwrap().mods.contains(&first)));
    press(&mut app, KeyCode::Char(' '));
    assert_eq!(app.search.level.mods.get(&first), Some(&false));
    let without = listed(&app).len();
    assert!(
        without > 0 && listed(&app).iter().all(|word| !level_of(&app, word).unwrap().mods.contains(&first))
    );
    press(&mut app, KeyCode::Up);
    assert_eq!(app.form.cursor, starts);
    // The letter drawn tiles become, among the rack's.
    ctrl(&mut app, 'x');
    app.form.cursor = search::SEARCH_ROWS - 1;
    press(&mut app, KeyCode::Char('d'));
    assert!(app.search_text().contains("level_curse = 'D'"));
    // The word list's line says how much is asked of the level; a click on the tick is any letter again.
    assert_eq!(app.search.parts(), ["1 level mod"]);
    let (column, row) = find(&mut app, "X% of drawn tiles become  <");
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), column - 3, row);
    assert_eq!(app.search.level.curse, None);
    press(&mut app, KeyCode::Char('d'));
    let shown = screen(&mut app);
    assert!(
        shown.contains("Rack debuffs") && shown.contains("[\u{2713}] X% of drawn tiles become  <  D"),
        "{shown}"
    );
    // Neither tab is taller than the other.
    let height = |shown: &str| shown.lines().filter(|line| line.contains('\u{2502}')).count();
    press(&mut app, KeyCode::Tab);
    assert_eq!(height(&screen(&mut app)), height(&shown));
    press(&mut app, KeyCode::Tab);
    ctrl(&mut app, 'x');
    // Tab is the word's side again.
    press(&mut app, KeyCode::Tab);
    assert_eq!((app.form.tab, app.form.cursor), (search::Tab::Unit, search::SPLIT_ROWS));
}

#[test]
fn every_view_has_its_own_search() {
    let mut app = fixture_app();
    let (soup, fry) = (id_of(&app, "soup"), id_of(&app, "fry"));
    let words = listed(&app).len();
    let partners = |app: &App| app.word.as_ref().unwrap().partner_count();
    // A word's page: its bonuses, searched for towers, are none of soup's mods.
    app.open_word(soup);
    let all = partners(&app);
    assert!(all > 0);
    ctrl(&mut app, 'r');
    assert_eq!((app.popup, app.scope), (Some(Popup::Search), Scope::Page));
    press(&mut app, KeyCode::Char('t'));
    press(&mut app, KeyCode::Enter);
    assert_eq!((app.popup, partners(&app)), (Some(Popup::Word), 0));
    assert!(screen(&mut app).contains("Search: kind IN ('tower')"));
    // The word list behind it is as it was.
    assert_eq!((app.search.clone(), listed(&app).len()), (Search::default(), words));
    // Another page starts afresh; back has the first as it was left, and forward the second.
    app.open_word(fry);
    assert!(partners(&app) > 0 && app.word.as_ref().unwrap().search() == Some(&Search::default()));
    press(&mut app, KeyCode::Left);
    assert_eq!(partners(&app), 0);
    press(&mut app, KeyCode::Right);
    assert!(partners(&app) > 0);
    press(&mut app, KeyCode::Esc);

    // The loadout's is its own too.
    ctrl(&mut app, 'd');
    ctrl(&mut app, 'r');
    assert_eq!(app.scope, Scope::Loadout);
    press(&mut app, KeyCode::Char('t'));
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.popup, Some(Popup::Loadout));
    assert!(screen(&mut app).contains("Search: unlocked AND kind IN ('tower')"));
    assert_eq!((app.search.clone(), app.loadout_search == Search::default()), (Search::default(), false));
    press(&mut app, KeyCode::Esc);
    // And the word list's own leaves both alone.
    ctrl(&mut app, 'r');
    assert_eq!(app.scope, Scope::Main);
    press(&mut app, KeyCode::Char('m'));
    press(&mut app, KeyCode::Enter);
    assert!(app.popup.is_none() && listed(&app).len() < words);
    assert_eq!(search_sql(&app.loadout_search), "unlocked AND kind IN ('tower')");
}

/// A word that makes no level has no way to one: no button, no tab.
#[test]
fn no_level_for_a_mod() {
    let mut app = fixture_app();
    let (soup, new) = (id_of(&app, "soup"), id_of(&app, "new"));
    assert!(app.makes_level(soup) && !app.makes_level(new));
    for (id, level) in [(soup, true), (new, false)] {
        app.open_word(id);
        assert_eq!(screen(&mut app).contains("Rack splits   Level"), level);
        // Tab goes round the tabs the word has.
        for _ in 0..3 {
            press(&mut app, KeyCode::Tab);
        }
        let on_level = app.word.as_ref().and_then(word::WordModal::tab) == Some(word::Tab::Level);
        assert_eq!(on_level, level);
        press(&mut app, KeyCode::Esc);
    }
}

/// A word's Level tab lists the words its level is a mastery goal of, as the
/// goals themselves are listed under those words; each opens its word.
#[test]
fn mastery_the_other_way() {
    let mut app = fixture_app();
    let soup = id_of(&app, "soup");
    let goals = app.mastery.goals(&app.db, "soup").unwrap();
    let level = goals.iter().find_map(|goal| goal.level.clone()).unwrap();
    let details: Vec<String> = app.word_lines(soup).lines.iter().map(ToString::to_string).collect();
    let asked = details.iter().find(|line| line.contains(&level)).unwrap().replace(&level, "SOUP");
    app.open_word(id_of(&app, &level));
    for _ in 0..3 {
        press(&mut app, KeyCode::Tab);
    }
    let shown = screen(&mut app);
    let after = shown.split("MASTERY FOR:").nth(1).expect(&shown);
    assert!(after.contains(asked.trim()), "{asked}\n{shown}");
    click(&mut app, "SOUP  ");
    assert_eq!(app.word.as_ref().and_then(word::WordModal::unit), Some(soup));
}

/// The loadout opened from the level modal is picked for the level typed
/// there, loaded or not: what that level won't let start is struck out.
#[test]
fn loadout_over_a_typed_level() {
    use ratatui::style::Modifier;
    let mut app = fixture_app();
    std::sync::Arc::make_mut(&mut app.db).save = crate::data::Save::default();
    app.loadout_search = app.default_search(Scope::Loadout);
    let struck = |app: &mut App| {
        screen(app);
        let mut terminal = Terminal::new(TestBackend::new(150, 36)).unwrap();
        terminal.draw(|f| app.draw(f)).unwrap();
        let buffer = terminal.backend().buffer();
        buffer.content.iter().filter(|cell| cell.modifier.contains(Modifier::CROSSED_OUT)).count()
    };
    // A level of the fixture's that won't let one of its buildings start.
    let buildings = ["drillabilities", "banana", "farm", "retina", "axe", "fare", "fire", "fore", "stone"];
    let pairs = buildings.iter().flat_map(|level| buildings.iter().map(move |word| (*level, *word)));
    let (level, word) = pairs
        .into_iter()
        .find(|(level, word)| app.db.level_problem(level).is_none() && !Level::of(level).starters.allow(word))
        .unwrap();
    ctrl(&mut app, 'l');
    type_text(&mut app, level);
    ctrl(&mut app, 'd');
    assert!(app.level.is_none() && app.popup == Some(Popup::Loadout));
    type_text(&mut app, word);
    assert_eq!(struck(&mut app), word.len());
    // Opened on its own, there is no level to pick for.
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Esc);
    ctrl(&mut app, 'd');
    assert_eq!(struck(&mut app), 0);
}

/// The word list is of what the level lets be played, unless its search says
/// otherwise: then what it doesn't is struck out.
#[test]
fn words_the_level_bars() {
    let mut app = fixture_app();
    let all = listed(&app).len();
    // A level of the fixture's with a rule that some word breaks.
    let level = ["drillabilities", "banana", "farm", "retina", "axe", "fare", "fire", "fore", "stone"]
        .into_iter()
        .find(|word| {
            app.ask_level(word);
            while app.confirm_level.is_some() {
                press(&mut app, KeyCode::Enter);
            }
            (1..all).contains(&listed(&app).len())
        })
        .unwrap();
    let played = listed(&app).len();
    assert!(app.list.barred.is_empty(), "{level}");
    // Any: the rest are listed too, and they are the ones struck out.
    ctrl(&mut app, 'r');
    click(&mut app, "Meets level restrictions");
    press(&mut app, KeyCode::Char('a'));
    press(&mut app, KeyCode::Esc);
    assert_eq!((listed(&app).len(), app.list.barred.len()), (all, all - played));
    assert!(screen(&mut app).contains("Search: Restricted too"));
    // No: only those.
    app.search.meets.level = Tri::No;
    app.refresh();
    assert_eq!((listed(&app).len(), app.list.barred.len()), (all - played, all - played));
}

/// A level that lets fewer buildings in drops the last slots of the loadout.
#[test]
fn a_level_with_fewer_slots() {
    use crate::level::Starters;
    let mut app = fixture_app();
    let ids = ["soup", "stone", "farm", "banana"].map(|word| id_of(&app, word));
    app.edit_loadout(|loadout| loadout.extend(ids));
    let mut level = Level::of("stone");
    // No letter twice, and two slots: banana is out for its letters, farm for its slot.
    level.starters = Starters { most: 3, unique_letters: true, ..Starters::default() };
    assert_eq!(app.starting(Some(&level)), ids[..3]);
    level.starters.most = 2;
    assert_eq!(app.starting(Some(&level)), ids[..2]);
    let behind = app.left_behind(Some(&level));
    assert!(behind.len() == 2 && behind.contains(&ids[2]) && behind.contains(&ids[3]));
    assert_eq!(app.starting(None), ids);
}

/// The loadout is picked from what is unlocked, as its search says from the
/// start: unticked, every building is there to pick.
#[test]
fn the_loadout_search_begins_unlocked() {
    let mut app = fixture_app();
    ctrl(&mut app, 'd');
    screen(&mut app);
    let unlocked = app.picks.ids.len();
    ctrl(&mut app, 'r');
    let shown = screen(&mut app);
    assert!(shown.contains("[\u{2713}] Unlocked"), "{shown}");
    assert!(shown.contains("Meets level restrictions        (o) Any"), "{shown}");
    click(&mut app, "] Unlocked");
    click(&mut app, "] Unlocked");
    press(&mut app, KeyCode::Esc);
    screen(&mut app);
    assert!(app.picks.ids.len() > unlocked);
    // Reset goes back to where it began.
    ctrl(&mut app, 'r');
    ctrl(&mut app, 'x');
    assert_eq!(app.loadout_search, app.default_search(Scope::Loadout));
}

/// The quests on the level's line, as the screen shows them.
fn quests_shown(app: &mut App, width: u16) -> Vec<String> {
    let shown = screen_sized(app, width, 36);
    let line = shown.lines().find(|line| line.contains("Quests: ")).expect("no quests on screen");
    let quests = line.split("Quests: ").nth(1).unwrap();
    quests.trim().split("   ").map(str::to_string).collect()
}

#[test]
fn a_level_shows_its_quests() {
    let mut app = fixture_app();
    assert!(!screen(&mut app).contains("Quests:"));
    app.load_level("stone", false);
    let titles: Vec<String> = app.quests().iter().map(crate::level::Quest::title).collect();
    assert_eq!(titles.len(), 3);
    // Beside the level where there is room, under it where there is not.
    assert_eq!(quests_shown(&mut app, 150), titles);
    assert_eq!(find(&mut app, "Quests: ").1, find(&mut app, "Level: ").1);
    let narrow = screen_sized(&mut app, 70, 36);
    let row = |text: &str| narrow.lines().position(|line| line.contains(text)).unwrap();
    assert_eq!(quests_shown(&mut app, 70), titles);
    assert_eq!(row(" Quests: "), row(" Level: ") + 1);
    assert_eq!(row(" Search: "), row(" Level: ") + 2);

    // A click on a quest opens its popup; one anywhere else on the line, the level.
    click(&mut app, &titles[1]);
    assert_eq!((app.quest_open, app.popup), (Some(1), None));
    let shown = screen(&mut app);
    assert!(shown.contains(&format!(" {} (0/", titles[1])), "{shown}");
    assert!(shown.contains("Search for words S") && shown.contains("Mark as completed M"));
    press(&mut app, KeyCode::Left);
    assert_eq!(app.quest_open, Some(0));
    assert!(screen(&mut app).contains("Major quest"));
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.quest_open, None);
    click(&mut app, "Level: ");
    assert_eq!(app.popup, Some(Popup::Level));
    press(&mut app, KeyCode::Esc);
    ctrl(&mut app, 'x');
    assert_eq!(app.quest_open, Some(0));

    // The major quest is only ever said to be done, and stays; a minor one makes way.
    press(&mut app, KeyCode::Char('m'));
    assert!(app.quest_open.is_none() && app.quests()[0].done());
    assert_eq!(quests_shown(&mut app, 150), titles);
    click(&mut app, &titles[1]);
    click(&mut app, "Mark as completed");
    let now: Vec<String> = app.quests().iter().map(crate::level::Quest::title).collect();
    assert_eq!((&now[..2], app.quest_open), (&[titles[0].clone(), titles[2].clone()][..], None));
    assert!(!titles.contains(&now[2]));

    // Another level, other quests; none, none.
    app.load_level("", false);
    assert!(app.quests().is_empty() && !screen(&mut app).contains("Quests:"));
}

/// Finds a level of the fixture with a minor quest `wanted` picks, and opens its popup.
fn quest_where(app: &mut App, wanted: impl Fn(&crate::level::Quest) -> bool) -> usize {
    let words: Vec<String> = app.db.units().map(|unit| unit.word.clone()).collect();
    for word in words {
        app.load_level(&word, false);
        for _ in 0..13 {
            if let Some(at) = app.quests().iter().position(|quest| !quest.major && wanted(quest)) {
                app.perform(Action::Quest(at));
                return at;
            }
            app.perform(Action::Quest(1));
            app.perform(Action::QuestDone);
        }
    }
    panic!("no level has that quest");
}

#[test]
fn a_quest_searches_and_counts_words() {
    let mut app = fixture_app();
    app.built.loadout.clear();
    type_text(&mut app, "bananadrillabilities");
    click(&mut app, "Condition");
    type_text(&mut app, "len > 3");
    click(&mut app, "Pattern");
    type_text(&mut app, "zz");
    app.search.cursed = Tri::Yes;
    let at = quest_where(&mut app, |quest| quest.title() == "2 TRIPLE-LETTER WORDS");
    // Its search takes the place of the pattern and the advanced search; the condition stays.
    press(&mut app, KeyCode::Char('s'));
    assert_eq!((app.quest_open, app.inputs.glob.as_str()), (None, ""));
    assert_eq!(app.inputs.condition.as_str(), "len > 3");
    let asked = Search { repeated: 1, repeat_times: 3, ..Search::default() };
    assert_eq!(app.search, asked);
    assert!(screen(&mut app).contains("Search: 1 repeated x3"));
    let found: BTreeSet<&str> = listed(&app).into_iter().collect();
    assert!(found.is_subset(&BTreeSet::from(["banana", "drillabilities"])) && !found.is_empty());

    // A word built counts; taken back, it no longer does.
    let banana = id_of(&app, "banana");
    app.build(banana);
    assert_eq!((app.quests()[at].progress(), app.quests()[at].done()), (1, false));
    app.build(banana);
    assert!(app.quests()[at].done());
    app.perform(Action::Quest(at));
    let shown = screen(&mut app);
    assert!(
        shown.contains("2 TRIPLE-LETTER WORDS (2/2)") && shown.contains("Mark as completed M"),
        "{shown}"
    );
    press(&mut app, KeyCode::Esc);
    app.undo_build();
    // The bar at the top of the popup: a slice to each word asked for, the first one filled.
    app.perform(Action::Quest(at));
    let mut terminal = Terminal::new(TestBackend::new(150, 36)).unwrap();
    terminal.draw(|f| app.draw(f)).unwrap();
    let buffer = terminal.backend().buffer();
    let bar: Vec<_> = buffer.content().iter().filter(|cell| cell.symbol() == "\u{2501}").collect();
    let orange = bar.iter().filter(|cell| cell.fg == theme::ORANGE).count();
    let white = bar.iter().filter(|cell| cell.fg == ratatui::style::Color::White).count();
    assert_eq!((orange, white), (27, 26));
    app.build(banana);
    press(&mut app, KeyCode::Esc);
    app.undo_build();
    assert_eq!(app.quests()[at].progress(), 1);
    app.perform(Action::UsedClear);
    assert_eq!(app.quests()[at].progress(), 0);

    // A quest no word counts towards has no search.
    let at = quest_where(&mut app, |quest| quest.hunt().is_none());
    let was = app.search.clone();
    press(&mut app, KeyCode::Char('s'));
    assert_eq!((app.quest_open, &app.search), (Some(at), &was));

    // The mystery word is searched for by name.
    quest_where(&mut app, |quest| quest.title() == "MYSTERY WORD");
    assert!(screen(&mut app).contains("-letter word whose definition is:"));
    click(&mut app, "Search for words");
    assert!(["soup", "fire", "stone"].contains(&app.inputs.glob.as_str()));
}

/// What a level starts with was not made in it.
#[test]
fn the_loadout_counts_towards_no_quest() {
    let mut app = fixture_app();
    let banana = id_of(&app, "banana");
    app.built.loadout = vec![banana];
    quest_where(&mut app, |quest| quest.title() == "2 TRIPLE-LETTER WORDS");
    assert!(app.built.used.contains(&banana));
    assert!(app.quests().iter().all(|quest| quest.progress() == 0));
}

/// The wheel turned sideways over the row drawn at `row`, `ticks` times.
fn wheel(app: &mut App, row: usize, kind: MouseEventKind, ticks: usize) {
    for _ in 0..ticks {
        mouse(app, kind, 10, row);
    }
}

#[test]
fn a_row_cut_off_scrolls_sideways() {
    let mut app = fixture_app();
    app.load_level("stone", false);
    let titles: Vec<String> = app.quests().iter().map(crate::level::Quest::title).collect();
    // Too long for the screen, the quests are cut off, with an arrow where there is more.
    let row = |app: &mut App| {
        let shown = screen_sized(app, 40, 36);
        let at = shown.lines().position(|line| line.contains(&titles[0]) || line.contains('\u{25c0}'));
        (at.unwrap(), shown.lines().nth(at.unwrap()).unwrap().to_string())
    };
    let (at, line) = row(&mut app);
    assert!(line.starts_with(" Quests: ") && line.ends_with('\u{25b6}') && !line.contains(&titles[2]));
    // The wheel brings the rest in, no further than its end, and back.
    wheel(&mut app, at, MouseEventKind::ScrollRight, 40);
    let (_, line) = row(&mut app);
    // The arrow is at the row's first column, as on the rows under it.
    assert!(line.starts_with('\u{25c0}') && line.trim_end().ends_with(&titles[2]), "{line}");
    assert!(!line.contains("Quests:"));
    // A click finds the quest where it is now.
    let column = line.split(&titles[2]).next().unwrap().chars().count();
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), column + 1, at);
    assert_eq!(app.quest_open, Some(2));
    press(&mut app, KeyCode::Esc);
    wheel(&mut app, at, MouseEventKind::ScrollLeft, 40);
    assert!(row(&mut app).1.starts_with(" Quests: "));
    // A row that fits stays where it is.
    screen(&mut app);
    wheel(&mut app, at, MouseEventKind::ScrollRight, 5);
    assert!(screen(&mut app).contains(" Level: STONE"));
}

#[test]
fn the_search_resets_from_its_row() {
    let mut app = fixture_app();
    assert!(!screen(&mut app).contains("Reset"));
    app.search.cursed = Tri::Yes;
    type_text(&mut app, "dire");
    click(&mut app, "Pattern");
    type_text(&mut app, "d");
    app.refresh();
    assert!(screen(&mut app).contains("Search: Cursed  Reset    Sort"));
    click(&mut app, "Reset");
    // The advanced search alone: the rack and the pattern are as they were.
    assert_eq!((&app.search, app.popup), (&Search::default(), None));
    assert_eq!((app.inputs.letters.as_str(), app.inputs.glob.as_str()), ("DIRE", "d"));
    assert!(screen(&mut app).contains("Search: (all)   Sort"));
}

#[test]
fn a_used_word_opens_them_on_it() {
    let mut app = fixture_app();
    app.built.loadout.clear();
    app.bring();
    for word in ["soup", "fire", "stone"] {
        let id = id_of(&app, word);
        app.build(id);
    }
    click(&mut app, "FIRE  STONE");
    assert_eq!((app.popup, app.used_modal.cursor), (Some(Popup::Used), 1));
    press(&mut app, KeyCode::Esc);
    click(&mut app, "STONE");
    assert_eq!((app.popup, app.used_modal.cursor), (Some(Popup::Used), 2));
    press(&mut app, KeyCode::Esc);
    // Anywhere else on the row opens them as they were.
    click(&mut app, "Used (3)");
    assert_eq!((app.popup, app.used_modal.cursor), (Some(Popup::Used), 2));
}
