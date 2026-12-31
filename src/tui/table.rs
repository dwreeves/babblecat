//! The one table of words, shared by the word list, the bonus box, the bonus
//! modal, the loadout and the used words.

use super::partners::{Fit, PartnerData, Status};
use super::theme::{self, accent, dim, kind_color, lacking, marks, pct, styled};
use crate::data::{Boost, Db, LetterCounts, UnitId};
use ratatui::Frame;
use ratatui::layout::{Constraint, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Row, Table};
use std::collections::{HashMap, HashSet};

/// The one table of words. The word list, the bonus box and the bonus modal
/// all draw through this, so a column or style change lands in all three.
pub(super) struct WordTable<'a> {
    pub(super) ids: &'a [UnitId],
    /// The first row shown.
    pub(super) offset: usize,
    pub(super) selected: Option<usize>,
    /// When the rows are bonus partners: adds Bonus and Status columns and
    /// grays out the unplayable ones.
    pub(super) partners: Option<&'a PartnerData>,
    /// The rack; adds the Need column listing the letters each word lacks.
    pub(super) need: Option<LetterCounts>,
    /// Adds the Bonus column: a star for a word with a bonus with something used.
    pub(super) built_fits: Option<&'a HashMap<UnitId, Vec<Fit>>>,
    /// The words the level in play bars, struck out: from starting, in a
    /// loadout; from being played, in a list that shows those too.
    pub(super) barred: Option<&'a HashSet<UnitId>>,
    /// When the rows are there to pick from: what has been picked, to tick it.
    pub(super) held: Option<&'a [UnitId]>,
    /// When the table fills a modal: the modal's frame, where its arrows then go.
    pub(super) frame: Option<Rect>,
    /// What the talents add to the stats told.
    pub(super) boost: Boost,
}

/// The columns, in the order they are shown.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Col {
    /// A tick, at the far left: whether the word has been picked.
    Check,
    Word,
    Kind,
    /// What the save says: favorite, unlocked, mastery.
    Marks,
    Pts,
    Rating,
    /// A partner's bonus, as a percentage.
    Share,
    /// Whether a partner can be played.
    Status,
    Need,
    /// A star for a word with a bonus with something built.
    Star,
    Stats,
}

/// The columns given up as the table narrows, first to last: the numbers,
/// then the stats, the save's marks and the kind. The word is never given up.
const FOLDS: [Col; 9] =
    [Col::Star, Col::Need, Col::Status, Col::Share, Col::Rating, Col::Pts, Col::Stats, Col::Marks, Col::Kind];

/// The word column's width where there is room for it.
const WORD_WIDTH: u16 = 16;

impl Col {
    const ALL: [Col; 11] = [
        Col::Check,
        Col::Word,
        Col::Kind,
        Col::Marks,
        Col::Pts,
        Col::Rating,
        Col::Share,
        Col::Status,
        Col::Need,
        Col::Star,
        Col::Stats,
    ];

    fn header(self) -> &'static str {
        match self {
            Col::Word => "Word",
            Col::Check | Col::Kind | Col::Marks => "",
            Col::Pts => "Pts",
            Col::Rating => "Rating",
            Col::Share | Col::Star => "Bonus",
            Col::Status => "Status",
            Col::Need => "Need",
            Col::Stats => "Stats",
        }
    }

    /// The least width the column is shown at; `word` is the longest word in view.
    fn width(self, word: u16) -> u16 {
        match self {
            Col::Word => word,
            Col::Check => 1,
            Col::Kind | Col::Marks | Col::Pts => 3,
            Col::Rating | Col::Need => 6,
            Col::Share | Col::Star => 5,
            Col::Status => 10,
            // Narrower than this the stats say too little to be worth the numbers' room.
            Col::Stats => 16,
        }
    }
}

