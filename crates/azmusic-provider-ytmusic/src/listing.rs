// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reading pages that are lists of lists: the home page, explore, the parts
//! of the library, the listening history, and the next part of any of
//! them.
//!
//! These pages wrap their lists differently from one another and from one
//! month to the next, and most of them can only be seen signed in, so no
//! recording of them can be kept here. The lists themselves are always one
//! of a few kinds, though, holding the same rows and tiles as everywhere
//! else. So the reply is searched for those lists wherever they sit,
//! instead of being walked along a fixed path.

use azmusic_model::{Item, ProviderId, Shelf, Track};
use azmusic_provider::{Account, ProviderError, Result};
use serde_json::Value;

use crate::browse::{all_unreadable, item_from_row, item_from_tile, read, text_of, track_row};
use crate::catalog::is_picture_address;
use crate::podcasts::EPISODE_ROW;

/// The lists a page is made of: a carousel, a plain shelf, a grid, a
/// playlist's tracks, and what each is called in the reply that continues
/// it.
const LISTS: [&str; 7] = [
    "musicCarouselShelfRenderer",
    "musicShelfRenderer",
    "gridRenderer",
    "musicPlaylistShelfRenderer",
    "musicShelfContinuation",
    "gridContinuation",
    "musicPlaylistShelfContinuation",
];

/// A row of a list.
const ROW: &str = "musicResponsiveListItemRenderer";

/// A tile of a carousel or a grid.
const TILE: &str = "musicTwoRowItemRenderer";

/// How to ask for the next part of a list. The service has two ways of
/// handing out the token, and each is given back differently.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum More {
    /// Ask for the same page again with the token in the address.
    SamePage(String),
    /// Ask with the token alone.
    Token(String),
}

/// What a page of lists held.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Listing {
    /// The lists, top to bottom. Empty ones are left out.
    pub(crate) shelves: Vec<Shelf>,
    /// How to ask for more, when there is more.
    pub(crate) more: Option<More>,
}

/// A token as it has to be sent. One taken from a reply can already be
/// escaped for an address, and would be escaped twice.
fn unescaped(token: &str) -> String {
    token.replace("%3D", "=").replace("%3d", "=")
}

/// The first token for more that `value` holds, rows and tiles aside: a
/// row's menu can hold a token of its own, which is not the list's.
pub(crate) fn more_in(value: &Value) -> Option<More> {
    match value {
        Value::Object(map) => map.iter().find_map(|(key, inner)| match key.as_str() {
            ROW | TILE | EPISODE_ROW => None,
            "nextContinuationData" => inner
                .get("continuation")
                .and_then(Value::as_str)
                .map(|token| More::SamePage(unescaped(token))),
            "continuationCommand" => inner
                .get("token")
                .and_then(Value::as_str)
                .map(|token| More::Token(unescaped(token))),
            _ => more_in(inner),
        }),
        Value::Array(list) => list.iter().find_map(more_in),
        _ => None,
    }
}

/// Every row and tile under `value`, in order, as an item where it can be
/// read as one.
fn collect_items(provider: &ProviderId, value: &Value, items: &mut Vec<Item>, skipped: &mut usize) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                let item = match key.as_str() {
                    ROW => item_from_row(provider, inner),
                    TILE => item_from_tile(provider, inner),
                    _ => {
                        collect_items(provider, inner, items, skipped);
                        continue;
                    }
                };
                match item {
                    Some(item) => items.push(item),
                    None => *skipped += 1,
                }
            }
        }
        Value::Array(list) => {
            for inner in list {
                collect_items(provider, inner, items, skipped);
            }
        }
        _ => {}
    }
}

/// The heading of a list, wherever its kind keeps it.
fn heading(list: &Value) -> String {
    [
        "/header/musicCarouselShelfBasicHeaderRenderer/title",
        "/title",
        "/header/gridHeaderRenderer/title",
    ]
    .iter()
    .map(|place| text_of(list.pointer(place)))
    .find(|title| !title.trim().is_empty())
    .unwrap_or_default()
}

