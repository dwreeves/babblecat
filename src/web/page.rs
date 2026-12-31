//! The program as it runs on the page.
//!
//! The data comes from the site's `data` folder, the searches go to `DuckDB`'s
//! WebAssembly build through `web/duck.js`, and ratzilla draws the frames
//! into the page. The keys and the mouse are the page's own events.

use super::WORDS;
use crate::semantic::Semantic;
use crate::store::{Engine, Store, site};
use crate::term::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use crate::tui::Hosted;
use anyhow::{Context, Result, anyhow};
use ratzilla::DomBackend;
use ratzilla::ratatui::Terminal;
use ratzilla::ratatui::backend::{Backend, ClearType, WindowSize};
use ratzilla::ratatui::buffer::{Buffer, Cell as ScreenCell};
use ratzilla::ratatui::layout::{Position, Size};
use ratzilla::ratatui::style::{Color, Modifier};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

/// `web/duck.js`, which the page loads before this.
#[wasm_bindgen]
extern "C" {
    /// Fetches the site's file of that name, and opens the word table from it.
    #[wasm_bindgen(js_namespace = babblecatDuck, catch)]
    async fn open(name: &str) -> Result<JsValue, JsValue>;

    /// The total, then the id of each row.
    #[wasm_bindgen(js_namespace = babblecatDuck, catch)]
    fn search(sql: &str, params: Vec<String>) -> Result<Vec<f64>, JsValue>;

    #[wasm_bindgen(js_namespace = babblecatDuck, catch)]
    fn exec(sql: &str) -> Result<(), JsValue>;

    #[wasm_bindgen(js_namespace = babblecatDuck, catch)]
    fn columns() -> Result<Vec<String>, JsValue>;

    #[wasm_bindgen(js_namespace = babblecatDuck, catch)]
    fn numbers(sql: &str) -> Result<Vec<f64>, JsValue>;

    #[wasm_bindgen(js_namespace = babblecatDuck, catch)]
    fn strings(sql: &str) -> Result<Vec<String>, JsValue>;

    #[wasm_bindgen(js_namespace = babblecatDuck, catch)]
    fn blob(sql: &str) -> Result<Vec<u8>, JsValue>;

    /// Lets the file go once everything has been read from it.
    #[wasm_bindgen(js_namespace = babblecatDuck, catch)]
    fn done() -> Result<(), JsValue>;
}

/// An error of the page's as one of ours.
#[expect(clippy::needless_pass_by_value, reason = "what `map_err` hands over")]
fn js(e: JsValue) -> anyhow::Error {
    let text = e.dyn_ref::<js_sys::Error>().map(|e| String::from(e.message())).or_else(|| e.as_string());
    anyhow!(text.unwrap_or_else(|| format!("{e:?}")))
}

/// `DuckDB` as the page runs it.
struct Duck;

impl Engine for Duck {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "ids and counts, sent as numbers"
    )]
    fn search(&self, sql: &str, params: &[String]) -> Result<Vec<(u32, i64)>> {
        let found = search(sql, params.to_vec()).map_err(js)?;
        let total = found.first().copied().unwrap_or(0.0) as i64;
        Ok(found.iter().skip(1).map(|id| (*id as u32, total)).collect())
    }

    fn add_partners(&self, owner: u32, rows: &[(u32, f64)]) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        // Numbers only, so they can go in as they are: each list as one text
        // for the engine to part, which it does far sooner than it reads a
        // list of thousands written out as SQL.
        let ids: Vec<String> = rows.iter().map(|(id, _)| id.to_string()).collect();
        let fractions: Vec<String> = rows.iter().map(|(_, fraction)| format!("{fraction:?}")).collect();
        exec(&format!(
            "INSERT INTO partners SELECT {owner}, \
             unnest(string_split('{}', ',')::UINTEGER[]), unnest(string_split('{}', ',')::DOUBLE[])",
            ids.join(","),
            fractions.join(",")
        ))
        .map_err(js)
    }

    fn clear_partners(&self) -> Result<()> {
        exec("DELETE FROM partners").map_err(js)
    }

    fn exec(&self, sql: &str) -> Result<()> {
        exec(sql).map_err(js)
    }

    fn columns(&self) -> Result<Vec<String>> {
        columns().map_err(js)
    }

    fn numbers(&self, sql: &str) -> Result<Vec<f64>> {
        numbers(sql).map_err(js)
    }

    fn strings(&self, sql: &str) -> Result<Vec<String>> {
        strings(sql).map_err(js)
    }

    fn blob(&self, sql: &str) -> Result<Vec<u8>> {
        blob(sql).map_err(js)
    }
}

