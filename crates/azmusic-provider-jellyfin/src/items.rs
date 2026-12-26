// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Jellyfin's and Emby's items, turned into azmusic's types.
//!
//! Everything in a library of either is a `BaseItemDto`, told apart by its
//! `Type`. Nearly every field may be missing or null. A row that cannot
//! be read, or that is not music, is passed over; it does not spoil the
//! list it is in.

use std::collections::HashMap;
use std::time::Duration;

use azmusic_model::{
    Album, AlbumId, AlbumRef, Artist, ArtistId, ArtistRef, Artwork, Item, LikeStatus, LyricLine,
    Lyrics, LyricsBody, Playlist, PlaylistId, ProviderId, Thumbnail, Track, TrackId,
};
use serde::Deserialize;
use serde_json::Value;
use url::Url;

use crate::flavour::Flavour;

/// The sizes covers are offered in, in pixels. The server makes and keeps
/// whichever is asked for.
const COVER_SIZES: [u32; 3] = [120, 300, LARGEST_COVER];
pub(crate) const LARGEST_COVER: u32 = 600;

/// Where lyrics are said to come from.
const LYRICS_SOURCE: &str = "Jellyfin";

/// The kinds of item that are music.
pub(crate) const TRACK: &str = "Audio";
pub(crate) const ALBUM: &str = "MusicAlbum";
pub(crate) const ARTIST: &str = "MusicArtist";
pub(crate) const PLAYLIST: &str = "Playlist";

/// An id as azmusic keeps it: 32 hexadecimal digits in lower case. The
/// server writes one so, or with dashes, and reads both. `None` for
/// anything else, the all-zero id that stands for none included.
pub(crate) fn item_id(raw: &str) -> Option<String> {
    let id: String = raw
        .chars()
        .filter(|c| *c != '-')
        .map(|c| c.to_ascii_lowercase())
        .collect();
    (is_item_id(&id) && id.bytes().any(|b| b != b'0')).then_some(id)
}

/// Whether an id someone hands back could be one of the server's. Checked
/// before it goes into a request.
pub(crate) fn is_item_id(raw: &str) -> bool {
    raw.len() == 32
        && raw
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A length or a moment in Jellyfin's ticks: ten million to the second.
fn from_ticks(ticks: i64) -> Option<Duration> {
    u64::try_from(ticks)
        .ok()
        .map(|ticks| Duration::from_micros(ticks / 10))
}

/// A name with the id it goes by.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Named {
    name: Option<String>,
    id: Option<String>,
}

/// What an item is to the signed-in user.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub(crate) struct UserData {
    is_favorite: bool,
    /// Emby's description has this up to some version before 4.10 and
    /// then no longer.
    pub(crate) likes: Option<bool>,
}

/// One version of a track's file.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub(crate) struct Source {
    pub(crate) id: Option<String>,
    pub(crate) bitrate: Option<u32>,
    /// What kind of file it is, as an extension or several.
    pub(crate) container: Option<String>,
    media_streams: Option<Vec<Stream>>,
}

impl Source {
    /// The codec of the sound, among the cover and whatever else the file
    /// holds.
    pub(crate) fn codec(&self) -> Option<String> {
        self.media_streams
            .iter()
            .flatten()
            .find(|stream| stream.kind.as_deref() == Some("Audio"))
            .and_then(|stream| stream.codec.clone())
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct Stream {
    codec: Option<String>,
    #[serde(rename = "Type")]
    kind: Option<String>,
}

/// One item, with the fields that are used.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub(crate) struct Row {
    id: String,
    #[serde(rename = "Type")]
    pub(crate) kind: String,
    name: Option<String>,
    album: Option<String>,
    album_id: Option<String>,
    album_primary_image_tag: Option<String>,
    album_artist: Option<String>,
    album_artists: Option<Vec<Named>>,
    artists: Option<Vec<String>>,
    artist_items: Option<Vec<Named>>,
    run_time_ticks: Option<i64>,
    production_year: Option<i32>,
    child_count: Option<u32>,
    can_delete: Option<bool>,
    /// Only Emby's, and only of late.
    can_edit_items: Option<bool>,
    image_tags: Option<HashMap<String, String>>,
    user_data: Option<UserData>,
    /// Which place on a playlist this is, on a playlist's page.
    pub(crate) playlist_item_id: Option<String>,
    pub(crate) media_sources: Option<Vec<Source>>,
}

impl Row {
    /// Whether the server says that the user may delete this and does not
    /// say that they may not change it.
    pub(crate) fn may_be_changed(&self) -> bool {
        self.can_delete == Some(true) && self.can_edit_items != Some(false)
    }
}

/// Rows, the unreadable ones left out.
pub(crate) fn rows(values: Vec<Value>) -> Vec<Row> {
    values
        .into_iter()
        .filter_map(|value| match serde_json::from_value(value) {
            Ok(row) => Some(row),
            Err(_) => {
                tracing::debug!("passed over an item that could not be read");
                None
            }
        })
        .collect()
}

/// Turns rows into azmusic's types: it knows whose they are and where
/// their pictures come from.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Reader<'a> {
    pub(crate) flavour: Flavour,
    pub(crate) provider: &'a ProviderId,
    pub(crate) base: &'a Url,
}

