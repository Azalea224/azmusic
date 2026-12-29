// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! How what a page holds is laid out as the lines of a list.
//!
//! A page is one list from top to bottom, whatever is on it. A song or an
//! episode has a line to itself; albums, artists, playlists and podcasts
//! are cards that stand side by side, and a line of the list is then as
//! many of them as the window has room for. [`Layout`] says which lines
//! there are and what is on each, and holds nothing for each song: a
//! playlist of ten thousand is one [`Stretch`].
//!
//! Everything that means one item goes by its number among the page's
//! items, which stays what it is however the lines are broken.

use std::mem::discriminant;
use std::ops::Range;

use azmusic_model::Item;

use crate::items::{self, Row};

/// How many lines of cards a section shows until all of it is asked for.
const LINES_SHOWN: usize = 2;

/// Whether an item is drawn as a card.
pub(crate) fn is_card(item: &Item) -> bool {
    match item {
        Item::Album(_) | Item::Artist(_) | Item::Playlist(_) | Item::Podcast(_) => true,
        Item::Track(_) | Item::Episode(_) | Item::Category(_) => false,
    }
}

/// The same rows with the cards of each section side by side. A section
/// that mixes them with songs, as a service's suggestions do, would
/// otherwise break off a line of cards at every song. What the section
/// begins with stays first, and songs stay in order among themselves.
pub(crate) fn gathered(rows: Vec<Row>) -> Vec<Row> {
    let mixed = rows.windows(2).any(|two| {
        two[0].section == two[1].section && is_card(&two[0].item) != is_card(&two[1].item)
    });
    if !mixed {
        return rows;
    }
    let mut gathered: Vec<Row> = Vec::with_capacity(rows.len());
    let mut others: Vec<Row> = Vec::new();
    // The section being gone through, by its name and whether it leads
    // with cards.
    let mut section: Option<(String, bool)> = None;
    for row in rows {
        let card = is_card(&row.item);
        match &section {
            Some((name, leads)) if *name == row.section => {
                if card == *leads {
                    gathered.push(row);
                } else {
                    others.push(row);
                }
            }
            _ => {
                gathered.append(&mut others);
                section = Some((row.section.clone(), card));
                gathered.push(row);
            }
        }
    }
    gathered.append(&mut others);
    gathered
}

/// How much of a section's cards is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shows<'a> {
    /// All of them, as in the library.
    Everything,
    /// The first lines, with a button that shows the rest: all of them
    /// only in the sections named here.
    FirstLines { but_all_of: &'a [String] },
}

/// Some items that follow one another and are drawn alike.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stretch {
    /// Its first line in the list.
    line: usize,
    /// Its first item, how many it has, and how many of them are shown.
    first: usize,
    items: usize,
    shown: usize,
    /// How many cards stand side by side; none for songs, which have a
    /// line each.
    across: usize,
    /// Whether it is cards that are all of one kind, albums only say.
    alike: bool,
}

impl Stretch {
    /// How many lines it takes.
    fn lines(&self) -> usize {
        if self.across == 0 {
            self.shown
        } else {
            self.shown.div_ceil(self.across)
        }
    }

    /// The first line after it.
    fn end(&self) -> usize {
        self.line + self.lines()
    }

    fn holds(&self, item: usize) -> bool {
        (self.first..self.first + self.items).contains(&item)
    }

    fn is_cards(&self) -> bool {
        self.across > 0
    }
}

/// What is on a line: items by their number on the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Line {
    /// One item that has the line to itself.
    Row(usize),
    /// Cards side by side, and whether their section holds one kind of
    /// thing only.
    Cards(Range<usize>, bool),
}

impl Line {
    /// The first item on the line.
    pub(crate) fn first(&self) -> usize {
        match self {
            Self::Row(item) => *item,
            Self::Cards(items, _) => items.start,
        }
    }

    /// The item in a column of the line, or the last one where the line
    /// is shorter than that.
    pub(crate) fn item_at(&self, column: usize) -> usize {
        match self {
            Self::Row(item) => *item,
            Self::Cards(items, _) => (items.start + column).min(items.end.saturating_sub(1)),
        }
    }
}

/// A change to how many lines there are, for telling a view of it: the
/// first and the last line that go or come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Fewer(usize, usize),
    More(usize, usize),
    /// As many as before.
    Same,
    /// Two sections of cards that go by one name have met, or were parted:
    /// their cards stand on other lines all the way. A view is told that
    /// everything is new.
    Anew,
}

