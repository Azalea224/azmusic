// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the search results and the catalogue pages have in common: rows
//! that are a track, an album, an artist or a playlist, or a mood or genre
//! that leads to a page of playlists.
//!
//! Both lists give QML the same roles, so one row component draws either.
//! On a page the albums, artists, playlists and podcasts are cards, of
//! which several share a line (see [`crate::cards`]); such a line has the
//! kind `cards` and hands its cards over together, in the role `cards`.
//!
//! A podcast is a row of a kind of its own, which opens the show's page.
//! An episode of one is a track row to QML (`kind` is `track`), so
//! everything a track row can do, an episode's can: it differs in what
//! its lines say, which [`podcast_data`] holds.

use std::collections::HashSet;
use std::ops::Range;

use azmusic_core::{Command, OFFLINE_SOURCE, SaveState};
use azmusic_model::{
    Artwork, Episode, Item, LikeStatus, Playlist, PlaylistId, SearchResults, Shelf, Track, TrackId,
};
use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QString, QVariant};
use serde_json::{Value, json};

use crate::{context, format};

/// The width, in pixels, a row's picture is asked for at.
const ROW_ART_PX: u32 = 96;

/// And a card's.
const CARD_ART_PX: u32 = 300;

/// One row: an item, and the heading it is listed under.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Row {
    pub(crate) item: Item,
    pub(crate) section: String,
}

/// Role numbers. Qt reserves everything below `Qt::UserRole` (256).
mod role {
    pub(super) const TITLE: i32 = 256;
    pub(super) const ARTISTS: i32 = 257;
    pub(super) const DURATION: i32 = 258;
    pub(super) const EXPLICIT: i32 = 259;
    pub(super) const KIND: i32 = 260;
    pub(super) const ART: i32 = 261;
    pub(super) const SECTION: i32 = 262;
    pub(super) const PAGE_ID: i32 = 263;
    pub(super) const ARTIST_ID: i32 = 264;
    pub(super) const ALBUM_ID: i32 = 265;
    pub(super) const TRACK_ID: i32 = 266;
    pub(super) const LIKED: i32 = 267;
    pub(super) const STRIPE: i32 = 268;
    pub(super) const DISLIKED: i32 = 269;
    pub(super) const SAVED: i32 = 270;
    pub(super) const PLACE: i32 = 271;
    pub(super) const CARDS: i32 = 272;
    // What an episode of a podcast is about. Numbered apart from the
    // rest, so a role added after `LIKED` does not meet it.
    pub(super) const DETAIL: i32 = 300;
}

/// The roles every row has, by the names QML uses.
///
/// `title`, `artists` (the line under the title), `duration` (as text) and
/// `explicit` are the ones a track list has too. `kind` is `track`,
/// `album`, `artist`, `playlist`, `podcast` or `category` (a mood or a
/// genre), and an episode of a podcast is a `track`; `art`
/// is a picture's address; `section`
/// is the heading the row belongs under; `pageId` is what to open for a row
/// that is not a track; `artistId` and `albumId` are the pages a track or
/// an album leads to, empty when there is none; `trackId` is a track's own
/// id, for telling which row is playing; `liked` and `disliked` say
/// whether the signed-in user has liked or disliked a track, and are
/// never both set; `stripe` is the colour a mood or genre is marked
/// with, as `#rrggbb`, empty when it has none and for every other kind
/// of row. `detail` is a further line, which only an episode of a podcast
/// has: what it is about. `saved` says how a track stands with being saved
/// to play offline, in one of the words of [`save_word`], and is empty for
/// a row that is not a track; it is read from the core each time it is
/// asked for, so a page kept from before shows it as it is now.
///
/// `place` is the row's number among everything the list holds, which is
/// what the functions of the models go by. It is not the number of its
/// line where some lines are cards: those are of the kind `cards`, and
/// what they hold is in `cards`, written by [`cards_json`] and empty for
/// every other row.
pub(crate) fn role_names() -> QHash<QHashPair_i32_QByteArray> {
    let mut roles = QHash::<QHashPair_i32_QByteArray>::default();
    for (role, name) in [
        (role::TITLE, "title"),
        (role::ARTISTS, "artists"),
        (role::DURATION, "duration"),
        (role::EXPLICIT, "explicit"),
        (role::KIND, "kind"),
        (role::ART, "art"),
        (role::SECTION, "section"),
        (role::PAGE_ID, "pageId"),
        (role::ARTIST_ID, "artistId"),
        (role::ALBUM_ID, "albumId"),
        (role::TRACK_ID, "trackId"),
        (role::LIKED, "liked"),
        (role::STRIPE, "stripe"),
        (role::DISLIKED, "disliked"),
        (role::SAVED, "saved"),
        (role::DETAIL, "detail"),
        (role::PLACE, "place"),
        (role::CARDS, "cards"),
    ] {
        roles.insert_clone(&role, &QByteArray::from(name));
    }
    roles
}

/// The address of a picture at least `px` wide, or nothing.
pub(crate) fn art_url(artwork: &Artwork, px: u32) -> String {
    artwork
        .best_for(px)
        .map(|thumbnail| thumbnail.url.clone())
        .unwrap_or_default()
}

/// The parts of a line that are there, joined with bullets.
pub(crate) fn line<const N: usize>(parts: [Option<String>; N]) -> String {
    parts
        .into_iter()
        .flatten()
        .filter(|part| !part.trim().is_empty())
        .collect::<Vec<_>>()
        .join(" \u{2022} ")
}

/// How many songs, in words.
pub(crate) fn song_count(count: usize) -> String {
    if count == 1 {
        "1 song".to_owned()
    } else {
        format!("{count} songs")
    }
}

