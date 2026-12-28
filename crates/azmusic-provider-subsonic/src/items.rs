// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a Subsonic server lists, turned into azmusic's types.
//!
//! The API is spoken by a dozen servers, and its JSON was an XML document
//! first: a list of one may come without its brackets, an empty one as an
//! empty text or not at all, and a number as text or the other way round.
//! So a field is read by asking for what it says, whichever way it is
//! written, and a row is passed over only when it has no id or no name.

use std::collections::HashMap;
use std::time::Duration;

use azmusic_model::{
    Album, AlbumId, AlbumRef, Artist, ArtistId, ArtistRef, Artwork, Item, LikeStatus, LyricLine,
    Lyrics, LyricsBody, Playlist, PlaylistId, ProviderId, Thumbnail, Track, TrackId,
};
use serde_json::Value;

/// Where lyrics are said to come from.
const LYRICS_SOURCE: &str = "Subsonic";

/// The longest id that is taken for one, in bytes. They are made up by
/// the server and may look like anything.
const LONGEST_ID: usize = 512;

/// Whether an id someone hands back could be one of the server's.
pub(crate) fn is_item_id(raw: &str) -> bool {
    !raw.is_empty() && raw.len() <= LONGEST_ID && !raw.contains(char::is_control)
}

/// What a field says, when that is not nothing.
pub(crate) fn text(value: &Value, name: &str) -> Option<String> {
    match value.get(name)? {
        Value::String(text) if !text.trim().is_empty() => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

pub(crate) fn number(value: &Value, name: &str) -> Option<u64> {
    match value.get(name)? {
        // Some servers give a length with a fraction.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        Value::Number(number) => number
            .as_u64()
            .or_else(|| number.as_f64().filter(|n| *n >= 0.0).map(|n| n as u64)),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

fn signed_number(value: &Value, name: &str) -> Option<i64> {
    match value.get(name)? {
        #[allow(clippy::cast_possible_truncation)]
        Value::Number(number) => number
            .as_i64()
            .or_else(|| number.as_f64().map(|n| n as i64)),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

pub(crate) fn flag(value: &Value, name: &str) -> Option<bool> {
    match value.get(name)? {
        Value::Bool(flag) => Some(*flag),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}

/// What is listed under a name.
pub(crate) fn list<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    match value.get(name) {
        Some(Value::Array(items)) => items,
        Some(one) if is_one(one) => std::slice::from_ref(one),
        _ => &[],
    }
}

/// The same, taken out of the answer: a copy of a long playlist takes up
/// as much memory again.
pub(crate) fn taken(value: &mut Value, name: &str) -> Vec<Value> {
    match value.get_mut(name).map(Value::take) {
        Some(Value::Array(items)) => items,
        Some(one) if is_one(&one) => vec![one],
        _ => Vec::new(),
    }
}

/// Whether a list of one came without its brackets.
fn is_one(value: &Value) -> bool {
    value.as_object().is_some_and(|fields| !fields.is_empty())
}

fn id(value: &Value, name: &str) -> Option<String> {
    text(value, name).filter(|id| is_item_id(id))
}

/// What a row is. The API does not say in the row; it is known from the
/// list a row was in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    Song,
    Album,
    Artist,
    Playlist,
}

#[derive(Debug, Clone)]
pub(crate) struct Row {
    kind: Kind,
    pub(crate) value: Value,
}

/// What a picture belongs to.
type Owner = (Kind, String);

impl Row {
    pub(crate) fn new(kind: Kind, value: Value) -> Self {
        Self { kind, value }
    }

    /// The rows listed under a name, [`taken`] out of there.
    pub(crate) fn listed(kind: Kind, value: &mut Value, name: &str) -> Vec<Self> {
        taken(value, name)
            .into_iter()
            .map(|value| Self::new(kind, value))
            .collect()
    }

    pub(crate) fn id(&self) -> Option<String> {
        id(&self.value, "id")
    }

    /// The name something goes by. Albums have been given theirs under
    /// each of these.
    fn name(&self) -> Option<String> {
        let names: &[&str] = match self.kind {
            Kind::Song => &["title"],
            Kind::Album => &["name", "title", "album"],
            Kind::Artist | Kind::Playlist => &["name"],
        };
        names.iter().find_map(|name| text(&self.value, name))
    }

    /// Whether a song's row is one: folders and films come in the same
    /// lists.
    pub(crate) fn is_music(&self) -> bool {
        flag(&self.value, "isDir") != Some(true) && flag(&self.value, "isVideo") != Some(true)
    }

    /// Whose picture this row shows. The songs of an album share one:
    /// many servers have a cover id for every song, and fetching the same
    /// picture once for each would be most of the work of a page.
    fn owner(&self) -> Option<Owner> {
        match self.kind {
            Kind::Song => id(&self.value, "albumId")
                .map(|album| (Kind::Album, album))
                .or_else(|| Some((Kind::Song, self.id()?))),
            kind => Some((kind, self.id()?)),
        }
    }
}

/// Which cover each thing on a page shows, and where the ones that are at
/// hand are.
#[derive(Debug, Default)]
pub(crate) struct Pictures {
    covers: HashMap<Owner, String>,
    files: HashMap<String, String>,
}

impl Pictures {
    /// Goes through the rows of a page and gives, too, the ids of the
    /// covers to have at hand, each once and in the order of the page.
    pub(crate) fn wanted<'a>(rows: impl IntoIterator<Item = &'a Row>) -> (Self, Vec<String>) {
        let mut pictures = Self::default();
        let mut wanted = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for row in rows {
            let (Some(owner), Some(cover)) = (row.owner(), id(&row.value, "coverArt")) else {
                continue;
            };
            let cover = pictures.covers.entry(owner).or_insert(cover);
            if seen.insert(cover.clone()) {
                wanted.push(cover.clone());
            }
        }
        (pictures, wanted)
    }

    /// Takes in where the covers are: an address for each id.
    pub(crate) fn at(mut self, files: HashMap<String, String>) -> Self {
        self.files = files;
        self
    }

    fn of(&self, row: &Row) -> Artwork {
        let file = row
            .owner()
            .and_then(|owner| self.covers.get(&owner))
            .and_then(|cover| self.files.get(cover));
        Artwork(
            file.map(|url| Thumbnail {
                url: url.clone(),
                width: None,
                height: None,
            })
            .into_iter()
            .collect(),
        )
    }
}

/// Turns rows into azmusic's types.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Reader<'a> {
    pub(crate) provider: &'a ProviderId,
    /// Who is signed in, to tell whose a playlist is.
    pub(crate) user: &'a str,
    pub(crate) pictures: &'a Pictures,
    /// Whether the server is an Ampache, which has `readonly` the wrong
    /// way round: 8.5.0 sets it on the playlists the user may change.
    pub(crate) is_ampache: bool,
}

impl Reader<'_> {
    pub(crate) fn track(&self, row: &Row) -> Option<Track> {
        if row.kind != Kind::Song || !row.is_music() {
            return None;
        }
        let value = &row.value;
        Some(Track {
            id: TrackId::new(self.provider.clone(), row.id()?).ok()?,
            title: row.name()?,
            artists: self.artists(value),
            album: text(value, "album").map(|title| AlbumRef {
                id: id(value, "albumId")
                    .and_then(|id| AlbumId::new(self.provider.clone(), id).ok()),
                title,
            }),
            duration: number(value, "duration")
                .filter(|seconds| *seconds > 0)
                .map(Duration::from_secs),
            artwork: self.pictures.of(row),
            explicit: text(value, "explicitStatus").as_deref() == Some("explicit"),
            // A star has a date, and no star is no field.
            like: if text(value, "starred").is_some() {
                LikeStatus::Liked
            } else {
                LikeStatus::Indifferent
            },
        })
    }

    pub(crate) fn album(&self, row: &Row) -> Option<Album> {
        if row.kind != Kind::Album {
            return None;
        }
        Some(Album {
            id: AlbumId::new(self.provider.clone(), row.id()?).ok()?,
            title: row.name()?,
            artists: self.artists(&row.value),
            year: number(&row.value, "year")
                .and_then(|year| u16::try_from(year).ok())
                .filter(|year| *year > 0),
            artwork: self.pictures.of(row),
        })
    }

    pub(crate) fn artist(&self, row: &Row) -> Option<Artist> {
        if row.kind != Kind::Artist {
            return None;
        }
        Some(Artist {
            id: ArtistId::new(self.provider.clone(), row.id()?).ok()?,
            name: row.name()?,
            artwork: self.pictures.of(row),
        })
    }

    pub(crate) fn playlist(&self, row: &Row) -> Option<Playlist> {
        if row.kind != Kind::Playlist {
            return None;
        }
        let value = &row.value;
        let owner = text(value, "owner");
        Some(Playlist {
            id: PlaylistId::new(self.provider.clone(), row.id()?).ok()?,
            title: row.name()?,
            track_count: number(value, "songCount").and_then(|count| u32::try_from(count).ok()),
            artwork: self.pictures.of(row),
            // Newer servers say. Otherwise it is the owner who may, and
            // one that names no owner is taken to list the user's own:
            // the server has the last word either way.
            editable: flag(value, "readonly")
                .filter(|_| !self.is_ampache)
                .map_or_else(
                    || {
                        owner
                            .as_deref()
                            .is_none_or(|owner| owner.eq_ignore_ascii_case(self.user))
                    },
                    |readonly| !readonly,
                ),
            owner,
        })
    }

    pub(crate) fn items(&self, rows: &[Row]) -> Vec<Item> {
        rows.iter()
            .filter_map(|row| match row.kind {
                Kind::Song => self.track(row).map(Item::Track),
                Kind::Album => self.album(row).map(Item::Album),
                Kind::Artist => self.artist(row).map(Item::Artist),
                Kind::Playlist => self.playlist(row).map(Item::Playlist),
            })
            .collect()
    }

    pub(crate) fn tracks(&self, rows: &[Row]) -> Vec<Track> {
        rows.iter().filter_map(|row| self.track(row)).collect()
    }

    /// Everyone credited where the server lists them, as OpenSubsonic
    /// ones do, and otherwise the one line the API began with.
    fn artists(&self, value: &Value) -> Vec<ArtistRef> {
        let artist = |value: &Value, name_in: &str, id_in: &str| {
            Some(ArtistRef {
                name: text(value, name_in)?,
                id: id(value, id_in).and_then(|id| ArtistId::new(self.provider.clone(), id).ok()),
            })
        };
        let all: Vec<ArtistRef> = list(value, "artists")
            .iter()
            .filter_map(|one| artist(one, "name", "id"))
            .collect();
        if all.is_empty() {
            artist(value, "artist", "artistId").into_iter().collect()
        } else {
            all
        }
    }
}

/// The lyrics in a reply to `getLyricsBySongId`: the first that are timed,
/// or else the first there are. `None` for a song without any.
pub(crate) fn structured_lyrics(envelope: &Value) -> Option<Lyrics> {
    let sheets = list(envelope.get("lyricsList")?, "structuredLyrics");
    let read = |timed: bool| {
        sheets
            .iter()
            .filter(|sheet| (flag(sheet, "synced") == Some(true)) == timed)
            .find_map(|sheet| lyric_sheet(sheet, timed))
    };
    read(true).or_else(|| read(false))
}

fn lyric_sheet(sheet: &Value, timed: bool) -> Option<Lyrics> {
    let lines = list(sheet, "line");
    let words = |line: &Value| text(line, "value").unwrap_or_default();
    if lines.iter().all(|line| words(line).is_empty()) {
        return None;
    }
    // In milliseconds. More than nothing means that the lines are to
    // come sooner.
    let sooner = signed_number(sheet, "offset").unwrap_or(0);
    let starts: Option<Vec<LyricLine>> = lines
        .iter()
        .map(|line| {
            let start = signed_number(line, "start")?.saturating_sub(sooner);
            Some(LyricLine {
                start: Duration::from_millis(u64::try_from(start).unwrap_or(0)),
                text: words(line),
            })
        })
        .collect();
    let body = match starts.filter(|_| timed) {
        Some(mut lines) => {
            lines.sort_by_key(|line| line.start);
            LyricsBody::Synced(lines)
        }
        None => LyricsBody::Plain(lines.iter().map(words).collect::<Vec<_>>().join("\n")),
    };
    Some(Lyrics {
        body,
        source: LYRICS_SOURCE.into(),
    })
}

/// The lyrics in a reply to `getLyrics`, which looks for a song by its
/// artist and title. An answer that says it is for another song is not
/// taken: lyrics of another song are worse than none.
pub(crate) fn plain_lyrics(envelope: &Value, artist: &str, title: &str) -> Option<Lyrics> {
    let found = envelope.get("lyrics")?;
    let same = |name: &str, wanted: &str| {
        text(found, name).is_none_or(|got| got.trim().to_lowercase() == wanted.to_lowercase())
    };
    if !same("artist", artist.trim()) || !same("title", title.trim()) {
        return None;
    }
    Some(Lyrics {
        body: LyricsBody::Plain(text(found, "value")?),
        source: LYRICS_SOURCE.into(),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn with_reader<T>(pictures: &Pictures, work: impl FnOnce(Reader<'_>) -> T) -> T {
        let provider = ProviderId::new("subsonic").expect("static id is valid");
        work(Reader {
            provider: &provider,
            user: "robin",
            pictures,
            is_ampache: false,
        })
    }

    #[test]
    fn a_field_is_read_whichever_way_it_is_written() {
        let value = json!({ "a": 7, "b": "7", "c": 7.9, "d": "true", "e": "", "f": null, "g": -3 });
        assert_eq!(text(&value, "a").as_deref(), Some("7"));
        for name in ["a", "b", "c"] {
            assert_eq!(number(&value, name), Some(7), "{name}");
        }
        assert_eq!(flag(&value, "d"), Some(true));
        for name in ["e", "f", "none"] {
            assert_eq!(text(&value, name), None, "{name}");
            assert_eq!(number(&value, name), None, "{name}");
        }
        assert_eq!(number(&value, "g"), None);
    }

    #[test]
    fn a_list_may_be_one_thing_or_nothing() {
        let mut value = json!({ "one": { "id": 1 }, "many": [{}, {}], "none": "", "empty": {} });
        for (name, many) in [
            ("one", 1),
            ("many", 2),
            ("none", 0),
            ("empty", 0),
            ("absent", 0),
        ] {
            assert_eq!(list(&value, name).len(), many, "{name}");
            assert_eq!(taken(&mut value, name).len(), many, "{name}");
        }
    }

    #[test]
    fn what_has_no_id_or_name_or_is_not_music_is_passed_over() {
        let rows = Row::listed(
            Kind::Song,
            &mut json!({ "song": [
                { "id": "1", "title": "Kelp" },
                { "id": 2, "title": "Tide" },
                { "title": "No id" },
                { "id": "4" },
                { "id": "5", "title": "A folder", "isDir": true },
                { "id": "6", "title": "A film", "isVideo": true },
                "not a song",
            ] }),
            "song",
        );
        let tracks = with_reader(&Pictures::default(), |reader| reader.tracks(&rows));
        let titles: Vec<&str> = tracks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["Kelp", "Tide"]);
        assert!(tracks[0].artists.is_empty() && tracks[0].album.is_none());
        assert_eq!(tracks[0].duration, None);
    }

    #[test]
    fn the_songs_of_an_album_share_one_cover() {
        let song = |id: &str, album: Option<&str>, cover: Option<&str>| {
            let value = json!({ "id": id, "title": id, "albumId": album, "coverArt": cover });
            Row::new(Kind::Song, value)
        };
        let rows = [
            song("1", Some("a"), None),
            song("2", Some("a"), Some("c2")),
            song("3", Some("a"), Some("c3")),
            song("4", None, Some("c4")),
            song("5", None, None),
        ];
        let (pictures, wanted) = Pictures::wanted(&rows);
        assert_eq!(wanted, ["c2", "c4"]);
        let files = wanted
            .iter()
            .map(|id| (id.clone(), format!("file:///{id}")));
        let pictures = pictures.at(files.collect());
        let tracks = with_reader(&pictures, |reader| reader.tracks(&rows));
        let urls: Vec<Option<&str>> = tracks
            .iter()
            .map(|track| track.artwork.best_for(96).map(|t| t.url.as_str()))
            .collect();
        let (two, four) = (Some("file:///c2"), Some("file:///c4"));
        assert_eq!(urls, [two, two, two, four, None]);
    }

    #[test]
    fn who_may_edit_a_playlist() {
        for (fields, editable) in [
            (json!({ "owner": "robin" }), true),
            (json!({ "owner": "Robin" }), true),
            (json!({ "owner": "wren" }), false),
            (json!({}), true),
            (json!({ "owner": "robin", "readonly": true }), false),
            (json!({ "owner": "wren", "readonly": false }), true),
        ] {
            let mut value = fields.clone();
            value["id"] = json!("p");
            value["name"] = json!("A list");
            let row = Row::new(Kind::Playlist, value);
            let playlist = with_reader(&Pictures::default(), |reader| reader.playlist(&row));
            assert_eq!(playlist.expect("a playlist").editable, editable, "{fields}");
        }
    }

    #[test]
    fn an_ampache_says_the_wrong_way_round_who_may_edit_a_playlist() {
        // From Ampache 8.5.0, asked by the user named here.
        let mut reply = json!({ "playlist": [
            { "id": "pl-2", "name": "One", "owner": "robin", "public": true, "songCount": 2,
              "duration": 17, "created": "2026-12-26T19:39:48+00:00", "readonly": true },
            { "id": "sp-13", "name": "Song 3* (System)", "owner": "System", "public": true,
              "songCount": 0, "duration": 0, "created": "1970-01-01T00:00:00+00:00",
              "readonly": false },
        ] });
        let rows = Row::listed(Kind::Playlist, &mut reply, "playlist");
        let editable: Vec<bool> = with_reader(&Pictures::default(), |mut reader| {
            reader.is_ampache = true;
            let lists = rows.iter().filter_map(|row| reader.playlist(row));
            lists.map(|list| list.editable).collect()
        });
        assert_eq!(editable, [true, false]);
    }

    #[test]
    fn timed_lyrics_come_first_and_heed_the_offset() {
        let plain = json!({ "synced": false, "line": [{ "value": "One" }, { "value": "Two" }] });
        let timed = json!({ "synced": true, "offset": 500, "line": [
            { "start": 2000, "value": "Two" }, { "start": 100, "value": "One" },
        ] });
        let read = |sheets: Value| {
            structured_lyrics(&json!({ "lyricsList": { "structuredLyrics": sheets } }))
                .map(|lyrics| lyrics.body)
        };
        let line = |start, text: &str| LyricLine {
            start: Duration::from_millis(start),
            text: text.into(),
        };
        assert_eq!(
            read(json!([plain, timed])),
            Some(LyricsBody::Synced(vec![line(0, "One"), line(1500, "Two")]))
        );
        assert_eq!(
            read(json!([plain])),
            Some(LyricsBody::Plain("One\nTwo".into()))
        );
        // Said to be timed, with a line that is not.
        assert_eq!(
            read(json!([{ "synced": true, "line": [{ "value": "One" }] }])),
            Some(LyricsBody::Plain("One".into()))
        );
        assert_eq!(read(json!([])), None);
        assert_eq!(read(json!([{ "synced": false, "line": [] }])), None);
        assert_eq!(structured_lyrics(&json!({ "lyricsList": {} })), None);
    }

    #[test]
    fn lyrics_of_another_song_are_not_taken() {
        let read = |lyrics: Value| {
            plain_lyrics(&json!({ "lyrics": lyrics }), "The Paper Boats", "Kelp").is_some()
        };
        assert!(read(
            json!({ "artist": "the paper boats", "title": "Kelp", "value": "La" })
        ));
        assert!(read(json!({ "value": "La" })));
        assert!(!read(
            json!({ "artist": "The Paper Boats", "title": "Tide", "value": "La" })
        ));
        assert!(!read(
            json!({ "artist": "The Paper Boats", "title": "Kelp" })
        ));
        assert!(!read(json!({})));
    }
}