impl Step {
    /// From `had` lines to `has`, the first of which is `line`. What is
    /// too many goes from the end, and what is missing comes there.
    fn between(line: usize, had: usize, has: usize) -> Self {
        match had.cmp(&has) {
            std::cmp::Ordering::Greater => Self::Fewer(line + has, line + had - 1),
            std::cmp::Ordering::Less => Self::More(line + had, line + has - 1),
            std::cmp::Ordering::Equal => Self::Same,
        }
    }
}

/// One stretch giving way to another at the same place, for
/// [`Layout::put`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Exchange {
    at: usize,
    stretch: Stretch,
    /// What it does to the number of lines.
    pub(crate) step: Step,
    /// The lines that stay and hold other cards than before: the first
    /// and the last.
    pub(crate) redrawn: Option<(usize, usize)>,
}

/// The lines of a page.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Layout {
    stretches: Vec<Stretch>,
    /// The sections that have more cards than are shown.
    folded: Vec<String>,
    /// The sections shown in full that would be cut short if the user had
    /// not asked for all of them.
    unfolded: Vec<String>,
}

impl Layout {
    /// Lays rows out with this many cards side by side. The rows are ones
    /// [`gathered`] has been through.
    pub(crate) fn of(rows: &[Row], columns: usize, shows: Shows<'_>) -> Self {
        let columns = columns.max(1);
        let mut laid = Self::default();
        let mut first = 0;
        while let Some(row) = rows.get(first) {
            let card = is_card(&row.item);
            // Songs of one section and the next are lines like any
            // others; cards of two sections never share a line.
            let items = rows[first..]
                .iter()
                .take_while(|next| {
                    is_card(&next.item) == card && (!card || next.section == row.section)
                })
                .count();
            let mut shown = items;
            // A section with no name has no heading, and so no place for
            // the button that shows the rest.
            if let Shows::FirstLines { but_all_of } = shows
                && card
                && !row.section.is_empty()
                && items > columns * LINES_SHOWN
            {
                if but_all_of.contains(&row.section) {
                    laid.unfolded.push(row.section.clone());
                } else {
                    laid.folded.push(row.section.clone());
                    shown = columns * LINES_SHOWN;
                }
            }
            laid.stretches.push(Stretch {
                line: laid.len(),
                first,
                items,
                shown,
                across: if card { columns } else { 0 },
                alike: card
                    && rows[first..first + items]
                        .iter()
                        .all(|next| discriminant(&next.item) == discriminant(&row.item)),
            });
            first += items;
        }
        laid
    }

    /// So many rows that have a line each, whatever is on them.
    pub(crate) fn of_rows(count: usize) -> Self {
        let stretch = Stretch {
            line: 0,
            first: 0,
            items: count,
            shown: count,
            across: 0,
            alike: false,
        };
        Self {
            stretches: Vec::from_iter((count > 0).then_some(stretch)),
            ..Self::default()
        }
    }

    /// How many lines there are.
    pub(crate) fn len(&self) -> usize {
        self.stretches.last().map_or(0, Stretch::end)
    }

    /// The sections with more cards than are shown, and the ones the user
    /// has asked for in full.
    pub(crate) fn sections(&self) -> (&[String], &[String]) {
        (&self.folded, &self.unfolded)
    }

    /// What is on a line.
    pub(crate) fn line(&self, line: usize) -> Option<Line> {
        let after = self.stretches.partition_point(|s| s.line <= line);
        let stretch = self.stretches.get(after.checked_sub(1)?)?;
        if line >= stretch.end() {
            return None;
        }
        let into = line - stretch.line;
        if !stretch.is_cards() {
            return Some(Line::Row(stretch.first + into));
        }
        let from = into * stretch.across;
        let to = (from + stretch.across).min(stretch.shown);
        Some(Line::Cards(
            stretch.first + from..stretch.first + to,
            stretch.alike,
        ))
    }

    /// Where an item is: its line, and its place on it from the left.
    /// None for one that is not shown.
    pub(crate) fn place_of(&self, item: usize) -> Option<(usize, usize)> {
        let stretch = self.stretches.get(self.stretch_of(item)?)?;
        let into = item - stretch.first;
        if into >= stretch.shown {
            return None;
        }
        Some(if stretch.is_cards() {
            (stretch.line + into / stretch.across, into % stretch.across)
        } else {
            (stretch.line + into, 0)
        })
    }