/// The kind of an item, as QML names it.
fn kind(item: &Item) -> &'static str {
    match item {
        Item::Track(_) => "track",
        Item::Album(_) => "album",
        Item::Artist(_) => "artist",
        Item::Playlist(_) => "playlist",
        Item::Category(_) => "category",
        Item::Podcast(_) => "podcast",
        // It plays, queues and is rated as a track is.
        Item::Episode(_) => "track",
    }
}

/// A colour for QML, written out from the number alone, so that nothing a
/// service sends can reach QML as anything but a colour.
fn color_text(color: Option<u32>) -> String {
    color
        .map(|color| format!("#{:06x}", color & 0x00FF_FFFF))
        .unwrap_or_default()
}

/// The line under an item's title.
fn subtitle(item: &Item) -> String {
    match item {
        Item::Track(track) => track.artist_line(),
        Item::Album(album) => {
            let artists: Vec<_> = album.artists.iter().map(|a| a.name.as_str()).collect();
            line([
                Some("Album".to_owned()),
                Some(artists.join(", ")),
                album.year.map(|year| year.to_string()),
            ])
        }
        Item::Artist(_) => "Artist".to_owned(),
        Item::Playlist(playlist) => line([
            Some("Playlist".to_owned()),
            playlist.owner.clone(),
            playlist.track_count.map(|count| song_count(count as usize)),
        ]),
        Item::Category(category) => category_line(
            context::get().and_then(|context| context.app.categories_name(category.id.provider())),
        ),
        Item::Podcast(podcast) => line([Some("Podcast".to_owned()), podcast.author.clone()]),
        Item::Episode(episode) => episode_line(episode),
    }
}

/// The line under a category's title: what its source says its
/// categories are (a server's folders, say), and for a source that says
/// nothing what a music service's are.
fn category_line(named: Option<String>) -> String {
    named.unwrap_or_else(|| CATEGORIES.to_owned())
}

/// What a category is called where its source does not say.
pub(crate) const CATEGORIES: &str = "Moods & genres";

/// The line under an episode's title: when it came out, and whose show
/// it is.
fn episode_line(episode: &Episode) -> String {
    line([episode.published.clone(), Some(episode.track.artist_line())])
}

/// What a row that is a podcast or an episode of one holds for a role,
/// where that differs from every other row. `None` leaves the role to
/// [`data`].
fn podcast_data(row: &Row, role: i32) -> Option<QVariant> {
    Some(match (role, &row.item) {
        (role::TITLE, Item::Podcast(podcast)) => text(&podcast.title),
        (role::ART, Item::Podcast(podcast)) => text(&art_url(&podcast.artwork, ROW_ART_PX)),
        (role::PAGE_ID, Item::Podcast(podcast)) => text(&podcast.id.to_string()),
        // An episode runs for most of an hour or longer, and the service
        // gives its length to the minute.
        (role::DURATION, Item::Episode(episode)) => text(
            &episode
                .track
                .duration
                .map(format::minutes)
                .unwrap_or_default(),
        ),
        // One line of it: the first that says anything.
        (role::DETAIL, Item::Episode(episode)) => text(
            episode
                .description
                .as_deref()
                .and_then(|about| about.lines().map(str::trim).find(|line| !line.is_empty()))
                .unwrap_or_default(),
        ),
        // For the rest an episode is the track it plays as.
        (_, Item::Episode(episode)) => track_data(&episode.track, role)?,
        _ => return None,
    })
}

/// What a track holds for the roles only a track has.
fn track_data(track: &Track, role: i32) -> Option<QVariant> {
    let id = |id: Option<String>| text(&id.unwrap_or_default());
    Some(match role {
        role::TITLE => text(&track.title),
        role::EXPLICIT => QVariant::from(&track.explicit),
        role::LIKED => QVariant::from(&(track.like == LikeStatus::Liked)),
        role::DISLIKED => QVariant::from(&(track.like == LikeStatus::Disliked)),
        role::ART => text(&art_url(&track.artwork, ROW_ART_PX)),
        role::TRACK_ID => text(&track.id.to_string()),
        role::SAVED => text(saved_now(&track.id)),
        role::ARTIST_ID => id(track
            .artists
            .iter()
            .find_map(|artist| artist.id.as_ref())
            .map(ToString::to_string)),
        role::ALBUM_ID => id(track
            .album
            .as_ref()
            .and_then(|album| album.id.as_ref())
            .map(ToString::to_string)),
        _ => return None,
    })
}

fn text(value: &str) -> QVariant {
    QVariant::from(&QString::from(value))
}

/// What the row with this number holds for a role.
pub(crate) fn data_at(rows: &[Row], at: usize, role: i32) -> QVariant {
    if role == role::PLACE {
        return QVariant::from(&i32::try_from(at).unwrap_or(-1));
    }
    rows.get(at).map(|row| data(row, role)).unwrap_or_default()
}

/// What a line of cards holds for a role: the cards, and what the list
/// has to know of any line. `alike` says whether its section holds one
/// kind of thing only.
pub(crate) fn cards_data(rows: &[Row], cards: Range<usize>, alike: bool, role: i32) -> QVariant {
    match role {
        role::KIND => text("cards"),
        role::CARDS => text(&cards_json(rows.get(cards).unwrap_or_default(), alike)),
        role::PLACE | role::SECTION => data_at(rows, cards.start, role),
        // Nothing else is said of a line: it is each card's own.
        _ => QVariant::default(),
    }
}

