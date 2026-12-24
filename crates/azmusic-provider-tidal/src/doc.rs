// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reading Tidal's answers.
//!
//! The API speaks JSON:API: a document's `data` holds what was asked for,
//! each thing with `attributes` and `relationships`, and `included` holds
//! the things those relationships point at, once each. A relationship is
//! a list of `{type, id}` and nothing more, so reading a track means
//! looking its artists and its album up among the included.
//!
//! Rows that cannot be read are left out instead of failing the page, and
//! an enum value this code has not met is passed over: the description
//! says new ones may come at any time.

use std::collections::HashMap;
use std::time::Duration;

use azmusic_model::{
    Album, AlbumId, AlbumRef, Artist, ArtistId, ArtistRef, Artwork, Item, LikeStatus, Playlist,
    PlaylistId, ProviderId, Thumbnail, Track, TrackId,
};
use serde_json::Value;

/// Whether `raw` is an id this provider will put into a request. Tidal
/// calls its ids opaque; the ones documented are numbers and UUIDs, and
/// nothing with a `/`, a `?` or a space is ever let into an address.
pub(crate) fn is_id(raw: &str) -> bool {
    (1..=64).contains(&raw.len())
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Everything a set of answers held, by type and id.
#[derive(Debug, Default)]
pub(crate) struct Index(HashMap<(String, String), Value>);

impl Index {
    /// Takes in a document's `data` and `included`. A bare mention of a
    /// thing (its type and id alone) is not kept, and a thing met again,
    /// on a later page say, adds the relationships it now comes with to
    /// the ones it had.
    pub(crate) fn take_in(&mut self, document: &Value) {
        let primary = match &document["data"] {
            Value::Array(many) => many.iter().collect(),
            one @ Value::Object(_) => vec![one],
            _ => Vec::new(),
        };
        let included = document["included"].as_array().into_iter().flatten();
        for resource in primary.into_iter().chain(included) {
            let (Some(kind), Some(id)) = (resource["type"].as_str(), resource["id"].as_str())
            else {
                continue;
            };
            if resource.get("attributes").is_none() && resource.get("relationships").is_none() {
                continue;
            }
            let key = (kind.to_owned(), id.to_owned());
            let Some(known) = self.0.get_mut(&key) else {
                self.0.insert(key, resource.clone());
                continue;
            };
            if let Some(attributes) = resource.get("attributes") {
                known["attributes"] = attributes.clone();
            }
            for (name, relationship) in resource["relationships"].as_object().into_iter().flatten()
            {
                known["relationships"][name] = relationship.clone();
            }
        }
    }

    fn get(&self, kind: &str, id: &str) -> Option<&Value> {
        self.0.get(&(kind.to_owned(), id.to_owned()))
    }
}

/// A mention of a thing: its type and id, and what the relationship says
/// about it besides (`meta`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Mention {
    pub(crate) kind: String,
    pub(crate) id: String,
    pub(crate) meta: Value,
}

/// The mentions in a list of `{type, id}`.
pub(crate) fn mentions(list: &Value) -> Vec<Mention> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            Some(Mention {
                kind: entry["type"].as_str()?.to_owned(),
                id: entry["id"].as_str()?.to_owned(),
                meta: entry["meta"].clone(),
            })
        })
        .collect()
}

/// What one of a resource's relationships points at.
pub(crate) fn related(resource: &Value, name: &str) -> Vec<Mention> {
    mentions(&resource["relationships"][name]["data"])
}

/// The cursor for the page after this one, from a `links` object. The
/// description gives it twice: by itself, and inside the address of the
/// next page. Only the cursor is taken; the next page is asked for at the
/// address this code builds, never at one an answer names.
pub(crate) fn next_cursor(links: &Value) -> Option<String> {
    if let Some(cursor) = links["meta"]["nextCursor"].as_str() {
        return (!cursor.is_empty()).then(|| cursor.to_owned());
    }
    let next = links["next"].as_str()?;
    let url = url::Url::parse("https://tidal.invalid/")
        .and_then(|base| base.join(next))
        .ok()?;
    url.query_pairs()
        .find(|(name, _)| name == "page[cursor]")
        .map(|(_, cursor)| cursor.into_owned())
        .filter(|cursor| !cursor.is_empty())
}

