//! Rack mode: the list shows the ways to split the rack into several words
//! instead of the words one at a time.

use super::glyph::glyph_small;
use super::layout::{cells, scrolled, wrap_around};
use super::theme::{ORANGE, accent, dim, kind_color, lacking, marks_line, pct, styled};
use super::word::{Rows, TableKind};
use super::{Action, App, MAX_ROWS, Pane};
use crate::data::{Kind, LetterCounts, UnitId};
use crate::filter::{Filter, Search, Sort};
use crate::split::{Limits, Split, SplitSearch, SplitSort, splits};
use ratatui::Frame;
use ratatui::layout::{Constraint, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Cell, Paragraph, Row, Table};
use std::collections::HashMap;

/// The state of rack mode.
#[derive(Default)]
pub(super) struct SplitView {
    pub(super) on: bool,
    pub(super) sort: SplitSort,
    pub(super) search: SplitSearch,
    pub(super) rows: Vec<Split>,
    /// The search gave up before it had seen every split.
    pub(super) cut: bool,
    /// The mods with a bonus on each building looked up so far.
    mods: HashMap<UnitId, HashMap<UnitId, f32>>,
    /// The row the Details pane last showed.
    shown: Option<usize>,
    /// Word mode: the box under Details shows the splits that use the
    /// selected word, not its semantic bonuses.
    pub(super) side: bool,
    /// Those splits, once worked out.
    pub(super) beside: Option<Beside>,
    /// The first of them shown.
    pub(super) beside_offset: usize,
    /// The words every split of the list must hold.
    pub(super) locked: Vec<UnitId>,
}

/// The splits of the rack that use one word.
pub(super) struct Beside {
    unit: UnitId,
    pub(super) rows: Vec<Split>,
    pub(super) total: usize,
    pub(super) cut: bool,
}

/// How many splits the box under Details holds.
const SIDE_ROWS: usize = 500;

/// Where a table of splits put its rows, by index, and its words.
pub(super) struct Drawn {
    pub(super) rows: Vec<(usize, Rect)>,
    pub(super) words: Vec<(UnitId, Rect)>,
}

/// A semantic bonus a split would bring.
struct Bonus {
    modifier: UnitId,
    building: UnitId,
    fraction: f32,
}

/// The columns after the words, in the order they are shown.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Col {
    Pts,
    Towers,
    Harvesters,
    Mods,
    /// How many of the words are cursed.
    Cursed,
    Longest,
    Left,
    Bonus,
}

impl Col {
    const ALL: [Col; 8] =
        [Col::Pts, Col::Towers, Col::Harvesters, Col::Mods, Col::Cursed, Col::Longest, Col::Left, Col::Bonus];

    /// The order they are given up in as the list narrows.
    const FOLDS: [Col; 8] =
        [Col::Bonus, Col::Left, Col::Longest, Col::Mods, Col::Harvesters, Col::Towers, Col::Cursed, Col::Pts];

    fn header(self) -> &'static str {
        match self {
            Col::Pts => "Pts",
            Col::Towers => "Twr",
            Col::Harvesters => "Hrv",
            Col::Mods => "Mod",
            Col::Cursed => "Crs",
            Col::Longest => "Len",
            Col::Left => "Left",
            Col::Bonus => "Bonus",
        }
    }

    fn width(self) -> u16 {
        match self {
            Col::Pts | Col::Towers | Col::Harvesters | Col::Mods | Col::Cursed | Col::Longest => 3,
            Col::Left => 6,
            Col::Bonus => 5,
        }
    }
}

impl App {
    /// Rows in the list, whichever it is showing.
    pub(super) fn list_len(&self) -> usize {
        if self.split.on { self.split.rows.len() } else { self.list.ids.len() }
    }

    pub(super) fn selected_split(&self) -> Option<&Split> {
        self.split.rows.get(self.list.selected).filter(|_| self.split.on)
    }

    /// The letters the selected row would take off the rack.
    pub(super) fn selected_letters(&self) -> Option<LetterCounts> {
        let words: Vec<UnitId> = match self.selected_split() {
            Some(split) => split.words.clone(),
            None => self.selected_id().into_iter().collect(),
        };
        let letters: String = words.iter().map(|&id| self.unit(id).word.as_str()).collect();
        Some(LetterCounts::of(&letters)).filter(|counts| !counts.is_empty())
    }