/// Cards as the JSON text QML draws them from: an array with, for each,
/// its `kind` and its `pageId`, which open it, its `title`, the `line`
/// under that, its picture's address (`art`), and what a screen reader
/// `says` of it after its title. The line leaves out what sort of thing
/// the card is where all of them are the same.
fn cards_json(cards: &[Row], alike: bool) -> String {
    let word = |row: &Row, role| {
        data(row, role)
            .value::<QString>()
            .map(|text| text.to_string())
            .unwrap_or_default()
    };
    let cards = cards.iter().map(|row| {
        let says = subtitle(&row.item);
        let line = if alike {
            card_line(&row.item)
        } else {
            says.clone()
        };
        let art = match &row.item {
            Item::Album(album) => art_url(&album.artwork, CARD_ART_PX),
            Item::Artist(artist) => art_url(&artist.artwork, CARD_ART_PX),
            Item::Playlist(playlist) => art_url(&playlist.artwork, CARD_ART_PX),
            Item::Podcast(podcast) => art_url(&podcast.artwork, CARD_ART_PX),
            Item::Track(_) | Item::Episode(_) | Item::Category(_) => String::new(),
        };
        json!({
            "kind": kind(&row.item),
            "pageId": word(row, role::PAGE_ID),
            "title": word(row, role::TITLE),
            "line": line,
            "says": says,
            "art": art,
        })
    });
    Value::Array(cards.collect()).to_string()
}

/// The line under a card among others of its kind: whose it is, and when
/// it came out or how much is in it.
fn card_line(item: &Item) -> String {
    match item {
        Item::Album(album) => {
            let artists: Vec<_> = album.artists.iter().map(|a| a.name.as_str()).collect();
            line([
                Some(artists.join(", ")),
                album.year.map(|year| year.to_string()),
            ])
        }
        Item::Playlist(playlist) => line([
            playlist.owner.clone(),
            playlist.track_count.map(|count| song_count(count as usize)),
        ]),
        Item::Podcast(podcast) => podcast.author.clone().unwrap_or_default(),
        Item::Artist(_) => String::new(),
        Item::Track(_) | Item::Episode(_) | Item::Category(_) => subtitle(item),
    }
}

/// Whether two items are the same thing, whatever has changed about it.
pub(crate) fn is_same(one: &Item, other: &Item) -> bool {
    match (one, other) {
        (Item::Track(one), Item::Track(other)) => one.id == other.id,
        (Item::Episode(one), Item::Episode(other)) => one.track.id == other.track.id,
        (Item::Album(one), Item::Album(other)) => one.id == other.id,
        (Item::Artist(one), Item::Artist(other)) => one.id == other.id,
        (Item::Playlist(one), Item::Playlist(other)) => one.id == other.id,
        (Item::Podcast(one), Item::Podcast(other)) => one.id == other.id,
        (Item::Category(one), Item::Category(other)) => one.id == other.id,
        _ => false,
    }
}

/// What a row holds for a role.
pub(crate) fn data(row: &Row, role: i32) -> QVariant {
    if let Some(value) = podcast_data(row, role) {
        return value;
    }
    let id = |id: Option<String>| text(&id.unwrap_or_default());
    match (role, &row.item) {
        (role::TITLE, Item::Track(track)) => text(&track.title),
        (role::TITLE, Item::Album(album)) => text(&album.title),
        (role::TITLE, Item::Artist(artist)) => text(&artist.name),
        (role::TITLE, Item::Playlist(playlist)) => text(&playlist.title),
        (role::TITLE, Item::Category(category)) => text(&category.title),
        (role::ARTISTS, item) => text(&subtitle(item)),
        (role::DURATION, Item::Track(track)) => {
            text(&track.duration.map(format::clock).unwrap_or_default())
        }
        (role::DURATION, _) => text(""),
        (role::EXPLICIT, Item::Track(track)) => QVariant::from(&track.explicit),
        (role::EXPLICIT, _) => QVariant::from(&false),
        (role::LIKED, Item::Track(track)) => QVariant::from(&(track.like == LikeStatus::Liked)),
        (role::LIKED, _) => QVariant::from(&false),
        (role::DISLIKED, Item::Track(track)) => {
            QVariant::from(&(track.like == LikeStatus::Disliked))
        }
        (role::DISLIKED, _) => QVariant::from(&false),
        (role::KIND, item) => text(kind(item)),
        (role::ART, Item::Track(track)) => text(&art_url(&track.artwork, ROW_ART_PX)),
        (role::ART, Item::Album(album)) => text(&art_url(&album.artwork, ROW_ART_PX)),
        (role::ART, Item::Artist(artist)) => text(&art_url(&artist.artwork, ROW_ART_PX)),
        (role::ART, Item::Playlist(playlist)) => text(&art_url(&playlist.artwork, ROW_ART_PX)),
        (role::SECTION, _) => text(&row.section),
        (role::TRACK_ID, Item::Track(track)) => text(&track.id.to_string()),
        (role::SAVED, Item::Track(track)) => text(saved_now(&track.id)),
        (role::PAGE_ID, Item::Track(_)) => text(""),
        (role::PAGE_ID, Item::Album(album)) => text(&album.id.to_string()),
        (role::PAGE_ID, Item::Artist(artist)) => text(&artist.id.to_string()),
        (role::PAGE_ID, Item::Playlist(playlist)) => text(&playlist.id.to_string()),
        (role::PAGE_ID, Item::Category(category)) => text(&category.id.to_string()),
        (role::STRIPE, Item::Category(category)) => text(&color_text(category.color)),
        (role::ARTIST_ID, Item::Track(track)) => id(track
            .artists
            .iter()
            .find_map(|artist| artist.id.as_ref())
            .map(ToString::to_string)),
        (role::ARTIST_ID, Item::Album(album)) => id(album
            .artists
            .iter()
            .find_map(|artist| artist.id.as_ref())
            .map(ToString::to_string)),
        (role::ALBUM_ID, Item::Track(track)) => id(track
            .album
            .as_ref()
            .and_then(|album| album.id.as_ref())
            .map(ToString::to_string)),
        // Every role is a string or a flag, so QML never meets a missing
        // value where it expects text.
        _ => text(""),
    }
}

