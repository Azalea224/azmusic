// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reading the replies that hold more than songs: an album, an artist, a
//! playlist, and a search that mixes all of them.
//!
//! Like the song search in `catalog`, these are plain functions over JSON,
//! each tested against a trimmed recording of a real reply in `fixtures/`.
//! A row that cannot be read is skipped; a reply fails as a whole only when
//! it is not the kind of reply that was asked for.

use azmusic_model::{
    Album, AlbumId, AlbumRef, Artist, ArtistId, ArtistRef, Artwork, Item, LikeStatus, Page,
    Playlist, PlaylistId, Podcast, PodcastId, ProviderId, SearchResults, Shelf, Track, TrackId,
};
use azmusic_provider::{ProviderError, Result};
use serde_json::Value;

use crate::catalog::{artwork, read_byline, reply_error, run_text, track_from_item};
use crate::is_video_id;
use crate::listing::{More, more_in};
use crate::podcasts;

/// Where a link says what kind of page it leads to.
const PAGE_TYPE: &str =
    "/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType";

/// Where the cover of a list row is.
const ROW_THUMBNAILS: &str = "/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails";

/// Where the cover of a tile in a carousel is.
const TILE_THUMBNAILS: &str = "/thumbnailRenderer/musicThumbnailRenderer/thumbnail/thumbnails";

/// The page header albums and playlists share.
const HEADER: &str = "/contents/twoColumnBrowseResultsRenderer/tabs/0/tabRenderer/content\
                      /sectionListRenderer/contents/0";

/// The lists beside that header.
const BESIDE_HEADER: &str =
    "/contents/twoColumnBrowseResultsRenderer/secondaryContents/sectionListRenderer/contents";

/// The kinds of page a row or tile can lead to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PageKind {
    Album,
    Artist,
    Playlist,
    /// A podcast: the show's page.
    Podcast,
}

/// The page a navigation endpoint leads to, and its id.
fn page_of(endpoint: Option<&Value>) -> Option<(PageKind, &str)> {
    let browse = endpoint?.get("browseEndpoint")?;
    let id = browse.get("browseId")?.as_str()?;
    let kind = match browse.pointer(PAGE_TYPE)?.as_str()? {
        "MUSIC_PAGE_TYPE_ALBUM" => PageKind::Album,
        "MUSIC_PAGE_TYPE_ARTIST" | "MUSIC_PAGE_TYPE_USER_CHANNEL" => PageKind::Artist,
        // An artist in the signed-in user's library leads to a page of
        // what they saved by that artist. Its id is the artist's with a
        // prefix, and the artist's own page is what azmusic opens.
        "MUSIC_PAGE_TYPE_LIBRARY_ARTIST" => {
            return Some((PageKind::Artist, id.strip_prefix("MPLA").unwrap_or(id)));
        }
        "MUSIC_PAGE_TYPE_PLAYLIST" => PageKind::Playlist,
        podcasts::SHOW_PAGE => PageKind::Podcast,
        _ => return None,
    };
    Some((kind, id))
}

