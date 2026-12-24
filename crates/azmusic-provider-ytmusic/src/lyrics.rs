// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The lyrics the service itself has for a song.
//!
//! In the web app they are a tab of the page a song plays on. The reply
//! that lists what plays next also names the page behind that tab, and
//! asking for that page gives the words as one text, with a line under it
//! that says where they come from. They carry no times.
//!
//! Nothing here makes a request.

use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};

use azmusic_model::{Lyrics, LyricsBody};
use azmusic_provider::{ProviderError, Result};
use serde_json::Value;

use crate::catalog::{reply_error, run_text};

/// What the id of every lyrics page starts with.
const LYRICS_PAGE: &str = "MPLY";
/// Shown as the source when the page names none.
const SERVICE: &str = "YouTube Music";

/// The id of the page that holds the lyrics of the song a watch reply is
/// about. `None` when the song has none: its lyrics tab is then marked as
/// one that cannot be opened, or leads nowhere.
///
/// The tab is found by where it leads, not by its place or its title,
/// which is in the listener's language.
#[cfg(test)]
fn page_of(watch_reply: &str) -> Option<String> {
    known_page_of(watch_reply).flatten()
}

/// As [`page_of`], and whether that is known at all: `None` when the
/// reply's tabs could not be found, which says nothing about the song.
/// A reply laid out some other way must not be remembered as "this song
/// has no lyrics".
pub(crate) fn known_page_of(watch_reply: &str) -> Option<Option<String>> {
    let reply: Value = serde_json::from_str(watch_reply).ok()?;
    let tabs = reply
        .pointer(
            "/contents/singleColumnMusicWatchNextResultsRenderer/tabbedRenderer\
             /watchNextTabbedResultsRenderer/tabs",
        )?
        .as_array()?;
    if !tabs.iter().any(|tab| tab.get("tabRenderer").is_some()) {
        return None;
    }
    Some(tabs.iter().find_map(|tab| {
        let tab = tab.get("tabRenderer")?;
        if tab.get("unselectable").and_then(Value::as_bool) == Some(true) {
            return None;
        }
        let page = tab.pointer("/endpoint/browseEndpoint/browseId")?.as_str()?;
        is_page(page).then(|| page.to_owned())
    }))
}

/// Whether `id` could be the id of a lyrics page: the known start, and
/// nothing after it that an id never holds.
fn is_page(id: &str) -> bool {
    id.len() > LYRICS_PAGE.len()
        && id.len() <= 64
        && id.starts_with(LYRICS_PAGE)
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Reads a lyrics page. `Ok(None)` when it holds no words, which is how
/// the service answers for a song whose lyrics it has lost since the tab
/// was drawn.
///
/// The words are looked for anywhere on the page rather than at a fixed
/// place, so that something put above them does not hide them.
pub(crate) fn parse(reply: &str) -> Result<Option<Lyrics>> {
    let reply: Value = serde_json::from_str(reply)
        .map_err(|_| ProviderError::Incompatible("the lyrics reply was not JSON".into()))?;
    if let Some(error) = reply.get("error") {
        return Err(reply_error(error));
    }
    let Some(shelf) = find(&reply, "musicDescriptionShelfRenderer", 0) else {
        tracing::debug!("the lyrics page held no text");
        return Ok(None);
    };
    let text_of = |key: &str| -> String {
        shelf
            .pointer(&format!("/{key}/runs"))
            .and_then(Value::as_array)
            .map(|runs| runs.iter().filter_map(run_text).collect())
            .unwrap_or_default()
    };
    // Lines end the same way whoever typed them in.
    let words = text_of("description").replace("\r\n", "\n");
    let words = words.trim_matches(['\n', '\r', ' ']);
    if words.is_empty() {
        return Ok(None);
    }
    let source = text_of("footer").trim().to_owned();
    Ok(Some(Lyrics {
        body: LyricsBody::Plain(words.to_owned()),
        source: if source.is_empty() {
            SERVICE.to_owned()
        } else {
            source
        },
    }))
}

/// The first object under `key`, wherever it is in `value`.
fn find<'a>(value: &'a Value, key: &str, depth: usize) -> Option<&'a Value> {
    // A page is a dozen levels deep; this is only against a reply made to
    // be bottomless.
    if depth > 32 {
        return None;
    }
    match value {
        Value::Object(map) => map
            .get(key)
            .or_else(|| map.values().find_map(|inner| find(inner, key, depth + 1))),
        Value::Array(items) => items.iter().find_map(|inner| find(inner, key, depth + 1)),
        _ => None,
    }
}

