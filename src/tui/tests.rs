use super::partners::{Fit, Status};
use super::*;
use crate::filter::{Double, Edge, Resource, Rules, Search, Sort, WordKind};
use crate::store::{PartnerKey, search_sql};
use crate::testing::{fixture, fixture_semantic, game};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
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
    let line = shown.lines().find(|line| line.contains("Rating")).unwrap();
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
    // FRY outranks NEW on budget; BURN lacks one letter, HOT two.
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
    assert!(screen(&mut app).contains("TIN - Semantic Bonuses"));
}

/// A level's rules move partners it forbids to the end.
#[test]
fn partners_a_level_forbids() {
    let mut app = fixture_app();
    app.load_level("drillabilities");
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
    click(&mut app, "Build word Enter");
    assert_eq!(app.built.used, [id_of(&app, "soup")]);
    // Its letters leave the rack.
    assert_eq!((app.inputs.letters.as_str(), listed(&app)), ("NEWFRY", vec!["fry", "new"]));

    // Mods now show the bonus they get on what's built.
    select(&mut app, "fry");
    let shown = screen(&mut app);
    assert!(shown.contains("Bonus") && shown.contains('\u{2b51}'), "{shown}");
    assert!(shown.contains("SEMANTIC BONUSES: SOUP (+50%)"), "{shown}");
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
    click(&mut app, "Sort ^K");
    assert_eq!(app.popup, Some(Popup::View));
    insta::assert_snapshot!(screen(&mut app));
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    assert_eq!((app.popup, Some(app.sort)), (None, SORTS.get(1).copied()));

    // "Only words with a bonus" needs something built to have a bonus with.
    click(&mut app, "Sort ^K");
    click(&mut app, "] Only words with a bonus");
    assert!(!app.built.only);
    click(&mut app, "Close Esc");
    assert_eq!(app.popup, None);
    let soup = id_of(&app, "soup");
    app.build(soup);
    click(&mut app, "Sort ^K");
    click(&mut app, "] Only words with a bonus");
    press(&mut app, KeyCode::Esc);
    assert!(app.built.only && screen(&mut app).contains("Bonus only"));
    let mut got = listed(&app);
    got.sort_unstable();
    assert_eq!(got, ["burn", "fry", "hot", "new"]);
}

#[test]
fn bonuses_modal() {
    let mut app = fixture_app();
    type_text(&mut app, "soupnewfry");
    select(&mut app, "soup");
    // Clicking a partner in the box (below the same word in the list) opens the full list on that row.
    let (column, row) = find_all(&mut app, &format!("{:<16} MOD", "NEW")).pop().unwrap();
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), column + 1, row);
    assert_eq!((app.popup, app.bonus_modal.cursor), (Some(Popup::Bonuses), 1));
    press(&mut app, KeyCode::Esc);

    click(&mut app, "All bonuses ^P");
    assert_eq!(app.popup, Some(Popup::Bonuses));
    insta::assert_snapshot!(screen(&mut app));
    // Nothing is built from here: the list is for looking.
    press(&mut app, KeyCode::Enter);
    assert!(app.built.used.is_empty() && app.popup == Some(Popup::Bonuses));
    press(&mut app, KeyCode::End);
    assert_eq!(app.bonus_modal.cursor, 3);
    press(&mut app, KeyCode::Home);
    assert_eq!(app.bonus_modal.cursor, 0);
}

