// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Podcasts: a show's page, and an episode wherever one is listed.
//!
//! A show is a page whose id starts `MPSP`. An episode plays by its video
//! id, as a song does, so it is read into a track with what a list of
//! episodes says besides: when it came out and what it is about. The
//! track's artist is whoever makes the show and its album is the show's
//! name, with no id, since a show opens no album page.
//!
//! A show's page lists its episodes as rows of a kind no other page has.
//! They are searched for wherever they sit, as `listing` does with the
//! rows it knows, so the same code reads the page and what continues it.

use std::time::Duration;

use azmusic_model::{
    AlbumRef, ArtistId, ArtistRef, Episode, Podcast, PodcastId, ProviderId, Track, TrackId,
};
use azmusic_provider::{ProviderError, Result};
use serde_json::Value;

use crate::browse::{all_unreadable, read, text_of};
use crate::catalog::{artwork, fixed_column, length_of, like_status, parse_clock, run_text};
use crate::is_video_id;
use crate::listing::{More, more_in};

/// What a link to a show says it leads to.
pub(crate) const SHOW_PAGE: &str = "MUSIC_PAGE_TYPE_PODCAST_SHOW_DETAIL_PAGE";

/// What a link to an episode's own page says it leads to. azmusic has no
/// such page: the episode is played instead.
const EPISODE_PAGE: &str = "MUSIC_PAGE_TYPE_NON_MUSIC_AUDIO_TRACK_PAGE";

/// What an episode's page id has in front of the video id.
const EPISODE_PREFIX: &str = "MPED";

/// What a show's page id starts with.
pub(crate) const SHOW_PREFIX: &str = "MPSP";

/// A row of a show's list of episodes.
pub(crate) const EPISODE_ROW: &str = "musicMultiRowListItemRenderer";

/// The header a show's page shares with albums and playlists.
const HEADER: &str = "musicResponsiveHeaderRenderer";

/// Where a link says what kind of page it leads to.
const PAGE_TYPE: &str = "/navigationEndpoint/browseEndpoint/browseEndpointContextSupportedConfigs\
                         /browseEndpointContextMusicConfig/pageType";

/// Where the picture of a row or a header is.
const THUMBNAILS: &str = "/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails";

