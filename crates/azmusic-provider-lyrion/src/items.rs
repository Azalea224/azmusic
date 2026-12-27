// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a Lyrion server lists, turned into azmusic's types, and the ids
//! that lead back.
//!
//! The server writes a number now as one and now as text, and leaves out
//! what it does not know. So a field is read by asking for what it says,
//! whichever way it is written, and a row is passed over only when it has
//! no id or no name.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use azmusic_model::{
    Album, AlbumId, AlbumRef, Artist, ArtistId, ArtistRef, Artwork, Item, LikeStatus, LyricLine,
    Lyrics, LyricsBody, Playlist, PlaylistId, ProviderId, Thumbnail, Track, TrackId,
};
use openssl::hash::{MessageDigest, hash};
use serde_json::{Map, Value};

use crate::api::hex;

/// Where lyrics are said to come from.
const LYRICS_SOURCE: &str = "Lyrion Music Server";

/// The most of a song's lyrics that is read, in bytes, and the most lines
/// they come to. The longest songs there are have some tens of kilobytes.
const MOST_OF_LYRICS: usize = 256 * 1024;
const MOST_LINES: usize = 5_000;

/// How many times one line is sung at the most. Each has a copy of the
/// words, so without an end to them a tag could fill the memory.
const MOST_TIMES: usize = 16;

/// How many digits of the digest of a song's address go into its id.
const CHECK: usize = 8;

/// The longest length that is taken for one: a hundred days.
const LONGEST: f64 = 100.0 * 24.0 * 60.0 * 60.0;

/// What a field says, when that is not nothing.
pub(crate) fn text(value: &Value, name: &str) -> Option<String> {
    match value.get(name)? {
        Value::String(text) if !text.trim().is_empty() => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// A name of the server's as it is put into a sentence of azmusic's own:
/// on one line, not long, and with nothing in it that turns the sentence
/// around.
pub(crate) fn shown(name: &str) -> String {
    const MOST: usize = 80;
    let turns = |c: char| {
        matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{2028}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}')
    };
    // Enough to choose from, however long it is.
    let plain: String = name
        .chars()
        .take(MOST * 4)
        .map(|c| if c.is_control() || turns(c) { ' ' } else { c })
        .collect();
    let plain = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    if plain.chars().count() <= MOST && name.chars().nth(MOST * 4).is_none() {
        return plain;
    }
    let cut: String = plain.chars().take(MOST).collect();
    format!("{}\u{2026}", cut.trim_end())
}

pub(crate) fn number(value: &Value, name: &str) -> Option<u64> {
    match value.get(name)? {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => digits(text.trim()),
        _ => None,
    }
}

fn duration(value: &Value, name: &str) -> Option<Duration> {
    let seconds = match value.get(name)? {
        Value::Number(number) => number.as_f64()?,
        Value::String(text) => text.trim().parse().ok()?,
        _ => return None,
    };
    (seconds > 0.0 && seconds < LONGEST)
        .then(|| Duration::try_from_secs_f64(seconds).ok())
        .flatten()
}

/// What is listed under a name.
pub(crate) fn list<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    value
        .get(name)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

/// A number written as digits and nothing else.
fn digits(text: &str) -> Option<u64> {
    text.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| text.parse().ok())
        .flatten()
}

/// What a row is, which is known from the list it was in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    Song,
    Album,
    Artist,
    Playlist,
}

impl Kind {
    /// What an id of this kind begins with.
    fn letter(self) -> char {
        match self {
            Self::Song => 't',
            Self::Album => 'l',
            Self::Artist => 'a',
            Self::Playlist => 'p',
        }
    }

    /// The number in an id of this kind, which is all of it.
    pub(crate) fn number(self, raw: &str) -> Option<u64> {
        digits(raw.strip_prefix(self.letter())?)
    }
}

/// A song's id: the server's number for it, and a few digits that go with
/// the song's own address there.
///
/// The number alone will not do. The server deals its numbers out afresh
/// when it is told to clear its library and scan again, and azmusic keeps
/// ids for longer than that: in the queue, and for good in an offline
/// playlist. The digits are how a number that has come to mean another
/// song is told, and the song is then not found instead of being another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SongId {
    pub(crate) number: u64,
    check: String,
}

