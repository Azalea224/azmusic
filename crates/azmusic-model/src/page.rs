// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Browse pages and search.

use serde::{Deserialize, Serialize};

use crate::{Album, Artist, CategoryId, Episode, Playlist, Podcast, Track};

/// A mood or a genre: a heading the service sorts playlists under, which
/// opens a page of them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Category {
    /// Identifier.
    pub id: CategoryId,
    /// Name, such as "Chill" or "Jazz".
    pub title: String,
    /// The colour the service marks it with, as `0xRRGGBB`, when it has
    /// one. It is decoration only: nothing depends on it.
    pub color: Option<u32>,
}

/// Anything that can appear in a shelf or a search result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Item {
    /// A track.
    Track(Track),
    /// An album.
    Album(Album),
    /// An artist.
    Artist(Artist),
    /// A playlist.
    Playlist(Playlist),
    /// A mood or a genre.
    Category(Category),
    /// A podcast: a show.
    Podcast(Podcast),
    /// An episode of a podcast, which plays as a track does.
    Episode(Episode),
}

impl Item {
    /// What plays when the item is chosen: a track, or the track that an
    /// episode is. `None` for anything that opens a page instead.
    pub fn track(&self) -> Option<&Track> {
        match self {
            Self::Track(track) => Some(track),
            Self::Episode(episode) => Some(&episode.track),
            _ => None,
        }
    }

    /// The same, to change the track where it is.
    pub fn track_mut(&mut self) -> Option<&mut Track> {
        match self {
            Self::Track(track) => Some(track),
            Self::Episode(episode) => Some(&mut episode.track),
            _ => None,
        }
    }
}

/// A titled row of items, such as "Quick picks" on a home page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shelf {
    /// Heading.
    pub title: String,
    /// Contents, in display order.
    pub items: Vec<Item>,
}

/// A browse page: home, explore, or a provider-specific landing page.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    /// Page heading.
    pub title: String,
    /// Shelves, top to bottom.
    pub shelves: Vec<Shelf>,
}

/// Restricts a search to one kind of result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchFilter {
    /// Tracks only.
    Tracks,
    /// Albums only.
    Albums,
    /// Artists only.
    Artists,
    /// Playlists only.
    Playlists,
    /// Podcasts only: the shows.
    Podcasts,
    /// Episodes of podcasts only.
    Episodes,
}

/// What the user typed, plus an optional filter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchQuery {
    /// Search text.
    pub text: String,
    /// `None` searches everything.
    pub filter: Option<SearchFilter>,
}

impl SearchQuery {
    /// An unfiltered search.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            filter: None,
        }
    }
}

/// Results of a search, grouped the way the provider grouped them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResults {
    /// The single best match, when the provider singles one out.
    pub top: Option<Item>,
    /// Result groups.
    pub shelves: Vec<Shelf>,
}

impl SearchResults {
    /// Every track in the results, in display order. An episode of a
    /// podcast counts: it plays as a track does.
    pub fn tracks(&self) -> impl Iterator<Item = &Track> {
        self.top
            .iter()
            .chain(self.shelves.iter().flat_map(|s| &s.items))
            .filter_map(Item::track)
    }
}

/// One piece of the text of a [`SearchSuggestion`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SuggestionPart {
    /// The piece, as plain text.
    pub text: String,
    /// Whether this is what the user typed, rather than what the service
    /// adds to it.
    pub typed: bool,
}

/// A search a service offers while one is being typed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchSuggestion {
    /// The search to run when it is chosen.
    pub query: String,
    /// What to show for it, in pieces, so that the part that was typed can
    /// be told from the rest. Usually they add up to `query`.
    pub parts: Vec<SuggestionPart>,
}

impl SearchSuggestion {
    /// A suggestion shown as the search it runs, with the first place
    /// `typed` occurs in it, whatever its case, marked as typed. For a
    /// service that gives its suggestions as bare text.
    pub fn marking(query: impl Into<String>, typed: &str) -> Self {
        let query = query.into();
        let piece = |text: &str, typed| SuggestionPart {
            text: text.to_owned(),
            typed,
        };
        let parts = match find_ignoring_case(&query, typed) {
            Some((start, end)) => [
                piece(&query[..start], false),
                piece(&query[start..end], true),
                piece(&query[end..], false),
            ]
            .into_iter()
            .filter(|part| !part.text.is_empty())
            .collect(),
            None => vec![piece(&query, false)],
        };
        Self { query, parts }
    }

    /// The whole of what is shown.
    pub fn text(&self) -> String {
        self.parts.iter().map(|part| part.text.as_str()).collect()
    }
}

/// Where `needle` first occurs in `text`, whatever the case of either: the
/// bytes it starts and ends at. Letters are compared one for one, so the
/// answer always falls between characters of `text`.
fn find_ignoring_case(text: &str, needle: &str) -> Option<(usize, usize)> {
    if needle.is_empty() {
        return None;
    }
    text.char_indices().find_map(|(start, _)| {
        let mut rest = text[start..].chars();
        let mut end = start;
        for wanted in needle.chars() {
            let found = rest.next()?;
            if !found.to_lowercase().eq(wanted.to_lowercase()) {
                return None;
            }
            end += found.len_utf8();
        }
        Some((start, end))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(suggestion: &SearchSuggestion) -> Vec<(&str, bool)> {
        suggestion
            .parts
            .iter()
            .map(|part| (part.text.as_str(), part.typed))
            .collect()
    }

    #[test]
    fn a_suggestion_marks_what_was_typed_wherever_it_is() {
        let start = SearchSuggestion::marking("Paper Lanterns", "pap");
        assert_eq!(shown(&start), [("Pap", true), ("er Lanterns", false)]);
        assert_eq!(start.query, "Paper Lanterns");
        assert_eq!(start.text(), "Paper Lanterns");

        let middle = SearchSuggestion::marking("Paper Lanterns", "LANT");
        assert_eq!(
            shown(&middle),
            [("Paper ", false), ("Lant", true), ("erns", false)]
        );

        let whole = SearchSuggestion::marking("lanterns", "Lanterns");
        assert_eq!(shown(&whole), [("lanterns", true)]);
    }

    #[test]
    fn a_suggestion_that_does_not_hold_what_was_typed_marks_nothing() {
        for typed in ["", "tide", "paper lanterns and more"] {
            let suggestion = SearchSuggestion::marking("Paper Lanterns", typed);
            assert_eq!(shown(&suggestion), [("Paper Lanterns", false)], "{typed:?}");
        }
    }

    #[test]
    fn marking_keeps_to_whole_characters() {
        // Letters of more than one byte, and one whose lower case is
        // longer than itself.
        let suggestion = SearchSuggestion::marking("Żółć İstanbul", "ÓŁĆ");
        assert_eq!(
            shown(&suggestion),
            [("Ż", false), ("ółć", true), (" İstanbul", false)]
        );
        let suggestion = SearchSuggestion::marking("Żółć İstanbul", "i");
        assert_eq!(suggestion.text(), "Żółć İstanbul");
    }
}