/// Every list under `value`, in order.
fn collect_shelves(
    provider: &ProviderId,
    value: &Value,
    shelves: &mut Vec<Shelf>,
    skipped: &mut usize,
) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                if LISTS.contains(&key.as_str()) {
                    let mut items = Vec::new();
                    collect_items(provider, inner, &mut items, skipped);
                    if !items.is_empty() {
                        shelves.push(Shelf {
                            title: heading(inner),
                            items,
                        });
                    }
                } else if key != ROW && key != TILE {
                    collect_shelves(provider, inner, shelves, skipped);
                }
            }
        }
        Value::Array(list) => {
            for inner in list {
                collect_shelves(provider, inner, shelves, skipped);
            }
        }
        _ => {}
    }
}

/// Whether `value` holds `key` anywhere.
fn holds(value: &Value, key: &str) -> bool {
    match value {
        Value::Object(map) => map
            .iter()
            .any(|(name, inner)| name == key || holds(inner, key)),
        Value::Array(list) => list.iter().any(|inner| holds(inner, key)),
        _ => false,
    }
}

/// Reads a page of lists, or the reply that continues one. `what` names
/// the page in an error.
///
/// A page with nothing on it is not an error: a new account's library is
/// empty. A page that instead asks the user to sign in is
/// [`ProviderError::AuthRequired`].
pub(crate) fn parse_listing(provider: &ProviderId, reply: &str, what: &str) -> Result<Listing> {
    let reply = read(reply, what)?;
    let mut shelves = Vec::new();
    let mut skipped = 0;
    collect_shelves(provider, &reply, &mut shelves, &mut skipped);
    if shelves.is_empty() {
        // The next part of a list can come as bare rows.
        let mut items = Vec::new();
        collect_items(provider, &reply, &mut items, &mut skipped);
        if !items.is_empty() {
            shelves.push(Shelf {
                title: String::new(),
                items,
            });
        }
    }
    let kept = shelves.iter().map(|shelf| shelf.items.len()).sum();
    all_unreadable(kept, skipped, what)?;
    if kept == 0 && holds(&reply, "signInEndpoint") {
        return Err(ProviderError::AuthRequired);
    }
    Ok(Listing {
        shelves,
        more: more_in(&reply),
    })
}

/// Reads the reply that continues a playlist: its next tracks, and how to
/// ask for the ones after.
///
/// Its rows are read as the first page's are (`browse::track_row`): an
/// episode among the songs is an episode here too, whichever of its two
/// kinds of row it comes in.
pub(crate) fn parse_more_tracks(
    provider: &ProviderId,
    reply: &str,
) -> Result<(Vec<Track>, Option<More>)> {
    let reply = read(reply, "playlist")?;
    let mut tracks = Vec::new();
    let mut skipped = 0;
    collect_tracks(provider, &reply, &mut tracks, &mut skipped);
    all_unreadable(tracks.len(), skipped, "playlist's tracks")?;
    Ok((tracks, more_in(&reply)))
}

fn collect_tracks(
    provider: &ProviderId,
    value: &Value,
    tracks: &mut Vec<Track>,
    skipped: &mut usize,
) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                match track_row(provider, key, inner) {
                    Some(Some(track)) => tracks.push(track),
                    Some(None) => *skipped += 1,
                    None if key != TILE => collect_tracks(provider, inner, tracks, skipped),
                    None => {}
                }
            }
        }
        Value::Array(list) => {
            for inner in list {
                collect_tracks(provider, inner, tracks, skipped);
            }
        }
        _ => {}
    }
}