fn runs_of(text: Option<&Value>) -> &[Value] {
    text.and_then(|text| text.get("runs"))
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn is_bullet(run: &Value) -> bool {
    run_text(run).is_some_and(|text| text.trim() == "\u{2022}")
}

/// The kind of page a run of text links to.
fn links_to(run: &Value) -> Option<&str> {
    run.pointer(PAGE_TYPE).and_then(Value::as_str)
}

/// Reads a length written in words, to the minute, which is all a list of
/// episodes gives: `44 min`, `1 hr`, `1 hr 3 min`. A clock is read too.
/// `None` for one over [`crate::catalog::LONGEST`], as for a clock.
pub(crate) fn parse_length(text: &str) -> Option<Duration> {
    if let Some(clock) = parse_clock(text) {
        return Some(clock);
    }
    let mut words = text.split_whitespace();
    let mut seconds: u64 = 0;
    let mut parts = 0;
    while let Some(number) = words.next() {
        let number: u64 = number.parse().ok()?;
        let each = match words.next()? {
            "hr" | "hrs" | "hour" | "hours" => 3600,
            "min" | "mins" | "minute" | "minutes" => 60,
            "sec" | "secs" | "second" | "seconds" => 1,
            _ => return None,
        };
        seconds = seconds.checked_add(number.checked_mul(each)?)?;
        parts += 1;
    }
    if parts == 0 {
        return None;
    }
    length_of(seconds)
}

/// The first video id anywhere under `value`.
fn video_id_in(value: &Value) -> Option<&str> {
    match value {
        Value::Object(map) => map.iter().find_map(|(name, inner)| {
            if name == "videoId" {
                inner.as_str()
            } else {
                video_id_in(inner)
            }
        }),
        Value::Array(list) => list.iter().find_map(video_id_in),
        _ => None,
    }
}

/// The video id an episode's title leads to, when the title links to the
/// episode's own page.
fn id_from_title(title: Option<&Value>) -> Option<&str> {
    runs_of(title).iter().find_map(|run| {
        (links_to(run) == Some(EPISODE_PAGE))
            .then(|| {
                run.pointer("/navigationEndpoint/browseEndpoint/browseId")?
                    .as_str()
            })
            .flatten()?
            .strip_prefix(EPISODE_PREFIX)
    })
}

/// A plain text or none, when it is empty.
fn said(text: String) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// The track an episode is, before the page it is on has said whose show
/// it belongs to. `row` is the row it was read from, whose menu carries
/// the signed-in user's rating as a song's does.
fn episode_track(
    provider: &ProviderId,
    raw_id: &str,
    title: String,
    duration: Option<Duration>,
    row: &Value,
) -> Option<Track> {
    if title.trim().is_empty() || !is_video_id(raw_id) {
        return None;
    }
    Some(Track {
        id: TrackId::new(provider.clone(), raw_id).ok()?,
        title,
        artists: Vec::new(),
        album: None,
        duration,
        artwork: artwork(row.pointer(THUMBNAILS)),
        explicit: false,
        like: like_status(row),
    })
}

/// One row of a show's list of episodes. The show is filled in by whoever
/// knows it.
pub(crate) fn episode_from_row(provider: &ProviderId, row: &Value) -> Option<Episode> {
    let title = row.get("title");
    // What a press on the row plays; failing that the page its title
    // leads to, and then the play button over its picture.
    let raw_id = row
        .pointer("/onTap/watchEndpoint/videoId")
        .and_then(Value::as_str)
        .or_else(|| id_from_title(title))
        .or_else(|| video_id_in(row.get("overlay")?))?;
    // `12K views • 3d ago`: the date is the part that is not a figure.
    let published = runs_of(row.get("subtitle"))
        .split(is_bullet)
        .filter(|part| part.iter().all(|run| links_to(run).is_none()))
        .map(|part| part.iter().filter_map(run_text).collect::<String>())
        .map(|part| part.trim().to_owned())
        .find(|part| !part.is_empty() && !part.ends_with(" views") && !part.ends_with(" view"));
    let duration = row
        .pointer("/playbackProgress/musicPlaybackProgressRenderer/durationText")
        .map(|length| runs_of(Some(length)))
        .into_iter()
        .flatten()
        .filter_map(run_text)
        .find_map(parse_length);
    Some(Episode {
        track: episode_track(provider, raw_id, text_of(title), duration, row)?,
        published,
        description: said(text_of(row.get("description"))),
    })
}

/// A row of an ordinary list, such as a search's, when it is an episode:
/// its title links to an episode's page. `None` for any other row.
///
/// The line under the title is `Mar 9, 2025 • The Show`, which read as a
/// song's would make the date the artist. A search's row says no more; a
/// playlist's has the length in a column of its own, as a song's has, and
/// the listener's rating in its menu.
pub(crate) fn episode_from_list_row(provider: &ProviderId, row: &Value) -> Option<Episode> {
    let column = |index: usize| {
        row.get("flexColumns")?
            .get(index)?
            .pointer("/musicResponsiveListItemFlexColumnRenderer/text")
    };
    let title = column(0);
    let from_title = id_from_title(title)?;
    let raw_id = row
        .pointer("/playlistItemData/videoId")
        .and_then(Value::as_str)
        .unwrap_or(from_title);
    let line = runs_of(column(1));
    let show = line
        .iter()
        .find(|run| links_to(run) == Some(SHOW_PAGE))
        .and_then(run_text)
        .map(|name| name.trim().to_owned());
    let published = line
        .split(is_bullet)
        .filter(|part| part.iter().all(|run| links_to(run).is_none()))
        .map(|part| part.iter().filter_map(run_text).collect::<String>())
        .map(|part| part.trim().to_owned())
        .find(|part| !part.is_empty() && part != "Episode");
    // A clock, as a song's is; in words, should the service write an
    // episode's here as it does in a show's own list.
    let duration = fixed_column(row).and_then(parse_length);
    let mut track = episode_track(provider, raw_id, text_of(title), duration, row)?;
    if let Some(show) = show {
        // The row names the show and not who makes it, so the show stands
        // in both places.
        track.artists.push(ArtistRef {
            id: None,
            name: show.clone(),
        });
        track.album = Some(AlbumRef {
            id: None,
            title: show,
        });
    }
    Some(Episode {
        track,
        published,
        description: None,
    })
}

/// Every row of episodes under `value`, in order, with the lists that
/// hold them.
fn collect_episodes<'a>(
    provider: &ProviderId,
    value: &'a Value,
    episodes: &mut Vec<Episode>,
    skipped: &mut usize,
    lists: &mut Vec<&'a Value>,
) {
    match value {
        Value::Object(map) => {
            for inner in map.values() {
                let holds_rows = inner
                    .as_array()
                    .is_some_and(|list| list.iter().any(|entry| entry.get(EPISODE_ROW).is_some()));
                if holds_rows {
                    lists.push(value);
                }
                collect_episodes(provider, inner, episodes, skipped, lists);
            }
        }
        Value::Array(list) => {
            for inner in list {
                match inner.get(EPISODE_ROW) {
                    Some(row) => match episode_from_row(provider, row) {
                        Some(episode) => episodes.push(episode),
                        None => *skipped += 1,
                    },
                    None => collect_episodes(provider, inner, episodes, skipped, lists),
                }
            }
        }
        _ => {}
    }
}