/// The rows of some shelves, each row under its shelf's title.
pub(crate) fn rows_of(shelves: Vec<Shelf>) -> Vec<Row> {
    shelves
        .into_iter()
        .flat_map(|shelf| {
            let section = shelf.title;
            shelf.items.into_iter().map(move |item| Row {
                item,
                section: section.clone(),
            })
        })
        .collect()
}

/// The rows of a search: the result the service singles out first, under
/// its own heading, then the rest.
pub(crate) fn rows_of_search(results: SearchResults) -> Vec<Row> {
    let top = results.top.map(|item| Row {
        item,
        section: "Top result".to_owned(),
    });
    top.into_iter().chain(rows_of(results.shelves)).collect()
}

/// The roles a rating changes, for telling views which to read again.
pub(crate) const LIKED_ROLE: i32 = role::LIKED;
pub(crate) const DISLIKED_ROLE: i32 = role::DISLIKED;

/// The role a new title changes.
pub(crate) const TITLE_ROLE: i32 = role::TITLE;

/// The roles that change when a playlist holds other songs than before:
/// the line that says how many, and its picture.
pub(crate) const SUBTITLE_ROLE: i32 = role::ARTISTS;
pub(crate) const ART_ROLE: i32 = role::ART;

/// The role of a row's number.
pub(crate) const PLACE_ROLE: i32 = role::PLACE;

/// The role of a line of cards that changes with anything about them.
pub(crate) const CARDS_ROLE: i32 = role::CARDS;

/// Puts playlists as they now are over the rows that show them, and says
/// which rows changed.
pub(crate) fn refresh_playlists(rows: &mut [Row], playlists: &[Playlist]) -> Vec<usize> {
    rows.iter_mut()
        .enumerate()
        .filter_map(|(index, row)| {
            let Item::Playlist(shown) = &mut row.item else {
                return None;
            };
            let now = playlists.iter().find(|now| now.id == shown.id)?;
            (shown != now).then(|| {
                shown.clone_from(now);
                index
            })
        })
        .collect()
}

/// The role that says how a track stands with being saved for offline.
pub(crate) const SAVED_ROLE: i32 = role::SAVED;

/// How a track stands with being saved to play offline, in the word QML
/// uses: `no`, `waiting`, `saving`, `saved` or `failed`.
pub(crate) fn save_word(state: &SaveState) -> &'static str {
    match state {
        SaveState::No => "no",
        SaveState::Waiting => "waiting",
        SaveState::Saving => "saving",
        SaveState::Saved => "saved",
        SaveState::Failed(_) => "failed",
    }
}

/// How a track stands with being saved right now, as the core has it.
/// The core answers from memory, so this is asked for every row drawn.
pub(crate) fn saved_now(track: &TrackId) -> &'static str {
    context::get().map_or("no", |context| save_word(&context.app.save_state(track)))
}

/// The track a menu's entry means: the one on `row`, if that is still the
/// track with the id the menu was opened over, and otherwise the first
/// track with that id, wherever the list shows it now. An entry that
/// asks for a title first is answered a while after the menu was opened,
/// and the list may have changed under it meanwhile.
///
/// `rows` gives each row's track, or nothing for a row that is no track.
pub(crate) fn track_named<'a>(
    rows: impl Iterator<Item = Option<&'a Track>> + Clone,
    row: i32,
    id: &str,
) -> Option<&'a Track> {
    let id: TrackId = id.parse().ok()?;
    let at = usize::try_from(row).ok();
    at.and_then(|at| rows.clone().nth(at))
        .flatten()
        .filter(|track| track.id == id)
        .or_else(|| rows.flatten().find(|track| track.id == id))
}

/// The track of each of some rows, for [`track_named`].
pub(crate) fn tracks_of(rows: &[Row]) -> impl Iterator<Item = Option<&Track>> + Clone {
    rows.iter().map(|row| row.item.track())
}

/// The command that saves tracks to play offline, or nothing for none.
pub(crate) fn save_command(tracks: Vec<Track>) -> Option<Command> {
    (!tracks.is_empty()).then_some(Command::SaveTracks(tracks))
}

/// The command that adds tracks to an offline playlist. Nothing when the
/// id is not one of an offline playlist, or there is nothing to add.
pub(crate) fn offline_add_command(playlist: &str, tracks: Vec<Track>) -> Option<Command> {
    let playlist: PlaylistId = playlist.parse().ok()?;
    if playlist.provider().as_str() != OFFLINE_SOURCE || tracks.is_empty() {
        return None;
    }
    Some(Command::AddToOfflinePlaylist { playlist, tracks })
}

/// The command that makes an offline playlist of these tracks, which may
/// be none. Nothing for a title that says nothing.
pub(crate) fn offline_new_command(title: &str, tracks: Vec<Track>) -> Option<Command> {
    let title = title.trim();
    (!title.is_empty()).then(|| Command::CreateOfflinePlaylist {
        title: title.to_owned(),
        tracks,
    })
}

/// Sends the core a command, if there is one to send.
pub(crate) fn send_if(command: Option<Command>) {
    if let Some(command) = command {
        send(vec![command]);
    }
}

/// Records a playlist's new title on every row that shows the playlist,
/// and says which rows those were.
pub(crate) fn rename_playlist(rows: &mut [Row], playlist: &PlaylistId, title: &str) -> Vec<usize> {
    rows.iter_mut()
        .enumerate()
        .filter_map(|(index, row)| match &mut row.item {
            Item::Playlist(shown) if &shown.id == playlist && shown.title != title => {
                title.clone_into(&mut shown.title);
                Some(index)
            }
            _ => None,
        })
        .collect()
}

/// The rows that show a playlist, last first, so they can be taken out
/// one by one without the places of the rest changing.
pub(crate) fn rows_showing_playlist(rows: &[Row], playlist: &PlaylistId) -> Vec<usize> {
    rows.iter()
        .enumerate()
        .rev()
        .filter(|(_, row)| matches!(&row.item, Item::Playlist(shown) if &shown.id == playlist))
        .map(|(index, _)| index)
        .collect()
}