    /// The splits of the rack over the words the filters let through; with
    /// `with`, only those that hold that word.
    fn find_splits(&self, with: Option<UnitId>, keep: usize) -> anyhow::Result<crate::split::Splits> {
        // Every word of a split comes off the rack: none may be short of a letter.
        // What is asked for (a stat, the pattern, the condition) is asked of the
        // split, not of each word: some word must have it.
        let mut filter = Filter { missing: 0, ..self.filter() };
        let stats = std::mem::take(&mut filter.search.stats);
        let glob = std::mem::take(&mut filter.glob);
        let condition = std::mem::take(&mut filter.condition);
        let mut asked: Vec<Filter> = stats
            .into_iter()
            .map(|stat| Filter {
                search: Search { stats: vec![stat], ..filter.search.clone() },
                ..filter.clone()
            })
            .collect();
        // Not of the splits that are there to show a word. Each pattern wants
        // a word of its own.
        let mut patterns: Vec<Filter> = Vec::new();
        if with.is_none() {
            let globs = glob.split([',', ' ']).filter(|glob| !glob.is_empty()).take(16);
            patterns = globs.map(|glob| Filter { glob: glob.to_string(), ..filter.clone() }).collect();
            if !condition.trim().is_empty() {
                asked.push(Filter { condition, ..filter.clone() });
            }
        }
        asked.truncate(64);
        let search = |filter: &Filter| -> anyhow::Result<Vec<UnitId>> {
            match &filter.rack {
                Some(_) => Ok(self.store.search(&self.db, filter, Sort::Points, None, usize::MAX >> 2)?.ids),
                None => Ok(Vec::new()),
            }
        };
        let ids = search(&filter)?;
        let mut has: HashMap<UnitId, u64> = ids.iter().map(|&id| (id, 0)).collect();
        for (bit, asked) in asked.iter().enumerate() {
            for id in search(asked)? {
                if let Some(has) = has.get_mut(&id) {
                    *has |= 1 << bit;
                }
            }
        }
        let mut matches: HashMap<UnitId, u16> = HashMap::new();
        for (bit, pattern) in patterns.iter().enumerate() {
            for id in search(pattern)? {
                *matches.entry(id).or_default() |= 1 << bit;
            }
        }
        let of =
            |id: &UnitId| (*id, has.get(id).copied().unwrap_or(0), matches.get(id).copied().unwrap_or(0));
        let words: Vec<(UnitId, u64, u16)> = ids.iter().map(of).collect();
        let level = self.level.as_ref();
        let limits = Limits {
            unique_tower_letter: level.is_some_and(|l| l.unique_tower_letter),
            unique_tower_len: level.is_some_and(|l| l.unique_tower_len),
            unique_mod_len: level.is_some_and(|l| l.unique_mod_len),
            stats: (0..asked.len()).fold(0, |all, bit| all | (1 << bit)),
            patterns: u32::try_from(patterns.len()).unwrap_or(0),
            with: with.map_or_else(|| self.split.locked.clone(), |with| vec![with]),
        };
        let rack = filter.rack.unwrap_or_default();
        // The criteria for a split as a whole belong to rack mode.
        let any = SplitSearch::default();
        let (search, sort) =
            if with.is_some() { (&any, SplitSort::Points) } else { (&self.split.search, self.split.sort) };
        Ok(splits(&self.db, &words, &rack, search, sort, &limits, keep))
    }

    /// Splits the rack again and puts the cursor back at the top.
    pub(super) fn refresh_splits(&mut self) {
        let found = match self.find_splits(None, MAX_ROWS) {
            Ok(found) => found,
            Err(e) => {
                let text = format!("{e:#}");
                self.list.error = Some(text.lines().next().unwrap_or("").to_string());
                return;
            }
        };
        self.split.rows = found.rows;
        self.split.cut = found.cut;
        self.split.shown = None;
        self.list.ids.clear();
        self.list.total = found.total;
        self.list.error = None;
        self.list.selected = 0;
        self.list.offset = 0;
    }