/// How to ask for the episodes after these: the token of the list that
/// holds them, in whichever of the service's two styles it comes. The
/// rows themselves are not looked into.
fn more_episodes(lists: &[&Value]) -> Option<More> {
    lists.iter().find_map(|list| {
        let fields = list.as_object()?;
        fields.values().find_map(|field| match field {
            Value::Array(entries) => entries
                .iter()
                .filter(|entry| entry.get(EPISODE_ROW).is_none())
                .find_map(more_in),
            other => more_in(other),
        })
    })
}

/// Marks every episode as the show's: who makes it as the artist, the
/// show as the album.
fn belong_to(episodes: &mut [Episode], show: &Podcast, by: Option<&ArtistRef>) {
    for episode in episodes {
        let track = &mut episode.track;
        if track.artists.is_empty() {
            track.artists.push(by.cloned().unwrap_or_else(|| ArtistRef {
                id: None,
                name: show.title.clone(),
            }));
        }
        track.album = Some(AlbumRef {
            id: None,
            title: show.title.clone(),
        });
        if track.artwork.0.is_empty() {
            track.artwork = show.artwork.clone();
        }
    }
}

/// The first header anywhere under `value`.
fn header_in(value: &Value) -> Option<&Value> {
    match value {
        Value::Object(map) => map.iter().find_map(|(name, inner)| {
            if name == HEADER {
                Some(inner)
            } else if name == EPISODE_ROW {
                None
            } else {
                header_in(inner)
            }
        }),
        Value::Array(list) => list.iter().find_map(header_in),
        _ => None,
    }
}

/// A show's page as it was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShowPage {
    pub(crate) show: Podcast,
    /// Who makes the show, to mark the episodes of a later part with.
    pub(crate) by: Option<ArtistRef>,
    /// The episodes on the first part of the page.
    pub(crate) episodes: Vec<Episode>,
    /// How to ask for the next part.
    pub(crate) more: Option<More>,
}