fn window() -> Result<web_sys::Window> {
    web_sys::window().context("no window")
}

/// Says how the loading is going, in the page's own words above the grid.
fn status(text: &str) {
    let found = web_sys::window().and_then(|w| w.document()).and_then(|d| d.get_element_by_id("status"));
    if let Some(element) = found {
        element.set_text_content(Some(text));
    }
}

/// Where the page keeps the options between visits.
const OPTIONS: &str = "babblecat.options";

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

/// Keeps the options for the next visit, if any has changed.
fn keep_options(app: &mut Hosted) {
    if let (Some(kept), Some(storage)) = (app.take_options(), storage()) {
        // A page that may not keep them has them for this visit only.
        drop(storage.set_item(OPTIONS, &kept));
    }
}

/// Everything the browser is made of, loaded.
async fn load() -> Result<Hosted> {
    status("Loading the words...");
    open(WORDS).await.map_err(js)?;
    status("Reading the words...");
    let db = site::read_db(&Duck)?;
    status("Reading the semantic bonuses...");
    let vectors = site::asset(&Duck, site::VECTORS)?;
    let sem = if vectors.is_empty() {
        Err(anyhow!("the site has no semantic data"))
    } else {
        let (bare, pairs) = (site::asset(&Duck, site::BARE)?, site::asset(&Duck, site::PAIRS)?);
        Semantic::from_parts(&db, &vectors, &bare, &pairs)
    };
    let thresholds = site::asset(&Duck, site::THRESHOLDS)?;
    done().map_err(js)?;
    let store = Store::over(&db, Box::new(Duck))?;
    let mut hosted = Hosted::new(db, store, sem, &thresholds);
    if let Some(kept) = storage().and_then(|storage| storage.get_item(OPTIONS).ok().flatten()) {
        hosted.set_options(&kept);
    }
    Ok(hosted)
}

/// A key of the page's as the browser hears of keys; `None` for one that is not its to take.
fn key_of(event: &web_sys::KeyboardEvent) -> Option<KeyEvent> {
    let name = event.key();
    let mut letters = name.chars();
    let code = match (letters.next(), letters.next()) {
        (Some(c), None) => KeyCode::Char(c),
        _ => match name.as_str() {
            "Backspace" => KeyCode::Backspace,
            "Enter" => KeyCode::Enter,
            "ArrowLeft" => KeyCode::Left,
            "ArrowRight" => KeyCode::Right,
            "ArrowUp" => KeyCode::Up,
            "ArrowDown" => KeyCode::Down,
            "Tab" if event.shift_key() => KeyCode::BackTab,
            "Tab" => KeyCode::Tab,
            "Delete" => KeyCode::Delete,
            "Home" => KeyCode::Home,
            "End" => KeyCode::End,
            "PageUp" => KeyCode::PageUp,
            "PageDown" => KeyCode::PageDown,
            "Escape" => KeyCode::Esc,
            "F1" => KeyCode::F(1),
            _ => return None,
        },
    };
    let mut modifiers = KeyModifiers::NONE;
    for (held, modifier) in [
        (event.ctrl_key(), KeyModifiers::CONTROL),
        (event.alt_key(), KeyModifiers::ALT),
        (event.shift_key(), KeyModifiers::SHIFT),
        (event.meta_key(), KeyModifiers::SUPER),
    ] {
        if held {
            modifiers = modifiers | modifier;
        }
    }
    // Copy, paste, reload and the like stay the page's.
    let letter = matches!(code, KeyCode::Char(_));
    if letter && event.meta_key() || (event.ctrl_key() && matches!(code, KeyCode::Char('c' | 'v' | 'q'))) {
        return None;
    }
    Some(KeyEvent::new(code, modifiers))
}

/// The element of the page that is the grid's alone. Ratzilla empties
/// whatever holds its grid each time the window changes size: left the body,
/// it takes the keyboard's box and button with it the moment a phone's
/// keyboard comes up.
const SCREEN: &str = "screen";