#[test]
fn used_words_modal() {
    let mut app = fixture_app();
    type_text(&mut app, "newfry");
    click(&mut app, "Used words ^T");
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
    press(&mut app, KeyCode::Up);
    press(&mut app, KeyCode::Delete);
    assert_eq!(app.built.used, [soup]);
    click(&mut app, "Close Esc");
    // A level starts with nothing built.
    app.load_level("banana");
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
    assert!(screen(&mut app).contains("Loadout (0/5):"));
    ctrl(&mut app, 'd');
    assert_eq!(app.popup, Some(Popup::Loadout));
    // Only buildings, each once.
    for word in ["fry", "qqq", "soup", "soup", "stone"] {
        ctrl(&mut app, 'u');
        type_text(&mut app, word);
        press(&mut app, KeyCode::Enter);
    }
    let (soup, stone) = (id_of(&app, "soup"), id_of(&app, "stone"));
    assert_eq!(app.built.loadout, [soup, stone]);
    // A building not yet unlocked gets a warning, and can still be added.
    type_text(&mut app, "banana");
    assert!(screen(&mut app).contains("not unlocked"));
    ctrl(&mut app, 'u');
    type_text(&mut app, "stone");
    assert!(!screen(&mut app).contains("not unlocked"));
    ctrl(&mut app, 'u');
    assert!(app.built.used.is_empty());
    type_text(&mut app, "soup");
    let shown = screen(&mut app);
    assert!(shown.contains("Loadout (2/5)") && shown.contains("already in"), "{shown}");
    ctrl(&mut app, 'u');
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.popup, None);
    assert!(screen(&mut app).contains("Loadout (2/5): SOUP  STONE"));
    // It gives bonuses like anything built, and outlasts a change of level.
    assert!(!app.built.best.is_empty());
    type_text(&mut app, "fry");
    select(&mut app, "fry");
    press(&mut app, KeyCode::Enter);
    app.load_level("banana");
    assert_eq!((app.built.loadout.len(), app.built.used.len()), (2, 0));

    // From the level's modal, and back to it.
    ctrl(&mut app, 'l');
    assert!(screen(&mut app).contains("Loadout (2/5): SOUP  STONE"));
    ctrl(&mut app, 'd');
    press(&mut app, KeyCode::Up);
    press(&mut app, KeyCode::Delete);
    assert_eq!(app.built.loadout, [stone]);
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.popup, Some(Popup::Level));
    press(&mut app, KeyCode::Esc);
    ctrl(&mut app, 'd');
    ctrl(&mut app, 'x');
    assert!(app.built.loadout.is_empty() && app.built.best.is_empty());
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
    click(&mut app, "Undo ^Z");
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
    assert!(top.contains("Boxes") && top.contains("scroll for more") && top.contains("Close Esc"));
    assert!(!top.contains("Stat columns"));
    press(&mut app, KeyCode::End);
    let end = screen_sized(&mut app, 100, 14);
    assert!(end.contains("Stat columns") && !end.contains("Boxes") && end.contains("Close Esc"), "{end}");
    press(&mut app, KeyCode::PageUp);
    mouse(&mut app, MouseEventKind::ScrollUp, 40, 6);
    for _ in 0..40 {
        press(&mut app, KeyCode::Up);
    }
    assert_eq!(screen_sized(&mut app, 100, 14), top);
    assert_eq!(app.popup, Some(Popup::Help));
}

/// Shift and the arrows scroll the Details pane from the keyboard.
#[test]
fn details_scroll_by_keyboard() {
    let shift = |app: &mut App, code| app.on_key(KeyEvent::new(code, KeyModifiers::SHIFT));
    let mut app = fixture_app();
    select(&mut app, "soup");
    let top = screen_sized(&mut app, 100, 16);
    assert!(top.contains("scroll for more") && top.contains("HARVESTS"), "{top}");
    shift(&mut app, KeyCode::Down);
    shift(&mut app, KeyCode::Down);
    let down = screen_sized(&mut app, 100, 16);
    assert!(
        !down.contains("HARVESTS")
            && app.list.selected == listed(&app).iter().position(|w| *w == "soup").unwrap()
    );
    shift(&mut app, KeyCode::Up);
    shift(&mut app, KeyCode::Up);
    assert_eq!(screen_sized(&mut app, 100, 16), top);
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
    let under_box = shown.lines().nth(2).unwrap();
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
fn budget_column_is_an_option() {
    let mut app = fixture_app();
    assert!(!screen(&mut app).contains("Budget"));
    click(&mut app, "Options ^O");
    click(&mut app, "] Budget column");
    click(&mut app, "Close Esc");
    assert!(app.show_budget && screen(&mut app).contains("Budget"));
    ctrl(&mut app, 'o');
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Esc);
    assert!(!app.show_budget);
}