/// Reads a show's page: the show, the episodes on its first part, and how
/// to ask for the next.
///
/// Fails when the reply has no header with a title: it is then not a
/// show's page. A show with no episodes is still a show.
pub(crate) fn parse_podcast(
    provider: &ProviderId,
    id: &PodcastId,
    reply: &str,
) -> Result<ShowPage> {
    let reply = read(reply, "podcast")?;
    let header = header_in(&reply)
        .ok_or_else(|| ProviderError::Incompatible("the podcast reply had no header".into()))?;
    let title = text_of(header.get("title"));
    if title.trim().is_empty() {
        return Err(ProviderError::Incompatible(
            "the podcast had no title".into(),
        ));
    }
    // Who makes it stands over the title, and links to their channel.
    let by_runs = runs_of(header.get("straplineTextOne"));
    let author = said(by_runs.iter().filter_map(run_text).collect());
    let by = author.as_ref().map(|name| ArtistRef {
        id: by_runs
            .iter()
            .find(|run| {
                matches!(
                    links_to(run),
                    Some("MUSIC_PAGE_TYPE_USER_CHANNEL" | "MUSIC_PAGE_TYPE_ARTIST")
                )
            })
            .and_then(|run| {
                run.pointer("/navigationEndpoint/browseEndpoint/browseId")?
                    .as_str()
            })
            .and_then(|raw| ArtistId::new(provider.clone(), raw).ok()),
        name: name.clone(),
    });
    let show = Podcast {
        id: id.clone(),
        title,
        author,
        description: said(text_of(
            header.pointer("/description/musicDescriptionShelfRenderer/description"),
        )),
        artwork: artwork(header.pointer(THUMBNAILS)),
        // The service's own list of saved shows is not one azmusic
        // changes, so nothing here says which are on it.
        subscribed: false,
    };

    let mut episodes = Vec::new();
    let mut skipped = 0;
    let mut lists = Vec::new();
    collect_episodes(provider, &reply, &mut episodes, &mut skipped, &mut lists);
    all_unreadable(episodes.len(), skipped, "podcast's episodes")?;
    belong_to(&mut episodes, &show, by.as_ref());
    Ok(ShowPage {
        show,
        by,
        episodes,
        more: more_episodes(&lists),
    })
}

/// Reads the reply that continues a show's page: its next episodes, and
/// how to ask for the ones after.
pub(crate) fn parse_more_episodes(
    provider: &ProviderId,
    page: &ShowPage,
    reply: &str,
) -> Result<(Vec<Episode>, Option<More>)> {
    let reply = read(reply, "podcast")?;
    let mut episodes = Vec::new();
    let mut skipped = 0;
    let mut lists = Vec::new();
    collect_episodes(provider, &reply, &mut episodes, &mut skipped, &mut lists);
    all_unreadable(episodes.len(), skipped, "podcast's episodes")?;
    belong_to(&mut episodes, &page.show, page.by.as_ref());
    Ok((episodes, more_episodes(&lists)))
}

#[cfg(test)]
mod tests {
    use azmusic_model::LikeStatus;
    use serde_json::json;

    use super::*;
    use crate::catalog::LONGEST;

    fn provider() -> ProviderId {
        ProviderId::new(crate::PROVIDER_ID).unwrap()
    }

    fn show_id() -> PodcastId {
        PodcastId::new(provider(), "MPSPPLmadeupShow1").unwrap()
    }

    /// A show's page, signed out, trimmed to its header and three
    /// episodes. The shape is the one the service sent; the show, its
    /// maker, the episodes, every id, picture address, figure, date and
    /// token were replaced with made-up ones, so nothing in it is
    /// anybody's.
    const RECORDED: &str = include_str!("fixtures/podcast.json");