    /// The stretch an item is in, by its number.
    fn stretch_of(&self, item: usize) -> Option<usize> {
        let after = self.stretches.partition_point(|s| s.first <= item);
        let at = after.checked_sub(1)?;
        self.stretches.get(at)?.holds(item).then_some(at)
    }

    /// What it takes to get from here to another layout of the same
    /// items, as when the window has room for more cards side by side or
    /// all of a section is asked for. They are to be done one after
    /// another in this order, which goes up from the end of the page: a
    /// line then still has the number it is told by.
    pub(crate) fn exchanges(&self, to: &Self) -> Vec<Exchange> {
        debug_assert_eq!(self.stretches.len(), to.stretches.len());
        self.stretches
            .iter()
            .zip(&to.stretches)
            .enumerate()
            .rev()
            .filter(|(_, (had, has))| (had.shown, had.across) != (has.shown, has.across))
            .map(|(at, (had, has))| Exchange::new(at, had, *has))
            .collect()
    }

    /// Puts a stretch in the place of the one that is there.
    pub(crate) fn put(&mut self, exchange: &Exchange) {
        if let Some(stretch) = self.stretches.get_mut(exchange.at) {
            *stretch = exchange.stretch;
        }
        self.renumber();
    }

    fn renumber(&mut self) {
        let mut line = 0;
        for stretch in &mut self.stretches {
            stretch.line = line;
            line = stretch.end();
        }
    }

    /// What a view is told when `item` is taken out of the page, which
    /// leaves it laid out as `to`: the lines that go, and the lines that
    /// hold other cards.
    pub(crate) fn without(&self, item: usize, to: &Self) -> (Step, Option<(usize, usize)>) {
        let Some((at, had)) = self.around(item) else {
            return (Step::Same, None);
        };
        if self.parted_in(at, to) {
            return (Step::Anew, None);
        }
        if !had.is_cards() {
            let line = had.line + (item - had.first);
            return (Step::Fewer(line, line), None);
        }
        // The last card of a section takes the section with it.
        let has = if had.items > 1 {
            to.stretches.get(at).map_or(0, Stretch::lines)
        } else {
            0
        };
        (
            Step::between(had.line, had.lines(), has),
            redrawn(had.line, has),
        )
    }

    /// The same for an item that was put in, which is `item` in `to`.
    pub(crate) fn with(&self, item: usize, to: &Self) -> (Step, Option<(usize, usize)>) {
        let Some((at, has)) = to.around(item) else {
            return (Step::Same, None);
        };
        if to.parted_in(at, self) {
            return (Step::Anew, None);
        }
        if !has.is_cards() {
            let line = has.line + (item - has.first);
            return (Step::More(line, line), None);
        }
        let had = if has.items > 1 {
            self.stretches.get(at).map_or(0, Stretch::lines)
        } else {
            0
        };
        (
            Step::between(has.line, had, has.lines()),
            redrawn(has.line, had.min(has.lines())),
        )
    }

    /// The same for a page that goes on: `to` is it with more after the last
    /// of its items. Nothing before those moves, but for a last line of
    /// cards, which may have had room for some of them.
    pub(crate) fn longer(&self, to: &Self) -> (Step, Option<(usize, usize)>) {
        let (had, has) = (self.len(), to.len());
        let last = self.stretches.last().map_or(had, |last| last.line);
        let first = (last..had).find(|line| self.line(*line) != to.line(*line));
        (
            Step::between(0, had, has),
            first.map(|first| (first, had - 1)),
        )
    }

    /// Whether the stretches of cards on either side of the one at `at` are
    /// a single one in `less`, which is without it. Songs that meet so
    /// keep a line each, and only that stretch's lines go.
    fn parted_in(&self, at: usize, less: &Self) -> bool {
        less.stretches.len() + 2 == self.stretches.len()
            && at
                .checked_sub(1)
                .and_then(|before| less.stretches.get(before))
                .is_some_and(Stretch::is_cards)
    }

    fn around(&self, item: usize) -> Option<(usize, &Stretch)> {
        let at = self.stretch_of(item)?;
        Some((at, self.stretches.get(at)?))
    }
}

impl Exchange {
    fn new(at: usize, had: &Stretch, has: Stretch) -> Self {
        Self {
            at,
            stretch: has,
            step: Step::between(had.line, had.lines(), has.lines()),
            redrawn: redrawn(had.line, had.lines().min(has.lines())),
        }
    }
}