#[test]
fn level_modal() {
    let mut app = fixture_app();
    click(&mut app, "Level ^L");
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
    for (text, popup) in [("Kind: ", Popup::Search), ("Sort: ", Popup::View), ("Search: ", Popup::Search)] {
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
    click(&mut app, "Advanced search ^R");
    assert_eq!(app.popup, Some(Popup::Search));
    // The arrow to the right of a value raises it.
    let (_, row) = find(&mut app, "Min length");
    let column = screen(&mut app).lines().nth(row).unwrap().split('>').next().unwrap().chars().count();
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), column, row);
    assert_eq!(app.search.rules.min_len, 4);
    click(&mut app, "] Pierce");
    assert_eq!(app.search.stats, ["pierce"]);
    assert_eq!(app.search_text(), "len >= 4 AND \"pierce\" > 0");
    assert_eq!(listed(&app), ["fore", "fine"]);

    // Tick boxes and radio buttons.
    // A tick box steps from blank to must, to must not, and back.
    click(&mut app, "] mod");
    assert_eq!(app.search.kinds, BTreeSet::from([WordKind::Mod]));
    click(&mut app, "] mod");
    assert_eq!((app.search.kinds.len(), &app.search.kinds_not), (0, &BTreeSet::from([WordKind::Mod])));
    assert!(screen(&mut app).contains("[\u{2717}] mod") && listed(&app).iter().all(|w| *w != "fine"));
    click(&mut app, "] mod");
    assert!(app.search.kind_names().is_empty());
    click(&mut app, ") consonant");
    assert_eq!(app.search.rules.start, Edge::Consonant);
    click(&mut app, "] wood");
    click(&mut app, "] ore");
    assert_eq!(app.search.harvests, [Resource::Wood, Resource::Ore]);
    click(&mut app, ") forbidden");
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
    assert_eq!(app.form.cursor, 0);
    for _ in 0..search::SEARCH_ROWS {
        press(&mut app, KeyCode::Down);
    }
    press(&mut app, KeyCode::Char(' '));
    assert_eq!(app.search.stats, app.store.stat_columns.iter().take(1).cloned().collect::<Vec<_>>());
    press(&mut app, KeyCode::Left);
    press(&mut app, KeyCode::Up);
    assert_eq!(app.form.cursor, search::SEARCH_ROWS - 1);
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.popup, None);
}

/// A level's rules show above the player's own, which are searched on top of them.
#[test]
fn advanced_search_under_a_level() {
    let mut app = fixture_app();
    app.load_level("drillabilities");
    app.search = Search { rules: Rules { min_len: 5, ..Rules::default() }, ..Search::default() };
    app.refresh();
    assert!(
        listed(&app).iter().all(|word| word.len() >= 5 && word.ends_with(['a', 'e', 'i', 'o', 'u', 'y']))
    );
    assert!(listed(&app).contains(&"retina"));
    ctrl(&mut app, 'r');
    let shown = screen(&mut app);
    assert!(shown.contains(" Level: ") && shown.contains("len >= 5"), "{shown}");
    assert_eq!(search_sql(&app.search), "len >= 5");
}