    /// True when the box of splits that use the selected word is showing and out of date.
    pub(super) fn word_splits_stale(&self) -> bool {
        self.split.side
            && !self.split.on
            && self.selected_id() != self.split.beside.as_ref().map(|beside| beside.unit)
    }

    /// Works out the splits that use the selected word. Called when the
    /// keyboard is idle, like the bonuses the box otherwise shows.
    pub(super) fn update_word_splits(&mut self) {
        if !self.word_splits_stale() {
            return;
        }
        self.split.beside_offset = 0;
        self.split.beside = self.selected_id().map(|unit| self.splits_with(unit));
    }

    /// The splits of the rack that use a word.
    pub(super) fn splits_with(&self, unit: UnitId) -> Beside {
        // A search that fails has already said so on the list.
        let found = self.find_splits(Some(unit), SIDE_ROWS).ok();
        let (rows, total, cut) = found.map_or((Vec::new(), 0, false), |f| (f.rows, f.total, f.cut));
        Beside { unit, rows, total, cut }
    }

    /// Builds every word of the selected split.
    pub(super) fn build_split(&mut self) {
        let Some(split) = self.selected_split() else { return };
        for id in split.words.clone() {
            self.spend(id);
        }
        self.used_changed();
        self.refresh();
    }

    /// The semantic bonuses a split would bring: between its own mods and
    /// buildings, and with what is already built.
    fn split_bonuses(&mut self, words: &[UnitId]) -> Vec<Bonus> {
        let Some(sem) = self.index.sem.clone() else { return Vec::new() };
        let mut bonuses = Vec::new();
        for &word in words {
            let is_mod = self.db[word].kind().is_mod();
            for fit in self.built.fits.get(&word).map(Vec::as_slice).unwrap_or_default() {
                let (modifier, building) = if is_mod { (word, fit.partner) } else { (fit.partner, word) };
                bonuses.push(Bonus { modifier, building, fraction: fit.fraction });
            }
            if is_mod {
                continue;
            }
            let db = &self.db;
            let mods = self.split.mods.entry(word).or_insert_with(|| sem.mods_for(db, &db[word].word));
            for &modifier in words {
                if let Some(&fraction) = mods.get(&modifier) {
                    bonuses.push(Bonus { modifier, building: word, fraction });
                }
            }
        }
        bonuses.sort_by(|a, b| b.fraction.total_cmp(&a.fraction));
        bonuses
    }

    /// How many words of a split are cursed.
    fn cursed_in(&self, split: &Split) -> usize {
        split.words.iter().filter(|&&id| self.db.cursed.contains(&self.unit(id).word)).count()
    }