/// The entries of a playlist in a reply: each track's id with the id of
/// its place in the list, which is what removing it takes.
pub(crate) fn playlist_entries(reply: &str) -> Vec<(String, String)> {
    fn collect(value: &Value, entries: &mut Vec<(String, String)>) {
        match value {
            Value::Object(map) => {
                for (key, inner) in map {
                    if key == ROW {
                        let data = inner.get("playlistItemData");
                        let field = |name: &str| data?.get(name)?.as_str().map(str::to_owned);
                        if let (Some(video), Some(entry)) =
                            (field("videoId"), field("playlistSetVideoId"))
                        {
                            entries.push((video, entry));
                        }
                    } else if key != TILE {
                        collect(inner, entries);
                    }
                }
            }
            Value::Array(list) => list.iter().for_each(|inner| collect(inner, entries)),
            _ => {}
        }
    }
    let mut entries = Vec::new();
    if let Ok(reply) = serde_json::from_str::<Value>(reply) {
        collect(&reply, &mut entries);
    }
    entries
}

/// Reads the reply that says who is signed in. `None` when nobody is.
///
/// The reply marks a signed-in request apart from what it shows, so an
/// account whose name cannot be found is still an account.
pub(crate) fn parse_account(reply: &str) -> Result<Option<Account>> {
    let reply = read(reply, "account")?;
    let header = reply.pointer(
        "/actions/0/openPopupAction/popup/multiPageMenuRenderer/header\
         /activeAccountHeaderRenderer",
    );
    let name = header
        .map(|header| text_of(header.get("accountName")))
        .filter(|name| !name.trim().is_empty());
    let marked = reply
        .pointer("/responseContext/serviceTrackingParams")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|service| service.get("params")?.as_array())
        .flatten()
        .any(|param| {
            param.get("key").and_then(Value::as_str) == Some("logged_in")
                && param.get("value").and_then(Value::as_str) == Some("1")
        });
    if name.is_none() && !marked {
        return Ok(None);
    }
    Ok(Some(Account {
        name: name.unwrap_or_else(|| "your account".into()),
        // The interface fetches it, so only an address a picture may be
        // fetched from is passed on.
        avatar_url: header
            .and_then(|header| header.pointer("/accountPhoto/thumbnails/0/url"))
            .and_then(Value::as_str)
            .filter(|url| is_picture_address(url))
            .map(str::to_owned),
        premium: None,
    }))
}

#[cfg(test)]
mod tests {
    use azmusic_model::LikeStatus;
    use serde_json::json;

    use super::*;

    fn provider() -> ProviderId {
        ProviderId::new("ytmusic").unwrap()
    }

    fn kinds(shelf: &Shelf) -> String {
        shelf
            .items
            .iter()
            .map(|item| match item {
                Item::Track(_) => 't',
                Item::Album(_) => 'a',
                Item::Artist(_) => 'r',
                Item::Playlist(_) => 'p',
                Item::Category(_) => 'g',
                Item::Podcast(_) => 'c',
                Item::Episode(_) => 'e',
            })
            .collect()
    }