/// An ISO 8601 length such as `PT3M5S`.
pub(crate) fn length(text: &str) -> Option<Duration> {
    let rest = text.strip_prefix('P')?;
    let (days, time) = match rest.split_once('T') {
        Some((days, time)) => (days, time),
        None => (rest, ""),
    };
    let mut seconds = 0f64;
    for (part, units) in [
        (days, &[('D', 86_400.0)][..]),
        (time, &[('H', 3600.0), ('M', 60.0), ('S', 1.0)][..]),
    ] {
        let mut number = String::new();
        for c in part.chars() {
            if c.is_ascii_digit() || c == '.' {
                number.push(c);
            } else {
                let (_, unit) = units.iter().find(|(letter, _)| *letter == c)?;
                seconds += number.parse::<f64>().ok()? * unit;
                number.clear();
            }
        }
        if !number.is_empty() {
            return None;
        }
    }
    Duration::try_from_secs_f64(seconds).ok()
}

/// Turns what an [`Index`] holds into azmusic's own types.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Reader<'a> {
    pub(crate) provider: &'a ProviderId,
    pub(crate) index: &'a Index,
    /// Tidal's id for the signed-in user, by which a playlist of their
    /// own is told.
    pub(crate) user: Option<&'a str>,
}

impl Reader<'_> {
    /// A title with the version Tidal keeps beside it, such as
    /// `Remastered`, the way Tidal shows the two.
    fn title(attributes: &Value) -> Option<String> {
        let title = attributes["title"].as_str()?.trim();
        if title.is_empty() {
            return None;
        }
        Some(match attributes["version"].as_str().map(str::trim) {
            Some(version) if !version.is_empty() => format!("{title} ({version})"),
            _ => title.to_owned(),
        })
    }

    /// The pictures a relationship points at. Only still images, and only
    /// addresses the interface may load.
    fn artwork(&self, resource: &Value, relationship: &str) -> Artwork {
        let mut sizes = Vec::new();
        for mention in related(resource, relationship) {
            let Some(art) = self.index.get(&mention.kind, &mention.id) else {
                continue;
            };
            if art["attributes"]["mediaType"]
                .as_str()
                .is_some_and(|media| media != "IMAGE")
            {
                continue;
            }
            for file in art["attributes"]["files"].as_array().into_iter().flatten() {
                let Some(url) = file["href"].as_str().filter(|url| is_picture_address(url)) else {
                    continue;
                };
                let side = |name: &str| {
                    file["meta"][name]
                        .as_u64()
                        .and_then(|side| u32::try_from(side).ok())
                };
                sizes.push(Thumbnail {
                    url: url.to_owned(),
                    width: side("width"),
                    height: side("height"),
                });
            }
        }
        Artwork(sizes)
    }

    fn artists(&self, resource: &Value) -> Vec<ArtistRef> {
        related(resource, "artists")
            .iter()
            .filter_map(|mention| {
                let artist = self.index.get("artists", &mention.id)?;
                Some(ArtistRef {
                    id: is_id(&mention.id)
                        .then(|| ArtistId::new(self.provider.clone(), &mention.id).ok())
                        .flatten(),
                    name: artist["attributes"]["name"].as_str()?.to_owned(),
                })
            })
            .collect()
    }

    /// A track, with its artists, its album and the album's cover as far
    /// as the answers held them.
    pub(crate) fn track(&self, id: &str) -> Option<Track> {
        let resource = self.index.get("tracks", id).filter(|_| is_id(id))?;
        let attributes = &resource["attributes"];
        let album = related(resource, "albums")
            .first()
            .and_then(|mention| self.index.get("albums", &mention.id));
        Some(Track {
            id: TrackId::new(self.provider.clone(), id).ok()?,
            title: Self::title(attributes)?,
            artists: self.artists(resource),
            album: album.and_then(|album| {
                let id = album["id"].as_str().filter(|id| is_id(id))?;
                Some(AlbumRef {
                    id: AlbumId::new(self.provider.clone(), id).ok(),
                    title: Self::title(&album["attributes"])?,
                })
            }),
            duration: attributes["duration"].as_str().and_then(length),
            artwork: album
                .map(|album| self.artwork(album, "coverArt"))
                .unwrap_or_default(),
            explicit: attributes["explicit"].as_bool().unwrap_or(false),
            like: LikeStatus::Indifferent,
        })
    }

    /// An album as a row.
    pub(crate) fn album(&self, id: &str) -> Option<Album> {
        let resource = self.index.get("albums", id).filter(|_| is_id(id))?;
        let attributes = &resource["attributes"];
        Some(Album {
            id: AlbumId::new(self.provider.clone(), id).ok()?,
            title: Self::title(attributes)?,
            artists: self.artists(resource),
            year: attributes["releaseDate"]
                .as_str()
                .and_then(|date| date.get(..4)?.parse().ok()),
            artwork: self.artwork(resource, "coverArt"),
        })
    }

    /// An artist as a row.
    pub(crate) fn artist(&self, id: &str) -> Option<Artist> {
        let resource = self.index.get("artists", id).filter(|_| is_id(id))?;
        Some(Artist {
            id: ArtistId::new(self.provider.clone(), id).ok()?,
            name: resource["attributes"]["name"].as_str()?.to_owned(),
            artwork: self.artwork(resource, "profileArt"),
        })
    }

    /// A playlist as a row. It is the user's own to change when Tidal
    /// lists them among its owners; who else owns one is not read, since
    /// that names a person.
    pub(crate) fn playlist(&self, id: &str) -> Option<Playlist> {
        let resource = self.index.get("playlists", id).filter(|_| is_id(id))?;
        let attributes = &resource["attributes"];
        let own = self.user.is_some_and(|user| {
            related(resource, "owners")
                .iter()
                .any(|owner| owner.id == user)
        });
        Some(Playlist {
            id: PlaylistId::new(self.provider.clone(), id).ok()?,
            title: attributes["name"].as_str()?.to_owned(),
            owner: None,
            track_count: attributes["numberOfItems"]
                .as_u64()
                .and_then(|count| u32::try_from(count).ok()),
            artwork: self.artwork(resource, "coverArt"),
            editable: own
                && attributes["playlistType"]
                    .as_str()
                    .is_none_or(|kind| kind == "USER"),
        })
    }

    /// The tracks among `mentions`, in order. A video, which a playlist
    /// may hold, is passed over.
    pub(crate) fn tracks(&self, mentions: &[Mention]) -> Vec<Track> {
        mentions
            .iter()
            .filter(|mention| mention.kind == "tracks")
            .filter_map(|mention| self.track(&mention.id))
            .collect()
    }

    /// Whatever `mentions` are that azmusic has a row for, in order.
    pub(crate) fn items(&self, mentions: &[Mention]) -> Vec<Item> {
        mentions
            .iter()
            .filter_map(|mention| match mention.kind.as_str() {
                "tracks" => self.track(&mention.id).map(Item::Track),
                "albums" => self.album(&mention.id).map(Item::Album),
                "artists" => self.artist(&mention.id).map(Item::Artist),
                "playlists" => self.playlist(&mention.id).map(Item::Playlist),
                _ => None,
            })
            .collect()
    }
}