/// So many lines from `line` on, as the first and the last.
fn redrawn(line: usize, lines: usize) -> Option<(usize, usize)> {
    (lines > 0).then(|| (line, line + lines - 1))
}

/// An item of a page to be found again, on the page as it is then.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Mark {
    /// Its number, which tells a song from the same song further down.
    at: usize,
    item: Item,
}

impl Mark {
    pub(crate) fn of(rows: &[Row], at: usize) -> Option<Self> {
        Some(Self {
            at,
            item: rows.get(at)?.item.clone(),
        })
    }

    /// Where the item is now: the nearest to where it was, if the page
    /// has it more than once.
    pub(crate) fn find(&self, rows: &[Row]) -> Option<usize> {
        let is_it = |row: &Row| items::is_same(&row.item, &self.item);
        if rows.get(self.at).is_some_and(is_it) {
            return Some(self.at);
        }
        rows.iter()
            .enumerate()
            .filter(|(_, row)| is_it(row))
            .map(|(at, _)| at)
            .min_by_key(|at| at.abs_diff(self.at))
    }
}

/// Where the user is on a page: what is kept of it while they are on
/// another, to be put back when they return.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Place {
    /// What is at the top of the view. None at the top of the page, and
    /// where no line is in sight.
    top: Option<Mark>,
    /// How far the view has gone past the top of that line, or else past
    /// the top of the page, in pixels.
    past: f64,
    /// What the keyboard is on, or would come to with Tab.
    keyboard: Option<Mark>,
    /// The sections the user has asked to see all of.
    pub(crate) all_of: Vec<String>,
}

/// A place in terms of the lines of a list, as a view goes by them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Spot {
    /// The line at the top of the view, or -1 for the top of the page,
    /// and how far past the top of that the view is.
    pub(crate) line: i32,
    pub(crate) past: f64,
    /// The line the keyboard is on, or -1, and which card of it.
    pub(crate) keyboard: i32,
    pub(crate) column: i32,
}

impl Spot {
    /// Whether another spot is this one, to the nearest pixel.
    pub(crate) fn is_about(&self, other: &Self) -> bool {
        (self.line, self.keyboard, self.column) == (other.line, other.keyboard, other.column)
            && (self.past - other.past).abs() < 1.0
    }
}

impl Place {
    /// Notes a place by what the view says of it.
    pub(crate) fn noted(rows: &[Row], layout: &Layout, view: Spot, all_of: Vec<String>) -> Self {
        let line = |line: i32| layout.line(usize::try_from(line).ok()?);
        let column = usize::try_from(view.column).unwrap_or(0);
        Self {
            top: line(view.line).and_then(|line| Mark::of(rows, line.first())),
            past: view.past,
            keyboard: line(view.keyboard).and_then(|line| Mark::of(rows, line.item_at(column))),
            all_of,
        }
    }

    /// Where that is on the page as it is now. None when there is nothing
    /// to go back to: neither what was at the top nor what the keyboard
    /// was on is there any more, or the user had not moved.
    pub(crate) fn find(&self, rows: &[Row], layout: &Layout) -> Option<Spot> {
        let number = |number: usize| i32::try_from(number).unwrap_or(-1);
        let place = |mark: &Mark| layout.place_of(mark.find(rows)?);
        let keyboard = self.keyboard.as_ref().and_then(place);
        let (line, past) = match (&self.top, keyboard) {
            (None, None) if self.past <= 0.0 => return None,
            (None, _) => (-1, self.past),
            (Some(top), keyboard) => match (place(top), keyboard) {
                (Some((line, _)), _) => (number(line), self.past),
                // What was at the top has gone. What the keyboard was on
                // is the next best thing to show.
                (None, Some((line, _))) => (number(line), 0.0),
                (None, None) => return None,
            },
        };
        Some(Spot {
            line,
            past,
            keyboard: keyboard.map_or(-1, |(line, _)| number(line)),
            column: keyboard.map_or(0, |(_, column)| number(column)),
        })
    }
}

#[cfg(test)]
mod tests {
    use azmusic_model::{
        Album, AlbumId, Artist, ArtistId, Artwork, LikeStatus, ProviderId, Track, TrackId,
    };

    use super::*;

    fn provider() -> ProviderId {
        ProviderId::new("fake").expect("valid")
    }