/// The runs of a piece of text: `{ "runs": [...] }`.
fn runs_of(text: Option<&Value>) -> &[Value] {
    text.and_then(|text| text.get("runs"))
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// A piece of text as one string.
pub(crate) fn text_of(text: Option<&Value>) -> String {
    runs_of(text).iter().filter_map(run_text).collect()
}

fn is_bullet(run: &Value) -> bool {
    run_text(run).is_some_and(|text| text.trim() == "\u{2022}")
}

/// The parts of a line such as `Album • Green Day • 2004`.
fn parts(runs: &[Value]) -> Vec<String> {
    runs.split(is_bullet)
        .map(|part| part.iter().filter_map(run_text).collect::<String>())
        .map(|part| part.trim().to_owned())
        .filter(|part| !part.is_empty())
        .collect()
}

/// The runs that link to an artist's page.
fn linked_artists(provider: &ProviderId, runs: &[Value]) -> Vec<ArtistRef> {
    runs.iter()
        .filter_map(|run| {
            let (kind, id) = page_of(run.get("navigationEndpoint"))?;
            (kind == PageKind::Artist).then(|| ArtistRef {
                id: ArtistId::new(provider.clone(), id).ok(),
                name: run_text(run).unwrap_or_default().to_owned(),
            })
        })
        .collect()
}

/// A year, if that is all the text is.
fn year(text: &str) -> Option<u16> {
    let year: u16 = text.parse().ok()?;
    (text.len() == 4 && (1000..3000).contains(&year)).then_some(year)
}

/// The number in `57 songs`.
fn track_count(text: &str) -> Option<u32> {
    let (number, word) = text.split_once(' ')?;
    matches!(
        word,
        "song" | "songs" | "track" | "tracks" | "video" | "videos"
    )
    .then(|| number.replace(',', "").parse().ok())?
}

/// Whether a part of a playlist's line is a figure rather than a name.
fn is_figure(text: &str) -> bool {
    track_count(text).is_some() || text.ends_with(" views") || text.ends_with(" view")
}

/// The words the service puts first to say what a result is.
fn is_kind_word(text: &str) -> bool {
    matches!(
        text,
        "Album"
            | "Single"
            | "EP"
            | "Playlist"
            | "Artist"
            | "Song"
            | "Video"
            | "Episode"
            | "Podcast"
    )
}

/// Something that leads to a page, as an item.
fn page_item(
    provider: &ProviderId,
    kind: PageKind,
    raw_id: &str,
    title: String,
    line: &[Value],
    thumbnails: Option<&Value>,
) -> Option<Item> {
    if title.trim().is_empty() {
        return None;
    }
    let texts = parts(line);
    let artwork = artwork(thumbnails);
    Some(match kind {
        PageKind::Album => {
            let mut artists = linked_artists(provider, line);
            if artists.is_empty() {
                // `Album • Name • 2004` with a name that has no page.
                artists = texts
                    .iter()
                    .filter(|text| !is_kind_word(text) && year(text).is_none())
                    .map(|name| ArtistRef {
                        id: None,
                        name: name.clone(),
                    })
                    .collect();
            }
            Item::Album(Album {
                id: AlbumId::new(provider.clone(), raw_id).ok()?,
                title,
                artists,
                year: texts.iter().rev().find_map(|text| year(text)),
                artwork,
            })
        }
        PageKind::Artist => Item::Artist(Artist {
            id: ArtistId::new(provider.clone(), raw_id).ok()?,
            name: title,
            artwork,
        }),
        PageKind::Playlist => Item::Playlist(Playlist {
            // The page's id is the list's id with a prefix.
            id: PlaylistId::new(
                provider.clone(),
                raw_id.strip_prefix("VL").unwrap_or(raw_id),
            )
            .ok()?,
            title,
            owner: texts
                .iter()
                .find(|text| !is_kind_word(text) && !is_figure(text))
                .cloned(),
            track_count: texts.iter().find_map(|text| track_count(text)),
            artwork,
            editable: false,
        }),
        // `Podcast • Whoever makes it`, or the maker's name alone.
        PageKind::Podcast => Item::Podcast(Podcast {
            id: PodcastId::new(provider.clone(), raw_id).ok()?,
            title,
            author: texts.iter().find(|text| !is_kind_word(text)).cloned(),
            description: None,
            artwork,
            subscribed: false,
        }),
    })
}

/// One row of a list: a track, or something that opens a page.
pub(crate) fn item_from_row(provider: &ProviderId, row: &Value) -> Option<Item> {
    let Some((kind, raw_id)) = page_of(row.get("navigationEndpoint")) else {
        // An episode of a podcast plays as a song does, and the line
        // under its title is laid out differently.
        if let Some(episode) = podcasts::episode_from_list_row(provider, row) {
            return Some(Item::Episode(episode));
        }
        let mut track = track_from_item(provider, row)?;
        // A row can say `Song` where the artist would be. That is what it
        // is, not who made it.
        track
            .artists
            .retain(|artist| artist.id.is_some() || !is_kind_word(&artist.name));
        return Some(Item::Track(track));
    };
    let column = |index: usize| {
        row.get("flexColumns")?
            .get(index)?
            .pointer("/musicResponsiveListItemFlexColumnRenderer/text")
    };
    page_item(
        provider,
        kind,
        raw_id,
        text_of(column(0)),
        runs_of(column(1)),
        row.pointer(ROW_THUMBNAILS),
    )
}

/// Something that plays when chosen, with a title and a line under it.
fn playable(
    provider: &ProviderId,
    endpoint: Option<&Value>,
    title: String,
    line: &[Value],
    thumbnails: Option<&Value>,
) -> Option<Item> {
    let raw_id = endpoint?.pointer("/watchEndpoint/videoId")?.as_str()?;
    if title.trim().is_empty() || !is_video_id(raw_id) {
        return None;
    }
    // A leading `Song` or `Video` says what it is, not who made it.
    let line = match line.iter().position(is_bullet) {
        Some(bullet) if parts(&line[..bullet]).iter().all(|text| is_kind_word(text)) => {
            &line[bullet + 1..]
        }
        _ => line,
    };
    let (artists, album, duration) = read_byline(provider, line);
    Some(Item::Track(Track {
        id: TrackId::new(provider.clone(), raw_id).ok()?,
        title,
        artists,
        album,
        duration,
        artwork: artwork(thumbnails),
        explicit: false,
        like: LikeStatus::Indifferent,
    }))
}

/// One tile of a carousel.
pub(crate) fn item_from_tile(provider: &ProviderId, tile: &Value) -> Option<Item> {
    let title = text_of(tile.get("title"));
    let line = runs_of(tile.get("subtitle"));
    let endpoint = tile.get("navigationEndpoint");
    let thumbnails = tile.pointer(TILE_THUMBNAILS);
    match page_of(endpoint) {
        Some((kind, raw_id)) => page_item(provider, kind, raw_id, title, line, thumbnails),
        None => playable(provider, endpoint, title, line, thumbnails),
    }
}

/// The readable items among rows and tiles, and how many were not.
fn items_in(provider: &ProviderId, contents: Option<&Value>) -> (Vec<Item>, usize) {
    let mut items = Vec::new();
    let mut skipped = 0;
    for entry in contents.and_then(Value::as_array).into_iter().flatten() {
        let item = if let Some(row) = entry.get("musicResponsiveListItemRenderer") {
            item_from_row(provider, row)
        } else if let Some(tile) = entry.get("musicTwoRowItemRenderer") {
            item_from_tile(provider, tile)
        } else {
            // A divider, a message, a "show all" link: not a result.
            continue;
        };
        match item {
            Some(item) => items.push(item),
            None => skipped += 1,
        }
    }
    (items, skipped)
}

/// A row of a list of tracks, read as the kind of row `kind` names:
/// `None` when that is no kind of row a track comes in, `Some(None)` when
/// it is one and the row cannot be read.
///
/// Every part of a list of tracks is read through this, the first and
/// the ones that continue it, so a row means the same wherever it comes.
pub(crate) fn track_row(provider: &ProviderId, kind: &str, row: &Value) -> Option<Option<Track>> {
    match kind {
        // A playlist can hold episodes of podcasts among its songs.
        "musicResponsiveListItemRenderer" => Some(
            podcasts::episode_from_list_row(provider, row)
                .map(|episode| episode.track)
                .or_else(|| track_from_item(provider, row)),
        ),
        // A list of nothing but episodes, such as the ones saved for
        // later, may use the rows a show's page has. Never seen.
        podcasts::EPISODE_ROW => {
            Some(podcasts::episode_from_row(provider, row).map(|episode| episode.track))
        }
        _ => None,
    }
}

/// The tracks among rows, and how many rows were not readable as one.
fn tracks_in(provider: &ProviderId, contents: Option<&Value>) -> (Vec<Track>, usize) {
    let mut tracks = Vec::new();
    let mut skipped = 0;
    for entry in contents.and_then(Value::as_array).into_iter().flatten() {
        let read = entry
            .as_object()
            .into_iter()
            .flatten()
            .find_map(|(kind, row)| track_row(provider, kind, row));
        match read {
            Some(Some(track)) => tracks.push(track),
            Some(None) => skipped += 1,
            // A divider, a message, the token for more: not a row.
            None => {}
        }
    }
    (tracks, skipped)
}

/// A reply as JSON, unless it is not JSON or says the request failed.
pub(crate) fn read(reply: &str, what: &str) -> Result<Value> {
    let reply: Value = serde_json::from_str(reply)
        .map_err(|_| ProviderError::Incompatible(format!("the {what} reply was not JSON")))?;
    if let Some(error) = reply.get("error") {
        return Err(reply_error(error));
    }
    Ok(reply)
}

/// Fails when there were rows and none of them could be read: the layout
/// changed.
pub(crate) fn all_unreadable(kept: usize, skipped: usize, what: &str) -> Result<()> {
    if kept == 0 && skipped > 0 {
        return Err(ProviderError::Incompatible(format!(
            "none of the {what} could be read"
        )));
    }
    if skipped > 0 {
        tracing::debug!(skipped, kept, "skipped unreadable {what}");
    }
    Ok(())
}

/// Reads the reply to a search that is not for songs alone: everything at
/// once, or albums, artists or playlists.
///
/// The service singles out one "top result" on a search for everything; it
/// becomes [`SearchResults::top`]. The rest keeps the order it came in.
pub(crate) fn parse_search(provider: &ProviderId, reply: &str) -> Result<SearchResults> {
    let reply = read(reply, "search")?;
    let sections = reply
        .pointer(
            "/contents/tabbedSearchResultsRenderer/tabs/0/tabRenderer/content\
             /sectionListRenderer/contents",
        )
        .and_then(Value::as_array)
        .ok_or_else(|| {
            ProviderError::Incompatible("the search reply had no list of results".into())
        })?;

    let mut results = SearchResults::default();
    // Results that come one to a section, as a mixed search sends them.
    let mut loose = Vec::new();
    let mut skipped = 0;
    for section in sections {
        if let Some(card) = section.get("musicCardShelfRenderer") {
            let title = card.get("title");
            let endpoint = runs_of(title)
                .first()
                .and_then(|run| run.get("navigationEndpoint"));
            let line = runs_of(card.get("subtitle"));
            let thumbnails = card.pointer(ROW_THUMBNAILS);
            results.top = match page_of(endpoint) {
                Some((kind, raw_id)) => {
                    page_item(provider, kind, raw_id, text_of(title), line, thumbnails)
                }
                None => playable(provider, endpoint, text_of(title), line, thumbnails),
            };
            // The card can carry a few rows of its own, such as an
            // artist's best-known songs. Those rows leave the artist out,
            // since the card has just named them.
            let (mut items, unread) = items_in(provider, card.get("contents"));
            if let Some(Item::Artist(artist)) = &results.top {
                for item in &mut items {
                    if let Item::Track(track) = item
                        && track.artists.is_empty()
                    {
                        track.artists.push(ArtistRef {
                            id: Some(artist.id.clone()),
                            name: artist.name.clone(),
                        });
                    }
                }
            }
            loose.extend(items);
            skipped += unread;
        } else if let Some(shelf) = section.get("musicShelfRenderer") {
            let (items, unread) = items_in(provider, shelf.get("contents"));
            skipped += unread;
            if !items.is_empty() {
                results.shelves.push(Shelf {
                    title: text_of(shelf.get("title")),
                    items,
                });
            }
        } else if let Some(list) = section.get("itemSectionRenderer") {
            let (items, unread) = items_in(provider, list.get("contents"));
            loose.extend(items);
            skipped += unread;
        }
    }
    if !loose.is_empty() {
        results.shelves.insert(
            0,
            Shelf {
                title: String::new(),
                items: loose,
            },
        );
    }
    let kept = results.shelves.iter().map(|shelf| shelf.items.len()).sum();
    all_unreadable(kept, skipped, "search results")?;
    Ok(results)
}

/// The header of an album's or a playlist's page.
fn page_header<'a>(reply: &'a Value, what: &str) -> Result<&'a Value> {
    let first = reply.pointer(HEADER);
    first
        .and_then(|first| first.get("musicResponsiveHeaderRenderer"))
        // A playlist the signed-in user may edit wraps its header.
        .or_else(|| {
            first?.pointer(
                "/musicEditablePlaylistDetailHeaderRenderer/header/musicResponsiveHeaderRenderer",
            )
        })
        .ok_or_else(|| ProviderError::Incompatible(format!("the {what} reply had no header")))
}