/// A word in capitals. With a rack, the letters it can't supply are marked:
/// each letter is taken from the rack in turn, and those left over stand out.
fn spelled(word: &str, rack: Option<&LetterCounts>) -> Line<'static> {
    let Some(rack) = rack else { return Line::from(word.to_uppercase()) };
    let letters = rack.cover(word).map(|(letter, held)| {
        let style = if held { Style::new() } else { lacking() };
        Span::styled(char::from(letter.to_ascii_uppercase()).to_string(), style)
    });
    Line::from(letters.collect::<Vec<_>>())
}

impl<'a> WordTable<'a> {
    /// A plain table of these words from the first on: no cursor, and none
    /// of the columns that are there only when asked for.
    pub(super) fn new(ids: &'a [UnitId]) -> WordTable<'a> {
        WordTable {
            ids,
            offset: 0,
            selected: None,
            partners: None,
            need: None,
            built_fits: None,
            barred: None,
            held: None,
            frame: None,
            boost: Boost::default(),
        }
    }

    /// Rows that fit in `area` under the header.
    pub(super) fn page(area: Rect) -> usize {
        usize::from(area.height.saturating_sub(1)).max(1)
    }

    /// Draws the table and returns the index and screen row of each word shown.
    /// Where it is too narrow for every column, columns are given up in the
    /// order of `FOLDS`.
    pub(super) fn render(&self, db: &Db, f: &mut Frame, area: Rect) -> Vec<(usize, Rect)> {
        let visible: Vec<(usize, UnitId)> =
            self.ids.iter().copied().enumerate().skip(self.offset).take(Self::page(area)).collect();
        let below = self.offset + Self::page(area) < self.ids.len();
        match self.frame {
            Some(frame) => theme::modal_marks(f, frame, self.offset > 0, below),
            None => theme::scroll_marks(f, theme::around(area), self.offset > 0, below),
        }
        // The word is shown whole: its column is as wide as the longest one in view.
        let longest = visible.iter().map(|&(_, id)| db[id].word.len()).max().unwrap_or(0).max(4);
        let longest = u16::try_from(longest).unwrap_or(u16::MAX);
        // The save's marks sit beside the kind, when there is a save.
        let has = |col| match col {
            Col::Check => self.held.is_some(),
            Col::Marks => !db.save.is_empty(),
            Col::Share | Col::Status => self.partners.is_some(),
            Col::Need => self.need.is_some(),
            Col::Star => self.built_fits.is_some(),
            _ => true,
        };
        // It keeps its usual width while only the numbers need to go.
        let usual = longest.max(WORD_WIDTH);
        let mut cols: Vec<(Col, u16)> =
            Col::ALL.into_iter().filter(|&col| has(col)).map(|col| (col, col.width(usual))).collect();
        // Each column but the last is followed by a space.
        let taken = |cols: &[(Col, u16)]| cols.iter().map(|&(_, width)| width.saturating_add(1)).sum::<u16>();
        let room = area.width.saturating_add(1);
        // Among partners the bonus is the point: there it outlasts the stats.
        let mut folds = FOLDS.to_vec();
        if self.partners.is_some() {
            folds.retain(|&col| col != Col::Share);
            let after = folds.iter().position(|&col| col == Col::Stats).map_or(folds.len(), |at| at + 1);
            folds.insert(after, Col::Share);
        }
        for fold in folds {
            if taken(&cols) <= room {
                break;
            }
            // Before anything but a number goes, the word's own padding does.
            if fold == Col::Stats
                && let Some((_, width)) = cols.first_mut()
            {
                *width = longest;
                if taken(&cols) <= room {
                    break;
                }
            }
            cols.retain(|&(col, _)| col != fold);
        }
        let header: Vec<&str> = cols.iter().map(|&(col, _)| col.header()).collect();
        let widths: Vec<Constraint> = cols
            .iter()
            .map(
                |&(col, width)| {
                    if col == Col::Stats { Constraint::Min(width) } else { Constraint::Length(width) }
                },
            )
            .collect();

        let mut rows = Vec::new();
        let mut shown = Vec::new();
        for (&(n, id), y) in visible.iter().zip(area.y + 1..) {
            let u = &db[id];
            let status = self.partners.map(|d| d.status(n));
            let off = matches!(status, Some(Status::Unplayable | Status::Restricted));
            let colored = |cell: Cell<'static>, style: Style| if off { cell } else { cell.style(style) };
            // Something built needs no letters.
            let rack = self.need.as_ref().filter(|_| status != Some(Status::Built));
            let cell = |col: Col| match col {
                Col::Check => {
                    let held = self.held.is_some_and(|held| held.contains(&id));
                    Cell::from(if held { "\u{2713}" } else { "" })
                }
                Col::Word => {
                    let barred = self.barred.is_some_and(|barred| barred.contains(&id));
                    let word = spelled(&u.word, rack);
                    // Struck out as far as the word goes, not the cell.
                    let style = if barred { theme::barred() } else { Style::new() };
                    Cell::from(Line::from(
                        word.spans.into_iter().map(|span| span.patch_style(style)).collect::<Vec<_>>(),
                    ))
                }
                Col::Kind => colored(Cell::from(u.kind().short()), Style::new().fg(kind_color(u.kind()))),
                Col::Marks => Cell::from(marks(db.save.marks(&u.word), !off)),
                Col::Pts => Cell::from(format!("{:>3}", u.points)),
                Col::Rating => Cell::from(format!("{:>6.1}", u.rating())),
                Col::Share => {
                    Cell::from(format!("{:>5}", self.partners.map_or_default(|d| pct(d.fraction(id)))))
                }
                Col::Status => match status {
                    Some(Status::Built) => Cell::from("Built").style(accent()),
                    Some(Status::Playable) => Cell::from("Playable"),
                    Some(Status::Restricted) => Cell::from("Restricted").style(theme::error()),
                    _ => Cell::from("Unplayable"),
                },
                Col::Need => {
                    let lacks = match (&self.need, status) {
                        (
                            Some(rack),
                            Some(Status::Unplayable | Status::Playable | Status::Restricted) | None,
                        ) => u.counts.missing_from(rack),
                        _ => String::new(),
                    };
                    Cell::from(if lacks.len() > 6 { lacks.len().to_string() } else { lacks }).style(lacking())
                }
                Col::Star => {
                    let fits = self.built_fits.is_some_and(|fits| fits.contains_key(&id));
                    colored(Cell::from(if fits { "  \u{2b51}" } else { "" }), accent())
                }
                Col::Stats => Cell::from(styled(&u.summary_with(&self.boost), !off)),
            };
            let cells: Vec<Cell> = cols.iter().map(|&(col, _)| cell(col)).collect();
            let mut style = if off { dim() } else { Style::new() };
            if self.selected == Some(n) {
                style = style.add_modifier(Modifier::REVERSED);
            }
            rows.push(Row::new(cells).style(style));
            shown.push((n, Rect::new(area.x, y, area.width, 1)));
        }
        f.render_widget(Table::new(rows, widths).header(Row::new(header).style(dim())), area);
        shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With PAZZ on the rack JAZZ lacks its J; with PAZ, its second Z too.
    #[test]
    fn letters_the_rack_lacks_are_marked() {
        let marked = |word: &str, rack: &str| -> String {
            let line = spelled(word, Some(&LetterCounts::of(rack)));
            line.spans.iter().filter(|s| s.style == lacking()).map(|s| s.content.as_ref()).collect()
        };
        assert_eq!(marked("jazz", "PAZZ"), "J");
        assert_eq!(marked("jazz", "PAZ"), "JZ");
        assert_eq!(marked("zap", "PAZZ"), "");
        // Without a rack the word is plain.
        assert_eq!(spelled("jazz", None), Line::from("JAZZ"));
    }
}