impl Reader<'_> {
    pub(crate) fn track(&self, row: &Row) -> Option<Track> {
        if row.kind != TRACK {
            return None;
        }
        let artwork = self.own_cover(row).or_else(|| {
            let album = self.flavour.item_id(row.album_id.as_deref()?)?;
            Some(self.cover(&album, row.album_primary_image_tag.as_deref()?))
        });
        Some(Track {
            id: TrackId::new(self.provider.clone(), self.flavour.item_id(&row.id)?).ok()?,
            title: row.name.clone()?,
            artists: self.track_artists(row),
            album: row.album.clone().map(|title| AlbumRef {
                id: row
                    .album_id
                    .as_deref()
                    .and_then(|id| self.flavour.item_id(id))
                    .and_then(|id| AlbumId::new(self.provider.clone(), id).ok()),
                title,
            }),
            duration: row.run_time_ticks.and_then(from_ticks),
            artwork: artwork.unwrap_or_default(),
            // Jellyfin does not say.
            explicit: false,
            like: like(row.user_data.as_ref()),
        })
    }

    pub(crate) fn album(&self, row: &Row) -> Option<Album> {
        if row.kind != ALBUM {
            return None;
        }
        let mut artists = self.named(row.album_artists.as_deref());
        if artists.is_empty() {
            artists = match &row.album_artist {
                Some(name) => vec![unlinked(name)],
                None => self.track_artists(row),
            };
        }
        Some(Album {
            id: AlbumId::new(self.provider.clone(), self.flavour.item_id(&row.id)?).ok()?,
            title: row.name.clone()?,
            artists,
            year: row
                .production_year
                .and_then(|year| u16::try_from(year).ok())
                .filter(|year| *year > 0),
            artwork: self.own_cover(row).unwrap_or_default(),
        })
    }

    pub(crate) fn artist(&self, row: &Row) -> Option<Artist> {
        if row.kind != ARTIST {
            return None;
        }
        Some(Artist {
            id: ArtistId::new(self.provider.clone(), self.flavour.item_id(&row.id)?).ok()?,
            name: row.name.clone()?,
            artwork: self.own_cover(row).unwrap_or_default(),
        })
    }

    /// A playlist as listed. Whether it may be changed is taken from
    /// whether it may be deleted, which a list says and which comes to
    /// the same but for two cases: a playlist someone else shared for
    /// editing, and an administrator looking at someone else's. The
    /// playlist's own page asks properly.
    pub(crate) fn playlist(&self, row: &Row) -> Option<Playlist> {
        if row.kind != PLAYLIST {
            return None;
        }
        Some(Playlist {
            id: PlaylistId::new(self.provider.clone(), self.flavour.item_id(&row.id)?).ok()?,
            title: row.name.clone()?,
            owner: None,
            track_count: row.child_count,
            artwork: self.own_cover(row).unwrap_or_default(),
            editable: row.may_be_changed(),
        })
    }

    pub(crate) fn item(&self, row: &Row) -> Option<Item> {
        match row.kind.as_str() {
            TRACK => self.track(row).map(Item::Track),
            ALBUM => self.album(row).map(Item::Album),
            ARTIST => self.artist(row).map(Item::Artist),
            PLAYLIST => self.playlist(row).map(Item::Playlist),
            _ => None,
        }
    }

    pub(crate) fn items(&self, rows: &[Row]) -> Vec<Item> {
        rows.iter().filter_map(|row| self.item(row)).collect()
    }

    pub(crate) fn tracks(&self, rows: &[Row]) -> Vec<Track> {
        rows.iter().filter_map(|row| self.track(row)).collect()
    }

    /// The artists a track credits, or its album's when it credits none.
    fn track_artists(&self, row: &Row) -> Vec<ArtistRef> {
        let linked = self.named(row.artist_items.as_deref());
        if !linked.is_empty() {
            return linked;
        }
        let names: Vec<ArtistRef> = row.artists.iter().flatten().map(|n| unlinked(n)).collect();
        if !names.is_empty() {
            return names;
        }
        self.named(row.album_artists.as_deref())
    }

    fn named(&self, named: Option<&[Named]>) -> Vec<ArtistRef> {
        named
            .unwrap_or_default()
            .iter()
            .filter_map(|named| {
                Some(ArtistRef {
                    id: named
                        .id
                        .as_deref()
                        .and_then(|id| self.flavour.item_id(id))
                        .and_then(|id| ArtistId::new(self.provider.clone(), id).ok()),
                    name: named.name.clone()?,
                })
            })
            .collect()
    }

    fn own_cover(&self, row: &Row) -> Option<Artwork> {
        let tag = row.image_tags.as_ref()?.get("Primary")?;
        Some(self.cover(&self.flavour.item_id(&row.id)?, tag))
    }

    /// An item's picture. The server gives pictures to anyone who asks,
    /// so the address needs no token and must not be given one. (Emby's
    /// page on pictures asks for no token; its API description marks every
    /// request as needing one, this and those made signed out alike.) The tag
    /// changes with the picture, which is what lets it be cached.
    fn cover(&self, id: &str, tag: &str) -> Artwork {
        Artwork(
            COVER_SIZES
                .iter()
                .map(|size| {
                    let pixels = size.to_string();
                    let [width, height] = self.flavour.picture_size();
                    let url = self.flavour.endpoint(
                        self.base,
                        &["Items", id, "Images", "Primary"],
                        &[
                            (width, &pixels),
                            (height, &pixels),
                            ("quality", "90"),
                            ("tag", tag),
                        ],
                    );
                    Thumbnail {
                        url: url.into(),
                        width: Some(*size),
                        height: Some(*size),
                    }
                })
                .collect(),
        )
    }
}