/// The rows of every list of the given kinds beside the header.
fn rows_beside_header<'a>(reply: &'a Value, lists: &[&str]) -> Vec<&'a Value> {
    reply
        .pointer(BESIDE_HEADER)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|section| lists.iter().find_map(|list| section.get(*list)))
        .filter_map(|list| list.get("contents"))
        .collect()
}

/// Reads an album's page: the album, and its tracks in order.
///
/// A track on an album's page does not repeat what the page already says,
/// so the album, its cover and, where a track names no artist of its own,
/// the album's artists are filled in.
pub(crate) fn parse_album(
    provider: &ProviderId,
    id: &AlbumId,
    reply: &str,
) -> Result<(Album, Vec<Track>)> {
    let reply = read(reply, "album")?;
    let header = page_header(&reply, "album")?;
    let title = text_of(header.get("title"));
    if title.trim().is_empty() {
        return Err(ProviderError::Incompatible("the album had no title".into()));
    }
    let by = runs_of(header.get("straplineTextOne"));
    let mut artists = linked_artists(provider, by);
    if artists.is_empty() {
        artists = parts(by)
            .into_iter()
            .map(|name| ArtistRef { id: None, name })
            .collect();
    }
    let album = Album {
        id: id.clone(),
        title,
        artists,
        year: parts(runs_of(header.get("subtitle")))
            .iter()
            .find_map(|text| year(text)),
        artwork: artwork(header.pointer(ROW_THUMBNAILS)),
    };

    let mut tracks = Vec::new();
    let mut skipped = 0;
    for rows in rows_beside_header(&reply, &["musicShelfRenderer"]) {
        let (found, unread) = tracks_in(provider, Some(rows));
        tracks.extend(found);
        skipped += unread;
    }
    all_unreadable(tracks.len(), skipped, "album's tracks")?;
    for track in &mut tracks {
        if track.artists.is_empty() {
            track.artists.clone_from(&album.artists);
        }
        track.album = Some(AlbumRef {
            id: Some(album.id.clone()),
            title: album.title.clone(),
        });
        if track.artwork == Artwork::default() {
            track.artwork = album.artwork.clone();
        }
    }
    Ok((album, tracks))
}

