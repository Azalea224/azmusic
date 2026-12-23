// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reading the moods and genres: the page that lists them, and the page of
//! playlists each one opens.
//!
//! The list is a few grids of buttons, each button a name, a colour and
//! the request that opens its page. Every one of them asks for the same
//! page with a parameter that says which mood or genre is meant, so that
//! parameter is the id azmusic knows a category by. It comes from the
//! service and goes back to it, and is checked both ways
//! ([`is_category_params`]).
//!
//! Like the pages in `listing`, the reply is searched for the grids and
//! the buttons wherever they sit, and a button that cannot be read is
//! skipped. Both readers are tested against trimmed recordings in
//! `fixtures/`.

use azmusic_model::{Category, CategoryId, Item, Page, ProviderId, Shelf};
use azmusic_provider::{ProviderError, Result};
use serde::Deserialize;
use serde_json::Value;

use crate::browse::{all_unreadable, read, text_of};
use crate::listing;

/// The page that lists the moods and genres.
pub(crate) const MOODS_PAGE: &str = "FEmusic_moods_and_genres";

/// The page every mood and genre is a view of.
pub(crate) const CATEGORY_PAGE: &str = "FEmusic_moods_and_genres_category";

/// A group of buttons under one heading.
const GRID: &str = "gridRenderer";

/// One button.
const BUTTON: &str = "musicNavigationButtonRenderer";

/// What the list is called when the reply does not say.
const TITLE: &str = "Moods & genres";

/// Whether `raw` could be the parameter that names a mood or genre: the
/// letters, digits and marks of base64 as the service writes it, escaped
/// for an address or not, and no longer than a few of the ones seen (24
/// characters). Checked before one is kept as an id and again before it is
/// put in a request.
pub(crate) fn is_category_params(raw: &str) -> bool {
    (8..=128).contains(&raw.len())
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'%' | b'='))
}

/// One button as a mood or genre, if it opens the page of one.
fn category_from_button(provider: &ProviderId, button: &Value) -> Option<Category> {
    let title = text_of(button.get("buttonText"));
    let title = title.trim();
    let endpoint = button.pointer("/clickCommand/browseEndpoint")?;
    let params = endpoint.get("params")?.as_str()?;
    let opens_one = endpoint.get("browseId").and_then(Value::as_str) == Some(CATEGORY_PAGE);
    if title.is_empty() || !opens_one || !is_category_params(params) {
        return None;
    }
    // Alpha, red, green, blue in one number. Only the colour is kept: the
    // button is drawn by azmusic, which decides how solid it is.
    let color = button
        .pointer("/solid/leftStripeColor")
        .and_then(Value::as_u64)
        .and_then(|argb| u32::try_from(argb & 0xFFFFFF).ok());
    Some(Category {
        id: CategoryId::new(provider.clone(), params).ok()?,
        title: title.to_owned(),
        color,
    })
}

/// Every button under `value`, in order, as a mood or genre where it can
/// be read as one.
fn collect_buttons(
    provider: &ProviderId,
    value: &Value,
    found: &mut Vec<Item>,
    skipped: &mut usize,
) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                if key == BUTTON {
                    match category_from_button(provider, inner) {
                        Some(category) => found.push(Item::Category(category)),
                        None => *skipped += 1,
                    }
                } else {
                    collect_buttons(provider, inner, found, skipped);
                }
            }
        }
        Value::Array(list) => {
            for inner in list {
                collect_buttons(provider, inner, found, skipped);
            }
        }
        _ => {}
    }
}

/// Every group of buttons under `value`, in order.
fn collect_groups(
    provider: &ProviderId,
    value: &Value,
    groups: &mut Vec<Shelf>,
    skipped: &mut usize,
) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                if key == GRID {
                    let mut items = Vec::new();
                    collect_buttons(provider, inner, &mut items, skipped);
                    if !items.is_empty() {
                        groups.push(Shelf {
                            title: text_of(inner.pointer("/header/gridHeaderRenderer/title"))
                                .trim()
                                .to_owned(),
                            items,
                        });
                    }
                } else if key != BUTTON {
                    collect_groups(provider, inner, groups, skipped);
                }
            }
        }
        Value::Array(list) => {
            for inner in list {
                collect_groups(provider, inner, groups, skipped);
            }
        }
        _ => {}
    }
}

