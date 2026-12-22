// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Catalogue calls to YouTube Music, through the `ytmapi-rs` crate.
//!
//! `ytmapi-rs` makes the requests: it knows the headers, the client version
//! and the visitor id the service expects. The replies are read here, by
//! [`parse_song_search`] and [`parse_watch_queue`], and in the `browse`
//! module, rather than by that crate's own parsers. Those
//! reject a whole reply when one result is unusual, and YouTube Music mixes
//! unusual results in often (a music video among songs has no album, for
//! one). Here a result that cannot be read is skipped and the rest are kept.
//!
//! The parsing functions are plain functions over JSON, each tested against
//! a trimmed recording of a real reply in `fixtures/`.

use std::time::Duration;

use async_trait::async_trait;
use azmusic_model::{
    Album, AlbumId, AlbumRef, Artist, ArtistId, ArtistRef, Artwork, LikeStatus, Page, Playlist,
    PlaylistId, ProviderId, SearchFilter, SearchResults, Thumbnail, Track, TrackId,
};
use azmusic_provider::{ProviderError, Result};
use serde_json::Value;
use tokio::sync::OnceCell;
use ytmapi_rs::auth::noauth::NoAuthToken;
use ytmapi_rs::common::{AlbumID, ArtistChannelID, PlaylistID, VideoID, YoutubeID};
use ytmapi_rs::error::ErrorKind;
use ytmapi_rs::query::search::{
    AlbumsFilter, ArtistsFilter, BasicSearch, FilteredSearch, PlaylistsFilter, SongsFilter,
};
use ytmapi_rs::query::{
    GetAlbumQuery, GetArtistQuery, GetPlaylistTracksQuery, GetWatchPlaylistQuery, SearchQuery,
};

use crate::{browse, is_video_id};

/// Where catalogue answers come from. The provider holds one of these so
/// its tests can supply answers without the network.
#[async_trait]
pub(crate) trait CatalogSource: Send + Sync + std::fmt::Debug {
    /// Searches for songs.
    async fn search_songs(&self, provider: &ProviderId, text: &str) -> Result<Vec<Track>>;

    /// The queue the service plays from a track: the track itself first,
    /// then tracks like it. `video_id` has been checked by the caller.
    async fn watch_queue(&self, provider: &ProviderId, video_id: &str) -> Result<Vec<Track>>;

    /// Searches for everything at once (`filter` is `None`), or for albums,
    /// artists or playlists. Songs alone go through `search_songs`.
    async fn search(
        &self,
        provider: &ProviderId,
        text: &str,
        filter: Option<SearchFilter>,
    ) -> Result<SearchResults>;

    /// An album and its tracks. The id has been checked by the caller, as
    /// have the ids given to `artist` and `playlist`.
    async fn album(&self, id: &AlbumId) -> Result<(Album, Vec<Track>)>;

    /// An artist and the shelves on their page.
    async fn artist(&self, id: &ArtistId) -> Result<(Artist, Page)>;

    /// A playlist and the first page of its tracks.
    async fn playlist(&self, id: &PlaylistId) -> Result<(Playlist, Vec<Track>)>;
}

/// The signed-out connection to YouTube Music.
///
/// The connection needs one request to set itself up, so it is made on first
/// use and then kept. A failed attempt is not kept, so the next call tries
/// again.
#[derive(Default)]
pub(crate) struct Catalog {
    client: OnceCell<ytmapi_rs::YtMusic<NoAuthToken>>,
}

impl std::fmt::Debug for Catalog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Catalog")
            .field("connected", &self.client.initialized())
            .finish()
    }
}

impl Catalog {
    async fn client(&self) -> Result<&ytmapi_rs::YtMusic<NoAuthToken>> {
        self.client
            .get_or_try_init(|| async {
                ytmapi_rs::YtMusic::new_unauthenticated()
                    .await
                    .map_err(provider_error)
            })
            .await
    }
}