/// How to ask for more of a playlist's tracks, from its page. The token
/// sits among the tracks; the page has another, for playlists like this
/// one, which is not wanted.
pub(crate) fn more_tracks_of(reply: &Value) -> Option<More> {
    reply
        .pointer(BESIDE_HEADER)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|section| section.get("musicPlaylistShelfRenderer"))
        .find_map(more_in)
}

/// Reads a playlist's page: the playlist, the tracks on its first page, and
/// how to ask for the next.
///
/// A long playlist comes in pages of about a hundred tracks; the caller
/// asks for the ones after the first with what is returned here.
///
/// An album can be asked for as a playlist, which is how the service's own
/// "share" link names it. The reply then has the tracks and no header, so
/// what the page says about itself is taken from the tracks.
pub(crate) fn parse_playlist(
    provider: &ProviderId,
    id: &PlaylistId,
    reply: &str,
) -> Result<(Playlist, Vec<Track>, Option<More>)> {
    let reply = read(reply, "playlist")?;
    let more = more_tracks_of(&reply);

    let mut tracks = Vec::new();
    let mut skipped = 0;
    // An album opened as a playlist lists its tracks on a plain shelf.
    for rows in rows_beside_header(
        &reply,
        &["musicPlaylistShelfRenderer", "musicShelfRenderer"],
    ) {
        let (found, unread) = tracks_in(provider, Some(rows));
        tracks.extend(found);
        skipped += unread;
    }
    all_unreadable(tracks.len(), skipped, "playlist's tracks")?;

    let header = match page_header(&reply, "playlist") {
        Ok(header) => header,
        Err(no_header) => {
            return album_as_playlist(id, tracks)
                .map(|(playlist, tracks)| (playlist, tracks, more))
                .ok_or(no_header);
        }
    };
    let title = text_of(header.get("title"));
    if title.trim().is_empty() {
        return Err(ProviderError::Incompatible(
            "the playlist had no title".into(),
        ));
    }
    let owner = header
        .pointer("/facepile/avatarStackViewModel/text/content")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| {
            let by = text_of(header.get("straplineTextOne"));
            (!by.trim().is_empty()).then_some(by)
        });

    let playlist = Playlist {
        id: id.clone(),
        title,
        owner,
        track_count: parts(runs_of(header.get("secondSubtitle")))
            .iter()
            .find_map(|text| track_count(text)),
        artwork: artwork(header.pointer(ROW_THUMBNAILS)),
        // The header of a playlist the signed-in user made is wrapped in
        // one that can be edited.
        editable: reply.pointer(HEADER).is_some_and(|first| {
            first
                .get("musicEditablePlaylistDetailHeaderRenderer")
                .is_some()
        }),
    };
    Ok((playlist, tracks, more))
}

