// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reading a list of subscriptions another podcast program wrote (OPML).

use quick_xml::Reader;
use quick_xml::events::Event;
use url::Url;

use crate::address::{self, Typed};
use crate::feed::{LONGEST_TITLE, attribute};
use crate::text::line;

/// How many outlines of a list are taken up, the folders among them. That
/// is ten times the shows that can be followed; a list holds hardly
/// anything else.
const MOST_OUTLINES: usize = 5000;

/// What a list says.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct List {
    /// The feeds in it, each with what the list calls it.
    pub(crate) feeds: Vec<(Url, String)>,
    /// How many more there are past the most that is taken up. They are
    /// only counted.
    pub(crate) left_out: usize,
}

/// Reads a list. `None` when it is none.
pub(crate) fn read(document: &str) -> Option<List> {
    let mut reader = Reader::from_str(document.trim_start_matches('\u{feff}').trim_start());
    let config = reader.config_mut();
    config.allow_dangling_amp = true;
    config.allow_unmatched_ends = true;
    config.check_end_names = false;
    let mut list = List::default();
    let mut outlines = 0;
    let mut is_list = false;
    // What comes before a place where the list is broken is of use.
    while let Ok(event) = reader.read_event() {
        let (Event::Start(start) | Event::Empty(start)) = event else {
            if matches!(event, Event::Eof) {
                break;
            }
            continue;
        };
        let name = start.name().0;
        if !is_list {
            if !name.eq_ignore_ascii_case("opml") {
                return None;
            }
            is_list = true;
        }
        if !name.eq_ignore_ascii_case("outline") {
            continue;
        }
        outlines += 1;
        let Some(named) = attribute(&start, "xmlUrl") else {
            continue;
        };
        if outlines > MOST_OUTLINES {
            list.left_out += 1;
            continue;
        }
        // The list is the user's own, so it is read as what they type is.
        if let Typed::Address(readings) = address::read(&named)
            && let Some(url) = readings.into_iter().next()
        {
            let title = attribute(&start, "text")
                .or_else(|| attribute(&start, "title"))
                .unwrap_or_default();
            list.feeds.push((url, line(&title, LONGEST_TITLE)));
        }
    }
    is_list.then_some(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_feeds_are_found_wherever_the_folders_put_them() {
        let list = r#"<?xml version="1.0"?><opml version="2.0"><head><title>Mine</title></head>
            <body><outline text="Sea"><outline type="rss" text="Lamp &amp; Oil"
              xmlUrl="https://lamp.example/feed?a=1&b=2"/></outline>
            <outline title="No address"/><outline xmlUrl="file:///etc/passwd"/>
            <outline xmlurl="http://tide.example/rss" title="Tide"/></body></opml>"#;
        let list = read(list).expect("a list");
        assert_eq!(list.left_out, 0);
        let feeds: Vec<(&str, &str)> = list
            .feeds
            .iter()
            .map(|(url, title)| (url.as_str(), title.as_str()))
            .collect();
        assert_eq!(
            feeds,
            [
                ("https://lamp.example/feed?a=1&b=2", "Lamp & Oil"),
                ("http://tide.example/rss", "Tide"),
            ]
        );
    }

    #[test]
    fn anything_else_is_no_list() {
        assert!(read("").is_none());
        assert!(read("<html><outline xmlUrl='https://a.example/f'/></html>").is_none());
        assert_eq!(read("<opml><body><outline"), Some(List::default()));
    }

    #[test]
    fn a_list_without_end_is_taken_up_so_far_and_counted_from_there() {
        let mut long = String::from("<opml><body>");
        for number in 0..MOST_OUTLINES + 7 {
            long.push_str(&format!("<outline xmlUrl='https://a.example/{number}'/>"));
        }
        let list = read(&long).expect("a list");
        assert_eq!((list.feeds.len(), list.left_out), (MOST_OUTLINES, 7));
    }
}