    fn song(raw: &str) -> Item {
        Item::Track(Track {
            id: TrackId::new(provider(), raw).expect("valid"),
            title: raw.to_owned(),
            artists: Vec::new(),
            album: None,
            duration: None,
            artwork: Artwork::default(),
            explicit: false,
            like: LikeStatus::Indifferent,
        })
    }

    fn album(raw: &str) -> Item {
        Item::Album(Album {
            id: AlbumId::new(provider(), raw).expect("valid"),
            title: raw.to_owned(),
            artists: Vec::new(),
            year: None,
            artwork: Artwork::default(),
        })
    }

    fn artist(raw: &str) -> Item {
        Item::Artist(Artist {
            id: ArtistId::new(provider(), raw).expect("valid"),
            name: raw.to_owned(),
            artwork: Artwork::default(),
        })
    }

    /// So many of one kind under one heading.
    fn section(name: &str, make: fn(&str) -> Item, count: usize) -> Vec<Row> {
        (0..count)
            .map(|n| Row {
                item: make(&format!("{name}-{n}").to_lowercase().replace(' ', "-")),
                section: name.to_owned(),
            })
            .collect()
    }

    /// A page like a service's Home: songs, more albums than two lines
    /// hold, songs again under another heading, and a few artists.
    fn home() -> Vec<Row> {
        [
            section("Quick picks", song, 5),
            section("Albums", album, 17),
            section("New songs", song, 3),
            section("Artists", artist, 4),
        ]
        .concat()
    }

    const CUT: Shows<'_> = Shows::FirstLines { but_all_of: &[] };

    /// What a view shows of a page: for each line the names on it.
    type Shown = Vec<Vec<String>>;

    fn on_line(rows: &[Row], layout: &Layout, line: usize) -> Vec<String> {
        let name = |item: usize| match &rows[item].item {
            Item::Track(track) => track.title.clone(),
            Item::Album(album) => album.title.clone(),
            Item::Artist(artist) => artist.name.clone(),
            other => panic!("not in these tests: {other:?}"),
        };
        match layout.line(line).expect("a line") {
            Line::Row(item) => vec![name(item)],
            Line::Cards(items, _) => items.map(name).collect(),
        }
    }

    fn shown(rows: &[Row], layout: &Layout) -> Shown {
        (0..layout.len())
            .map(|line| on_line(rows, layout, line))
            .collect()
    }

    /// Does to what a view shows what Qt's views do when they are told of
    /// a change: lines that went are gone, and lines that came and lines
    /// that changed are read from the page as it is by then.
    fn follow(
        view: &mut Shown,
        step: Step,
        redrawn: Option<(usize, usize)>,
        rows: &[Row],
        layout: &Layout,
    ) {
        match step {
            Step::Fewer(first, last) => {
                view.drain(first..=last);
            }
            Step::More(first, last) => {
                for line in first..=last {
                    view.insert(line, on_line(rows, layout, line));
                }
            }
            Step::Same => {}
            Step::Anew => *view = shown(rows, layout),
        }
        if let Some((first, last)) = redrawn {
            for (line, shown) in (first..).zip(&mut view[first..=last]) {
                *shown = on_line(rows, layout, line);
            }
        }
        assert_eq!(view.len(), layout.len(), "a view counts what the page does");
    }

    #[test]
    fn songs_have_a_line_each_and_cards_share_one() {
        let rows = home();
        let layout = Layout::of(&rows, 4, Shows::Everything);
        // 5 songs, 17 albums on 5 lines, 3 songs, 4 artists on one.
        assert_eq!(layout.len(), 5 + 5 + 3 + 1);
        assert_eq!(layout.line(0), Some(Line::Row(0)));
        assert_eq!(layout.line(4), Some(Line::Row(4)));
        assert_eq!(layout.line(5), Some(Line::Cards(5..9, true)));
        assert_eq!(
            layout.line(9),
            Some(Line::Cards(21..22, true)),
            "the last line of a section has what is left"
        );
        assert_eq!(layout.line(10), Some(Line::Row(22)));
        assert_eq!(layout.line(13), Some(Line::Cards(25..29, true)));
        assert_eq!(layout.line(14), None);
        assert_eq!(layout.sections(), (&[][..], &[][..]));

        assert_eq!(layout.place_of(3), Some((3, 0)));
        assert_eq!(layout.place_of(10), Some((6, 1)));
        assert_eq!(layout.place_of(28), Some((13, 3)));
        assert_eq!(layout.place_of(29), None);

        let nothing = Layout::of(&[], 4, Shows::Everything);
        assert_eq!((nothing.len(), nothing.line(0)), (0, None));
        // No columns yet, before the window has a size, is one column.
        assert_eq!(Layout::of(&rows, 0, Shows::Everything).len(), rows.len());
    }