    #[test]
    fn reads_a_recorded_show() {
        let page = parse_podcast(&provider(), &show_id(), RECORDED).unwrap();
        assert_eq!(page.show.id, show_id());
        assert_eq!(page.show.title, "Signal and Noise");
        assert_eq!(page.show.author.as_deref(), Some("Vale & Finch"));
        assert!(
            page.show
                .description
                .as_deref()
                .is_some_and(|text| text.starts_with("A made-up line") && text.contains("\n\n"))
        );
        assert!(!page.show.artwork.0.is_empty());
        // The older style of token, which goes back with the page's id.
        assert_eq!(
            page.more,
            Some(More::SamePage("MadeUpNextEpisodesToken".into()))
        );

        let titles: Vec<_> = page
            .episodes
            .iter()
            .map(|episode| episode.track.title.as_str())
            .collect();
        assert_eq!(titles.len(), 3);
        assert_eq!(titles[0], "Why Old Tape Sounds Warm");

        let first = &page.episodes[0];
        assert_eq!(first.track.id.to_string(), "ytmusic:madeupEp001");
        assert_eq!(first.published.as_deref(), Some("3d ago"));
        assert!(first.description.is_some());
        assert!(!first.track.artwork.0.is_empty());
        // Lengths come to the minute.
        let lengths: Vec<_> = page
            .episodes
            .iter()
            .map(|episode| episode.track.duration.map(|length| length.as_secs() / 60))
            .collect();
        assert_eq!(lengths, [Some(38), Some(60), Some(67)]);

        // Whoever makes the show is the artist, with their channel, and
        // the show is the album, which opens nothing.
        for episode in &page.episodes {
            assert_eq!(episode.track.artist_line(), "Vale & Finch");
            assert_eq!(
                episode.track.artists[0].id.as_ref().map(|id| id.raw()),
                Some("UCmadeupValeAndFinch0001")
            );
            let album = episode.track.album.as_ref().unwrap();
            assert_eq!(
                (album.title.as_str(), &album.id),
                ("Signal and Noise", &None)
            );
        }
    }