    #[test]
    fn reads_a_recorded_home_page() {
        let page = parse_listing(&provider(), include_str!("fixtures/home.json"), "home").unwrap();
        let titles: Vec<_> = page.shelves.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles.len(), 2);
        assert_eq!(titles[1], "Tamil Hits");
        assert_eq!(kinds(&page.shelves[0]), "paa");
        assert_eq!(kinds(&page.shelves[1]), "ppp");
        let Item::Playlist(first) = &page.shelves[1].items[0] else {
            panic!("a playlist");
        };
        assert_eq!(first.title, "Tamil Hits 2026");
        assert_eq!(
            first.id.raw(),
            "RDCLAK5uy_mK5Tm0QWs6olkJqG_Df7EYlbbYGVxKl7M"
        );
        assert!(matches!(page.more, Some(More::SamePage(_))));
    }

    #[test]
    fn reads_the_recorded_next_part_of_a_home_page() {
        let page =
            parse_listing(&provider(), include_str!("fixtures/home_more.json"), "home").unwrap();
        let titles: Vec<_> = page.shelves.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["Old School Romance", "Pump it up", "New releases"]);
        assert_eq!(kinds(&page.shelves[2]), "paa");
        assert!(page.more.is_some());
    }

    #[test]
    fn reads_a_recorded_explore_page() {
        let page = parse_listing(
            &provider(),
            include_str!("fixtures/explore.json"),
            "explore",
        )
        .unwrap();
        // The shelf of moods and the grid of buttons hold nothing that
        // opens a page azmusic has, so they are left out.
        let titles: Vec<_> = page.shelves.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["New albums & singles", "New music videos"]);
        assert_eq!(kinds(&page.shelves[0]), "aaa");
        assert_eq!(kinds(&page.shelves[1]), "ttt");
        let Item::Track(video) = &page.shelves[1].items[1] else {
            panic!("a track");
        };
        assert_eq!(video.id.raw(), "ZZ2_NH52mVs");
        assert_eq!(video.artist_line(), "Moresson");
        assert_eq!(page.more, None);
    }

    #[test]
    fn reads_the_recorded_next_part_of_a_playlist() {
        let (tracks, more) =
            parse_more_tracks(&provider(), include_str!("fixtures/playlist_more.json")).unwrap();
        assert_eq!(tracks.len(), 3);
        assert!(tracks.iter().all(|track| track.duration.is_some()));
        assert!(tracks.iter().all(|track| !track.artists.is_empty()));
        assert_eq!(tracks[0].like, LikeStatus::Indifferent);
        assert_eq!(more, None);
    }

    #[test]
    fn finds_each_entry_of_a_recorded_playlist() {
        let entries = playlist_entries(include_str!("fixtures/playlist_long.json"));
        assert_eq!(entries.len(), 4);
        assert_eq!(
            entries[1],
            ("NFvDHYMzj9U".to_owned(), "DA9646ADA7F0144B".to_owned())
        );
    }

    #[test]
    fn a_page_that_asks_for_sign_in_says_so() {
        let result = parse_listing(
            &provider(),
            include_str!("fixtures/library_signed_out.json"),
            "library",
        );
        assert!(matches!(result, Err(ProviderError::AuthRequired)));
    }

    #[test]
    fn an_empty_page_is_empty_not_an_error() {
        let reply = json!({ "contents": { "sectionListRenderer": { "contents": [] } } });
        let page = parse_listing(&provider(), &reply.to_string(), "library").unwrap();
        assert_eq!(page, Listing::default());
    }

    fn row(title: &str, video_id: &str) -> Value {
        json!({ "musicResponsiveListItemRenderer": {
            "flexColumns": [
                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": title }] } } },
                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Somebody" }] } } },
            ],
            "playlistItemData": { "videoId": video_id },
        }})
    }

    #[test]
    fn lists_are_found_however_they_are_wrapped() {
        // A part of the library has been seen wrapped in an extra section,
        // and a history page is several shelves with a day for a heading.
        let reply = json!({ "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [{
            "tabRenderer": { "content": { "sectionListRenderer": { "contents": [
                { "itemSectionRenderer": { "contents": [{ "musicShelfRenderer": {
                    "title": { "runs": [{ "text": "Today" }] },
                    "contents": [row("One", "aaaaaaaaaaa"), row("Two", "bbbbbbbbbbb")],
                    "continuations": [{ "nextContinuationData": { "continuation": "abc%3D" } }],
                }}]}},
                { "musicShelfRenderer": {
                    "title": { "runs": [{ "text": "Yesterday" }] },
                    "contents": [row("Three", "ccccccccccc"), row("", "ddddddddddd")],
                }},
            ]}}}
        }]}}});
        let page = parse_listing(&provider(), &reply.to_string(), "history").unwrap();
        let titles: Vec<_> = page.shelves.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["Today", "Yesterday"]);
        assert_eq!(kinds(&page.shelves[0]), "tt");
        // The row with no title was skipped and the rest kept.
        assert_eq!(kinds(&page.shelves[1]), "t");
        assert_eq!(page.more, Some(More::SamePage("abc=".into())));
    }

    #[test]
    fn bare_rows_are_one_untitled_list() {
        let reply = json!({ "onResponseReceivedActions": [{ "appendContinuationItemsAction": {
            "continuationItems": [
                row("One", "aaaaaaaaaaa"),
                { "continuationItemRenderer": { "continuationEndpoint": {
                    "continuationCommand": { "token": "next" } } } },
            ],
        }}]});
        let page = parse_listing(&provider(), &reply.to_string(), "library").unwrap();
        assert_eq!(page.shelves.len(), 1);
        assert_eq!(page.shelves[0].title, "");
        assert_eq!(page.more, Some(More::Token("next".into())));
    }

    #[test]
    fn a_followed_artist_in_the_library_opens_the_artists_page() {
        let reply = json!({ "musicShelfRenderer": { "contents": [{
            "musicResponsiveListItemRenderer": {
                "flexColumns": [
                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Nadia Rowe" }] } } },
                ],
                "navigationEndpoint": { "browseEndpoint": {
                    "browseId": "MPLAUCabcdefghijklmnopqrstuv",
                    "browseEndpointContextSupportedConfigs": { "browseEndpointContextMusicConfig": {
                        "pageType": "MUSIC_PAGE_TYPE_LIBRARY_ARTIST" } },
                }},
            },
        }]}});
        let page = parse_listing(&provider(), &reply.to_string(), "library").unwrap();
        let Item::Artist(artist) = &page.shelves[0].items[0] else {
            panic!("an artist");
        };
        assert_eq!(artist.name, "Nadia Rowe");
        assert_eq!(artist.id.raw(), "UCabcdefghijklmnopqrstuv");
    }

    /// The saved podcasts could not be recorded: this is the shape the
    /// other parts of the library come in, with a show for a tile.
    #[test]
    fn a_saved_podcast_in_the_library_opens_the_shows_page() {
        let tile = |title: &str, id: &str, kind: &str| {
            json!({ "musicTwoRowItemRenderer": {
                "title": { "runs": [{ "text": title }] },
                "subtitle": { "runs": [{ "text": "Vale & Finch" }] },
                "navigationEndpoint": { "browseEndpoint": {
                    "browseId": id,
                    "browseEndpointContextSupportedConfigs": { "browseEndpointContextMusicConfig": {
                        "pageType": kind } },
                }},
            }})
        };
        let reply = json!({ "gridRenderer": { "items": [
            // The list of new episodes is a playlist.
            tile("New Episodes", "VLRDPN", "MUSIC_PAGE_TYPE_PLAYLIST"),
            tile("Signal and Noise", "MPSPPLabc", "MUSIC_PAGE_TYPE_PODCAST_SHOW_DETAIL_PAGE"),
        ]}});
        let page = parse_listing(&provider(), &reply.to_string(), "library").unwrap();
        assert_eq!(kinds(&page.shelves[0]), "pc");
        let Item::Podcast(show) = &page.shelves[0].items[1] else {
            panic!("a podcast");
        };
        assert_eq!(show.id.raw(), "MPSPPLabc");
        assert_eq!(show.title, "Signal and Noise");
        assert_eq!(show.author.as_deref(), Some("Vale & Finch"));
    }

    /// A link to a page of the given kind, as a run of text carries it.
    fn link(text: &str, id: &str, kind: &str) -> Value {
        json!({ "text": text, "navigationEndpoint": { "browseEndpoint": {
            "browseId": id,
            "browseEndpointContextSupportedConfigs": { "browseEndpointContextMusicConfig": {
                "pageType": kind } },
        }}})
    }

    /// No part of a playlist after the first that holds episodes could be
    /// recorded. This one is built by hand: a song, an episode in the row
    /// a song comes in, and an episode in the row a show's page has.
    #[test]
    fn the_next_part_of_a_playlist_reads_songs_and_episodes_as_the_first_part_does() {
        let column = |runs: Value| json!({ "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": runs } } });
        let length = |clock: &str| {
            json!([{ "musicResponsiveListItemFixedColumnRenderer": {
            "text": { "runs": [{ "text": clock }] } } }])
        };
        let mut song = row("Low Tide", "aaaaaaaaaaa");
        song[ROW]["fixedColumns"] = length("3:07");
        let episode = json!({ ROW: {
            "flexColumns": [
                column(json!([link(
                    "Why a Watched Pot Does Boil",
                    "MPEDbbbbbbbbbbb",
                    "MUSIC_PAGE_TYPE_NON_MUSIC_AUDIO_TRACK_PAGE",
                )])),
                column(json!([
                    { "text": "Mar 9, 2025" },
                    { "text": " \u{2022} " },
                    link(
                        "Kettle Physics",
                        "MPSPPLmadeupShow1",
                        "MUSIC_PAGE_TYPE_PODCAST_SHOW_DETAIL_PAGE",
                    ),
                ])),
            ],
            "fixedColumns": length("1:02:03"),
            "playlistItemData": { "videoId": "bbbbbbbbbbb" },
        }});
        let in_a_shows_row = json!({ EPISODE_ROW: {
            "title": { "runs": [{ "text": "The Loudest Quiet Room" }] },
            "onTap": { "watchEndpoint": { "videoId": "ccccccccccc" } },
            "subtitle": { "runs": [{ "text": "Dec 9" }] },
            "playbackProgress": { "musicPlaybackProgressRenderer": {
                "durationText": { "runs": [{ "text": " \u{2022} " }, { "text": "29 min" }] } } },
            // A row's menu can hold a token of its own.
            "menu": { "continuationEndpoint": { "continuationCommand": { "token": "not this" } } },
        }});
        let reply = json!({ "onResponseReceivedActions": [{ "appendContinuationItemsAction": {
            "continuationItems": [
                song,
                episode,
                in_a_shows_row,
                { "continuationItemRenderer": { "continuationEndpoint": {
                    "continuationCommand": { "token": "next" } } } },
            ],
        }}]});
        let (tracks, more) = parse_more_tracks(&provider(), &reply.to_string()).unwrap();
        let titles: Vec<_> = tracks.iter().map(|track| track.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Low Tide",
                "Why a Watched Pot Does Boil",
                "The Loudest Quiet Room"
            ]
        );
        let seconds: Vec<_> = tracks
            .iter()
            .map(|track| track.duration.map(|length| length.as_secs()))
            .collect();
        assert_eq!(seconds, [Some(187), Some(3723), Some(29 * 60)]);

        assert_eq!(tracks[0].artist_line(), "Somebody");
        // The date is not who made it: the show is, and it is the album.
        assert_eq!(tracks[1].id.raw(), "bbbbbbbbbbb");
        assert_eq!(tracks[1].artist_line(), "Kettle Physics");
        assert_eq!(
            tracks[1]
                .album
                .as_ref()
                .map(|album| (album.title.as_str(), &album.id)),
            Some(("Kettle Physics", &None))
        );
        assert_eq!(tracks[2].id.raw(), "ccccccccccc");
        // The list's own token, not the one in a row's menu.
        assert_eq!(more, Some(More::Token("next".into())));

        // The same rows on a first page read the same.
        let rows = reply
            .pointer("/onResponseReceivedActions/0/appendContinuationItemsAction/continuationItems")
            .cloned()
            .unwrap();
        let first = json!({ "contents": { "twoColumnBrowseResultsRenderer": {
            "secondaryContents": { "sectionListRenderer": { "contents": [
                { "musicPlaylistShelfRenderer": { "contents": rows } },
            ]}},
            "tabs": [{ "tabRenderer": { "content": { "sectionListRenderer": { "contents": [
                { "musicResponsiveHeaderRenderer": { "title": { "runs": [{ "text": "Mixed" }] } } },
            ]}}}}],
        }}});
        let id = azmusic_model::PlaylistId::new(provider(), "PLmixed").unwrap();
        let (_, on_first_page, first_more) =
            crate::browse::parse_playlist(&provider(), &id, &first.to_string()).unwrap();
        assert_eq!(on_first_page, tracks);
        assert_eq!(first_more, more);
    }

    #[test]
    fn a_part_made_of_a_shows_rows_alone_is_read_and_goes_on() {
        let episode = |title: &str, id: &str| {
            json!({ EPISODE_ROW: {
                "title": { "runs": [{ "text": title }] },
                "onTap": { "watchEndpoint": { "videoId": id } },
            }})
        };
        let reply = json!({ "continuationContents": { "musicPlaylistShelfContinuation": {
            "contents": [
                episode("One", "aaaaaaaaaaa"),
                episode("No id", "not an id"),
                episode("Two", "bbbbbbbbbbb"),
            ],
            "continuations": [{ "nextContinuationData": { "continuation": "abc%3D" } }],
        }}});
        let (tracks, more) = parse_more_tracks(&provider(), &reply.to_string()).unwrap();
        let titles: Vec<_> = tracks.iter().map(|track| track.title.as_str()).collect();
        // The row that cannot be read is skipped and the rest kept.
        assert_eq!(titles, ["One", "Two"]);
        assert_eq!(more, Some(More::SamePage("abc=".into())));

        // Rows of that kind that nobody can read are a changed layout.
        let changed = json!({ "continuationContents": { "musicPlaylistShelfContinuation": {
            "contents": [{ EPISODE_ROW: { "somethingNew": {} } }] } } });
        assert!(matches!(
            parse_more_tracks(&provider(), &changed.to_string()),
            Err(ProviderError::Incompatible(_))
        ));
    }

    #[test]
    fn reads_who_is_signed_in() {
        let signed_in = json!({ "actions": [{ "openPopupAction": { "popup": {
            "multiPageMenuRenderer": { "header": { "activeAccountHeaderRenderer": {
                "accountName": { "runs": [{ "text": "Nadia" }] },
                "accountPhoto": { "thumbnails": [{ "url": "https://img.example/me" }] },
            }}}
        }}}]});
        let account = parse_account(&signed_in.to_string()).unwrap().unwrap();
        assert_eq!(account.name, "Nadia");
        assert_eq!(
            account.avatar_url.as_deref(),
            Some("https://img.example/me")
        );

        // A picture that is not fetched over https is not passed on; the
        // account is still an account.
        for address in [
            "http://img.example/me",
            "file:///home/me/face.png",
            "qrc:/me",
        ] {
            let mut reply = signed_in.clone();
            reply["actions"][0]["openPopupAction"]["popup"]["multiPageMenuRenderer"]["header"]["activeAccountHeaderRenderer"]
                ["accountPhoto"]["thumbnails"][0]["url"] = json!(address);
            let account = parse_account(&reply.to_string()).unwrap().unwrap();
            assert_eq!(account.name, "Nadia");
            assert_eq!(account.avatar_url, None, "{address}");
        }

        // Signed in, but the menu has changed shape.
        let marked = json!({ "responseContext": { "serviceTrackingParams": [{
            "params": [{ "key": "logged_in", "value": "1" }] }] } });
        let account = parse_account(&marked.to_string()).unwrap().unwrap();
        assert_eq!(account.name, "your account");

        let signed_out = json!({ "responseContext": { "serviceTrackingParams": [{
            "params": [{ "key": "logged_in", "value": "0" }] }] },
            "actions": [{ "openPopupAction": { "popup": { "multiPageMenuRenderer": {} } } }] });
        assert_eq!(parse_account(&signed_out.to_string()).unwrap(), None);
    }

    #[test]
    fn a_token_escaped_for_an_address_is_unescaped_once() {
        assert_eq!(unescaped("abc%3D%3d"), "abc==");
        assert_eq!(unescaped("abc"), "abc");
    }
}