/// The title a page gives itself, or nothing.
fn page_title(reply: &Value) -> String {
    text_of(reply.pointer("/header/musicHeaderRenderer/title"))
        .trim()
        .to_owned()
}

/// Reads the page that lists the moods and genres: a shelf for each group
/// of them, holding nothing but [`Item::Category`].
///
/// A list with nothing on it is an error, unlike an empty part of the
/// library: the service always has moods, so a reply without one is a
/// reply whose layout changed.
pub(crate) fn parse_moods(provider: &ProviderId, reply: &str) -> Result<Page> {
    let reply = read(reply, "moods and genres")?;
    let mut shelves = Vec::new();
    let mut skipped = 0;
    collect_groups(provider, &reply, &mut shelves, &mut skipped);
    if shelves.is_empty() {
        // Buttons that are in no grid are one group with no heading.
        let mut items = Vec::new();
        collect_buttons(provider, &reply, &mut items, &mut skipped);
        if !items.is_empty() {
            shelves.push(Shelf {
                title: String::new(),
                items,
            });
        }
    }
    let kept = shelves.iter().map(|shelf| shelf.items.len()).sum();
    all_unreadable(kept, skipped, "moods and genres")?;
    if kept == 0 {
        return Err(ProviderError::Incompatible(
            "the page of moods and genres listed none".into(),
        ));
    }
    let title = page_title(&reply);
    Ok(Page {
        title: if title.is_empty() {
            TITLE.to_owned()
        } else {
            title
        },
        shelves,
    })
}

/// The top of a page: all of it that says what the page is called.
#[derive(Deserialize)]
struct Titled {
    header: Option<Header>,
}

#[derive(Deserialize)]
struct Header {
    #[serde(rename = "musicHeaderRenderer")]
    renderer: Option<HeaderRenderer>,
}

#[derive(Deserialize)]
struct HeaderRenderer {
    title: Option<Value>,
}