/// How many songs' lyrics pages are remembered.
const KEPT: usize = 32;

/// Which page holds the lyrics of the songs a watch reply was lately read
/// for, so that asking for the lyrics of one of them asks for the page
/// alone. `None` is kept too: the song is known to have none.
///
/// Such an id names a page of the catalogue and not a place in a session,
/// so it is kept for as long as there is room.
#[derive(Debug, Default)]
pub(crate) struct Pages(Mutex<VecDeque<(String, Option<String>)>>);

impl Pages {
    /// Notes what a watch reply says about `video_id`.
    pub(crate) fn note(&self, video_id: &str, page: Option<String>) {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        kept.retain(|(known, _)| known != video_id);
        if kept.len() >= KEPT {
            kept.pop_front();
        }
        kept.push_back((video_id.to_owned(), page));
    }

    /// What is known of `video_id`: `None` if nothing, `Some(None)` if it
    /// has no lyrics.
    pub(crate) fn of(&self, video_id: &str) -> Option<Option<String>> {
        let kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        kept.iter()
            .find(|(known, _)| known == video_id)
            .map(|(_, page)| page.clone())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A watch reply trimmed to one row of its queue and its tabs.
    const WATCH: &str = include_str!("fixtures/watch_tabs.json");
    /// A lyrics page as recorded, with made-up words in place of the
    /// song's.
    const PAGE: &str = include_str!("fixtures/lyrics.json");

    #[test]
    fn finds_the_lyrics_page_in_a_recorded_watch_reply() {
        assert_eq!(page_of(WATCH).as_deref(), Some("MPLYt_bSAQXEE4uF4-11"));
        // The same reply is still a queue.
        let provider = azmusic_model::ProviderId::new("ytmusic").unwrap();
        let queue = crate::catalog::parse_watch_queue(&provider, WATCH).unwrap();
        assert_eq!(queue[0].title, "Paper Lanterns");
    }

    /// A watch reply whose second tab is as given.
    fn watch_with(lyrics_tab: serde_json::Value) -> String {
        json!({ "contents": { "singleColumnMusicWatchNextResultsRenderer": { "tabbedRenderer": {
            "watchNextTabbedResultsRenderer": { "tabs": [
                { "tabRenderer": { "title": "Up next" } },
                { "tabRenderer": lyrics_tab },
                { "tabRenderer": { "title": "Related", "endpoint": {
                    "browseEndpoint": { "browseId": "MPTRt_abc" } } } },
            ] }
        } } } })
        .to_string()
    }

    #[test]
    fn a_song_without_lyrics_has_no_page() {
        // The tab is drawn greyed out, with or without somewhere to lead.
        let greyed = watch_with(json!({ "title": "Lyrics", "unselectable": true }));
        assert_eq!(page_of(&greyed), None);
        let greyed = watch_with(json!({
            "title": "Lyrics", "unselectable": true,
            "endpoint": { "browseEndpoint": { "browseId": "MPLYt_abc" } },
        }));
        assert_eq!(page_of(&greyed), None);
        // Or it is not there at all; the related tab is not taken for it.
        assert_eq!(page_of(&watch_with(json!({ "title": "Lyrics" }))), None);
        assert_eq!(page_of("{}"), None);
        assert_eq!(page_of("not json"), None);
        // Tabs with no lyrics among them say the song has none; no tabs
        // at all say nothing about the song.
        assert_eq!(known_page_of(&greyed), Some(None));
        assert_eq!(known_page_of("{}"), None);
        assert_eq!(known_page_of("not json"), None);
        let other = json!({ "contents": { "someOtherRenderer": {} } }).to_string();
        assert_eq!(known_page_of(&other), None);
    }

    #[test]
    fn the_tab_is_known_by_where_it_leads() {
        let translated = watch_with(json!({
            "title": "Songtext",
            "endpoint": { "browseEndpoint": { "browseId": "MPLYt_abc-1" } },
        }));
        assert_eq!(page_of(&translated).as_deref(), Some("MPLYt_abc-1"));
        // An id that could not be one is not sent back to the service.
        let odd = watch_with(json!({
            "title": "Lyrics",
            "endpoint": { "browseEndpoint": { "browseId": "MPLY\"},{" } },
        }));
        assert_eq!(page_of(&odd), None);
        let bare = watch_with(json!({
            "title": "Lyrics",
            "endpoint": { "browseEndpoint": { "browseId": "MPLY" } },
        }));
        assert_eq!(page_of(&bare), None);
    }

    #[test]
    fn reads_a_recorded_lyrics_page() {
        let lyrics = parse(PAGE).unwrap().expect("the page has words");
        assert_eq!(lyrics.source, "Source: Musixmatch");
        let LyricsBody::Plain(text) = &lyrics.body else {
            panic!("the service's lyrics carry no times");
        };
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 8);
        assert_eq!(lines[0], "Paper boats along the gutter");
        // The gap between two verses is kept.
        assert_eq!(lines[2], "");
        assert_eq!(lines[7], "Paper boats and summer rain");
    }