    #[test]
    fn every_line_and_every_item_agree_on_where_it_is() {
        let rows = home();
        for columns in 1..=9 {
            for shows in [Shows::Everything, CUT] {
                let layout = Layout::of(&rows, columns, shows);
                let mut seen = 0;
                for line in 0..layout.len() {
                    let items = match layout.line(line).expect("a line") {
                        Line::Row(item) => item..item + 1,
                        Line::Cards(items, _) => items,
                    };
                    assert!(!items.is_empty() && items.len() <= columns);
                    for (column, item) in items.enumerate() {
                        assert_eq!(layout.place_of(item), Some((line, column)));
                        seen += 1;
                    }
                }
                let placed = (0..rows.len()).filter(|item| layout.place_of(*item).is_some());
                assert_eq!(placed.count(), seen);
            }
        }
    }

    #[test]
    fn a_long_playlist_is_one_stretch() {
        let rows: Vec<_> = section("", song, 10_000);
        let layout = Layout::of(&rows, 6, CUT);
        assert_eq!((layout.len(), layout.stretches.len()), (10_000, 1));
        assert_eq!(layout.line(9_999), Some(Line::Row(9_999)));
        assert_eq!(layout, Layout::of_rows(10_000));
        assert_eq!(Layout::of_rows(0), Layout::default());
    }

    #[test]
    fn cards_of_two_sections_never_share_a_line() {
        let rows = [section("Albums", album, 3), section("Singles", album, 3)].concat();
        let layout = Layout::of(&rows, 5, Shows::Everything);
        assert_eq!(layout.line(0), Some(Line::Cards(0..3, true)));
        assert_eq!(layout.line(1), Some(Line::Cards(3..6, true)));
    }

    #[test]
    fn a_section_of_several_kinds_has_its_cards_together() {
        let named = |items: Vec<Item>, section: &str| -> Vec<Row> {
            items
                .into_iter()
                .map(|item| Row {
                    item,
                    section: section.to_owned(),
                })
                .collect()
        };
        let mixed = |lead: Item| {
            [
                named(
                    vec![lead, song("a"), album("x"), song("b"), artist("y")],
                    "For you",
                ),
                named(vec![song("c"), album("z")], "More"),
            ]
            .concat()
        };
        // Names in order, whatever the lines.
        let names = |rows: &[Row]| shown(rows, &Layout::of(rows, 1, Shows::Everything)).concat();

        let rows = gathered(mixed(album("first")));
        assert_eq!(
            names(&rows),
            ["first", "x", "y", "a", "b", "c", "z"],
            "what comes first leads, and no section takes from another"
        );
        let layout = Layout::of(&rows, 4, Shows::Everything);
        assert_eq!(
            layout.line(0),
            Some(Line::Cards(0..3, false)),
            "albums and an artist: each says what it is"
        );
        let rows = gathered(mixed(song("first")));
        assert_eq!(names(&rows), ["first", "a", "b", "x", "y", "c", "z"]);
        // A page with nothing to put together is left as it is.
        assert_eq!(names(&gathered(home())), names(&home()));
    }

    #[test]
    fn two_lines_of_a_section_are_shown_until_all_of_it_is_asked_for() {
        let rows = home();
        let layout = Layout::of(&rows, 4, CUT);
        assert_eq!(layout.len(), 5 + 2 + 3 + 1);
        assert_eq!(layout.sections(), (&["Albums".to_owned()][..], &[][..]));
        assert_eq!(layout.place_of(12), Some((6, 3)));
        assert_eq!(layout.place_of(13), None, "not shown");
        assert_eq!(layout.line(7), Some(Line::Row(22)), "the songs after it");

        let all = ["Albums".to_owned()];
        let asked = Shows::FirstLines { but_all_of: &all };
        let layout = Layout::of(&rows, 4, asked);
        assert_eq!(layout.len(), 5 + 5 + 3 + 1);
        assert_eq!(layout.sections(), (&[][..], &all[..]));

        // Room for all of them on two lines: there is no more to show,
        // and nothing to put away.
        for shows in [CUT, asked] {
            let layout = Layout::of(&rows, 9, shows);
            assert_eq!(layout.len(), 5 + 2 + 3 + 1);
            assert_eq!(layout.sections(), (&[][..], &[][..]));
        }
        // With no heading there is nowhere to ask, so all are shown.
        let rows = section("", album, 40);
        assert_eq!(Layout::of(&rows, 4, CUT).len(), 10);
    }

