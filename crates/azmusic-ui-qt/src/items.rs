// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the search results and the catalogue pages have in common: rows
//! that are a track, an album, an artist or a playlist, or a mood or genre
//! that leads to a page of playlists.
//!
//! Both lists give QML the same roles, so one row component draws either.
//!
//! A podcast is a row of a kind of its own, which opens the show's page.
//! An episode of one is a track row to QML (`kind` is `track`), so
//! everything a track row can do, an episode's can: it differs in what
//! its lines say, which [`podcast_data`] holds.

use azmusic_core::Command;
use azmusic_model::{
    Artwork, Episode, Item, LikeStatus, PlaylistId, SearchResults, Shelf, Track, TrackId,
};
use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QString, QVariant};

use crate::{context, format};

/// The width, in pixels, a row's picture is asked for at.
const ROW_ART_PX: u32 = 96;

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
/// has: what it is about.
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
        (role::DETAIL, "detail"),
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
        Item::Category(_) => "Moods & genres".to_owned(),
        Item::Podcast(podcast) => line([Some("Podcast".to_owned()), podcast.author.clone()]),
        Item::Episode(episode) => episode_line(episode),
    }
}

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
    use azmusic_model::{Album, AlbumId, Category, CategoryId, Playlist, ProviderId};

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