/// The Details letter shrinks, then goes, as the box narrows; text wraps around it.
#[test]
fn details_letter_sizes() {
    let mut app = fixture_app();
    type_text(&mut app, "stone");
    select(&mut app, "stone");
    let blocks = |app: &mut App, width: u16| {
        let shown = screen_sized(app, width, 30);
        let right = usize::from(width) * 52 / 100;
        let pane = shown.lines().skip(7).take(13).flat_map(|line| line.chars().skip(right));
        pane.filter(|&c| c == '\u{2588}').count()
    };
    let (wide, medium, narrow) = (blocks(&mut app, 150), blocks(&mut app, 84), blocks(&mut app, 60));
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
        for shortcut in "lroktpg".chars() {
            ctrl(&mut app, shortcut);
            assert!(app.popup.is_some(), "^{shortcut}");
            screen_sized(&mut app, width, height);
            press(&mut app, KeyCode::Esc);
        }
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
    let (_, row) = find(&mut app, "SOUP - Semantic Bonuses");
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
    assert!(screen(&mut app).contains("SEMANTIC BONUSES: SOUP (+50%)"));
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
    assert!(listed(&app).iter().all(|word| word.ends_with(['a', 'e', 'i', 'o', 'u', 'y'])));

    // One letter short of FINASTERIDE.
    app.load_level("");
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
            app.store.search(&db, &filter, Sort::Budget, Some(key), 1 << 30).unwrap();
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
    assert!(top.contains("Level Preview") && top.contains("scroll for more") && top.contains("Load Enter"));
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
    assert!(!screen(&mut app).contains("scroll for more"));
    press(&mut app, KeyCode::Esc);

    // The advanced search: the page follows the cursor, and the wheel moves it too.
    ctrl(&mut app, 'r');
    let top = screen_sized(&mut app, 100, 12);
    assert!(top.contains("scroll for more") && top.contains("Reset") && !top.contains("Has stat"));
    let first = search::FIELDS.len() + app.store.stat_columns.len();
    for _ in 0..first {
        press(&mut app, KeyCode::Down);
        let shown = screen_sized(&mut app, 100, 12);
        assert!(shown.contains("Reset"), "{shown}");
    }
    let end = screen_sized(&mut app, 100, 12);
    assert!(end.contains("Has stat") && !end.contains("Min length"), "{end}");
    for _ in 0..10 {
        wheel(&mut app, MouseEventKind::ScrollUp);
    }
    assert_eq!(screen_sized(&mut app, 100, 12).replace("Has stat", ""), top.replace("Has stat", ""));
    assert!(!screen(&mut app).contains("scroll for more"));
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
    assert!(shown.contains("\u{2665} favorite  \u{25cf} unlocked  \u{2b51} mastered"), "{shown}");
    // Its goals are all ticked; STONE has only its second.
    assert!(
        shown.contains("MASTERY:") && shown.contains("[\u{2713}] ") && !shown.contains("[ ] "),
        "{shown}"
    );
    select(&mut app, "stone");
    let shown = screen_sized(&mut app, 150, 56);
    assert!(shown.contains("\u{2b52} partially mastered"), "{shown}");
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
    click(&mut app, "] favorite");
    assert_eq!(listed(&app), ["fry", "soup"]);
    click(&mut app, "] unlocked");
    click(&mut app, "] unlocked");
    assert_eq!((app.search_text().as_str(), listed(&app)), ("NOT (unlocked) AND favorite", vec!["fry"]));
    let shown = screen(&mut app);
    assert!(shown.contains("[\u{2713}] favorite") && shown.contains("[\u{2717}] unlocked"), "{shown}");
    // By key: pointing at the row, a status's letter steps it.
    hover(&mut app, "Status");
    type_text(&mut app, "u");
    assert_eq!(app.search_text(), "favorite");
    type_text(&mut app, "k");
    assert_eq!(app.search.status.get(&crate::filter::Status::Known), Some(&true));
    click(&mut app, "] partially mastered");
    assert_eq!(listed(&app).len(), 0);
    click(&mut app, "Reset");
    click(&mut app, "] mastered");
    assert_eq!(listed(&app), ["soup"]);
    press(&mut app, KeyCode::Esc);
    assert!(screen(&mut app).contains("Search: mastered"));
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

    type_text(&mut app, "perfectio");
    press(&mut app, KeyCode::Tab);
    type_text(&mut app, "1");
    select(&mut app, "perfection");
    draw(&mut app, "search.svg");

    ctrl(&mut app, 'l');
    type_text(&mut app, "cheater");
    draw(&mut app, "level.svg");
    std::fs::remove_dir_all(&save).ok();
}