    fn page_with(shelf: serde_json::Value) -> String {
        json!({ "contents": { "sectionListRenderer": { "contents": [
            { "musicDescriptionShelfRenderer": shelf }
        ] } } })
        .to_string()
    }

    #[test]
    fn joins_runs_and_names_the_service_when_no_source_is_given() {
        let page = page_with(json!({
            "description": { "runs": [ { "text": "\r\none\r\n" }, { "text": "two\n\n" } ] },
        }));
        let lyrics = parse(&page).unwrap().expect("the page has words");
        assert_eq!(lyrics.body, LyricsBody::Plain("one\ntwo".into()));
        assert_eq!(lyrics.source, "YouTube Music");
    }

    #[test]
    fn finds_the_words_under_something_else() {
        let page = json!({ "contents": { "sectionListRenderer": { "contents": [
            { "musicNoticeRenderer": { "text": { "runs": [ { "text": "A notice" } ] } } },
            { "itemSectionRenderer": { "contents": [ { "musicDescriptionShelfRenderer": {
                "description": { "runs": [ { "text": "la la" } ] },
                "footer": { "runs": [ { "text": "Source: Somebody" } ] },
            } } ] } },
        ] } } })
        .to_string();
        let lyrics = parse(&page).unwrap().expect("the page has words");
        assert_eq!(lyrics.body, LyricsBody::Plain("la la".into()));
        assert_eq!(lyrics.source, "Source: Somebody");
    }

    #[test]
    fn a_page_without_words_is_no_lyrics_and_an_error_is_an_error() {
        let message = json!({ "contents": { "messageRenderer": {
            "text": { "runs": [ { "text": "Lyrics not available" } ] }
        } } })
        .to_string();
        assert_eq!(parse(&message).unwrap(), None);
        let empty = page_with(json!({ "description": { "runs": [ { "text": " \n" } ] } }));
        assert_eq!(parse(&empty).unwrap(), None);

        assert!(matches!(
            parse("<html>"),
            Err(ProviderError::Incompatible(_))
        ));
        let refused = json!({ "error": { "code": 429, "message": "slow down" } }).to_string();
        assert!(matches!(parse(&refused), Err(ProviderError::RateLimited)));
    }

    #[test]
    fn remembers_the_last_few_songs() {
        let pages = Pages::default();
        assert_eq!(pages.of("aaaaaaaaaaa"), None);
        pages.note("aaaaaaaaaaa", Some("MPLYa".into()));
        pages.note("bbbbbbbbbbb", None);
        assert_eq!(pages.of("aaaaaaaaaaa"), Some(Some("MPLYa".into())));
        assert_eq!(pages.of("bbbbbbbbbbb"), Some(None));
        // What is heard later replaces what was heard before.
        pages.note("aaaaaaaaaaa", None);
        assert_eq!(pages.of("aaaaaaaaaaa"), Some(None));
        for n in 0..KEPT {
            pages.note(&format!("song{n:07}"), None);
        }
        assert_eq!(pages.of("bbbbbbbbbbb"), None);
        assert_eq!(pages.of("song0000000"), Some(None));
    }
}