impl SongId {
    pub(crate) fn read(raw: &str) -> Option<Self> {
        let (number, check) = raw.split_once('-')?;
        let is_check = check.len() == CHECK
            && check
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        is_check.then_some(Self {
            number: Kind::Song.number(number)?,
            check: check.to_owned(),
        })
    }

    fn of(row: &Row) -> Option<Self> {
        let digest = hash(MessageDigest::sha256(), row.url()?.as_bytes()).ok()?;
        Some(Self {
            number: row.number()?,
            check: hex(&digest).get(..CHECK)?.to_owned(),
        })
    }

    fn write(&self) -> String {
        format!("{}{}-{}", Kind::Song.letter(), self.number, self.check)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Row {
    kind: Kind,
    pub(crate) value: Value,
}

/// What a picture belongs to.
type Owner = (Kind, u64);

impl Row {
    pub(crate) fn new(kind: Kind, value: Value) -> Self {
        Self { kind, value }
    }

    /// The rows listed under a name.
    pub(crate) fn listed(kind: Kind, value: &Value, name: &str) -> Vec<Self> {
        list(value, name)
            .iter()
            .map(|value| Self::new(kind, value.clone()))
            .collect()
    }

    /// The song an answer to `songinfo` is about: that comes as a list
    /// with one field in each of its places.
    pub(crate) fn described(value: &Value) -> Option<Self> {
        let fields: Map<String, Value> = list(value, "songinfo_loop")
            .iter()
            .filter_map(Value::as_object)
            .flatten()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        (!fields.is_empty()).then(|| Self::new(Kind::Song, Value::Object(fields)))
    }

    pub(crate) fn is_song(&self) -> bool {
        self.kind == Kind::Song
    }

    /// The server's number for it. What a plugin brings from another
    /// service has one below nothing, and so has none here.
    pub(crate) fn number(&self) -> Option<u64> {
        number(&self.value, "id")
    }

    pub(crate) fn name(&self) -> Option<String> {
        let name = match self.kind {
            Kind::Song => "title",
            Kind::Album => "album",
            Kind::Artist => "artist",
            Kind::Playlist => "playlist",
        };
        text(&self.value, name)
    }

    /// The address the server knows a song or a playlist by, which is that
    /// of a file on the server's own disk.
    pub(crate) fn url(&self) -> Option<&str> {
        self.value.get("url").and_then(Value::as_str)
    }

    /// Whether it is a file the server has. What its plugins bring from
    /// other services is listed among the rest, and there is no fetching
    /// that from the server.
    pub(crate) fn is_local(&self) -> bool {
        number(&self.value, "remote").is_none_or(|remote| remote == 0)
            && self.url().is_some_and(|url| url.starts_with("file://"))
    }

    /// Whether a song is only a part of a file, as a cue sheet has it. Its
    /// address then ends in where the part begins and ends.
    pub(crate) fn is_part(&self) -> bool {
        self.url().is_some_and(|url| url.contains('#'))
    }

    /// Whether a playlist is one the server keeps itself, and not one a
    /// plugin has from another service.
    pub(crate) fn is_own_playlist(&self) -> bool {
        self.kind == Kind::Playlist && self.is_local() && text(&self.value, "extid").is_none()
    }

    /// Whether this is the song an id is of.
    pub(crate) fn is(&self, id: &SongId) -> bool {
        self.is_local() && SongId::of(self).as_ref() == Some(id)
    }

    /// The ending of a song's file, in lower case.
    pub(crate) fn ending(&self) -> Option<String> {
        let name = self.url()?.rsplit('/').next()?;
        let (_, ending) = name.rsplit_once('.')?;
        Some(ending.to_ascii_lowercase())
    }

    /// What a song's file is, by the name other programs give it.
    pub(crate) fn codec(&self) -> Option<String> {
        let kind = text(&self.value, "type")?;
        Some(match kind.as_str() {
            "flc" => "flac".to_owned(),
            "mp4" | "mp4x" => "aac".to_owned(),
            "alc" | "alcx" => "alac".to_owned(),
            "ops" => "opus".to_owned(),
            _ => kind,
        })
    }

    /// How many kbit/s a song's file has: it says `192kbps CBR`.
    pub(crate) fn bitrate(&self) -> Option<u32> {
        let said = text(&self.value, "bitrate")?;
        let end = said.find(|c: char| !c.is_ascii_digit())?;
        said[..end].parse().ok().filter(|bitrate| *bitrate > 0)
    }

    /// The id of its cover, by which the server hands it out. There is
    /// none for a song without a cover: asked for one all the same, the
    /// server sends a picture of a disc.
    fn cover(&self) -> Option<String> {
        ["coverid", "artwork_track_id"]
            .iter()
            .find_map(|name| text(&self.value, name))
            .filter(|id| id.len() <= 32 && id != "0" && id.bytes().all(|b| b.is_ascii_hexdigit()))
    }

    /// Whose picture this row shows. The songs of an album share one, or a
    /// file with a cover of its own in each song would be asked for as
    /// many times as there are songs.
    fn owner(&self) -> Option<Owner> {
        match self.kind {
            Kind::Song => number(&self.value, "album_id")
                .map(|album| (Kind::Album, album))
                .or_else(|| Some((Kind::Song, self.number()?))),
            kind => Some((kind, self.number()?)),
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
        let mut seen = HashSet::new();
        for row in rows {
            let (Some(owner), Some(cover)) = (row.owner(), row.cover()) else {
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
#[derive(Debug)]
pub(crate) struct Reader<'a> {
    pub(crate) provider: &'a ProviderId,
    pub(crate) pictures: Pictures,
    /// The addresses of the songs that are favourites.
    pub(crate) favourites: HashSet<String>,
}

impl Reader<'_> {
    /// An id as azmusic writes it, for all but a song.
    fn id(&self, kind: Kind, number: u64) -> (ProviderId, String) {
        (self.provider.clone(), format!("{}{number}", kind.letter()))
    }

    fn album_id(&self, number: u64) -> Option<AlbumId> {
        let (provider, raw) = self.id(Kind::Album, number);
        AlbumId::new(provider, raw).ok()
    }

    fn artist_id(&self, number: u64) -> Option<ArtistId> {
        let (provider, raw) = self.id(Kind::Artist, number);
        ArtistId::new(provider, raw).ok()
    }

    pub(crate) fn track(&self, row: &Row) -> Option<Track> {
        if row.kind != Kind::Song || !row.is_local() {
            return None;
        }
        let value = &row.value;
        // On an album of many artists the first says who made the song;
        // the others are who the album is under.
        let artists = ["trackartist", "artist", "albumartist"]
            .iter()
            .map(|role| self.artists(value, role, &format!("{role}_ids")))
            .find(|artists| !artists.is_empty())
            .unwrap_or_default();
        Some(Track {
            id: TrackId::new(self.provider.clone(), SongId::of(row)?.write()).ok()?,
            title: row.name()?,
            artists,
            album: text(value, "album").map(|title| AlbumRef {
                id: number(value, "album_id").and_then(|number| self.album_id(number)),
                title,
            }),
            duration: duration(value, "duration"),
            artwork: self.pictures.of(row),
            explicit: false,
            like: if row.url().is_some_and(|url| self.favourites.contains(url)) {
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
        let mut artists = self.artists(&row.value, "artists", "artist_ids");
        if artists.is_empty() {
            artists = self.artists(&row.value, "artist", "artist_id");
        }
        Some(Album {
            id: self.album_id(row.number()?)?,
            title: row.name()?,
            artists,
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
            id: self.artist_id(row.number()?)?,
            name: row.name()?,
            artwork: Artwork::default(),
        })
    }

    pub(crate) fn playlist(&self, row: &Row) -> Option<Playlist> {
        if row.kind != Kind::Playlist {
            return None;
        }
        let (provider, raw) = self.id(Kind::Playlist, row.number()?);
        Some(Playlist {
            id: PlaylistId::new(provider, raw).ok()?,
            title: row.name()?,
            // The server has no users, so nobody made it.
            owner: None,
            track_count: None,
            artwork: Artwork::default(),
            editable: row.is_own_playlist(),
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

    /// The artists in one field. Several come as one text with commas
    /// between them, and so does a name that has a comma in it: it is only
    /// taken apart when that gives as many names as there are ids.
    fn artists(&self, value: &Value, names: &str, ids: &str) -> Vec<ArtistRef> {
        let Some(names) = text(value, names) else {
            return Vec::new();
        };
        let ids: Vec<Option<ArtistId>> = text(value, ids)
            .unwrap_or_default()
            .split(',')
            .map(|id| digits(id.trim()).and_then(|number| self.artist_id(number)))
            .collect();
        let apart: Vec<&str> = names.split(", ").collect();
        if apart.len() == ids.len() {
            return apart
                .into_iter()
                .zip(ids)
                .map(|(name, id)| ArtistRef {
                    id,
                    name: name.to_owned(),
                })
                .collect();
        }
        // One name with commas has its id; several that cannot be told
        // apart have none.
        let mut ids = ids;
        vec![ArtistRef {
            id: if ids.len() == 1 { ids.remove(0) } else { None },
            name: names,
        }]
    }
}

/// The words in a song's own tags. They are timed when lines begin with a
/// time in brackets, as in an LRC file, and the lines without one are then
/// left out. What is beyond [`MOST_OF_LYRICS`] and [`MOST_LINES`] is not
/// read.
pub(crate) fn lyrics(words: &str) -> Option<Lyrics> {
    let words = &words[..words.floor_char_boundary(MOST_OF_LYRICS)];
    if words.trim().is_empty() {
        return None;
    }
    let mut timed: Vec<LyricLine> = words
        .lines()
        .flat_map(timed_line)
        .take(MOST_LINES)
        .collect();
    timed.sort_by_key(|line| line.start);
    let body = if timed.is_empty() {
        LyricsBody::Plain(
            words
                .lines()
                .take(MOST_LINES)
                .map(str::trim_end)
                .collect::<Vec<_>>()
                .join("\n"),
        )
    } else {
        LyricsBody::Synced(timed)
    };
    Some(Lyrics {
        body,
        source: LYRICS_SOURCE.into(),
    })
}

/// A line once for each of the times in front of it, up to [`MOST_TIMES`].
fn timed_line(line: &str) -> Vec<LyricLine> {
    let mut rest = line.trim();
    let mut starts = Vec::new();
    while let Some((time, after)) = rest
        .strip_prefix('[')
        .and_then(|inside| inside.split_once(']'))
        && let Some(start) = time_of(time)
    {
        // The rest are taken off the words all the same.
        if starts.len() < MOST_TIMES {
            starts.push(start);
        }
        rest = after.trim_start();
    }
    starts
        .into_iter()
        .map(|start| LyricLine {
            start,
            text: rest.to_owned(),
        })
        .collect()
}

/// A time such as `01:02.50`.
fn time_of(text: &str) -> Option<Duration> {
    let (minutes, seconds) = text.split_once(':')?;
    let minutes = digits(minutes).filter(|minutes| !text.starts_with(':') && *minutes < 6_000)?;
    let plain = |c: char| c.is_ascii_digit() || c == '.';
    if !seconds.starts_with(|c: char| c.is_ascii_digit()) || !seconds.chars().all(plain) {
        return None;
    }
    let seconds: f64 = seconds.parse().ok().filter(|seconds| *seconds < 60.0)?;
    Some(Duration::from_secs(minutes * 60) + Duration::try_from_secs_f64(seconds).ok()?)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn with_reader<T>(work: impl FnOnce(Reader<'_>) -> T) -> T {
        let provider = ProviderId::new("lyrion").expect("static id is valid");
        work(Reader {
            provider: &provider,
            pictures: Pictures::default(),
            favourites: HashSet::new(),
        })
    }

    fn recorded(name: &str) -> Value {
        let text = match name {
            "titles" => include_str!("fixtures/titles.json"),
            "albums" => include_str!("fixtures/albums.json"),
            "artists" => include_str!("fixtures/artists.json"),
            "playlists" => include_str!("fixtures/playlists.json"),
            "playlist-tracks" => include_str!("fixtures/playlist-tracks.json"),
            "songinfo" => include_str!("fixtures/songinfo.json"),
            other => panic!("there is no recording of {other}"),
        };
        serde_json::from_str(text).expect("a recording is JSON")
    }

    #[test]
    fn reads_songs_as_the_server_lists_them() {
        let rows = Row::listed(Kind::Song, &recorded("titles"), "titles_loop");
        let tracks = with_reader(|reader| reader.tracks(&rows));
        assert_eq!(tracks.len(), rows.len());
        let find = |title: &str| {
            let mut found = tracks.iter().filter(|track| track.title == title);
            found.next().unwrap_or_else(|| panic!("{title} is there"))
        };
        let artists = |title: &str| -> Vec<(String, Option<String>)> {
            let artists = find(title).artists.iter();
            artists
                .map(|a| (a.name.clone(), a.id.as_ref().map(|id| id.raw().to_owned())))
                .collect()
        };
        let one = |name: &str, id: &str| (name.to_owned(), Some(id.to_owned()));
        assert_eq!(artists("Kelp Garden"), [one("The Paper Boats", "a5")]);
        // Two people, whom the server puts in either order, and one with a
        // comma in the name.
        assert_eq!(
            artists("Two Voices"),
            [one("Bo Pike", "a9"), one("Nell Orr", "a8")]
        );
        assert_eq!(artists("Comma Song"), [one("Marsh, Reed", "a10")]);
        // Who made the song, not whom the album is under.
        assert_eq!(artists("Two Rivers"), [one("Wren Ashby", "a3")]);

        let rivers = find("Two Rivers");
        assert_eq!(rivers.duration, Some(Duration::from_millis(5_041)));
        let album = rivers.album.as_ref().expect("an album");
        assert_eq!(album.title, "A Mixed Shore");
        assert_eq!(album.id.as_ref().map(AlbumId::raw), Some("l1"));
        assert!(rivers.id.raw().starts_with("t1-"));
        // Only one of these is a part of a longer file.
        let parts: Vec<Option<String>> = rows
            .iter()
            .filter(|row| row.is_part())
            .map(Row::name)
            .collect();
        assert_eq!(parts, [Some("Low Half".to_owned())]);
    }

    #[test]
    fn says_what_a_songs_file_is() {
        let rows = Row::listed(Kind::Song, &recorded("titles"), "titles_loop");
        let of = |title: &str| {
            let row = rows
                .iter()
                .find(|row| row.name().as_deref() == Some(title))
                .expect("it is there");
            (row.codec(), row.bitrate(), row.ending())
        };
        let what = |codec: &str, bitrate, ending: &str| {
            (Some(codec.to_owned()), bitrate, Some(ending.to_owned()))
        };
        assert_eq!(of("Two Rivers"), what("mp3", Some(321), "mp3"));
        assert_eq!(of("Third Shore"), what("aac", Some(68), "m4a"));
        assert_eq!(of("Kelp Garden").0.as_deref(), Some("flac"));
    }

    #[test]
    fn reads_albums_and_artists_as_the_server_lists_them() {
        let rows = Row::listed(Kind::Album, &recorded("albums"), "albums_loop");
        let albums: Vec<Album> =
            with_reader(|reader| rows.iter().filter_map(|row| reader.album(row)).collect());
        assert_eq!(albums.len(), rows.len());
        let low_tide = albums
            .iter()
            .find(|album| album.title == "Low Tide")
            .expect("it is there");
        assert_eq!((low_tide.id.raw(), low_tide.year), ("l3", Some(2019)));
        assert_eq!(low_tide.artists[0].name, "The Paper Boats");
        // A year of 0 is none.
        assert!(albums.iter().any(|album| album.year.is_none()));
        // Only one has a cover, whose id is for the server alone.
        let (_, wanted) = Pictures::wanted(&rows);
        assert_eq!(wanted, ["4b64740f"]);

        let rows = Row::listed(Kind::Artist, &recorded("artists"), "artists_loop");
        let artists = with_reader(|reader| reader.items(&rows));
        assert_eq!(artists.len(), rows.len());
    }

    #[test]
    fn a_playlist_of_the_servers_own_can_be_edited() {
        let mut rows = Row::listed(Kind::Playlist, &recorded("playlists"), "playlists_loop");
        assert_eq!(rows.len(), 3);
        for row in &rows {
            let playlist = with_reader(|reader| reader.playlist(row)).expect("a playlist");
            assert!(playlist.editable, "{}", playlist.title);
        }
        // What a plugin brings along is not the server's to change.
        rows[0].value["remote"] = json!(1);
        rows[1].value["extid"] = json!("service:1");
        rows[2].value["url"] = json!("service://playlist/1");
        assert!(rows.iter().all(|row| !row.is_own_playlist()));
    }

    #[test]
    fn a_song_of_another_service_is_left_out_of_a_playlist() {
        let rows = Row::listed(
            Kind::Song,
            &recorded("playlist-tracks"),
            "playlisttracks_loop",
        );
        assert_eq!(rows.len(), 3);
        let tracks = with_reader(|reader| reader.tracks(&rows));
        let titles: Vec<&str> = tracks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["Salt & Rope", "Harbour Lights"]);
    }

    #[test]
    fn reads_what_is_said_about_one_song() {
        let row = Row::described(&recorded("songinfo")).expect("a song");
        let track = with_reader(|reader| reader.track(&row)).expect("a track");
        assert_eq!(track.title, "Two Voices");
        assert_eq!(track.artist_line(), "Nell Orr, Bo Pike");
        let words = text(&row.value, "lyrics").expect("it has words");
        let plain = LyricsBody::Plain("A made-up line\nAnd another".into());
        assert_eq!(lyrics(&words).expect("lyrics").body, plain);
        assert!(Row::described(&json!({})).is_none());
    }

    #[test]
    fn an_id_is_a_letter_and_digits() {
        assert_eq!(Kind::Album.number("l12"), Some(12));
        for raw in [
            "",
            "l",
            "12",
            "a12",
            "l-1",
            "l+1",
            "l1 ",
            "l1/x",
            "l99999999999999999999",
        ] {
            assert_eq!(Kind::Album.number(raw), None, "{raw:?}");
        }
        let id = SongId::read("t5-1f2e3d4c").expect("an id");
        assert_eq!((id.number, id.write().as_str()), (5, "t5-1f2e3d4c"));
        for raw in [
            "t5",
            "t5-",
            "t5-1f2e3d4",
            "t5-1F2E3D4C",
            "t-1f2e3d4c",
            "5-1f2e3d4c",
            "t5-../../xx",
        ] {
            assert_eq!(SongId::read(raw), None, "{raw:?}");
        }
    }

    #[test]
    fn a_number_that_means_another_song_is_noticed() {
        let song = |id: u64, url: &str| {
            Row::new(Kind::Song, json!({ "id": id, "title": "x", "url": url }))
        };
        let before = SongId::of(&song(5, "file:///music/a.flac")).expect("an id");
        assert!(song(5, "file:///music/a.flac").is(&before));
        assert!(!song(5, "file:///music/b.flac").is(&before));
        assert!(!song(6, "file:///music/a.flac").is(&before));
    }

    #[test]
    fn a_field_is_read_whichever_way_it_is_written() {
        let value = json!({ "a": 7, "b": "7", "c": 7.5, "d": "7.5", "e": "", "f": null, "g": -3,
            "h": "-3", "i": 0, "j": 1e300 });
        assert_eq!(text(&value, "a").as_deref(), Some("7"));
        for name in ["a", "b"] {
            assert_eq!(number(&value, name), Some(7), "{name}");
        }
        for name in ["c", "d"] {
            assert_eq!(duration(&value, name), Some(Duration::from_millis(7_500)));
        }
        for name in ["e", "f", "g", "h", "none"] {
            assert_eq!(number(&value, name), None, "{name}");
        }
        for name in ["e", "g", "h", "i", "j"] {
            assert_eq!(duration(&value, name), None, "{name}");
        }
    }

    #[test]
    fn names_that_cannot_be_told_apart_stay_together() {
        let read = |names: &str, ids: &str| {
            let value = json!({ "artist": names, "artist_ids": ids });
            with_reader(|reader| reader.artists(&value, "artist", "artist_ids"))
                .into_iter()
                .map(|artist| (artist.name, artist.id.is_some()))
                .collect::<Vec<_>>()
        };
        let one = |name: &str, linked| (name.to_owned(), linked);
        assert_eq!(read("A, B", "1,2"), [one("A", true), one("B", true)]);
        assert_eq!(read("A, B", "1, 2"), [one("A", true), one("B", true)]);
        assert_eq!(read("A, B", "1"), [one("A, B", true)]);
        assert_eq!(read("A, B, C", "1,2"), [one("A, B, C", false)]);
        assert_eq!(read("A", ""), [one("A", false)]);
        assert!(read("", "1").is_empty());
    }

    #[test]
    fn words_with_times_are_timed() {
        let line = |start, text: &str| LyricLine {
            start: Duration::from_millis(start),
            text: text.into(),
        };
        let body = |words: &str| lyrics(words).map(|lyrics| lyrics.body);
        assert_eq!(
            body("[ar:Nobody]\r\n[00:02.50][00:09]And another\r\n[00:01.00] A made-up line"),
            Some(LyricsBody::Synced(vec![
                line(1_000, "A made-up line"),
                line(2_500, "And another"),
                line(9_000, "And another"),
            ]))
        );
        let plain = "[Chorus]\nA made-up line [00:01]\n[1:]x\n[:01]y\n[00:-1]z\n[00:61]w";
        assert_eq!(body(plain), Some(LyricsBody::Plain(plain.into())));
        assert_eq!(body(" \n "), None);
    }

    #[test]
    fn a_name_in_a_sentence_is_plain_and_short() {
        assert_eq!(shown("Half  a\r\nsong"), "Half a song");
        assert_eq!(shown("a \u{202e}gnos\u{7} \u{2066}b"), "a gnos b");
        assert_eq!(shown(&"\u{e9}".repeat(80)), "\u{e9}".repeat(80));
        let cut = format!("{}\u{2026}", "\u{e9}".repeat(80));
        for long in [81, 10_000] {
            assert_eq!(shown(&"\u{e9}".repeat(long)), cut);
        }
    }

    #[test]
    fn no_lyrics_are_without_end() {
        let timed = |words: &str| match lyrics(words).map(|lyrics| lyrics.body) {
            Some(LyricsBody::Synced(lines)) => lines,
            other => panic!("they are timed, not {other:?}"),
        };
        // A line sung more often than any is.
        let lines = timed(&format!("{}La", "[00:01]".repeat(1_000)));
        assert_eq!(lines.len(), MOST_TIMES);
        assert!(lines.iter().all(|line| line.text == "La"));
        // Many lines, timed and not.
        assert_eq!(timed(&"[0:1]\n".repeat(20_000)).len(), MOST_LINES);
        let plain = |words: &str| match lyrics(words).map(|lyrics| lyrics.body) {
            Some(LyricsBody::Plain(text)) => text,
            other => panic!("they are not timed: {other:?}"),
        };
        assert_eq!(plain(&"a\n".repeat(20_000)).lines().count(), MOST_LINES);
        // Long ones, which end between two letters.
        let long = plain(&format!("a{}", "\u{e9}".repeat(MOST_OF_LYRICS)));
        assert_eq!(long.len(), MOST_OF_LYRICS - 1);
        let long = timed(&format!("[0:1][0:2]{}", "a".repeat(2 * MOST_OF_LYRICS)));
        assert!(long.iter().all(|line| line.text.len() < MOST_OF_LYRICS));
    }
}