    #[test]
    fn a_view_follows_every_change_of_width_and_of_what_is_shown() {
        let rows = home();
        let all = ["Albums".to_owned()];
        let ways = [
            Shows::Everything,
            CUT,
            Shows::FirstLines { but_all_of: &all },
        ];
        for had in 1..=8 {
            for has in 1..=8 {
                for before in ways {
                    for after in ways {
                        let mut layout = Layout::of(&rows, had, before);
                        let to = Layout::of(&rows, has, after);
                        let mut view = shown(&rows, &layout);
                        for exchange in layout.exchanges(&to) {
                            layout.put(&exchange);
                            follow(&mut view, exchange.step, exchange.redrawn, &rows, &layout);
                        }
                        assert_eq!(layout.stretches, to.stretches);
                        assert_eq!(view, shown(&rows, &to), "{had} to {has}");
                    }
                }
            }
        }
        // Nothing is touched where nothing changes.
        let songs = section("", song, 50);
        let layout = Layout::of(&songs, 3, CUT);
        assert!(layout.exchanges(&Layout::of(&songs, 7, CUT)).is_empty());
    }

    #[test]
    fn a_view_follows_a_page_that_goes_on() {
        let more = [
            section("", song, 7),
            section("", album, 7),
            section("Albums", artist, 7),
            Vec::new(),
        ];
        let begins = [
            Vec::new(),
            section("", song, 5),
            section("", album, 5),
            section("Albums", album, 5),
            home(),
        ];
        for (begins, more) in begins
            .iter()
            .flat_map(|begins| more.iter().map(move |more| (begins, more)))
        {
            let rows = [begins.clone(), more.clone()].concat();
            for columns in 1..=8 {
                for shows in [Shows::Everything, CUT] {
                    let had = Layout::of(begins, columns, shows);
                    let has = Layout::of(&rows, columns, shows);
                    let mut view = shown(begins, &had);
                    let (step, redrawn) = had.longer(&has);
                    follow(&mut view, step, redrawn, &rows, &has);
                    assert_eq!(view, shown(&rows, &has), "{columns} side by side");
                }
            }
        }
        // Songs that are there already are not drawn again.
        let songs = section("", song, 50);
        let (had, has) = (
            Layout::of(&songs[..30], 3, Shows::Everything),
            Layout::of(&songs, 3, Shows::Everything),
        );
        assert_eq!(had.longer(&has), (Step::More(30, 49), None));
    }

    #[test]
    fn a_view_follows_what_is_taken_out_and_put_in() {
        // A section of one, whose going brings two of songs together, or
        // two of cards that go by one name.
        let single = [
            home(),
            section("Single", album, 1),
            section("Last", song, 2),
        ]
        .concat();
        let parted = |by: fn(&str) -> Item| {
            [
                section("Same", album, 5),
                section("Other", by, 1),
                section("Same", artist, 3),
            ]
            .concat()
        };
        let pages = [single, parted(album), parted(song)];
        for (page, columns) in pages
            .iter()
            .flat_map(|page| (1..=6).map(move |c| (page, c)))
        {
            for shows in [Shows::Everything, CUT] {
                for at in 0..page.len() {
                    let whole = Layout::of(page, columns, shows);
                    let mut rows = page.clone();
                    let row = rows.remove(at);
                    let less = Layout::of(&rows, columns, shows);

                    let mut view = shown(page, &whole);
                    let (step, redrawn) = whole.without(at, &less);
                    follow(&mut view, step, redrawn, &rows, &less);
                    assert_eq!(view, shown(&rows, &less), "{at} out of {columns}");

                    let (step, redrawn) = less.with(at, &whole);
                    follow(&mut view, step, redrawn, page, &whole);
                    assert_eq!(view, shown(page, &whole), "{at} into {columns}");
                    rows.insert(at, row);
                }
            }
        }
        // The first of a page that was empty, and the last to go.
        let one = section("", album, 1);
        let (none, some) = (Layout::default(), Layout::of(&one, 4, CUT));
        assert_eq!(none.with(0, &some), (Step::More(0, 0), None));
        assert_eq!(some.without(0, &none), (Step::Fewer(0, 0), None));
        assert_eq!(none.without(0, &none), (Step::Same, None));
    }