/// Records a track's new rating on every row that shows the track, and
/// says which rows those were.
pub(crate) fn mark_rated(rows: &mut [Row], track: &TrackId, status: LikeStatus) -> Vec<usize> {
    rows.iter_mut()
        .enumerate()
        .filter_map(|(index, row)| match row.item.track_mut() {
            Some(shown) if &shown.id == track && shown.like != status => {
                shown.like = status;
                Some(index)
            }
            _ => None,
        })
        .collect()
}

/// The rows that show a track, last first, so they can be taken out one
/// by one without the places of the rest changing.
pub(crate) fn rows_showing(rows: &[Row], track: &TrackId) -> Vec<usize> {
    rows.iter()
        .enumerate()
        .rev()
        .filter(|(_, row)| matches!(row.item.track(), Some(shown) if &shown.id == track))
        .map(|(index, _)| index)
        .collect()
}

/// The rows that show any of these tracks, or any track at all where none
/// are named, as runs of rows that follow one another: the first and the
/// last of each. That is how a view is told of a change, and a long list
/// that is saved as a whole is one run.
///
/// `rows` gives each row's track, or nothing for a row that is no track.
pub(crate) fn runs_showing<'a>(
    rows: impl Iterator<Item = Option<&'a Track>>,
    tracks: Option<&[TrackId]>,
) -> Vec<(i32, i32)> {
    let wanted: Option<HashSet<&TrackId>> = tracks.map(|tracks| tracks.iter().collect());
    runs_of(rows.map(|track| {
        track.is_some_and(|track| wanted.as_ref().is_none_or(|ids| ids.contains(&track.id)))
    }))
}

/// The rows for which this says so, as runs of rows that follow one
/// another: the first and the last of each.
pub(crate) fn runs_of(rows: impl Iterator<Item = bool>) -> Vec<(i32, i32)> {
    let mut runs: Vec<(i32, i32)> = Vec::new();
    for (row, is_one) in (0_i32..).zip(rows) {
        if !is_one {
            continue;
        }
        match runs.last_mut() {
            Some((_, last)) if *last + 1 == row => *last = row,
            _ => runs.push((row, row)),
        }
    }
    runs
}

/// The track on a row, if the row is a track.
pub(crate) fn track_at(rows: &[Row], row: i32) -> Option<&Track> {
    rows.get(usize::try_from(row).ok()?)?.item.track()
}

/// The tracks to queue when the track on `row` is played: those listed
/// under the same heading, and where among them playing starts.
pub(crate) fn tracks_around(rows: &[Row], row: i32) -> Option<(Vec<Track>, usize)> {
    let at = usize::try_from(row).ok()?;
    let chosen = rows.get(at)?;
    chosen.item.track()?;
    let mut tracks = Vec::new();
    let mut start = 0;
    for (index, candidate) in rows.iter().enumerate() {
        if candidate.section != chosen.section {
            continue;
        }
        if let Some(track) = candidate.item.track() {
            if index == at {
                start = tracks.len();
            }
            tracks.push(track.clone());
        }
    }
    Some((tracks, start))
}