#[async_trait]
impl CatalogSource for Catalog {
    async fn search_songs(&self, provider: &ProviderId, text: &str) -> Result<Vec<Track>> {
        let query: SearchQuery<'_, FilteredSearch<SongsFilter>> = text.into();
        let reply = self
            .client()
            .await?
            .raw_json_query(query)
            .await
            .map_err(provider_error)?;
        parse_song_search(provider, &reply)
    }

    async fn watch_queue(&self, provider: &ProviderId, video_id: &str) -> Result<Vec<Track>> {
        let query = GetWatchPlaylistQuery::new_from_video_id(VideoID::from_raw(video_id));
        let reply = self
            .client()
            .await?
            .raw_json_query(query)
            .await
            .map_err(provider_error)?;
        parse_watch_queue(provider, &reply)
    }

    async fn search(
        &self,
        provider: &ProviderId,
        text: &str,
        filter: Option<SearchFilter>,
    ) -> Result<SearchResults> {
        let client = self.client().await?;
        let reply = match filter {
            None | Some(SearchFilter::Tracks) => {
                let query: SearchQuery<'_, BasicSearch> = text.into();
                client.raw_json_query(query).await
            }
            Some(SearchFilter::Albums) => {
                let query: SearchQuery<'_, FilteredSearch<AlbumsFilter>> = text.into();
                client.raw_json_query(query).await
            }
            Some(SearchFilter::Artists) => {
                let query: SearchQuery<'_, FilteredSearch<ArtistsFilter>> = text.into();
                client.raw_json_query(query).await
            }
            Some(SearchFilter::Playlists) => {
                let query: SearchQuery<'_, FilteredSearch<PlaylistsFilter>> = text.into();
                client.raw_json_query(query).await
            }
        }
        .map_err(provider_error)?;
        browse::parse_search(provider, &reply)
    }

    async fn album(&self, id: &AlbumId) -> Result<(Album, Vec<Track>)> {
        let query = GetAlbumQuery::new(AlbumID::from_raw(id.raw()));
        let reply = self
            .client()
            .await?
            .raw_json_query(query)
            .await
            .map_err(provider_error)?;
        browse::parse_album(id.provider(), id, &reply)
    }

    async fn artist(&self, id: &ArtistId) -> Result<(Artist, Page)> {
        let query = GetArtistQuery::new(ArtistChannelID::from_raw(id.raw()));
        let reply = self
            .client()
            .await?
            .raw_json_query(query)
            .await
            .map_err(provider_error)?;
        browse::parse_artist(id.provider(), id, &reply)
    }

    async fn playlist(&self, id: &PlaylistId) -> Result<(Playlist, Vec<Track>)> {
        // A playlist's page is asked for by the list's id with a prefix.
        let page = format!("VL{}", id.raw());
        let query = GetPlaylistTracksQuery::new(PlaylistID::from_raw(page));
        let reply = self
            .client()
            .await?
            .raw_json_query(query)
            .await
            .map_err(provider_error)?;
        browse::parse_playlist(id.provider(), id, &reply)
    }
}

/// Reads the reply to a song search.
///
/// Fails only if the reply as a whole is not what a search reply looks
/// like. Single results that cannot be read are skipped.
pub(crate) fn parse_song_search(provider: &ProviderId, reply: &str) -> Result<Vec<Track>> {
    let reply: Value = serde_json::from_str(reply)
        .map_err(|_| ProviderError::Incompatible("the search reply was not JSON".into()))?;
    if let Some(error) = reply.get("error") {
        return Err(reply_error(error));
    }
    let sections = reply
        .pointer(
            "/contents/tabbedSearchResultsRenderer/tabs/0/tabRenderer/content\
             /sectionListRenderer/contents",
        )
        .and_then(Value::as_array)
        .ok_or_else(|| {
            ProviderError::Incompatible("the search reply had no list of results".into())
        })?;

    let mut tracks = Vec::new();
    let mut skipped = 0_usize;
    // A search with no matches has a message here instead of a shelf.
    let items = sections
        .iter()
        .filter_map(|section| section.pointer("/musicShelfRenderer/contents"))
        .filter_map(Value::as_array)
        .flatten();
    for item in items {
        match item
            .get("musicResponsiveListItemRenderer")
            .and_then(|item| track_from_item(provider, item))
        {
            Some(track) => tracks.push(track),
            None => skipped += 1,
        }
    }
    if skipped > 0 {
        tracing::debug!(skipped, kept = tracks.len(), "skipped unreadable results");
    }
    // Every result being unreadable means the layout changed.
    if tracks.is_empty() && skipped > 0 {
        return Err(ProviderError::Incompatible(
            "none of the search results could be read".into(),
        ));
    }
    Ok(tracks)
}