/// The grid as it is drawn: all there is in its element.
fn grid() -> Option<web_sys::Element> {
    web_sys::window()?.document()?.get_element_by_id(SCREEN)?.first_element_child()
}

/// The cell of the grid under a point of the page.
#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a cell of the screen")]
fn cell_at(x: f64, y: f64, size: (u16, u16)) -> Option<(u16, u16)> {
    let grid = grid()?;
    let rect = grid.get_bounding_client_rect();
    if size.0 == 0 || size.1 == 0 || rect.width() <= 0.0 || rect.height() <= 0.0 {
        return None;
    }
    let column = (x - rect.left()) / (rect.width() / f64::from(size.0));
    let row = (y - rect.top()) / (rect.height() / f64::from(size.1));
    (column >= 0.0 && row >= 0.0 && column < f64::from(size.0) && row < f64::from(size.1))
        .then_some((column as u16, row as u16))
}

/// A finger on the screen: the cell it came down on, and where it was when last heeded.
#[derive(Clone, Copy)]
struct Finger {
    at: (u16, u16),
    x: f64,
    y: f64,
    dragged: bool,
}

/// What the page has heard since it last drew a frame. Nothing is drawn
/// until something has happened: an idle page costs nothing.
#[derive(Clone, Default)]
struct Heard {
    /// Something happened that a new frame may show.
    changed: Rc<Cell<bool>>,
    /// When a key or the mouse last did something, in milliseconds.
    at: Rc<Cell<f64>>,
}

impl Heard {
    /// How long the keys must have paused before the semantic bonuses of the
    /// word the cursor has come to are worked out, in milliseconds: long
    /// enough that a key held down, or a word being typed, never waits on them.
    const PAUSE: f64 = 100.0;

    /// A key or the mouse did something.
    fn input(&self) {
        self.changed.set(true);
        self.at.set(js_sys::Date::now());
    }

    fn paused(&self) -> bool {
        js_sys::Date::now() - self.at.get() >= Heard::PAUSE
    }
}

/// How far a finger may stray, in pixels, and still have tapped.
const TAP_SLACK: f64 = 8.0;
/// How many rows a turn of the wheel scrolls: a drag turns it once for as many.
const ROWS_A_TURN: f64 = 3.0;
/// What the hidden box a phone types into is kept holding.
const HELD: &str = "=";

/// The height of a row of the grid, in pixels.
fn row_height(size: (u16, u16)) -> Option<f64> {
    let grid = grid()?;
    (size.1 > 0).then(|| grid.get_bounding_client_rect().height() / f64::from(size.1))
}

/// Whether a key was typed into the hidden box, which says so itself: see `run`.
fn typed_into_box(event: &web_sys::KeyboardEvent) -> bool {
    let boxed = event.target().is_some_and(|t| t.dyn_into::<web_sys::HtmlInputElement>().is_ok());
    let plain = !(event.ctrl_key() || event.alt_key() || event.meta_key());
    let name = event.key();
    boxed
        && plain
        && (name.chars().count() == 1 || matches!(name.as_str(), "Backspace" | "Unidentified" | "Process"))
}

/// Listens for an event of the page for as long as the page lives.
fn listen<E: JsCast + 'static>(name: &str, passive: bool, mut heard: impl FnMut(E) + 'static) -> Result<()> {
    let closure = Closure::<dyn FnMut(web_sys::Event)>::new(move |event: web_sys::Event| {
        if let Ok(event) = event.dyn_into::<E>() {
            heard(event);
        }
    });
    let options = web_sys::AddEventListenerOptions::new();
    options.set_passive(passive);
    window()?
        .add_event_listener_with_callback_and_add_event_listener_options(
            name,
            closure.as_ref().unchecked_ref(),
            &options,
        )
        .map_err(js)?;
    closure.forget();
    Ok(())
}

/// The page's ink and paper, for the cells that leave the choice to the terminal.
const INK: Color = Color::Rgb(226, 232, 240);
const PAPER: Color = Color::Rgb(15, 23, 42);