/// Sends the core commands, one after another, from the interface.
///
/// Failures reach the interface as an `Event::Error` from the core, so
/// they are only logged here.
pub(crate) fn send(commands: Vec<Command>) {
    let Some(context) = context::get() else {
        return;
    };
    context.runtime.spawn(async move {
        for command in commands {
            if let Err(error) = context.app.dispatch(command).await {
                tracing::warn!(%error, "command failed");
                break;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use azmusic_model::{Album, AlbumId, Category, CategoryId, ProviderId};

    use super::*;

    fn provider() -> ProviderId {
        ProviderId::new("fake").expect("valid")
    }

    fn track(raw: &str) -> Item {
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
            year: Some(2004),
            artwork: Artwork::default(),
        })
    }

    fn shelf(title: &str, items: Vec<Item>) -> Shelf {
        Shelf {
            title: title.to_owned(),
            items,
        }
    }

    /// The cards of a line, as QML reads them.
    fn cards(rows: &[Row], alike: bool) -> Vec<Value> {
        let text = cards_data(rows, 0..rows.len(), alike, CARDS_ROLE)
            .value::<QString>()
            .expect("text");
        serde_json::from_str(&text.to_string()).expect("JSON")
    }

    #[test]
    fn a_line_of_cards_hands_them_over_with_what_each_opens() {
        let mut named = album("b1");
        if let Item::Album(album) = &mut named {
            album.title = "Quotes \" and <b>".to_owned();
            album.artwork = Artwork(vec![azmusic_model::Thumbnail {
                url: "https://pictures.invalid/b1".to_owned(),
                width: Some(400),
                height: Some(400),
            }]);
        }
        let rows = rows_of(vec![shelf("For you", vec![named, show("s1")])]);
        let line = cards(&rows, false);
        assert_eq!(line.len(), 2);
        assert_eq!(line[0]["kind"], "album");
        assert_eq!(line[0]["pageId"], "fake:b1");
        assert_eq!(line[0]["title"], "Quotes \" and <b>");
        assert_eq!(line[0]["art"], "https://pictures.invalid/b1");
        // Among other kinds a card says what it is; among its own only a
        // screen reader is told.
        assert_eq!(line[0]["line"], line[0]["says"]);
        assert_eq!(line[1]["kind"], "podcast");
        let line = cards(&rows[..1], true);
        assert_eq!(line[0]["line"], "2004");
        assert_eq!(line[0]["says"], "Album \u{2022} 2004");

        let role = |role| cards_data(&rows, 1..2, true, role);
        let text = |which| role_text(&role(which));
        assert_eq!(text(role::KIND), "cards");
        assert_eq!(text(role::SECTION), "For you");
        assert_eq!(role(role::PLACE).value::<i32>(), Some(1));
        assert!(role(role::TITLE).value::<QString>().is_none());
    }

    fn role_text(value: &QVariant) -> String {
        value.value::<QString>().expect("text").to_string()
    }

    #[test]
    fn a_thing_is_the_same_whatever_has_changed_about_it() {
        let mut renamed = album("x");
        if let Item::Album(album) = &mut renamed {
            album.title = "Another name".to_owned();
        }
        assert!(is_same(&album("x"), &renamed));
        assert!(!is_same(&album("x"), &album("y")));
        assert!(!is_same(&album("x"), &track("x")), "an id is of its kind");
        assert!(is_same(&episode("e"), &episode("e")));
        assert!(is_same(&show("s"), &show("s")));
    }

    #[test]
    fn playing_a_row_queues_the_tracks_under_the_same_heading() {
        let rows = rows_of(vec![
            shelf("Top songs", vec![track("a"), album("x"), track("b")]),
            shelf("Videos", vec![track("c"), track("d")]),
        ]);
        let ids = |tracks: &[Track]| -> Vec<String> {
            tracks.iter().map(|t| t.id.raw().to_owned()).collect()
        };

        let (tracks, start) = tracks_around(&rows, 2).expect("a track");
        assert_eq!((ids(&tracks), start), (vec!["a".into(), "b".into()], 1));
        let (tracks, start) = tracks_around(&rows, 4).expect("a track");
        assert_eq!((ids(&tracks), start), (vec!["c".into(), "d".into()], 1));

        assert!(tracks_around(&rows, 1).is_none(), "an album is not played");
        assert!(tracks_around(&rows, 9).is_none());
        assert!(tracks_around(&rows, -1).is_none());
        assert!(track_at(&rows, 0).is_some());
        assert!(track_at(&rows, 1).is_none());
    }

    #[test]
    fn a_rating_is_recorded_on_each_row_that_shows_the_track() {
        let mut rows = rows_of(vec![
            shelf("Top songs", vec![track("a"), album("x"), track("b")]),
            shelf("Videos", vec![track("a")]),
        ]);
        let a = TrackId::new(provider(), "a").expect("valid");
        assert_eq!(mark_rated(&mut rows, &a, LikeStatus::Liked), [0, 3]);
        assert_eq!(data(&rows[0], LIKED_ROLE), QVariant::from(&true));
        assert_eq!(data(&rows[2], LIKED_ROLE), QVariant::from(&false));
        // Nothing changes the second time, so no row is reported.
        assert!(mark_rated(&mut rows, &a, LikeStatus::Liked).is_empty());
        // Taking the rows out starts from the end.
        assert_eq!(rows_showing(&rows, &a), [3, 0]);
        let other = TrackId::new(provider(), "zz").expect("valid");
        assert!(rows_showing(&rows, &other).is_empty());
    }

    fn episode(raw: &str) -> Item {
        let Item::Track(mut track) = track(raw) else {
            unreachable!()
        };
        track.duration = Some(std::time::Duration::from_secs(63 * 60));
        track.artists = vec![azmusic_model::ArtistRef {
            id: None,
            name: "Vale & Finch".into(),
        }];
        Item::Episode(Episode {
            track,
            published: Some("Dec 13".into()),
            description: Some("\n  What the tape heard.\n\nAnd more besides.".into()),
        })
    }

    fn show(raw: &str) -> Item {
        Item::Podcast(azmusic_model::Podcast {
            id: azmusic_model::PodcastId::new(provider(), raw).expect("valid"),
            title: "Signal and Noise".into(),
            author: Some("Vale & Finch".into()),
            description: None,
            artwork: Artwork::default(),
            subscribed: false,
        })
    }

    #[test]
    fn an_episode_is_a_track_row_with_lines_of_its_own_and_a_show_opens_a_page() {
        let mut rows = rows_of(vec![shelf(
            "Episodes",
            vec![episode("e1"), show("pc1"), episode("e2"), track("a")],
        )]);
        let said = |row: &Row, name: &str| {
            let role = match name {
                "title" => role::TITLE,
                "artists" => role::ARTISTS,
                "duration" => role::DURATION,
                "kind" => role::KIND,
                "pageId" => role::PAGE_ID,
                "trackId" => role::TRACK_ID,
                "detail" => role::DETAIL,
                _ => unreachable!(),
            };
            data(row, role)
                .value::<QString>()
                .map(|text| text.to_string())
        };
        let is = |row: &Row, name: &str, expected: &str| {
            assert_eq!(said(row, name).as_deref(), Some(expected), "{name}");
        };

        is(&rows[0], "kind", "track");
        is(&rows[0], "title", "e1");
        is(&rows[0], "artists", "Dec 13 \u{2022} Vale & Finch");
        is(&rows[0], "duration", "1 hr 3 min");
        is(&rows[0], "trackId", "fake:e1");
        is(&rows[0], "pageId", "");
        is(&rows[0], "detail", "What the tape heard.");

        is(&rows[1], "kind", "podcast");
        is(&rows[1], "title", "Signal and Noise");
        is(&rows[1], "artists", "Podcast \u{2022} Vale & Finch");
        is(&rows[1], "pageId", "fake:pc1");
        is(&rows[1], "trackId", "");
        is(&rows[1], "detail", "");
        // A song has no such line, and QML still gets text for it.
        is(&rows[3], "detail", "");

        // Playing an episode queues what is listed with it, songs and
        // episodes alike, and not the show.
        let (tracks, start) = tracks_around(&rows, 2).expect("an episode plays");
        let ids: Vec<_> = tracks.iter().map(|t| t.id.raw()).collect();
        assert_eq!((ids, start), (vec!["e1", "e2", "a"], 1));
        assert!(tracks_around(&rows, 1).is_none(), "a show is opened");
        assert!(track_at(&rows, 0).is_some());

        // And it is rated as a track is.
        let e2 = TrackId::new(provider(), "e2").expect("valid");
        assert_eq!(mark_rated(&mut rows, &e2, LikeStatus::Liked), [2]);
        assert_eq!(data(&rows[2], LIKED_ROLE), QVariant::from(&true));
        assert_eq!(rows_showing(&rows, &e2), [2]);
    }

    #[test]
    fn a_mood_or_genre_is_a_row_that_opens_a_page_and_has_a_colour() {
        let category = |raw: &str, color| Row {
            item: Item::Category(Category {
                id: CategoryId::new(provider(), raw).expect("valid"),
                title: "Chill".to_owned(),
                color,
            }),
            section: "Moods & moments".to_owned(),
        };
        let role = |row: &Row, role| data(row, role);
        let row = category("chill", Some(0xA4C5FF));
        assert_eq!(role(&row, role::KIND), text("category"));
        assert_eq!(role(&row, role::TITLE), text("Chill"));
        assert_eq!(role(&row, role::PAGE_ID), text("fake:chill"));
        assert_eq!(role(&row, role::SECTION), text("Moods & moments"));
        assert_eq!(role(&row, role::STRIPE), text("#a4c5ff"));
        // Nothing to play, and no picture.
        assert_eq!(role(&row, role::TRACK_ID), text(""));
        assert_eq!(role(&row, role::ART), text(""));
        assert!(track_at(std::slice::from_ref(&row), 0).is_none());

        // A colour is six digits whatever number came; none is no text.
        assert_eq!(color_text(Some(0x00A513)), "#00a513");
        assert_eq!(color_text(Some(0)), "#000000");
        assert_eq!(color_text(Some(0xFFA4_C5FF)), "#a4c5ff");
        assert_eq!(role(&category("plain", None), role::STRIPE), text(""));
        // Only a mood or a genre has one.
        let other = Row {
            item: album("x"),
            section: String::new(),
        };
        assert_eq!(role(&other, role::STRIPE), text(""));
    }

    #[test]
    fn a_dislike_shows_on_a_row_and_never_beside_a_like() {
        let mut rows = rows_of(vec![shelf("Songs", vec![track("a"), album("x")])]);
        let a = TrackId::new(provider(), "a").expect("valid");
        let flags = |row: &Row| (data(row, LIKED_ROLE), data(row, DISLIKED_ROLE));
        let (yes, no) = (QVariant::from(&true), QVariant::from(&false));
        assert_eq!(flags(&rows[0]), (no.clone(), no.clone()));
        assert_eq!(mark_rated(&mut rows, &a, LikeStatus::Disliked), [0]);
        assert_eq!(flags(&rows[0]), (no.clone(), yes.clone()));
        assert_eq!(mark_rated(&mut rows, &a, LikeStatus::Liked), [0]);
        assert_eq!(flags(&rows[0]), (yes, no.clone()));
        // An album is neither.
        assert_eq!(flags(&rows[1]), (no.clone(), no));
    }

    #[test]
    fn a_playlists_rows_are_found_and_renamed() {
        let playlist = |raw: &str, title: &str| {
            Item::Playlist(Playlist {
                id: PlaylistId::new(provider(), raw).expect("valid"),
                title: title.to_owned(),
                owner: None,
                track_count: None,
                artwork: Artwork::default(),
                editable: false,
            })
        };
        let mut rows = rows_of(vec![
            shelf("Playlists", vec![playlist("p1", "Evening"), track("a")]),
            shelf(
                "More",
                vec![playlist("p2", "Morning"), playlist("p1", "Evening")],
            ),
        ]);
        let p1 = PlaylistId::new(provider(), "p1").expect("valid");
        assert_eq!(rename_playlist(&mut rows, &p1, "Late evening"), [0, 3]);
        assert_eq!(
            data(&rows[3], TITLE_ROLE),
            QVariant::from(&QString::from("Late evening"))
        );
        assert_eq!(
            data(&rows[2], TITLE_ROLE),
            QVariant::from(&QString::from("Morning"))
        );
        // Nothing changes the second time, so no row is reported.
        assert!(rename_playlist(&mut rows, &p1, "Late evening").is_empty());
        // Taking the rows out starts from the end.
        assert_eq!(rows_showing_playlist(&rows, &p1), [3, 0]);
        let other = PlaylistId::new(provider(), "zz").expect("valid");
        assert!(rows_showing_playlist(&rows, &other).is_empty());
    }

    #[test]
    fn a_saved_state_has_a_word_and_a_row_that_is_no_track_has_none() {
        assert_eq!(save_word(&SaveState::No), "no");
        assert_eq!(save_word(&SaveState::Waiting), "waiting");
        assert_eq!(save_word(&SaveState::Saving), "saving");
        assert_eq!(save_word(&SaveState::Saved), "saved");
        assert_eq!(save_word(&SaveState::Failed("why".into())), "failed");

        let rows = rows_of(vec![shelf("Songs", vec![track("a"), album("x")])]);
        // With no core to ask, as here, a track is not saved.
        assert_eq!(data(&rows[0], SAVED_ROLE), text("no"));
        assert_eq!(data(&rows[1], SAVED_ROLE), text(""));
        // An episode is a track for this too.
        let rows = rows_of(vec![shelf("Episodes", vec![episode("e1")])]);
        assert_eq!(data(&rows[0], SAVED_ROLE), text("no"));
    }

    #[test]
    fn rows_to_mark_afresh_come_in_runs() {
        let rows = rows_of(vec![shelf(
            "Songs",
            vec![
                track("a"),
                track("b"),
                album("x"),
                track("a"),
                track("c"),
                track("d"),
            ],
        )]);
        let runs = |ids: Option<&[&str]>| {
            let ids: Option<Vec<TrackId>> = ids.map(|ids| {
                ids.iter()
                    .map(|id| track(id).track().expect("a track").id.clone())
                    .collect()
            });
            runs_showing(tracks_of(&rows), ids.as_deref())
        };
        assert_eq!(runs(Some(&["a"])), [(0, 0), (3, 3)]);
        assert_eq!(runs(Some(&["a", "b", "d"])), [(0, 1), (3, 3), (5, 5)]);
        assert!(runs(Some(&["elsewhere"])).is_empty());
        assert!(runs(Some(&[])).is_empty());
        // After missed events: every track, and nothing else.
        assert_eq!(runs(None), [(0, 1), (3, 5)]);
    }

    #[test]
    fn a_menus_track_is_the_one_on_its_row_or_else_the_one_with_its_id() {
        let rows = rows_of(vec![shelf(
            "Songs",
            vec![track("a"), album("x"), track("b"), track("c")],
        )]);
        let named = |row: i32, id: &str| {
            track_named(tracks_of(&rows), row, id).map(|track| track.id.raw().to_owned())
        };
        assert_eq!(named(0, "fake:a").as_deref(), Some("a"));
        assert_eq!(named(2, "fake:b").as_deref(), Some("b"));
        // The rows changed under the menu: found where it is now.
        assert_eq!(named(0, "fake:c").as_deref(), Some("c"));
        assert_eq!(named(9, "fake:a").as_deref(), Some("a"));
        assert_eq!(named(-1, "fake:b").as_deref(), Some("b"));
        // A row that is no track is passed over for the id.
        assert_eq!(named(1, "fake:b").as_deref(), Some("b"));
        // Gone, or not an id at all: nothing, never another track.
        assert_eq!(named(0, "fake:zz"), None);
        assert_eq!(named(0, ""), None);
        assert_eq!(named(0, "a"), None);
    }

    #[test]
    fn offline_commands_are_made_only_of_what_can_be_sent() {
        let Item::Track(a) = track("a") else {
            unreachable!()
        };
        assert!(save_command(Vec::new()).is_none());
        assert!(matches!(
            save_command(vec![a.clone()]),
            Some(Command::SaveTracks(tracks)) if tracks.len() == 1
        ));

        // Only an offline playlist is added to this way.
        assert!(matches!(
            offline_add_command("offline:0a1b", vec![a.clone()]),
            Some(Command::AddToOfflinePlaylist { playlist, tracks })
                if playlist.raw() == "0a1b" && tracks.len() == 1
        ));
        assert!(offline_add_command("fake:pl1", vec![a.clone()]).is_none());
        assert!(offline_add_command("", vec![a.clone()]).is_none());
        assert!(offline_add_command("offline:0a1b", Vec::new()).is_none());

        // A title is taken without the blanks around it; none is no
        // playlist. An empty playlist is one all the same.
        assert!(matches!(
            offline_new_command("  Evening ", vec![a]),
            Some(Command::CreateOfflinePlaylist { title, tracks })
                if title == "Evening" && tracks.len() == 1
        ));
        assert!(matches!(
            offline_new_command("Empty", Vec::new()),
            Some(Command::CreateOfflinePlaylist { tracks, .. }) if tracks.is_empty()
        ));
        assert!(offline_new_command("   ", Vec::new()).is_none());
    }

    #[test]
    fn a_playlists_rows_are_brought_up_to_date() {
        let playlist = |raw: &str, count: u32| Playlist {
            id: PlaylistId::new(provider(), raw).expect("valid"),
            title: raw.to_owned(),
            owner: None,
            track_count: Some(count),
            artwork: Artwork::default(),
            editable: true,
        };
        let mut rows = rows_of(vec![shelf(
            "Playlists",
            vec![
                Item::Playlist(playlist("p1", 1)),
                track("a"),
                Item::Playlist(playlist("p2", 4)),
            ],
        )]);
        let now = [playlist("p1", 2), playlist("p2", 4), playlist("p3", 9)];
        assert_eq!(refresh_playlists(&mut rows, &now), [0]);
        assert_eq!(
            data(&rows[0], SUBTITLE_ROLE),
            text("Playlist \u{2022} 2 songs")
        );
        // Nothing changes the second time, so no row is reported.
        assert!(refresh_playlists(&mut rows, &now).is_empty());
    }

    #[test]
    fn the_top_result_comes_first_under_its_own_heading() {
        let results = SearchResults {
            top: Some(album("x")),
            shelves: vec![shelf("", vec![track("a")])],
        };
        let rows = rows_of_search(results);
        assert_eq!(rows[0].section, "Top result");
        assert_eq!(rows[1].section, "");
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn a_category_is_called_what_its_source_says_its_categories_are() {
        // A music service says nothing, and has moods and genres.
        assert_eq!(category_line(None), "Moods & genres");
        assert_eq!(category_line(None), CATEGORIES);
        // A media server's are its folders.
        assert_eq!(category_line(Some("Folders".into())), "Folders");
        // With no core to ask, as in these tests, a row says the first.
        let category = Item::Category(azmusic_model::Category {
            id: "fake:chill".parse().expect("an id"),
            title: "Chill".into(),
            color: None,
        });
        assert_eq!(subtitle(&category), "Moods & genres");
    }

    #[test]
    fn lines_leave_out_what_is_missing() {
        assert_eq!(
            line([Some("Album".into()), None, Some("2004".into())]),
            "Album \u{2022} 2004"
        );
        assert_eq!(line([None, Some(String::new())]), "");
        assert_eq!(song_count(1), "1 song");
        assert_eq!(song_count(57), "57 songs");
        assert_eq!(subtitle(&album("x")), "Album \u{2022} 2004");
    }
}