/// Reads the page of one mood or genre: its name, and its shelves of
/// playlists, found by [`listing::parse_listing`] like those of the home
/// page.
///
/// The recorded page (three megabytes, fifteen shelves) held the whole
/// category and no token for more, so none is followed; one that turns up
/// is only noted in the log.
pub(crate) fn parse_category(provider: &ProviderId, reply: &str) -> Result<Page> {
    let listing = listing::parse_listing(provider, reply, "mood or genre")?;
    if listing.more.is_some() {
        tracing::debug!("the mood or genre goes on past what azmusic reads");
    }
    // The shelves are read from the whole reply as JSON. The name is
    // picked out of the text on its own, which costs a pass over it
    // without building anything.
    let title = serde_json::from_str::<Titled>(reply)
        .ok()
        .and_then(|page| page.header?.renderer?.title)
        .map(|title| text_of(Some(&title)).trim().to_owned())
        .unwrap_or_default();
    Ok(Page {
        title,
        shelves: listing.shelves,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn provider() -> ProviderId {
        ProviderId::new("ytmusic").unwrap()
    }

    fn categories(shelf: &Shelf) -> Vec<&Category> {
        shelf
            .items
            .iter()
            .map(|item| match item {
                Item::Category(category) => category,
                other => panic!("not a mood or genre: {other:?}"),
            })
            .collect()
    }

    fn button(text: &str, page: &str, params: &str) -> Value {
        json!({ BUTTON: {
            "buttonText": { "runs": [{ "text": text }] },
            "solid": { "leftStripeColor": 4_278_255_360_u32 },
            "clickCommand": { "browseEndpoint": { "browseId": page, "params": params } },
        }})
    }

    #[test]
    fn reads_the_recorded_list_of_moods_and_genres() {
        let page = parse_moods(&provider(), include_str!("fixtures/moods.json")).unwrap();
        assert_eq!(page.title, "Moods & genres");
        let titles: Vec<_> = page.shelves.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["Moods & moments", "Genres"]);

        let moods = categories(&page.shelves[0]);
        let names: Vec<_> = moods.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(names, ["Chill", "Commute", "Energize", "Feel good"]);
        assert_eq!(moods[0].id.to_string(), "ytmusic:ggMPOg1uX1JOQWZFeDByc2Jm");
        // 0xFFA4C5FF as the service sends it: the colour without its alpha.
        assert_eq!(moods[0].color, Some(0xA4C5FF));

        let genres = categories(&page.shelves[1]);
        assert_eq!(genres.len(), 4);
        assert_eq!(genres[0].title, "African");
        assert_eq!(genres[0].color, Some(0x00A513));
        assert!(
            genres
                .iter()
                .chain(&moods)
                .all(|category| is_category_params(category.id.raw()))
        );
    }

    #[test]
    fn reads_the_recorded_page_of_one_mood() {
        let page =
            parse_category(&provider(), include_str!("fixtures/moods_category.json")).unwrap();
        assert_eq!(page.title, "Chill");
        let titles: Vec<_> = page.shelves.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Coffee shop blends",
                "Unwind + explore",
                "Mindfulness & meditation"
            ]
        );
        for shelf in &page.shelves {
            assert_eq!(shelf.items.len(), 3);
            for item in &shelf.items {
                let Item::Playlist(playlist) = item else {
                    panic!("not a playlist: {item:?}");
                };
                assert!(!playlist.title.is_empty());
                assert!(!playlist.artwork.0.is_empty());
            }
        }
        let Item::Playlist(first) = &page.shelves[0].items[0] else {
            panic!("a playlist");
        };
        assert_eq!(first.title, "Coffee Shop Blend");
        // The id a playlist's own page is asked for by, without the
        // prefix the link to it carries.
        assert_eq!(
            first.id.raw(),
            "RDCLAK5uy_nBE4bLuBHUXWZrF59ZrkPEToKt8M_I3Vc"
        );
        assert_eq!(first.owner.as_deref(), Some("YouTube Music"));
    }

    #[test]
    fn a_button_that_cannot_be_read_is_skipped_and_the_rest_kept() {
        let reply = json!({ "contents": { "sectionListRenderer": { "contents": [
            { GRID: {
                "header": { "gridHeaderRenderer": { "title": { "runs": [{ "text": "Genres" }] } } },
                "items": [
                    button("Jazz", CATEGORY_PAGE, "ggMPOg1uX0FBQUFBQUFBQUFB"),
                    // Leads somewhere else.
                    button("Charts", "FEmusic_charts", "ggMPOg1uX0JCQkJCQkJCQkJC"),
                    // No name.
                    button("  ", CATEGORY_PAGE, "ggMPOg1uX0VFRUVFRUVFRUVF"),
                    // A parameter that is not one.
                    button("Blues", CATEGORY_PAGE, "x\"},\"context\":{"),
                    button("Rock", CATEGORY_PAGE, "../browse?x=1"),
                    button("Folk", CATEGORY_PAGE, ""),
                    // No colour: still a genre.
                    { BUTTON: {
                        "buttonText": { "runs": [{ "text": "Soul" }] },
                        "clickCommand": { "browseEndpoint": {
                            "browseId": CATEGORY_PAGE, "params": "ggMPOg1uX0REREREREREREREd%3D" } },
                    }},
                ],
            }},
            // A grid of nothing that can be read is left out.
            { GRID: { "items": [button("New releases", "FEmusic_new_releases", "")] } },
        ]}}});
        let page = parse_moods(&provider(), &reply.to_string()).unwrap();
        assert_eq!(page.title, "Moods & genres", "the reply named no title");
        assert_eq!(page.shelves.len(), 1);
        let genres = categories(&page.shelves[0]);
        let names: Vec<_> = genres.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(names, ["Jazz", "Soul"]);
        assert_eq!(genres[0].color, Some(0x00FF00));
        assert_eq!(genres[1].color, None);
    }

    #[test]
    fn buttons_in_no_grid_are_one_group_and_none_at_all_is_an_error() {
        let bare = json!({ "contents": [
            button("Jazz", CATEGORY_PAGE, "ggMPOg1uX0FBQUFBQUFBQUFB"),
            button("Soul", CATEGORY_PAGE, "ggMPOg1uX0REREREREREREREd"),
        ]});
        let page = parse_moods(&provider(), &bare.to_string()).unwrap();
        assert_eq!(page.shelves.len(), 1);
        assert_eq!(page.shelves[0].title, "");
        assert_eq!(page.shelves[0].items.len(), 2);

        // Buttons, none of them a mood or genre: the layout changed.
        let unreadable = json!({ "contents": [button("Charts", "FEmusic_charts", "")] });
        assert!(matches!(
            parse_moods(&provider(), &unreadable.to_string()),
            Err(ProviderError::Incompatible(_))
        ));
        let empty = json!({ "contents": { "sectionListRenderer": { "contents": [] } } });
        assert!(matches!(
            parse_moods(&provider(), &empty.to_string()),
            Err(ProviderError::Incompatible(_))
        ));
        assert!(matches!(
            parse_moods(&provider(), "not JSON"),
            Err(ProviderError::Incompatible(_))
        ));
    }

    #[test]
    fn a_colour_is_only_ever_three_bytes() {
        let with = |color: Value| {
            let reply = json!({ BUTTON: {
                "buttonText": { "runs": [{ "text": "Jazz" }] },
                "solid": { "leftStripeColor": color },
                "clickCommand": { "browseEndpoint": {
                    "browseId": CATEGORY_PAGE, "params": "ggMPOg1uX0FBQUFBQUFBQUFB" } },
            }});
            let page = parse_moods(&provider(), &reply.to_string()).unwrap();
            categories(&page.shelves[0])[0].color
        };
        assert_eq!(with(json!(4_288_988_671_u32)), Some(0xA4C5FF));
        assert_eq!(with(json!(0)), Some(0));
        // More than four bytes: what is above the colour is dropped.
        assert_eq!(with(json!(1_099_511_627_775_u64)), Some(0xFFFFFF));
        // Not a number at all: no colour, and the genre is kept.
        assert_eq!(with(json!("red; background: url(x)")), None);
        assert_eq!(with(json!(-5)), None);
        assert_eq!(with(json!(1.5)), None);
    }

    #[test]
    fn a_parameter_is_base64_of_a_sane_length() {
        assert!(is_category_params("ggMPOg1uX1JOQWZFeDByc2Jm"));
        assert!(is_category_params("ggMPOg1uX1JOQWZFeDByc2Jm%3D"));
        assert!(is_category_params("ab-_0189=="));
        for bad in [
            "",
            "short",
            "has space in it",
            "quote\"inside",
            "slash/inside",
            "plus+inside",
            "amp&continuation=x",
            "new\nline-inside",
            // Letters, but not the ones a parameter is written in.
            "\u{e9}\u{e8}\u{ea}\u{eb}\u{e9}\u{e8}\u{ea}\u{eb}",
        ] {
            assert!(!is_category_params(bad), "{bad:?}");
        }
        assert!(is_category_params(&"a".repeat(128)));
        assert!(!is_category_params(&"a".repeat(129)));
    }

    #[test]
    fn a_page_of_one_mood_with_no_name_or_no_shelves_is_still_a_page() {
        let reply = json!({ "contents": { "sectionListRenderer": { "contents": [] } } });
        let page = parse_category(&provider(), &reply.to_string()).unwrap();
        assert_eq!(page, Page::default());

        let refused = json!({ "error": { "code": 404, "message": "gone" } });
        assert!(parse_category(&provider(), &refused.to_string()).is_err());
    }
}