/// A terminal's named color as the page shows it: ratzilla's own are the dim
/// ones of an old console, too dark to read on a dark page.
fn shade(color: Color) -> Color {
    match color {
        Color::Black => Color::Rgb(30, 41, 59),
        Color::Red => Color::Rgb(248, 113, 113),
        Color::Green => Color::Rgb(74, 222, 128),
        Color::Yellow => Color::Rgb(250, 204, 21),
        Color::Blue => Color::Rgb(96, 165, 250),
        Color::Magenta => Color::Rgb(232, 121, 249),
        Color::Cyan => Color::Rgb(34, 211, 238),
        Color::Gray => Color::Rgb(203, 213, 225),
        Color::DarkGray => Color::Rgb(100, 116, 139),
        Color::LightRed => Color::Rgb(252, 165, 165),
        Color::LightGreen => Color::Rgb(134, 239, 172),
        Color::LightYellow => Color::Rgb(253, 224, 71),
        Color::LightBlue => Color::Rgb(147, 197, 253),
        Color::LightMagenta => Color::Rgb(240, 171, 252),
        Color::LightCyan => Color::Rgb(103, 232, 249),
        Color::White => Color::Rgb(248, 250, 252),
        other => other,
    }
}

/// Gives every cell of a frame the colors the page should show: the named
/// ones through `shade`, and a reversed cell its two colors already swapped,
/// since ratzilla reverses a cell of no color to white on white.
fn paint(buffer: &mut Buffer) {
    for cell in &mut buffer.content {
        let (fg, bg) = (shade(cell.fg), shade(cell.bg));
        if cell.modifier.contains(Modifier::REVERSED) {
            cell.modifier.remove(Modifier::REVERSED);
            cell.fg = if bg == Color::Reset { PAPER } else { bg };
            cell.bg = if fg == Color::Reset { INK } else { fg };
        } else {
            cell.fg = if fg == Color::Reset { INK } else { fg };
            cell.bg = bg;
        }
    }
}

/// The page's type at its full size, and the fewest columns the browser is
/// given: on a screen too narrow for those the type shrinks until they fit.
const TYPE_PX: f64 = 14.0;
const FEWEST_COLUMNS: f64 = 68.0;

/// The room there is to draw in: what is left of the window above a phone's keyboard.
fn room(window: &web_sys::Window, body: &web_sys::HtmlElement) -> (f64, f64) {
    let number = |of: &JsValue, name: &str| js_sys::Reflect::get(of, &name.into()).ok()?.as_f64();
    let seen = js_sys::Reflect::get(window, &"visualViewport".into()).ok().filter(JsValue::is_object);
    let seen = seen.and_then(|v| Some((number(&v, "width")?, number(&v, "height")?)));
    seen.unwrap_or_else(|| {
        let all = body.get_bounding_client_rect();
        (all.width(), all.height())
    })
}

/// How many cells of the page's type fit the window, measured as ratzilla
/// measures them to lay its grid out. Sets the size of that type first.
#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "cells that fit a window")]
fn fitting() -> Option<Size> {
    let window = web_sys::window()?;
    let document = window.document()?;
    let body = document.body()?;
    let (width, height) = room(&window, &body);
    let measure = |px: f64| {
        body.style().set_property("font-size", &format!("{px:.2}px")).ok()?;
        let row = document.create_element("pre").ok()?;
        row.set_attribute("style", "margin: 0; padding: 0; border: 0; line-height: normal;").ok()?;
        let cell = document.create_element("span").ok()?;
        cell.set_inner_html("\u{2588}");
        cell.set_attribute("style", "display: inline-block; width: 1ch;").ok()?;
        row.append_child(&cell).ok()?;
        body.append_child(&row).ok()?;
        let measured = cell.get_bounding_client_rect();
        body.remove_child(&row).ok()?;
        (measured.width() > 0.0 && measured.height() > 0.0).then(|| (measured.width(), measured.height()))
    };
    let mut cell = measure(TYPE_PX)?;
    if width / cell.0 < FEWEST_COLUMNS {
        // A hair under, so that rounding never leaves a column short.
        cell = measure(TYPE_PX * width / (cell.0 * FEWEST_COLUMNS) * 0.995)?;
    }
    Some(Size::new((width / cell.0) as u16, (height / cell.1) as u16))
}

/// Ratzilla's grid, saying the size it really has. Its own `size` is a guess
/// from the window alone (a cell of 10 by 20 pixels), so the browser would
/// draw into one corner of the grid and take the mouse to be elsewhere.
struct Grid {
    inner: DomBackend,
    size: Rc<Cell<Size>>,
}