/// An error the service put in its reply instead of results.
pub(crate) fn reply_error(error: &Value) -> ProviderError {
    let message = error
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("the service reported an error");
    match error.get("code").and_then(Value::as_u64) {
        Some(429) => ProviderError::RateLimited,
        Some(401) => ProviderError::AuthRequired,
        _ => ProviderError::Other(first_line(message)),
    }
}

/// One row of a results shelf as a track. `None` if it has no title or no
/// id azmusic would be willing to hand to the stream resolver.
pub(crate) fn track_from_item(provider: &ProviderId, item: &Value) -> Option<Track> {
    let columns = item.get("flexColumns")?.as_array()?;
    let runs = |column: &Value| -> Vec<Value> {
        column
            .pointer("/musicResponsiveListItemFlexColumnRenderer/text/runs")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let title_runs = runs(columns.first()?);
    let title: String = title_runs.iter().filter_map(run_text).collect();
    if title.trim().is_empty() {
        return None;
    }

    let raw_id = item
        .pointer("/playlistItemData/videoId")
        .or_else(|| {
            title_runs
                .first()?
                .pointer("/navigationEndpoint/watchEndpoint/videoId")
        })
        .and_then(Value::as_str)?;
    if !is_video_id(raw_id) {
        return None;
    }
    let id = TrackId::new(provider.clone(), raw_id).ok()?;

    let byline = columns.get(1).map(runs).unwrap_or_default();
    let (artists, album, duration) = read_byline(provider, &byline);
    // A playlist's page gives the album a column of its own. Elsewhere
    // that column holds a play count, which links to no album.
    let album = album.or_else(|| read_byline(provider, &runs(columns.get(2)?)).1);
    // On an album's or a playlist's page the length has a column of its
    // own instead of a place in the line under the title.
    let duration = duration.or_else(|| {
        item.pointer("/fixedColumns/0/musicResponsiveListItemFixedColumnRenderer/text/runs/0/text")
            .and_then(Value::as_str)
            .and_then(parse_clock)
    });

    Some(Track {
        id,
        title,
        artists,
        album,
        duration,
        artwork: artwork(item.pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails")),
        explicit: is_explicit(item),
        like: LikeStatus::Indifferent,
    })
}

/// Reads the reply to a request for the queue that follows a track.
///
/// The rows come back in playing order, the track that was asked about
/// first. Fails only if the reply as a whole is not a queue; single rows
/// that cannot be read are skipped.
pub(crate) fn parse_watch_queue(provider: &ProviderId, reply: &str) -> Result<Vec<Track>> {
    let reply: Value = serde_json::from_str(reply)
        .map_err(|_| ProviderError::Incompatible("the queue reply was not JSON".into()))?;
    if let Some(error) = reply.get("error") {
        return Err(reply_error(error));
    }
    let rows = reply
        .pointer(
            "/contents/singleColumnMusicWatchNextResultsRenderer/tabbedRenderer\
             /watchNextTabbedResultsRenderer/tabs/0/tabRenderer/content\
             /musicQueueRenderer/content/playlistPanelRenderer/contents",
        )
        .and_then(Value::as_array)
        .ok_or_else(|| {
            ProviderError::Incompatible("the queue reply had no list of tracks".into())
        })?;

    let mut tracks = Vec::new();
    let mut skipped = 0_usize;
    for row in rows {
        // A track with both a song and a video version is wrapped; the
        // version the service would play is the primary one.
        let item = row.get("playlistPanelVideoRenderer").or_else(|| {
            row.pointer(
                "/playlistPanelVideoWrapperRenderer/primaryRenderer/playlistPanelVideoRenderer",
            )
        });
        match item.and_then(|item| track_from_queue_row(provider, item)) {
            Some(track) => tracks.push(track),
            None => skipped += 1,
        }
    }
    if skipped > 0 {
        tracing::debug!(
            skipped,
            kept = tracks.len(),
            "skipped unreadable queue rows"
        );
    }
    if tracks.is_empty() && skipped > 0 {
        return Err(ProviderError::Incompatible(
            "none of the tracks in the queue could be read".into(),
        ));
    }
    Ok(tracks)
}

fn track_from_queue_row(provider: &ProviderId, item: &Value) -> Option<Track> {
    let runs = |key: &str| -> Vec<Value> {
        item.pointer(&format!("/{key}/runs"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let title: String = runs("title").iter().filter_map(run_text).collect();
    if title.trim().is_empty() {
        return None;
    }
    let raw_id = item.get("videoId").and_then(Value::as_str)?;
    if !is_video_id(raw_id) {
        return None;
    }
    let id = TrackId::new(provider.clone(), raw_id).ok()?;

    // `Artist • Album • 1991`: the year is neither artist nor album, so it
    // is ignored, and the length has a field of its own.
    let (artists, album, _) = read_byline(provider, &runs("longBylineText"));
    let length: String = runs("lengthText").iter().filter_map(run_text).collect();

    Some(Track {
        id,
        title,
        artists,
        album,
        duration: parse_clock(&length),
        artwork: artwork(item.pointer("/thumbnail/thumbnails")),
        explicit: is_explicit(item),
        like: LikeStatus::Indifferent,
    })
}

/// Whether a row carries the badge for explicit lyrics.
fn is_explicit(item: &Value) -> bool {
    item.get("badges")
        .and_then(Value::as_array)
        .is_some_and(|badges| {
            badges.iter().any(|badge| {
                badge
                    .pointer("/musicInlineBadgeRenderer/icon/iconType")
                    .and_then(Value::as_str)
                    == Some("MUSIC_EXPLICIT_BADGE")
            })
        })
}

/// The cover images in a list of thumbnails, when there is one.
pub(crate) fn artwork(thumbnails: Option<&Value>) -> Artwork {
    Artwork(
        thumbnails
            .and_then(Value::as_array)
            .map(|thumbnails| thumbnails.iter().filter_map(thumbnail).collect())
            .unwrap_or_default(),
    )
}

pub(crate) fn run_text(run: &Value) -> Option<&str> {
    run.get("text").and_then(Value::as_str)
}

fn thumbnail(value: &Value) -> Option<Thumbnail> {
    let size = |key| {
        value
            .get(key)
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
    };
    Some(Thumbnail {
        url: value.get("url")?.as_str()?.to_owned(),
        width: size("width"),
        height: size("height"),
    })
}

/// Reads the line under a title: `Artist & Artist • Album • 3:07`.
///
/// The line is a list of text runs. Artists and the album link to their
/// pages, which is how they are told apart; the parts are separated by a
/// run holding a bullet. Parts that are neither (a view count, say) are
/// ignored.
pub(crate) fn read_byline(
    provider: &ProviderId,
    runs: &[Value],
) -> (Vec<ArtistRef>, Option<AlbumRef>, Option<Duration>) {
    let mut artists = Vec::new();
    let mut album = None;
    let mut duration = None;

    for (index, part) in runs
        .split(|run| run_text(run).is_some_and(|text| text.trim() == "\u{2022}"))
        .enumerate()
    {
        let whole: String = part.iter().filter_map(run_text).collect();
        if let Some(length) = parse_clock(&whole) {
            duration = Some(length);
            continue;
        }
        for run in part {
            let Some(text) = run_text(run) else { continue };
            let page = run.pointer("/navigationEndpoint/browseEndpoint");
            let page_id = page
                .and_then(|page| page.get("browseId"))
                .and_then(Value::as_str);
            let page_type = page
                .and_then(|page| {
                    page.pointer(
                        "/browseEndpointContextSupportedConfigs\
                         /browseEndpointContextMusicConfig/pageType",
                    )
                })
                .and_then(Value::as_str);
            match page_type {
                Some("MUSIC_PAGE_TYPE_ALBUM") => {
                    album = Some(AlbumRef {
                        id: page_id.and_then(|raw| AlbumId::new(provider.clone(), raw).ok()),
                        title: text.to_owned(),
                    });
                }
                Some("MUSIC_PAGE_TYPE_ARTIST" | "MUSIC_PAGE_TYPE_USER_CHANNEL") => {
                    artists.push(ArtistRef {
                        id: page_id.and_then(|raw| ArtistId::new(provider.clone(), raw).ok()),
                        name: text.to_owned(),
                    });
                }
                // Text with no page: in the first part it is an artist who
                // has none, unless it only joins two names.
                None if index == 0 && !is_joiner(text) => artists.push(ArtistRef {
                    id: None,
                    name: text.trim().to_owned(),
                }),
                _ => {}
            }
        }
    }
    (artists, album, duration)
}

/// Whether `text` only joins two artist names: `" & "`, `", "`.
fn is_joiner(text: &str) -> bool {
    matches!(text.trim(), "" | "&" | ",")
}

/// Reads a length written as a clock: `3:07` or `1:02:03`.
pub(crate) fn parse_clock(text: &str) -> Option<Duration> {
    let mut seconds: u64 = 0;
    let mut parts = 0;
    for part in text.trim().split(':') {
        let value: u64 = part.parse().ok()?;
        // Minutes and seconds only go up to 59 once there is a part before
        // them.
        if parts > 0 && value > 59 {
            return None;
        }
        seconds = seconds.checked_mul(60)?.checked_add(value)?;
        parts += 1;
    }
    (2..=3)
        .contains(&parts)
        .then(|| Duration::from_secs(seconds))
}

/// Sorts a `ytmapi-rs` error into the kinds the interface reacts to.
pub(crate) fn provider_error(error: ytmapi_rs::Error) -> ProviderError {
    let message = error.to_string();
    // The full text can be long and technical. It goes to the log; the
    // interface gets something a person can act on.
    tracing::debug!(error = %message, "YouTube Music request failed");
    match error.into_kind() {
        ErrorKind::Web { .. } | ErrorKind::Io(_) => {
            ProviderError::Network("YouTube Music could not be reached".into())
        }
        ErrorKind::OAuthTokenExpired { .. } => ProviderError::AuthExpired,
        ErrorKind::OtherErrorCodeInResponse { code: 429, .. } => ProviderError::RateLimited,
        ErrorKind::OtherErrorCodeInResponse { code: 401, .. } => ProviderError::AuthRequired,
        // The response was not shaped the way the parser expects, which is
        // what a change on YouTube's side looks like.
        ErrorKind::JsonParsing(_)
        | ErrorKind::InvalidResponse { .. }
        | ErrorKind::UnableToParseYtCfg { .. }
        | ErrorKind::NoVisitorData
        | ErrorKind::ApiStatusFailed => ProviderError::Incompatible(first_line(&message)),
        _ => ProviderError::Other(first_line(&message)),
    }
}

/// `ytmapi-rs` errors can carry the whole response. Keep what fits on a
/// line of the interface.
fn first_line(message: &str) -> String {
    const LIMIT: usize = 200;
    let line = message.lines().next().unwrap_or_default();
    match line.char_indices().nth(LIMIT) {
        Some((end, _)) => format!("{}...", &line[..end]),
        None => line.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A trimmed recording of a real reply to a song search: an ordinary
    /// song, a song whose artist is named like the search, a music video
    /// (no album, a view count instead) and an explicit song.
    const RECORDED: &str = include_str!("fixtures/search_songs.json");

    fn provider() -> ProviderId {
        ProviderId::new(crate::PROVIDER_ID).unwrap()
    }

    /// A reply holding the given rows.
    fn reply_with(rows: serde_json::Value) -> String {
        json!({ "contents": { "tabbedSearchResultsRenderer": { "tabs": [ { "tabRenderer": {
            "content": { "sectionListRenderer": { "contents": [
                { "musicShelfRenderer": { "contents": rows } }
            ] } }
        } } ] } } })
        .to_string()
    }

    /// A row with a title, a video id and byline runs.
    fn row(title: &str, video_id: &str, byline: serde_json::Value) -> serde_json::Value {
        let column = |runs: serde_json::Value| json!({ "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": runs } } });
        json!({ "musicResponsiveListItemRenderer": {
            "flexColumns": [ column(json!([{ "text": title }])), column(byline) ],
            "playlistItemData": { "videoId": video_id }
        } })
    }

    #[test]
    fn reads_a_recorded_reply() {
        let tracks = parse_song_search(&provider(), RECORDED).unwrap();
        assert_eq!(tracks.len(), 4);

        let song = &tracks[0];
        assert_eq!(song.id.to_string(), "ytmusic:pzH_HcUfuiI");
        assert_eq!(song.title, "Paper Lanterns");
        assert_eq!(song.artist_line(), "Green Day");
        assert_eq!(
            song.artists[0].id.as_ref().unwrap().to_string(),
            "ytmusic:UC4JNeITH4P7G51C1hJoG6vQ"
        );
        let album = song.album.as_ref().unwrap();
        assert_eq!(album.title, "1,039 / Smoothed out Slappy Hours");
        assert_eq!(
            album.id.as_ref().unwrap().to_string(),
            "ytmusic:MPREb_bSAQXEE4uF4"
        );
        assert_eq!(song.duration, Some(Duration::from_secs(144)));
        assert!(!song.explicit);
        assert_eq!(song.artwork.0.len(), 2);
        assert_eq!(song.artwork.0[1].width, Some(120));
    }

    #[test]
    fn a_music_video_among_the_songs_is_kept_without_an_album() {
        // This is the row that made the whole search fail before replies
        // were read here.
        let tracks = parse_song_search(&provider(), RECORDED).unwrap();
        let video = &tracks[2];
        assert_eq!(video.title, "Magnetic");
        assert_eq!(video.artist_line(), "ILLIT");
        assert!(video.album.is_none(), "a view count is not an album");
        assert_eq!(video.duration, Some(Duration::from_secs(189)));
    }

    #[test]
    fn reads_the_explicit_badge() {
        let tracks = parse_song_search(&provider(), RECORDED).unwrap();
        assert!(tracks[3].explicit);
        assert!(!tracks[1].explicit);
    }

    #[test]
    fn reads_several_artists_and_artists_without_a_page() {
        let artist = |name: &str, id: &str| {
            json!({ "text": name, "navigationEndpoint": { "browseEndpoint": {
                "browseId": id,
                "browseEndpointContextSupportedConfigs": { "browseEndpointContextMusicConfig": {
                    "pageType": "MUSIC_PAGE_TYPE_ARTIST" } } } } })
        };
        let byline = json!([
            artist("Nadia Rowe", "UCaaaaaaaaaaaaaaaaaaaaaa"),
            { "text": ", " },
            { "text": "Someone Without A Page" },
            { "text": " & " },
            artist("Koji Arai", "UCbbbbbbbbbbbbbbbbbbbbbb"),
            { "text": " \u{2022} " },
            { "text": "1:02:03" }
        ]);
        let reply = reply_with(json!([row("Low Tide", "abcdefghijk", byline)]));
        let tracks = parse_song_search(&provider(), &reply).unwrap();
        let names: Vec<_> = tracks[0].artists.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["Nadia Rowe", "Someone Without A Page", "Koji Arai"]);
        assert!(tracks[0].artists[1].id.is_none());
        assert_eq!(tracks[0].duration, Some(Duration::from_secs(3723)));
    }

    #[test]
    fn skips_rows_it_cannot_read_and_keeps_the_rest() {
        let reply = reply_with(json!([
            row("Good", "abcdefghijk", json!([{ "text": "Someone" }])),
            row("Bad id", "--exec=rm -rf", json!([])),
            row("", "abcdefghijk", json!([])),
            { "somethingElseEntirely": {} },
            row("No byline at all", "ABCDEFGHIJK", json!([])),
        ]));
        let tracks = parse_song_search(&provider(), &reply).unwrap();
        let titles: Vec<_> = tracks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["Good", "No byline at all"]);
        assert!(tracks[1].artists.is_empty());
        assert_eq!(tracks[1].duration, None);
    }

    #[test]
    fn a_search_with_no_matches_is_empty_not_an_error() {
        let reply = json!({ "contents": { "tabbedSearchResultsRenderer": { "tabs": [ {
            "tabRenderer": { "content": { "sectionListRenderer": { "contents": [
                { "messageRenderer": { "text": { "runs": [{ "text": "No results" }] } } }
            ] } } } } ] } } })
        .to_string();
        assert!(parse_song_search(&provider(), &reply).unwrap().is_empty());
    }

    #[test]
    fn a_reply_in_another_shape_is_an_incompatibility() {
        for reply in ["<html>", "{}", r#"{"contents":{"somethingNew":{}}}"#] {
            assert!(
                matches!(
                    parse_song_search(&provider(), reply),
                    Err(ProviderError::Incompatible(_))
                ),
                "{reply:?}"
            );
        }
        // Rows are there, but none of them can be read.
        let reply = reply_with(json!([{ "newKindOfRow": {} }, { "newKindOfRow": {} }]));
        assert!(matches!(
            parse_song_search(&provider(), &reply),
            Err(ProviderError::Incompatible(_))
        ));
    }

    #[test]
    fn an_error_in_the_reply_is_sorted_by_its_code() {
        let reply = |code: u64| json!({ "error": { "code": code, "message": "no" } }).to_string();
        assert!(matches!(
            parse_song_search(&provider(), &reply(429)),
            Err(ProviderError::RateLimited)
        ));
        assert!(matches!(
            parse_song_search(&provider(), &reply(401)),
            Err(ProviderError::AuthRequired)
        ));
        assert!(matches!(
            parse_song_search(&provider(), &reply(500)),
            Err(ProviderError::Other(_))
        ));
    }

    #[test]
    fn reads_clock_lengths() {
        assert_eq!(parse_clock("3:07"), Some(Duration::from_secs(187)));
        assert_eq!(parse_clock("0:45"), Some(Duration::from_secs(45)));
        assert_eq!(parse_clock("1:02:03"), Some(Duration::from_secs(3723)));
        assert_eq!(parse_clock(" 10:00 "), Some(Duration::from_secs(600)));
    }

    #[test]
    fn rejects_text_that_is_not_a_clock() {
        // A bare number is not a length: it could be an artist's name.
        for bad in [
            "", "abc", "45", "3:", ":07", "3:75", "1:2:3:4", "-1:00", "3.5",
        ] {
            assert_eq!(parse_clock(bad), None, "{bad:?} was accepted");
        }
    }

    #[test]
    fn long_messages_are_cut_to_one_line() {
        let long = format!("{}\nsecond line", "x".repeat(500));
        let cut = first_line(&long);
        assert!(cut.ends_with("..."));
        assert_eq!(cut.chars().count(), 203);
        assert_eq!(first_line("short"), "short");
    }

    /// A trimmed recording of a real reply to a request for the queue that
    /// follows a track: the track itself, an explicit song from the same
    /// album, and two songs by other artists.
    const RECORDED_QUEUE: &str = include_str!("fixtures/watch_queue.json");

    #[test]
    fn reads_a_recorded_queue() {
        let tracks = parse_watch_queue(&provider(), RECORDED_QUEUE).unwrap();
        let titles: Vec<_> = tracks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Paper Lanterns",
                "Going to Pasalacqua",
                "Shallow",
                "Nothing from Something (2008 Remaster)"
            ]
        );

        let seed = &tracks[0];
        assert_eq!(seed.id.to_string(), "ytmusic:pzH_HcUfuiI");
        assert_eq!(seed.artist_line(), "Green Day");
        // The year at the end of the line is not taken for an artist.
        assert_eq!(seed.artists.len(), 1);
        let album = seed.album.as_ref().unwrap();
        assert_eq!(album.title, "1,039 / Smoothed out Slappy Hours");
        assert_eq!(
            album.id.as_ref().unwrap().to_string(),
            "ytmusic:MPREb_bSAQXEE4uF4"
        );
        assert_eq!(seed.duration, Some(Duration::from_secs(144)));
        assert!(!seed.explicit);
        assert_eq!(seed.artwork.0.len(), 2);

        assert!(tracks[1].explicit);
        assert_eq!(tracks[2].artist_line(), "Unwritten Law");
        assert_eq!(tracks[2].duration, Some(Duration::from_secs(193)));
    }

    /// A queue reply holding the given rows.
    fn queue_with(rows: serde_json::Value) -> String {
        json!({ "contents": { "singleColumnMusicWatchNextResultsRenderer": { "tabbedRenderer": {
            "watchNextTabbedResultsRenderer": { "tabs": [ { "tabRenderer": { "content": {
                "musicQueueRenderer": { "content": { "playlistPanelRenderer": { "contents": rows } } }
            } } } ] }
        } } } })
        .to_string()
    }

    fn queue_row(title: &str, video_id: &str) -> serde_json::Value {
        json!({
            "title": { "runs": [{ "text": title }] },
            "longBylineText": { "runs": [{ "text": "Someone" }, { "text": " \u{2022} " }, { "text": "2001" }] },
            "lengthText": { "runs": [{ "text": "1:05" }] },
            "videoId": video_id
        })
    }

    #[test]
    fn a_queue_keeps_what_it_can_read() {
        let reply = queue_with(json!([
            { "playlistPanelVideoRenderer": queue_row("Plain", "aaaaaaaaaaa") },
            // A song that also has a video is wrapped.
            { "playlistPanelVideoWrapperRenderer": { "primaryRenderer": {
                "playlistPanelVideoRenderer": queue_row("Wrapped", "bbbbbbbbbbb")
            } } },
            { "playlistPanelVideoRenderer": queue_row("Bad id", "not an id") },
            { "automixPreviewVideoRenderer": {} },
        ]));
        let tracks = parse_watch_queue(&provider(), &reply).unwrap();
        let titles: Vec<_> = tracks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["Plain", "Wrapped"]);
        assert_eq!(tracks[0].artist_line(), "Someone");
        assert_eq!(tracks[0].duration, Some(Duration::from_secs(65)));
    }

    #[test]
    fn a_queue_that_cannot_be_read_at_all_is_an_error() {
        for reply in [
            "not json".to_owned(),
            json!({ "contents": {} }).to_string(),
            queue_with(json!([{ "somethingNew": {} }])),
        ] {
            assert!(
                matches!(
                    parse_watch_queue(&provider(), &reply),
                    Err(ProviderError::Incompatible(_))
                ),
                "{reply}"
            );
        }
        // No rows at all is an empty queue, not a changed layout.
        assert!(
            parse_watch_queue(&provider(), &queue_with(json!([])))
                .unwrap()
                .is_empty()
        );
    }
}