    /// The words of a split, each in the color of its kind.
    fn split_words(&self, split: &Split) -> Line<'static> {
        let mut spans = Vec::new();
        for (n, &id) in split.words.iter().enumerate() {
            if n > 0 {
                spans.push(Span::raw(" "));
            }
            let u = self.unit(id);
            spans.push(Span::styled(u.word.to_uppercase(), Style::new().fg(kind_color(u.kind()))));
        }
        Line::from(spans)
    }

    pub(super) fn draw_splits(&mut self, f: &mut Frame, area: Rect) {
        self.scrolls.add(area, Pane::List);
        // The locked words follow the name; a click lets one go.
        let mut title = vec![Span::raw(" Rack splits ")];
        let mut x = area.x + 1 + cells(" Rack splits ".len());
        if !self.split.locked.is_empty() {
            title.push(Span::styled("Locked: ", dim()));
            x += cells("Locked: ".len());
        }
        for id in self.split.locked.clone() {
            let chip = format!("{} \u{d7}", self.unit(id).word.to_uppercase());
            let w = cells(chip.chars().count());
            self.hits.add(Rect::new(x, area.y, w, 1).intersection(area), Action::Lock(id));
            title.push(Span::styled(chip, Style::new().fg(ORANGE)));
            title.push(Span::raw(" "));
            x += w + 1;
        }
        let block = Block::bordered().title(Line::from(title));
        let inner = block.inner(area);
        f.render_widget(block, area);
        if self.split.rows.is_empty() {
            let message = if self.rack().is_none() { "Rack is empty." } else { "No splits." };
            f.render_widget(Paragraph::new(message), inner);
            return;
        }
        self.list.page = usize::from(inner.height.saturating_sub(1)).max(1);
        self.list.offset = scrolled(self.list.offset, self.list.selected, self.list.page);
        let visible: Vec<(usize, Split)> =
            self.split.rows.iter().cloned().enumerate().skip(self.list.offset).take(self.list.page).collect();
        for (n, row) in self.split_table(f, inner, &visible, Some(self.list.selected)).rows {
            self.hits.add(row, Action::SelectRow(n));
        }
    }

    /// The names of the box under Details, the one showing first, and where each is.
    pub(super) fn side_title(&mut self, area: Rect) -> Line<'static> {
        let names = [(" Semantic Bonuses ", false), (" Splits ", true)];
        let mut x = area.x + 1;
        let mut spans = Vec::new();
        for (name, side) in names {
            let on = side == self.split.side;
            spans
                .push(Span::styled(name, if on { Style::new().add_modifier(Modifier::BOLD) } else { dim() }));
            let w = cells(name.len());
            self.hits.add(Rect::new(x, area.y, w, 1).intersection(area), Action::Side(side));
            x += w;
        }
        // The table showing opens on its own, larger.
        if let Some(id) = self.selected_id() {
            let kind = if self.split.side { TableKind::Splits } else { TableKind::Bonuses };
            spans.push(self.larger(x, area, Action::Table(kind, id)));
            spans.push(Span::raw(" "));
        }
        Line::from(spans)
    }

    /// Word mode's box under Details when it shows the splits that use the selected word.
    pub(super) fn draw_word_splits(&mut self, f: &mut Frame, area: Rect) {
        self.scrolls.add(area, Pane::BonusBox);
        let block = Block::bordered();
        let inner = block.inner(area);
        let message = match &self.split.beside {
            _ if self.rack().is_none() => Some("Rack is empty."),
            None => Some(""),
            Some(beside) if beside.rows.is_empty() => Some("No splits."),
            Some(_) => None,
        };
        let counts = self.split.beside.as_ref().filter(|_| message.is_none()).map(|beside| {
            let listed = if beside.total > beside.rows.len() {
                format!(" (top {} listed)", beside.rows.len())
            } else {
                String::new()
            };
            format!(" Total: {}{listed}{} ", beside.total, if beside.cut { "  Search cut short" } else { "" })
        });
        f.render_widget(block.title_bottom(counts.unwrap_or_default()), area);
        let title = self.side_title(area);
        f.render_widget(
            Paragraph::new(title),
            Rect { x: area.x + 1, height: 1, width: area.width.saturating_sub(2), ..area },
        );
        if let Some(message) = message {
            f.render_widget(Paragraph::new(message).style(dim()), inner);
            return;
        }
        let rows = self.split.beside.as_ref().map(|beside| beside.rows.clone()).unwrap_or_default();
        let page = usize::from(inner.height.saturating_sub(1)).max(1);
        self.split.beside_offset = self.split.beside_offset.min(rows.len().saturating_sub(page));
        let visible: Vec<(usize, Split)> =
            rows.into_iter().enumerate().skip(self.split.beside_offset).take(page).collect();
        // A row opens the split, each word its own modal.
        let drawn = self.split_table(f, inner, &visible, None);
        for (n, row) in drawn.rows {
            self.hits.add(row, Action::Rack(Rows::Side, n));
        }
        for (id, at) in drawn.words {
            self.hits.add(at, Action::Word(id));
        }
    }

    /// Draws rows of splits and says where each row and each word went.
    pub(super) fn split_table(
        &mut self,
        f: &mut Frame,
        inner: Rect,
        visible: &[(usize, Split)],
        selected: Option<usize>,
    ) -> Drawn {
        // The words are shown whole; the numbers go, last first, to make room.
        let width =
            |split: &Split| -> usize { split.words.iter().map(|&id| self.unit(id).word.len() + 1).sum() };
        let longest = cells(visible.iter().map(|(_, split)| width(split)).max().unwrap_or(0));
        let mut cols: Vec<Col> = Col::ALL.to_vec();
        let taken = |cols: &[Col]| 2 + longest + cols.iter().map(|col| col.width() + 1).sum::<u16>();
        for fold in Col::FOLDS {
            if taken(&cols) <= inner.width.saturating_add(1) {
                break;
            }
            cols.retain(|&col| col != fold);
        }
        let mut header = vec!["", "Words"];
        header.extend(cols.iter().map(|col| col.header()));
        let mut widths = vec![Constraint::Length(1), Constraint::Min(longest.saturating_sub(1))];
        widths.extend(cols.iter().map(|col| Constraint::Length(col.width())));

        let mut rows = Vec::new();
        let mut shown = Drawn { rows: Vec::new(), words: Vec::new() };
        for ((n, split), y) in visible.iter().zip(inner.y + 1..) {
            let bonuses = self.split_bonuses(&split.words).len();
            let cursed = self.cursed_in(split);
            let star = if split.perfect() { "\u{2b51}" } else { "" };
            // The counts of each kind, in the kind's color.
            let count =
                |n: u32, kind: Kind| Cell::from(format!("{n:>3}")).style(Style::new().fg(kind_color(kind)));
            let mut row = vec![Cell::from(star).style(accent()), Cell::from(self.split_words(split))];
            row.extend(cols.iter().map(|col| match col {
                Col::Pts => Cell::from(format!("{:>3}", split.points)),
                Col::Towers => count(split.towers, Kind::Tower),
                Col::Harvesters => count(split.harvesters, Kind::Harvester),
                Col::Mods => count(split.mods, Kind::Action),
                Col::Cursed if cursed == 0 => Cell::from(""),
                Col::Cursed => Cell::from(format!("{cursed:>3}")).style(Style::new().fg(Color::Red)),
                Col::Longest => Cell::from(format!("{:>3}", split.longest)),
                Col::Left if split.left.is_empty() => Cell::from(""),
                Col::Left if split.left.len() > 6 => {
                    Cell::from(split.left.len().to_string()).style(lacking())
                }
                Col::Left => Cell::from(split.left.clone()).style(lacking()),
                Col::Bonus if bonuses == 0 => Cell::from(""),
                Col::Bonus => Cell::from(format!("{bonuses:>5}")).style(accent()),
            }));
            let on = selected == Some(*n);
            let style = if on { Style::new().add_modifier(Modifier::REVERSED) } else { Style::new() };
            rows.push(Row::new(row).style(style));
            shown.rows.push((*n, Rect::new(inner.x, y, inner.width, 1)));
            // The words start after the star's column, a space between them.
            let mut x = inner.x + 2;
            for &id in &split.words {
                let w = cells(self.unit(id).word.len());
                shown.words.push((id, Rect::new(x, y, w, 1).intersection(inner)));
                x = x.saturating_add(w + 1);
            }
        }
        f.render_widget(Table::new(rows, widths).header(Row::new(header).style(dim())), inner);
        shown
    }

    /// The Details pane of rack mode: the selected split's sums, then each of its words.
    pub(super) fn draw_split_detail(&mut self, f: &mut Frame, area: Rect) {
        self.scrolls.add(area, Pane::Detail);
        let block = Block::bordered().title(" Details ");
        let Some(split) = self.selected_split().cloned() else {
            f.render_widget(block, area);
            return;
        };
        if self.split.shown != Some(self.list.selected) {
            self.split.shown = Some(self.list.selected);
            self.detail.offset = 0;
        }
        let inner = block.inner(area);
        let (offset, more) = self.draw_split(f, inner, &split, self.detail.offset);
        self.detail.offset = offset;
        f.render_widget(if more { block.title_bottom(" scroll for more ") } else { block }, area);
    }

    /// Draws a split in `inner` from row `offset`: its sums, then each of its
    /// words. Returns the offset, held to the end of the text, and whether
    /// there is more text than fits.
    pub(super) fn draw_split(
        &mut self,
        f: &mut Frame,
        inner: Rect,
        split: &Split,
        offset: usize,
    ) -> (usize, bool) {
        let label = |text: &str| Span::styled(text.to_string(), dim());
        let count = split.words.len();
        let mut top = vec![
            Span::raw(format!("{count} word{}", if count == 1 { "" } else { "s" })),
            label("   Points: "),
            Span::raw(split.points.to_string()),
        ];
        if split.perfect() {
            top.push(Span::styled("   \u{2b51} every letter used", accent()));
        } else {
            top.push(label("   Left: "));
            top.push(Span::styled(split.left.clone(), lacking()));
        }
        let cursed = self.cursed_in(split);
        if cursed > 0 {
            top.push(Span::styled(format!("   Cursed: {cursed}"), Style::new().fg(Color::Red)));
        }
        let mut lines = vec![Line::from(top)];
        let bonuses = self.split_bonuses(&split.words);
        if !bonuses.is_empty() {
            let mut spans = vec![label(&format!("SEMANTIC BONUSES ({}): ", bonuses.len()))];
            for (n, bonus) in bonuses.iter().enumerate() {
                if n > 0 {
                    spans.push(Span::raw(", "));
                }
                let (modifier, building) = (self.unit(bonus.modifier), self.unit(bonus.building));
                let text = format!(
                    "{} \u{2192} {} ({})",
                    modifier.word.to_uppercase(),
                    building.word.to_uppercase(),
                    pct(bonus.fraction)
                );
                spans.push(Span::styled(text, accent()));
            }
            lines.push(Line::from(spans));
        }
        let (full, height) = (usize::from(inner.width.max(1)), usize::from(inner.height));
        let mut lines = wrap_around(lines, full, 0, full);
        // Where each word's name is: it opens the word's modal. And its buttons.
        let mut headings: Vec<(usize, UnitId)> = Vec::new();
        let mut buttons: Vec<(usize, u16, u16, Action)> = Vec::new();
        let face = Style::new().fg(Color::Rgb(15, 23, 42)).bg(Color::Rgb(203, 213, 225));
        for &id in &split.words {
            let u = self.unit(id);
            let mut card = vec![Line::from(vec![
                Span::styled(u.word.to_uppercase(), Style::new().fg(ORANGE).add_modifier(Modifier::BOLD)),
                label(&format!(" ({})", u.kind().label())),
            ])];
            card.extend(u.card().iter().map(|l| styled(l, true)));
            card.extend(marks_line(self.db.save.marks(&u.word)));
            if self.db.cursed.contains(&u.word) {
                card.push(Line::styled("CURSED", Style::new().fg(Color::Red)));
            }
            // A building's letter sits to the right of its card: the small one,
            // since there are several cards to a pane. Gone where the pane is narrow.
            let (icon, wide) =
                if u.kind().is_building() && full >= 34 { (glyph_small(u), 8) } else { (Vec::new(), 0) };
            let narrow = full.saturating_sub(wide + 1);
            let mut card = wrap_around(card, narrow, icon.len(), full);
            card.resize(card.len().max(icon.len()), Line::default());
            for (line, row) in card.iter_mut().zip(icon) {
                let gap = (full - wide).saturating_sub(line.width());
                line.spans.push(Span::raw(" ".repeat(gap)));
                line.spans.extend(row.spans);
            }
            lines.push(Line::default());
            headings.push((lines.len(), id));
            lines.extend(card);
            let lock = if self.split.locked.contains(&id) { " Unlock " } else { " Lock " };
            buttons.push((lines.len(), 0, 7, Action::BuildWord(id)));
            buttons.push((lines.len(), 8, cells(lock.len()), Action::Lock(id)));
            lines.push(Line::from(vec![
                Span::styled(" Build ", face),
                Span::raw(" "),
                Span::styled(lock, face),
            ]));
        }
        let offset = offset.min(lines.len().saturating_sub(height));
        let more = lines.len() > height;
        f.render_widget(Paragraph::new(lines).scroll((cells(offset), 0)), inner);
        for (line, id) in headings {
            let Some(row) = line.checked_sub(offset) else { continue };
            let at =
                Rect::new(inner.x, inner.y.saturating_add(cells(row)), cells(self.unit(id).word.len()), 1);
            self.hits.add(at.intersection(inner), Action::Word(id));
        }
        for (line, x, w, action) in buttons {
            let Some(row) = line.checked_sub(offset) else { continue };
            let at = Rect::new(inner.x.saturating_add(x), inner.y.saturating_add(cells(row)), w, 1);
            self.hits.add(at.intersection(inner), action);
        }
        (offset, more)
    }
}