    /// The view on a line, with nothing said of the keyboard.
    fn at(line: i32, past: f64) -> Spot {
        Spot {
            line,
            past,
            keyboard: -1,
            column: 0,
        }
    }

    #[test]
    fn a_page_is_gone_back_to_where_it_was_left() {
        let rows = home();
        let layout = Layout::of(&rows, 4, CUT);
        // The top of the view is on the second line of albums, and the
        // keyboard on the third card of it.
        let view = Spot {
            line: 6,
            past: 12.5,
            keyboard: 6,
            column: 2,
        };
        let place = Place::noted(&rows, &layout, view, Vec::new());
        assert_eq!(place.find(&rows, &layout), Some(view));

        // The window is wider by then: the album that led the line and
        // the one with the keyboard are found where they are now.
        let wider = Layout::of(&rows, 6, CUT);
        assert_eq!(
            place.find(&rows, &wider),
            Some(Spot {
                line: 5,
                past: 12.5,
                keyboard: 6,
                column: 0,
            })
        );

        // The page has something new at its top since.
        let mut newer = rows.clone();
        newer.insert(0, section("Quick picks", song, 9).remove(8));
        let layout = Layout::of(&newer, 4, CUT);
        assert_eq!(
            place.find(&newer, &layout),
            Some(Spot {
                line: 7,
                keyboard: 7,
                ..view
            })
        );

        // What was at the top has gone: what the keyboard was on is shown.
        let less: Vec<_> = rows
            .iter()
            .filter(|row| !items::is_same(&row.item, &album("albums-4")))
            .cloned()
            .collect();
        let layout = Layout::of(&less, 4, CUT);
        assert_eq!(
            place.find(&less, &layout),
            Some(Spot {
                line: 6,
                past: 0.0,
                keyboard: 6,
                column: 1,
            })
        );
        // And with both gone the page is shown from its top.
        let songs = section("Quick picks", song, 5);
        let layout = Layout::of(&songs, 4, CUT);
        assert_eq!(place.find(&songs, &layout), None);
    }

    #[test]
    fn a_place_near_the_top_is_told_from_no_place() {
        let rows = home();
        let layout = Layout::of(&rows, 4, CUT);
        let noted = |view| Place::noted(&rows, &layout, view, Vec::new());
        // The top of the page, with nothing to say of it.
        assert_eq!(noted(at(-1, 0.0)).find(&rows, &layout), None);
        // Part of the way down a tall heading.
        let some = at(-1, 80.0);
        assert_eq!(noted(some).find(&rows, &layout), Some(some));
        // At the top, with the keyboard further down.
        let keys = Spot {
            keyboard: 2,
            ..at(-1, 0.0)
        };
        assert_eq!(noted(keys).find(&rows, &layout), Some(keys));
        // Above the top of its line, where a heading is.
        let heading = at(5, -30.0);
        assert_eq!(noted(heading).find(&rows, &layout), Some(heading));
        // A line there is not.
        assert_eq!(noted(at(99, 4.0)).find(&rows, &layout), Some(at(-1, 4.0)));
    }

    #[test]
    fn a_song_listed_twice_is_found_where_it_was() {
        let mut rows = section("", song, 6);
        rows[4] = rows[1].clone();
        let mark = Mark::of(&rows, 4).expect("a row");
        assert_eq!(mark.find(&rows), Some(4));
        rows.remove(0);
        assert_eq!(mark.find(&rows), Some(3), "the nearer of the two");
        rows.remove(3);
        assert_eq!(mark.find(&rows), Some(0));
        rows.remove(0);
        assert_eq!(mark.find(&rows), None);
        assert_eq!(Mark::of(&rows, 40), None);
    }

    #[test]
    fn a_spot_is_the_same_to_the_nearest_pixel() {
        assert!(at(3, 10.0).is_about(&at(3, 10.4)));
        assert!(!at(3, 10.0).is_about(&at(3, 12.0)));
        assert!(!at(3, 10.0).is_about(&at(4, 10.0)));
        assert!(!at(3, 10.0).is_about(&Spot {
            keyboard: 1,
            ..at(3, 10.0)
        }));
    }
}