/// A playlist page for tracks that came with no header: they must all be
/// from one album, whose name, artists and cover the page then takes.
fn album_as_playlist(id: &PlaylistId, tracks: Vec<Track>) -> Option<(Playlist, Vec<Track>)> {
    let first = tracks.first()?;
    let album = first.album.as_ref()?;
    if tracks
        .iter()
        .any(|track| track.album.as_ref() != Some(album))
    {
        return None;
    }
    let by = first.artist_line();
    let playlist = Playlist {
        id: id.clone(),
        title: album.title.clone(),
        owner: (!by.is_empty()).then_some(by),
        track_count: u32::try_from(tracks.len()).ok(),
        artwork: first.artwork.clone(),
        editable: false,
    };
    Some((playlist, tracks))
}

/// Reads an artist's page: the artist, and the shelves on it (top songs,
/// albums, singles and so on), in the order the service shows them.
pub(crate) fn parse_artist(
    provider: &ProviderId,
    id: &ArtistId,
    reply: &str,
) -> Result<(Artist, Page)> {
    let reply = read(reply, "artist")?;
    let header = [
        "musicImmersiveHeaderRenderer",
        "musicVisualHeaderRenderer",
        "musicHeaderRenderer",
    ]
    .iter()
    .find_map(|kind| reply.get("header")?.get(*kind))
    .ok_or_else(|| ProviderError::Incompatible("the artist reply had no header".into()))?;
    let name = text_of(header.get("title"));
    if name.trim().is_empty() {
        return Err(ProviderError::Incompatible("the artist had no name".into()));
    }
    let artist = Artist {
        id: id.clone(),
        name,
        artwork: artwork(header.pointer(ROW_THUMBNAILS).or_else(|| {
            header.pointer("/foregroundThumbnail/musicThumbnailRenderer/thumbnail/thumbnails")
        })),
    };

    let sections = reply
        .pointer(
            "/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content\
             /sectionListRenderer/contents",
        )
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let mut shelves = Vec::new();
    let mut skipped = 0;
    for section in sections {
        let (title, contents) = if let Some(shelf) = section.get("musicShelfRenderer") {
            (text_of(shelf.get("title")), shelf.get("contents"))
        } else if let Some(carousel) = section.get("musicCarouselShelfRenderer") {
            (
                text_of(carousel.pointer("/header/musicCarouselShelfBasicHeaderRenderer/title")),
                carousel.get("contents"),
            )
        } else {
            continue;
        };
        let (mut items, unread) = items_in(provider, contents);
        skipped += unread;
        for item in &mut items {
            // On an artist's own page an album does not say whose it is.
            if let Item::Album(album) = item
                && album.artists.is_empty()
            {
                album.artists.push(ArtistRef {
                    id: Some(artist.id.clone()),
                    name: artist.name.clone(),
                });
            }
        }
        if !items.is_empty() {
            shelves.push(Shelf { title, items });
        }
    }
    let kept = shelves.iter().map(|shelf| shelf.items.len()).sum();
    all_unreadable(kept, skipped, "artist's shelves")?;
    let page = Page {
        title: artist.name.clone(),
        shelves,
    };
    Ok((artist, page))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn provider() -> ProviderId {
        ProviderId::new(crate::PROVIDER_ID).unwrap()
    }

    fn kinds(items: &[Item]) -> String {
        items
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

    /// Both replies keep the shape the service sent them in; every show,
    /// maker, episode, id, date and picture address in them is made up.
    #[test]
    fn reads_recorded_searches_for_podcasts_and_for_episodes() {
        let shows =
            parse_search(&provider(), include_str!("fixtures/search_podcasts.json")).unwrap();
        assert_eq!(shows.top, None);
        assert_eq!(shows.shelves[0].title, "Podcasts");
        assert_eq!(kinds(&shows.shelves[0].items), "ccc");
        let Item::Podcast(show) = &shows.shelves[0].items[0] else {
            unreachable!()
        };
        assert_eq!(show.title, "Signal and Noise");
        assert_eq!(show.id.raw(), "MPSPPLmadeupShow1");
        assert_eq!(show.author.as_deref(), Some("Vale & Finch"));
        assert_eq!(show.description, None, "only its own page says");
        assert!(!show.artwork.0.is_empty());

        let episodes =
            parse_search(&provider(), include_str!("fixtures/search_episodes.json")).unwrap();
        assert_eq!(episodes.shelves[0].title, "Episodes");
        assert_eq!(kinds(&episodes.shelves[0].items), "eee");
        let Item::Episode(episode) = &episodes.shelves[0].items[0] else {
            unreachable!()
        };
        assert_eq!(episode.track.id.raw(), "madeupEp101");
        assert!(
            episode
                .track
                .title
                .starts_with("Why a Watched Pot Does Boil")
        );
        // The date is the date, and the show stands where a song has its
        // artist and its album.
        assert_eq!(episode.published.as_deref(), Some("Mar 9, 2025"));
        assert_eq!(episode.track.artist_line(), "Kettle Physics");
        let album = episode.track.album.as_ref().unwrap();
        assert_eq!((album.title.as_str(), &album.id), ("Kettle Physics", &None));
        assert_eq!(episode.track.duration, None, "a search does not say");
        // Every one of them plays.
        assert_eq!(episodes.tracks().count(), 3);
    }

    #[test]
    fn an_episode_among_a_playlists_songs_keeps_its_show() {
        let episodes: Value =
            serde_json::from_str(include_str!("fixtures/search_episodes.json")).unwrap();
        let rows = episodes
            .pointer(
                "/contents/tabbedSearchResultsRenderer/tabs/0/tabRenderer/content\
                 /sectionListRenderer/contents/0/musicShelfRenderer/contents",
            )
            .unwrap();
        let (tracks, skipped) = tracks_in(&provider(), Some(rows));
        assert_eq!((tracks.len(), skipped), (3, 0));
        assert_eq!(tracks[0].artist_line(), "Kettle Physics");
        assert_eq!(tracks[1].artist_line(), "Dial Tone Almanac");
    }

    #[test]
    fn reads_a_recorded_mixed_search() {
        let results = parse_search(&provider(), include_str!("fixtures/search_all.json")).unwrap();

        let Some(Item::Artist(top)) = &results.top else {
            panic!("the top result is an artist: {:?}", results.top);
        };
        assert_eq!(top.name, "Green Day");
        assert_eq!(top.id.raw(), "UC4JNeITH4P7G51C1hJoG6vQ");
        assert!(!top.artwork.0.is_empty());

        // The card's own songs, then an album, a song, a video, a playlist
        // and an artist, in the order they came.
        let [mixed] = results.shelves.as_slice() else {
            panic!("one shelf: {:?}", results.shelves);
        };
        let own = mixed.items.len() - 5;
        assert_eq!(kinds(&mixed.items[own..]), "attpr");
        assert!(own > 0, "the card has songs of its own");
        for item in &mixed.items[..own] {
            let Item::Track(track) = item else {
                panic!("the card's rows are songs: {item:?}");
            };
            // The row says only `Song`; the artist is the card's.
            assert_eq!(track.artist_line(), "Green Day");
            assert_eq!(track.artists[0].id.as_ref(), Some(&top.id));
            assert!(track.duration.is_some());
        }

        let Item::Album(album) = &mixed.items[own] else {
            unreachable!()
        };
        assert_eq!(album.title, "American Idiot");
        assert_eq!(album.id.raw(), "MPREb_jnYA50rlu4H");
        assert_eq!(album.year, Some(2004));
        assert_eq!(album.artists[0].name, "Green Day");

        let Item::Track(song) = &mixed.items[own + 1] else {
            unreachable!()
        };
        assert_eq!(song.title, "21 Guns");
        assert_eq!(song.artist_line(), "Green Day");
        assert_eq!(song.duration, Some(std::time::Duration::from_secs(322)));

        let Item::Playlist(playlist) = &mixed.items[own + 3] else {
            unreachable!()
        };
        assert_eq!(playlist.title, "Green Day - Greatest Hits");
        assert_eq!(playlist.id.raw(), "PLmadeupListenersGreatestHits00001");
        assert_eq!(playlist.owner.as_deref(), Some("A Made-Up Listener"));

        let Item::Artist(artist) = &mixed.items[own + 4] else {
            unreachable!()
        };
        assert_eq!(artist.name, "The Offspring");
    }

    #[test]
    fn reads_recorded_searches_for_one_kind() {
        let albums =
            parse_search(&provider(), include_str!("fixtures/search_albums.json")).unwrap();
        assert_eq!(albums.top, None);
        assert_eq!(albums.shelves[0].title, "Albums");
        assert_eq!(kinds(&albums.shelves[0].items), "aaa");

        let artists =
            parse_search(&provider(), include_str!("fixtures/search_artists.json")).unwrap();
        assert_eq!(kinds(&artists.shelves[0].items), "rrr");

        let playlists =
            parse_search(&provider(), include_str!("fixtures/search_playlists.json")).unwrap();
        assert_eq!(kinds(&playlists.shelves[0].items), "ppp");
        let Item::Playlist(first) = &playlists.shelves[0].items[0] else {
            unreachable!()
        };
        assert!(!first.id.raw().starts_with("VL"), "{}", first.id);
    }

    #[test]
    fn reads_a_recorded_album() {
        let id = AlbumId::new(provider(), "MPREb_jnYA50rlu4H").unwrap();
        let (album, tracks) =
            parse_album(&provider(), &id, include_str!("fixtures/album.json")).unwrap();
        assert_eq!(album.title, "American Idiot");
        assert_eq!(album.year, Some(2004));
        assert_eq!(album.artists[0].name, "Green Day");
        assert_eq!(
            album.artists[0].id.as_ref().map(|id| id.raw()),
            Some("UC4JNeITH4P7G51C1hJoG6vQ")
        );
        assert!(!album.artwork.0.is_empty());

        assert_eq!(tracks.len(), 3);
        let second = &tracks[1];
        assert_eq!(second.title, "Jesus of Suburbia");
        assert_eq!(second.id.raw(), "FNKPYhXmzoE");
        assert_eq!(second.duration, Some(std::time::Duration::from_secs(549)));
        // What the rows leave out is taken from the page.
        assert_eq!(second.artist_line(), "Green Day");
        assert_eq!(
            second.album.as_ref().map(|a| a.title.as_str()),
            Some("American Idiot")
        );
        assert_eq!(second.artwork, album.artwork);
    }

    #[test]
    fn reads_a_recorded_playlist() {
        let id = PlaylistId::new(provider(), "PLmadeupListenersGreatestHits00001").unwrap();
        let (playlist, tracks, more) =
            parse_playlist(&provider(), &id, include_str!("fixtures/playlist.json")).unwrap();
        assert_eq!(more, None);
        assert!(!playlist.editable);
        assert_eq!(playlist.title, "Green Day - Greatest Hits");
        assert_eq!(playlist.owner.as_deref(), Some("A Made-Up Listener"));
        assert_eq!(playlist.track_count, Some(57));
        assert!(!playlist.editable);

        assert_eq!(tracks.len(), 3);
        assert!(tracks.iter().all(|track| track.duration.is_some()));
        assert!(tracks.iter().all(|track| !track.artists.is_empty()));
        assert!(tracks.iter().all(|track| !track.artwork.0.is_empty()));
        // The album has a column of its own on a playlist's page.
        assert!(
            tracks
                .iter()
                .all(|track| { track.album.as_ref().is_some_and(|album| album.id.is_some()) })
        );
    }

    #[test]
    fn a_recorded_long_playlist_says_how_to_ask_for_the_rest() {
        let id = PlaylistId::new(provider(), "PLFgquLnL59alCl_2TQvOiD5Vgm1hCaGSI").unwrap();
        let (playlist, tracks, more) = parse_playlist(
            &provider(),
            &id,
            include_str!("fixtures/playlist_long.json"),
        )
        .unwrap();
        assert!(!playlist.title.is_empty());
        assert!(!playlist.editable);
        assert_eq!(tracks.len(), 4);
        assert_eq!(tracks[0].title, "BELLAKEO");
        // The token among the tracks, not the page's other one.
        assert!(matches!(more, Some(More::Token(_))));
    }

    #[test]
    fn a_playlist_the_listener_made_can_be_edited() {
        let mut reply: Value =
            serde_json::from_str(include_str!("fixtures/playlist.json")).unwrap();
        let first = reply.pointer_mut(HEADER).unwrap();
        *first =
            json!({ "musicEditablePlaylistDetailHeaderRenderer": { "header": first.clone() } });
        let id = PlaylistId::new(provider(), "PLmine").unwrap();
        let (playlist, _, _) = parse_playlist(&provider(), &id, &reply.to_string()).unwrap();
        assert!(playlist.editable);
    }

    #[test]
    fn reads_a_recorded_artist() {
        let id = ArtistId::new(provider(), "UC4JNeITH4P7G51C1hJoG6vQ").unwrap();
        let (artist, page) =
            parse_artist(&provider(), &id, include_str!("fixtures/artist.json")).unwrap();
        assert_eq!(artist.name, "Green Day");
        assert!(!artist.artwork.0.is_empty());
        assert_eq!(page.title, "Green Day");

        let titles: Vec<_> = page
            .shelves
            .iter()
            .map(|shelf| shelf.title.as_str())
            .collect();
        assert_eq!(titles, ["Top songs", "Albums", "Singles & EPs"]);
        assert_eq!(kinds(&page.shelves[0].items), "ttt");
        assert_eq!(kinds(&page.shelves[1].items), "aaa");

        let Item::Album(album) = &page.shelves[1].items[0] else {
            unreachable!()
        };
        assert!(album.year.is_some());
        assert_eq!(
            album.artists[0].name, "Green Day",
            "filled in from the page"
        );
    }

    #[test]
    fn a_reply_of_another_kind_is_an_error() {
        let id = AlbumId::new(provider(), "MPREb_x").unwrap();
        let wrong = include_str!("fixtures/artist.json");
        assert!(matches!(
            parse_album(&provider(), &id, wrong),
            Err(ProviderError::Incompatible(_))
        ));
        assert!(matches!(
            parse_search(&provider(), "not json"),
            Err(ProviderError::Incompatible(_))
        ));
    }

    #[test]
    fn rows_that_cannot_be_read_are_skipped_unless_they_all_are() {
        let unreadable = json!({ "musicResponsiveListItemRenderer": { "flexColumns": [] } });
        let reply = |rows: Value| {
            json!({ "contents": { "tabbedSearchResultsRenderer": { "tabs": [ { "tabRenderer": {
                "content": { "sectionListRenderer": { "contents": [
                    { "musicShelfRenderer": { "contents": rows } }
                ] } }
            } } ] } } })
            .to_string()
        };
        assert!(matches!(
            parse_search(&provider(), &reply(json!([unreadable]))),
            Err(ProviderError::Incompatible(_))
        ));
        // No rows at all is a search with no matches.
        let none = parse_search(&provider(), &reply(json!([]))).unwrap();
        assert!(none.shelves.is_empty());
    }

    #[test]
    fn reads_the_small_parts() {
        assert_eq!(year("2004"), Some(2004));
        assert_eq!(year("204"), None);
        assert_eq!(year("Green"), None);
        assert_eq!(track_count("57 songs"), Some(57));
        assert_eq!(track_count("1,204 songs"), Some(1204));
        assert_eq!(track_count("203K views"), None);
        assert!(is_figure("203K views"));
        assert!(!is_figure("A Made-Up Listener"));
    }

    #[test]
    fn reads_a_recorded_album_asked_for_as_a_playlist() {
        let id = PlaylistId::new(provider(), "OLAK5uy_example").unwrap();
        let (playlist, tracks, _) = parse_playlist(
            &provider(),
            &id,
            include_str!("fixtures/playlist_of_album.json"),
        )
        .unwrap();

        // There is no header: the page is named after the album its
        // tracks are on.
        assert_eq!(playlist.id, id);
        assert_eq!(playlist.title, "American Idiot");
        assert_eq!(playlist.owner.as_deref(), Some("Green Day"));
        assert_eq!(playlist.track_count, Some(3));
        assert!(!playlist.artwork.0.is_empty());
        assert_eq!(tracks.len(), 3);
        assert_eq!(
            tracks[0]
                .album
                .as_ref()
                .and_then(|a| a.id.as_ref())
                .map(|id| id.raw()),
            Some("MPREb_jnYA50rlu4H")
        );
    }

    #[test]
    fn a_reply_with_neither_header_nor_tracks_is_refused() {
        let id = PlaylistId::new(provider(), "PLnothing").unwrap();
        let empty = r#"{"contents":{"twoColumnBrowseResultsRenderer":{"tabs":[]}}}"#;
        assert!(matches!(
            parse_playlist(&provider(), &id, empty),
            Err(ProviderError::Incompatible(_))
        ));
    }
}
