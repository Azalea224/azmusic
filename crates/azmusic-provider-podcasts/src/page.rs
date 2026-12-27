// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Finding the feed a web page names.
//!
//! People have the address of a show's site at hand and not its feed's. A
//! page says where its feed is in a `<link rel="alternate">` near its top.
//! That is all that is read of it: the page is looked through for that one
//! kind of tag, and nothing in it is run, shown or fetched but the feed.

use quick_xml::events::BytesStart;
use url::Url;

use crate::address;
use crate::feed::attribute;

/// How much of a page is looked through, in bytes. The links are in its
/// head.
const MOST: usize = 1024 * 1024;

/// How many links are looked at.
const MOST_LINKS: usize = 200;

/// The feed a page that came from `base` names, its comments' passed
/// over: a blog names that of its posts first and that of what is written
/// under them after it.
pub(crate) fn feed_of(page: &str, base: &Url) -> Option<Url> {
    let mut rest = page;
    for _ in 0..MOST_LINKS {
        let read = page.len() - rest.len();
        let start = find_link(rest).filter(|start| read + start < MOST)?;
        let (tag, after) = rest.get(start + 1..)?.split_once('>')?;
        rest = after;
        if let Some(feed) = named_in(tag.trim_end_matches('/'), base) {
            return Some(feed);
        }
    }
    None
}

/// Where the next `<link` begins.
fn find_link(html: &str) -> Option<usize> {
    let bytes = html.as_bytes();
    html.match_indices('<').map(|(at, _)| at).find(|at| {
        let name = bytes.get(at + 1..at + 5);
        name.is_some_and(|name| name.eq_ignore_ascii_case(b"link"))
            && bytes.get(at + 5).is_some_and(u8::is_ascii_whitespace)
    })
}

fn named_in(tag: &str, base: &Url) -> Option<Url> {
    let tag = BytesStart::from_content(tag, "link".len());
    let rel = attribute(&tag, "rel")?;
    let kind = attribute(&tag, "type")?.to_ascii_lowercase();
    let is_feed = rel
        .split_ascii_whitespace()
        .any(|word| word.eq_ignore_ascii_case("alternate"))
        && ["application/rss+xml", "application/atom+xml"].contains(&kind.trim());
    let title = attribute(&tag, "title").unwrap_or_default();
    let address = attribute(&tag, "href").filter(|_| is_feed)?;
    let of_comments = [&title, &address]
        .iter()
        .any(|text| text.to_ascii_lowercase().contains("comments"));
    if of_comments {
        return None;
    }
    address::led_to(base, &address)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(page: &str) -> Option<String> {
        let base = Url::parse("https://lamp.example/show/").expect("an address");
        feed_of(page, &base).map(Into::into)
    }

    #[test]
    fn a_page_names_its_feed() {
        let page = "<!doctype html><HTML><head><link rel=stylesheet href=/a.css>\
            <link rel='alternate' type='application/rss+xml' title='Lamp » Comments' href='/c'>\
            <LINK title=\"Lamp\"\n href='../feed?a=1&amp;b=2' TYPE=\"application/rss+xml\" rel=\"Alternate\" />\
            </head><body>";
        assert_eq!(
            found(page).as_deref(),
            Some("https://lamp.example/feed?a=1&b=2")
        );
    }

    #[test]
    fn letters_of_any_alphabet_may_stand_anywhere() {
        // Before the `>` of a tag, right after it, and as a tag of its own.
        let page = "é<link rel=alternate href=/café><link é><link \u{1f3ee}>\
            <link rel=alternate type=application/rss+xml href=/été>é";
        assert_eq!(
            found(page).as_deref(),
            Some("https://lamp.example/%C3%A9t%C3%A9")
        );
        assert_eq!(found("<link é"), None);
        assert_eq!(found("<link é>é<"), None);
    }

    #[test]
    fn a_page_that_names_none_or_one_that_is_not_asked_gives_none() {
        for page in [
            "",
            "<link",
            "<link >",
            "<link rel=alternate type=application/rss+xml",
            "<link rel='alternate' hreflang='de' href='/de'>",
            "<link rel='alternate' type='application/rss+xml' href='http://192.168.1.1/x'>",
            "<link rel='alternate' type='application/rss+xml' href='file:///etc/passwd'>",
            "<linkrel='alternate' type='application/rss+xml' href='/f'>",
        ] {
            assert_eq!(found(page), None, "{page}");
        }
        let far = format!(
            "{}<link rel=alternate type=application/rss+xml href=/f>",
            "é".repeat(MOST)
        );
        assert_eq!(found(&far), None);
    }
}