/// What kind of picture this is, by how it begins. `None` for anything
/// else, whatever the server called it.
pub(crate) fn picture_ending(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\xff\xd8\xff") {
        Some("jpg")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("webp")
    } else {
        None
    }
}

fn unlinked(name: &str) -> ArtistRef {
    ArtistRef {
        id: None,
        name: name.to_owned(),
    }
}

/// A favourite is a like. Jellyfin has a thumbs-down of its own beside
/// favourites, which few of its clients show.
fn like(data: Option<&UserData>) -> LikeStatus {
    match data {
        Some(data) if data.is_favorite => LikeStatus::Liked,
        Some(data) if data.likes == Some(false) => LikeStatus::Disliked,
        _ => LikeStatus::Indifferent,
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Sung {
    text: Option<String>,
    start: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct LyricSheet {
    lyrics: Option<Vec<Sung>>,
}

impl LyricSheet {
    /// The lyrics, timed when every line has a time. `None` for a sheet
    /// with no words on it.
    ///
    /// The sheet can also carry an offset for the whole song. Which way
    /// it is meant to be applied, and whether the server has done so
    /// already, its documentation does not say, so it is left alone.
    pub(crate) fn read(self) -> Option<Lyrics> {
        let lines = self.lyrics.unwrap_or_default();
        if lines
            .iter()
            .all(|line| line.text.as_deref().unwrap_or_default().trim().is_empty())
        {
            return None;
        }
        let timed: Option<Vec<LyricLine>> = lines
            .iter()
            .map(|line| {
                Some(LyricLine {
                    start: from_ticks(line.start?)?,
                    text: line.text.clone().unwrap_or_default(),
                })
            })
            .collect();
        let body = match timed {
            Some(mut timed) => {
                timed.sort_by_key(|line| line.start);
                LyricsBody::Synced(timed)
            }
            None => LyricsBody::Plain(
                lines
                    .into_iter()
                    .map(|line| line.text.unwrap_or_default())
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
        };
        Some(Lyrics {
            body,
            source: LYRICS_SOURCE.into(),
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const ID: &str = "00000000000000000000000000000a01";

    fn with_reader<T>(work: impl FnOnce(Reader<'_>) -> T) -> T {
        let provider = ProviderId::new("jellyfin").expect("static id is valid");
        let base = Url::parse("https://music.example/jf").expect("an address");
        work(Reader {
            flavour: Flavour::Jellyfin,
            provider: &provider,
            base: &base,
        })
    }

    #[test]
    fn ids_are_kept_in_one_spelling() {
        let plain = "0123456789abcdef0123456789abcdef";
        assert_eq!(item_id(plain).as_deref(), Some(plain));
        assert_eq!(
            item_id("01234567-89AB-CDEF-0123-456789ABCDEF").as_deref(),
            Some(plain)
        );
        for bad in [
            "",
            "short",
            "00000000-0000-0000-0000-000000000000",
            "../../../../../../../../../etc/x",
        ] {
            assert_eq!(item_id(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_track_with_nothing_but_a_name_is_still_a_track() {
        let row = json!({ "Id": ID, "Type": "Audio", "Name": "Untagged", "Artists": null,
            "ImageTags": null, "UserData": null, "RunTimeTicks": null });
        let rows = rows(vec![row]);
        let track = with_reader(|reader| reader.track(&rows[0])).expect("a track");
        assert_eq!(track.title, "Untagged");
        assert!(track.artists.is_empty() && track.album.is_none());
        assert_eq!(track.artwork, Artwork::default());
        assert_eq!(track.duration, None);
    }

    #[test]
    fn a_track_without_a_picture_of_its_own_shows_its_albums() {
        let album = "00000000000000000000000000000b01";
        let rows = rows(vec![json!({ "Id": ID, "Type": "Audio", "Name": "Kelp",
            "Album": "Low Tide", "AlbumId": album, "AlbumPrimaryImageTag": "t1",
            "ImageTags": {}, "RunTimeTicks": 2_015_000_000_i64 })]);
        let track = with_reader(|reader| reader.track(&rows[0])).expect("a track");
        assert_eq!(track.duration, Some(Duration::from_millis(201_500)));
        assert_eq!(
            track.artwork.best_for(200).expect("a cover").url,
            format!(
                "https://music.example/jf/Items/{album}/Images/Primary\
                 ?fillWidth=300&fillHeight=300&quality=90&tag=t1"
            )
        );
    }

    #[test]
    fn embys_rows_are_read_with_ids_that_are_numbers() {
        let provider = ProviderId::new("emby").expect("static id is valid");
        let base = Url::parse("https://music.example/emby").expect("an address");
        let reader = Reader {
            flavour: Flavour::Emby,
            provider: &provider,
            base: &base,
        };
        let rows = rows(vec![json!({ "Id": "4711", "Type": "Audio", "Name": "Kelp",
            "Album": "Low Tide", "AlbumId": "4700", "AlbumPrimaryImageTag": "t1",
            "ArtistItems": [{ "Name": "The Paper Boats", "Id": "12" }] })]);
        let track = reader.track(&rows[0]).expect("a track");
        assert_eq!(track.id.to_string(), "emby:4711");
        let artist = track.artists[0].id.as_ref().expect("a linked artist");
        assert_eq!(artist.to_string(), "emby:12");
        assert_eq!(
            track.artwork.best_for(200).expect("a cover").url,
            "https://music.example/emby/Items/4700/Images/Primary\
             ?MaxWidth=300&MaxHeight=300&Quality=90&Tag=t1"
        );
    }

    #[test]
    fn a_playlist_is_not_to_be_changed_when_the_server_says_so() {
        let may = |value| {
            let row: Row = serde_json::from_value(value).expect("a row");
            row.may_be_changed()
        };
        assert!(may(json!({ "CanDelete": true })));
        assert!(may(json!({ "CanDelete": true, "CanEditItems": true })));
        assert!(!may(json!({ "CanDelete": true, "CanEditItems": false })));
        assert!(!may(json!({ "CanDelete": false, "CanEditItems": true })));
        assert!(!may(json!({ "CanEditItems": true })));
        assert!(!may(json!({})));
    }

    #[test]
    fn what_is_unreadable_or_not_music_is_passed_over() {
        let rows = rows(vec![
            json!("not an item"),
            json!({ "Id": 7, "Type": "Audio", "Name": "Odd" }),
            json!({ "Id": ID, "Type": "Movie", "Name": "A film" }),
            json!({ "Id": "nonsense", "Type": "Audio", "Name": "No id" }),
            json!({ "Id": ID, "Type": "Audio", "Name": "Kelp" }),
        ]);
        let items = with_reader(|reader| reader.items(&rows));
        assert_eq!(items.len(), 1);
    }

    #[test]
    fn lyrics_are_timed_only_when_every_line_is() {
        let read = |value| {
            serde_json::from_value::<LyricSheet>(value)
                .expect("a sheet")
                .read()
                .map(|lyrics| lyrics.body)
        };
        assert_eq!(
            read(json!({ "Metadata": {}, "Lyrics": [
                { "Text": "Second made-up line", "Start": 50_000_000 },
                { "Text": "First made-up line", "Start": 12_300_000 },
            ] })),
            Some(LyricsBody::Synced(vec![
                LyricLine {
                    start: Duration::from_millis(1230),
                    text: "First made-up line".into()
                },
                LyricLine {
                    start: Duration::from_secs(5),
                    text: "Second made-up line".into()
                },
            ]))
        );
        assert_eq!(
            read(json!({ "Lyrics": [{ "Text": "One" }, { "Text": "Two", "Start": null }] })),
            Some(LyricsBody::Plain("One\nTwo".into()))
        );
        assert_eq!(read(json!({ "Lyrics": [] })), None);
        assert_eq!(
            read(json!({ "Lyrics": [{ "Text": " ", "Start": 0 }] })),
            None
        );
    }
}