    /// An episode as a playlist lists it among its songs: the row a song
    /// comes in, with its title leading to the episode's page. Built by
    /// hand, since no playlist holding one could be recorded.
    fn list_row(title: &str, video_id: &str) -> Value {
        let page = |kind: &str, id: &str| {
            json!({ "browseEndpoint": {
                "browseId": id,
                "browseEndpointContextSupportedConfigs": { "browseEndpointContextMusicConfig": {
                    "pageType": kind } },
            }})
        };
        let column = |runs: Value| json!({ "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": runs } } });
        json!({
            "flexColumns": [
                column(json!([{
                    "text": title,
                    "navigationEndpoint": page(EPISODE_PAGE, &format!("{EPISODE_PREFIX}{video_id}")),
                }])),
                column(json!([
                    { "text": "Mar 9, 2025" },
                    { "text": " \u{2022} " },
                    { "text": "Kettle Physics", "navigationEndpoint": page(SHOW_PAGE, "MPSPPLmadeupShow1") },
                ])),
            ],
            "playlistItemData": { "videoId": video_id },
        })
    }

    fn with_length(mut row: Value, length: &str) -> Value {
        row["fixedColumns"] = json!([{ "musicResponsiveListItemFixedColumnRenderer": {
            "text": { "runs": [{ "text": length }] } } }]);
        row
    }

    fn with_rating(mut row: Value, status: &str) -> Value {
        row["menu"] = json!({ "menuRenderer": { "topLevelButtons": [
            { "likeButtonRenderer": { "likeStatus": status } },
        ]}});
        row
    }

    #[test]
    fn an_episode_in_a_list_keeps_the_length_its_row_gives() {
        let length = |row: &Value| {
            episode_from_list_row(&provider(), row)
                .unwrap()
                .track
                .duration
        };
        // A search's row has no such column.
        let bare = list_row("Why a Watched Pot Does Boil", "aaaaaaaaaaa");
        assert_eq!(length(&bare), None);
        // A playlist's has, as a song's row has: a clock.
        assert_eq!(
            length(&with_length(bare.clone(), "1:02:03")),
            Some(Duration::from_secs(3723))
        );
        assert_eq!(
            length(&with_length(bare.clone(), "58:20")),
            Some(Duration::from_secs(3500))
        );
        // In words, as a show's own list writes it.
        assert_eq!(
            length(&with_length(bare.clone(), "1 hr 7 min")),
            Some(Duration::from_secs(67 * 60))
        );
        // What is no length leaves the episode without one, and is no
        // reason to lose the episode.
        for odd in ["", "soon", "18446744073709551615 sec", "99999:00:00"] {
            let row = with_length(bare.clone(), odd);
            let episode = episode_from_list_row(&provider(), &row).unwrap();
            assert_eq!(episode.track.duration, None, "{odd:?}");
            assert_eq!(episode.track.artist_line(), "Kettle Physics");
            assert_eq!(episode.published.as_deref(), Some("Mar 9, 2025"));
        }
    }

    #[test]
    fn an_episode_keeps_the_rating_its_row_carries() {
        let rating = |row: &Value| episode_from_list_row(&provider(), row).unwrap().track.like;
        let bare = list_row("Why a Watched Pot Does Boil", "aaaaaaaaaaa");
        assert_eq!(rating(&bare), LikeStatus::Indifferent);
        assert_eq!(
            rating(&with_rating(bare.clone(), "LIKE")),
            LikeStatus::Liked
        );
        assert_eq!(
            rating(&with_rating(bare.clone(), "DISLIKE")),
            LikeStatus::Disliked
        );
        assert_eq!(
            rating(&with_rating(bare, "INDIFFERENT")),
            LikeStatus::Indifferent
        );

        // A row of a show's own list carries it in the same place.
        let mut liked = episode_row("Fourth", "bbbbbbbbbbb", "29 min")[EPISODE_ROW].clone();
        assert_eq!(
            episode_from_row(&provider(), &liked).unwrap().track.like,
            LikeStatus::Indifferent
        );
        liked["menu"] = with_rating(json!({}), "LIKE")["menu"].clone();
        assert_eq!(
            episode_from_row(&provider(), &liked).unwrap().track.like,
            LikeStatus::Liked
        );
    }

    fn episode_row(title: &str, video_id: &str, length: &str) -> Value {
        json!({ EPISODE_ROW: {
            "title": { "runs": [{ "text": title }] },
            "onTap": { "watchEndpoint": { "videoId": video_id } },
            "subtitle": { "runs": [{ "text": "Nov 4" }] },
            "playbackProgress": { "musicPlaybackProgressRenderer": {
                "durationText": { "runs": [{ "text": " \u{2022} " }, { "text": length }] } } },
            // A row's menu can hold tokens of its own.
            "menu": { "continuationEndpoint": { "continuationCommand": { "token": "not this" } } },
        }})
    }

    /// No reply that continues a show's page could be recorded, since a
    /// token only works in the session that got it. These are the two
    /// shapes the service continues other lists in.
    #[test]
    fn reads_what_continues_a_show_in_either_style() {
        let page = parse_podcast(&provider(), &show_id(), RECORDED).unwrap();

        let older = json!({ "continuationContents": { "musicShelfContinuation": {
            "contents": [
                episode_row("Fourth", "aaaaaaaaaaa", "29 min"),
                episode_row("Bad id", "not an id", "5 min"),
                episode_row("Fifth", "bbbbbbbbbbb", "2 hr 5 min"),
            ],
            "continuations": [{ "nextContinuationData": { "continuation": "older%3D" } }],
        }}});
        let (episodes, more) = parse_more_episodes(&provider(), &page, &older.to_string()).unwrap();
        let titles: Vec<_> = episodes.iter().map(|e| e.track.title.as_str()).collect();
        assert_eq!(titles, ["Fourth", "Fifth"]);
        assert_eq!(more, Some(More::SamePage("older=".into())));
        assert_eq!(episodes[1].track.duration, Some(Duration::from_secs(7500)));
        assert_eq!(episodes[0].published.as_deref(), Some("Nov 4"));
        // They are the same show's.
        assert_eq!(episodes[0].track.artist_line(), "Vale & Finch");
        assert_eq!(
            episodes[0].track.album.as_ref().map(|a| a.title.as_str()),
            Some("Signal and Noise")
        );

        let newer = json!({ "onResponseReceivedActions": [{ "appendContinuationItemsAction": {
            "continuationItems": [
                episode_row("Sixth", "ccccccccccc", "1 hr"),
                { "continuationItemRenderer": { "continuationEndpoint": {
                    "continuationCommand": { "token": "newer" } } } },
            ],
        }}]});
        let (episodes, more) = parse_more_episodes(&provider(), &page, &newer.to_string()).unwrap();
        assert_eq!(episodes.len(), 1);
        assert_eq!(more, Some(More::Token("newer".into())));

        // The last part has no token, and rows nobody can read are a
        // changed layout.
        let last = json!({ "continuationContents": { "musicShelfContinuation": {
            "contents": [episode_row("Last", "ddddddddddd", "3 min")] } } });
        let (_, more) = parse_more_episodes(&provider(), &page, &last.to_string()).unwrap();
        assert_eq!(more, None);
        let changed = json!({ "contents": [{ EPISODE_ROW: { "somethingNew": {} } }] });
        assert!(matches!(
            parse_more_episodes(&provider(), &page, &changed.to_string()),
            Err(ProviderError::Incompatible(_))
        ));
    }

    #[test]
    fn a_reply_that_is_not_a_show_is_refused_and_a_show_with_no_episodes_is_not() {
        for reply in ["not json", "{}", include_str!("fixtures/artist.json")] {
            assert!(
                matches!(
                    parse_podcast(&provider(), &show_id(), reply),
                    Err(ProviderError::Incompatible(_))
                ),
                "{}",
                &reply[..reply.len().min(20)]
            );
        }
        let empty =
            json!({ "contents": { HEADER: { "title": { "runs": [{ "text": "New show" }] } } } });
        let page = parse_podcast(&provider(), &show_id(), &empty.to_string()).unwrap();
        assert_eq!(page.show.title, "New show");
        assert_eq!(page.show.author, None);
        assert!(page.episodes.is_empty());
        assert_eq!(page.more, None);
    }

    #[test]
    fn reads_lengths_written_in_words() {
        let minutes = |text| parse_length(text).map(|length| length.as_secs() / 60);
        assert_eq!(minutes("44 min"), Some(44));
        assert_eq!(minutes("1 hr"), Some(60));
        assert_eq!(minutes("1 hr 3 min"), Some(63));
        assert_eq!(minutes(" 2 hours 5 minutes "), Some(125));
        assert_eq!(parse_length("45 sec"), Some(Duration::from_secs(45)));
        assert_eq!(parse_length("1:02:03"), Some(Duration::from_secs(3723)));
        for bad in [
            "",
            " \u{2022} ",
            "Played",
            "min",
            "44",
            "44 parsecs",
            "x min",
        ] {
            assert_eq!(parse_length(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_length_over_a_thousand_hours_is_not_one() {
        assert_eq!(parse_length("1000 hr"), Some(LONGEST));
        assert_eq!(
            parse_length("999 hr 59 min 59 sec"),
            LONGEST.checked_sub(Duration::from_secs(1))
        );
        for bad in [
            "1000 hr 1 sec",
            "1001 hr",
            "60001 min",
            // The largest number there is, which fits until it is added to.
            "18446744073709551615 sec",
            "5124095576030431 hr 15 sec",
            // And sums that do not fit at all.
            "18446744073709551615 hr",
            "18446744073709551615 sec 1 sec",
            "5124095576030431 hr 16 sec",
            "99999:00:00",
        ] {
            assert_eq!(parse_length(bad), None, "{bad:?}");
        }
    }
}