/// Whether a picture's address may be handed to the interface, whose
/// `Image` would load a `file:` address as readily as any other.
fn is_picture_address(url: &str) -> bool {
    url.starts_with("https://")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn lengths_are_read_as_iso_8601_writes_them() {
        let seconds = |text: &str| length(text).map(|length| length.as_secs_f64());
        assert_eq!(seconds("PT3M5S"), Some(185.0));
        assert_eq!(seconds("PT1H2M3S"), Some(3723.0));
        assert_eq!(seconds("PT45S"), Some(45.0));
        assert_eq!(seconds("PT2M"), Some(120.0));
        assert_eq!(seconds("PT30.5S"), Some(30.5));
        assert_eq!(seconds("P1DT1S"), Some(86_401.0));
        assert_eq!(seconds("PT0S"), Some(0.0));
        for unreadable in ["", "3:05", "PT3X", "PT5", "T3M", "PTMS"] {
            assert_eq!(seconds(unreadable), None, "{unreadable:?}");
        }
    }

    #[test]
    fn ids_never_carry_what_would_change_an_address() {
        for good in ["75413016", "550e8400-e29b-41d4-a716-446655440000", "a_b"] {
            assert!(is_id(good), "{good}");
        }
        for bad in ["", "1/2", "1?x", "a b", "é", "..", &"1".repeat(65)] {
            assert!(!is_id(bad), "{bad}");
        }
    }

    #[test]
    fn the_next_page_is_named_by_its_cursor_alone() {
        assert_eq!(
            next_cursor(&json!({"self": "/x", "meta": {"nextCursor": "abc"}})),
            Some("abc".into())
        );
        assert_eq!(
            next_cursor(
                &json!({"self": "/x", "next": "/albums/1/relationships/items?include=items&page%5Bcursor%5D=c%3D2"})
            ),
            Some("c=2".into())
        );
        // An address on another host gives its cursor and nothing else.
        assert_eq!(
            next_cursor(&json!({"next": "https://elsewhere.example/x?page[cursor]=zz"})),
            Some("zz".into())
        );
        assert_eq!(next_cursor(&json!({"self": "/x"})), None);
        assert_eq!(next_cursor(&json!({"meta": {"nextCursor": ""}})), None);
        assert_eq!(next_cursor(&Value::Null), None);
    }

    #[test]
    fn a_picture_is_only_taken_from_an_https_address() {
        let provider = ProviderId::new("tidal").unwrap();
        let mut index = Index::default();
        index.take_in(&json!({
            "data": {"id": "5", "type": "artists", "attributes": {"name": "Marrow Field"},
                "relationships": {"profileArt": {"data": [{"id": "a1", "type": "artworks"}]}}},
            "included": [{"id": "a1", "type": "artworks", "attributes": {"mediaType": "IMAGE", "files": [
                {"href": "https://pictures.example/a1/640.jpg", "meta": {"width": 640, "height": 640}},
                {"href": "file:///etc/passwd", "meta": {"width": 80, "height": 80}},
                {"href": "http://pictures.example/a1/80.jpg"}
            ]}}]
        }));
        let reader = Reader {
            provider: &provider,
            index: &index,
            user: None,
        };
        let artist = reader.artist("5").unwrap();
        assert_eq!(artist.name, "Marrow Field");
        assert_eq!(artist.artwork.0.len(), 1);
        assert_eq!(artist.artwork.0[0].width, Some(640));
    }

    #[test]
    fn a_row_that_cannot_be_read_is_left_out() {
        let provider = ProviderId::new("tidal").unwrap();
        let mut index = Index::default();
        index.take_in(&json!({"data": [
            {"id": "1", "type": "tracks", "attributes": {"title": "Low Tide", "version": "Live", "duration": "PT2M", "explicit": true}},
            {"id": "2", "type": "tracks", "attributes": {"duration": "PT2M"}},
            {"id": "3/4", "type": "tracks", "attributes": {"title": "Odd"}},
            {"id": "9", "type": "videos", "attributes": {"title": "A video"}}
        ]}));
        let reader = Reader {
            provider: &provider,
            index: &index,
            user: None,
        };
        let all = mentions(&json!([
            {"id": "1", "type": "tracks"}, {"id": "2", "type": "tracks"},
            {"id": "3/4", "type": "tracks"}, {"id": "9", "type": "videos"},
            {"id": "77", "type": "tracks"}
        ]));
        let tracks = reader.tracks(&all);
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].title, "Low Tide (Live)");
        assert!(tracks[0].explicit);
        assert_eq!(tracks[0].duration, Some(Duration::from_secs(120)));
        assert_eq!(reader.items(&all).len(), 1);
    }
}