impl Backend for Grid {
    type Error = <DomBackend as Backend>::Error;

    fn draw<'a, I>(&mut self, content: I) -> Result<(), Self::Error>
    where
        I: Iterator<Item = (u16, u16, &'a ScreenCell)>,
    {
        self.inner.draw(content)
    }

    fn hide_cursor(&mut self) -> Result<(), Self::Error> {
        self.inner.hide_cursor()
    }

    fn show_cursor(&mut self) -> Result<(), Self::Error> {
        self.inner.show_cursor()
    }

    fn get_cursor_position(&mut self) -> Result<Position, Self::Error> {
        self.inner.get_cursor_position()
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> Result<(), Self::Error> {
        self.inner.set_cursor_position(position)
    }

    fn clear(&mut self) -> Result<(), Self::Error> {
        self.inner.clear()
    }

    fn clear_region(&mut self, clear_type: ClearType) -> Result<(), Self::Error> {
        self.inner.clear_region(clear_type)
    }

    fn size(&self) -> Result<Size, Self::Error> {
        Ok(self.size.get())
    }

    fn window_size(&mut self) -> Result<WindowSize, Self::Error> {
        self.inner.window_size()
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        self.inner.flush()
    }
}

/// Calls `frame` before every repaint of the page, for as long as the page lives.
fn every_frame(mut frame: impl FnMut() + 'static) {
    type Again = Rc<RefCell<Option<Closure<dyn FnMut()>>>>;
    let again: Again = Rc::new(RefCell::new(None));
    let request = |closure: &Closure<dyn FnMut()>| {
        if let Some(window) = web_sys::window() {
            // A page that can't ask for a frame has stopped drawing; there is no one to tell.
            drop(window.request_animation_frame(closure.as_ref().unchecked_ref()));
        }
    };
    let next = Rc::clone(&again);
    *again.borrow_mut() = Some(Closure::new(move || {
        frame();
        if let Some(closure) = next.borrow().as_ref() {
            request(closure);
        }
    }));
    if let Some(closure) = again.borrow().as_ref() {
        request(closure);
    }
}

async fn run() -> Result<()> {
    let app = Rc::new(RefCell::new(load().await?));
    status("");
    let fits = Rc::new(Cell::new(fitting().context("the page's type could not be measured")?));
    let inner = DomBackend::new_by_id(SCREEN).map_err(|e| anyhow!("{e}"))?;
    let mut terminal = Terminal::new(Grid { inner, size: Rc::clone(&fits) }).map_err(|e| anyhow!("{e}"))?;
    let heard = Heard::default();
    heard.changed.set(true);
    let (resized, redraw) = (Rc::clone(&fits), Rc::clone(&heard.changed));
    listen("resize", true, move |_: web_sys::Event| {
        if let Some(size) = fitting() {
            resized.set(size);
        }
        redraw.set(true);
    })?;
    // The size of the last frame drawn: what the mouse is measured against.
    let size = Rc::new(Cell::new((0u16, 0u16)));

    let (keys, pressed) = (Rc::clone(&app), heard.clone());
    listen("keydown", false, move |event: web_sys::KeyboardEvent| {
        if typed_into_box(&event) {
            return;
        }
        let Some(key) = key_of(&event) else { return };
        event.prevent_default();
        keys.borrow_mut().key(key);
        keep_options(&mut keys.borrow_mut());
        pressed.input();
        if let (Some(text), Some(window)) = (super::take_copied(), web_sys::window()) {
            // If the page may not write to the clipboard there is nothing more to do.
            drop(window.navigator().clipboard().write_text(&text));
        }
    })?;
    // A mouse presses and hovers. A finger taps, which is a press once it lifts
    // without having moved, or drags, which turns the wheel under where it began.
    let finger: Rc<Cell<Option<Finger>>> = Rc::new(Cell::new(None));
    for name in ["pointerdown", "pointermove", "pointerup", "pointercancel"] {
        let (mice, size, finger) = (Rc::clone(&app), Rc::clone(&size), Rc::clone(&finger));
        let pointed = heard.clone();
        listen(name, true, move |event: web_sys::PointerEvent| {
            // The keyboard's button is the page's own.
            let target = event.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok());
            if target.is_some_and(|t| t.id() == "keyboard") {
                return;
            }
            let (x, y) = (f64::from(event.client_x()), f64::from(event.client_y()));
            let send = |kind, (column, row)| {
                let event = MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE };
                if mice.borrow_mut().mouse(event) {
                    pointed.input();
                }
                keep_options(&mut mice.borrow_mut());
            };
            if event.pointer_type() != "touch" {
                let kind = match event.type_().as_str() {
                    "pointerdown" if event.button() == 0 => MouseEventKind::Down(MouseButton::Left),
                    "pointermove" => MouseEventKind::Moved,
                    _ => return,
                };
                if let Some(at) = cell_at(x, y, size.get()) {
                    send(kind, at);
                }
                return;
            }
            match (event.type_().as_str(), finger.get()) {
                ("pointerdown", _) => {
                    finger.set(cell_at(x, y, size.get()).map(|at| Finger { at, x, y, dragged: false }));
                }
                ("pointermove", Some(mut held)) => {
                    let step = row_height(size.get()).unwrap_or(16.0) * ROWS_A_TURN;
                    held.dragged |= (x - held.x).abs() > TAP_SLACK || (y - held.y).abs() > TAP_SLACK;
                    while held.dragged && (y - held.y).abs() >= step {
                        // The text follows the finger: dragged up, it scrolls down.
                        let up = y > held.y;
                        send(if up { MouseEventKind::ScrollUp } else { MouseEventKind::ScrollDown }, held.at);
                        held.y += if up { step } else { -step };
                    }
                    finger.set(Some(held));
                }
                ("pointerup", Some(held)) => {
                    finger.set(None);
                    if !held.dragged {
                        send(MouseEventKind::Down(MouseButton::Left), held.at);
                    }
                }
                _ => finger.set(None),
            }
        })?;
    }
    // A phone's keyboard types into the page's hidden box, and only the box
    // can say what: its keys have no names. It is kept holding one mark, so
    // that a backspace too leaves a trace.
    let (typed, tapped) = (Rc::clone(&app), heard.clone());
    listen("input", true, move |event: web_sys::Event| {
        let Some(keys) = event.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok()) else {
            return;
        };
        let value = keys.value();
        keys.set_value(HELD);
        tapped.input();
        let mut app = typed.borrow_mut();
        match value.strip_prefix(HELD) {
            Some(text) => {
                for c in text.chars() {
                    app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
                }
            }
            None => app.key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE)),
        }
    })?;
    listen("focusin", true, move |event: web_sys::Event| {
        if let Some(keys) = event.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok()) {
            keys.set_value(HELD);
        }
    })?;
    let (wheels, wheel_size, turned) = (Rc::clone(&app), Rc::clone(&size), heard.clone());
    listen("wheel", false, move |event: web_sys::WheelEvent| {
        let at = cell_at(f64::from(event.client_x()), f64::from(event.client_y()), wheel_size.get());
        let Some((column, row)) = at else { return };
        event.prevent_default();
        // Sideways when it turns more that way than up or down.
        let (x, y) = (event.delta_x(), event.delta_y());
        let kind = match (x.abs() > y.abs(), x < 0.0, y < 0.0) {
            (true, true, _) => MouseEventKind::ScrollLeft,
            (true, false, _) => MouseEventKind::ScrollRight,
            (false, _, true) => MouseEventKind::ScrollUp,
            (false, _, false) => MouseEventKind::ScrollDown,
        };
        wheels.borrow_mut().mouse(MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE });
        turned.input();
    })?;

    every_frame(move || {
        let mut app = app.borrow_mut();
        // A frame is drawn when something has happened, or when the keys have
        // paused and something was waiting for that.
        let paused = heard.paused();
        if !heard.changed.replace(false) && !(paused && app.behind()) {
            return;
        }
        let drawn = terminal.draw(|f| {
            let area = f.area();
            size.set((area.width, area.height));
            app.draw(f, paused);
            paint(f.buffer_mut());
        });
        if let Err(e) = drawn {
            status(&format!("babblecat could not draw: {e}"));
        }
    });
    Ok(())
}

/// Starts the browser on the page; a failure is said where the loading was.
pub(crate) fn start() {
    console_error_panic_hook::set_once();
    wasm_bindgen_futures::spawn_local(async {
        if let Err(e) = run().await {
            status(&format!("babblecat could not start: {e:#}"));
        }
    });
}
