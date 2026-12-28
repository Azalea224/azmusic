// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The catalogue: tracks grouped into albums and artists, and what can be
//! asked of them. It is built whole after each scan and never changed
//! after that, so every question is answered from memory.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use azmusic_model::{
    Album, AlbumId, AlbumRef, Artist, ArtistId, ArtistRef, Artwork, Item, LikeStatus, Page,
    Playlist, PlaylistId, ProviderId, SearchFilter, SearchQuery, SearchResults, Shelf, Thumbnail,
    Track, TrackId,
};
use url::Url;

use crate::cache::Art;
use crate::scan::{Folders, Inside, PlaylistFile, Record, disc_of};
use crate::tags::Tags;
use crate::text::{digest, fold, same_name};

/// How many of a kind a search for everything shows, and how many a search
/// for one kind does.
const A_FEW: usize = 20;
const MANY: usize = 200;

/// How many items a shelf of the home page has.
const ON_A_SHELF: usize = 20;

/// Shown for an album whose tracks are by different artists and which does
/// not say whose it is.
const VARIOUS: &str = "Various artists";

/// One track and what the model has no place for.
#[derive(Debug)]
pub(crate) struct Song {
    pub(crate) track: Track,
    pub(crate) path: PathBuf,
    pub(crate) bitrate_kbps: Option<u32>,
    /// When the file was last changed, in seconds.
    changed: i64,
    year: Option<u16>,
    /// Who the album is by, when the tags say so.
    album_artists: Vec<ArtistRef>,
    /// Where it comes in the library: by artist, album, disc and number.
    place: Place,
    words: Words,
}

/// Compared from top to bottom.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Place {
    /// What has no artist, and then what has no album, comes last.
    no_artist: bool,
    artist: String,
    no_album: bool,
    album: String,
    disc: u32,
    /// A track with no number comes after those that have one.
    track: u32,
    title: String,
    path: PathBuf,
}

/// What a search looks at, folded.
#[derive(Debug)]
struct Words {
    name: String,
    /// The name and everything else that finds it.
    all: String,
}

impl Words {
    fn new<'a>(name: &str, others: impl IntoIterator<Item = &'a str>) -> Self {
        let name = fold(name);
        let mut all = name.clone();
        for other in others {
            // A line of its own, so that no search matches across two.
            all.push('\n');
            all.push_str(&fold(other));
        }
        Self { name, all }
    }
}

#[derive(Debug)]
struct AlbumEntry {
    album: Album,
    songs: Vec<usize>,
    words: Words,
}

#[derive(Debug)]
struct ArtistEntry {
    artist: Artist,
    songs: Vec<usize>,
    albums: Vec<usize>,
    words: Words,
}

#[derive(Debug)]
struct PlaylistEntry {
    playlist: Playlist,
    songs: Vec<usize>,
    words: Words,
}

/// Everything in the folders.
#[derive(Debug, Default)]
pub(crate) struct Index {
    songs: Vec<Song>,
    albums: Vec<AlbumEntry>,
    artists: Vec<ArtistEntry>,
    playlists: Vec<PlaylistEntry>,
    song_at: HashMap<TrackId, usize>,
    album_at: HashMap<AlbumId, usize>,
    artist_at: HashMap<ArtistId, usize>,
    playlist_at: HashMap<PlaylistId, usize>,
}

impl Index {
    /// Groups what was read. `art` is where covers from inside files are.
    pub(crate) fn build<'a>(
        provider: &ProviderId,
        records: impl Iterator<Item = &'a Record>,
        playlists: &[PlaylistFile],
        folders: &Folders,
        art: Option<&Art>,
    ) -> Self {
        let mut songs: Vec<Song> = records
            .filter_map(|record| song(provider, record, folders, art))
            .collect();
        songs.sort_by(|a, b| a.place.cmp(&b.place));

        let albums = albums_of(&songs);
        let artists = artists_of(&songs, &albums);
        let song_at: HashMap<TrackId, usize> = places(&songs, |song| &song.track.id);
        let by_path: HashMap<&Path, usize> = songs
            .iter()
            .enumerate()
            .map(|(at, song)| (song.path.as_path(), at))
            .collect();
        let mut playlists: Vec<PlaylistEntry> = playlists
            .iter()
            .filter_map(|file| playlist(provider, file, &by_path, &songs))
            .collect();
        playlists
            .sort_by(|a, b| (&a.words.name, &a.playlist.id).cmp(&(&b.words.name, &b.playlist.id)));
        drop(by_path);

        Self {
            album_at: places(&albums, |entry| &entry.album.id),
            artist_at: places(&artists, |entry| &entry.artist.id),
            playlist_at: places(&playlists, |entry| &entry.playlist.id),
            song_at,
            songs,
            albums,
            artists,
            playlists,
        }
    }

    pub(crate) fn track_count(&self) -> usize {
        self.songs.len()
    }

    pub(crate) fn song(&self, id: &TrackId) -> Option<&Song> {
        self.song_at.get(id).map(|at| &self.songs[*at])
    }

    pub(crate) fn album(&self, id: &AlbumId) -> Option<(Album, Vec<Track>)> {
        let entry = &self.albums[*self.album_at.get(id)?];
        Some((entry.album.clone(), self.tracks(&entry.songs)))
    }

    pub(crate) fn artist(&self, id: &ArtistId) -> Option<(Artist, Page)> {
        let entry = &self.artists[*self.artist_at.get(id)?];
        let songs = entry.songs.iter().map(|at| self.track_item(*at));
        let albums = entry.albums.iter().map(|at| self.album_item(*at));
        let page = Page {
            title: entry.artist.name.clone(),
            shelves: shelves([("Songs", songs.collect()), ("Albums", albums.collect())]),
        };
        Some((entry.artist.clone(), page))
    }

    pub(crate) fn playlist(&self, id: &PlaylistId) -> Option<(Playlist, Vec<Track>)> {
        let entry = &self.playlists[*self.playlist_at.get(id)?];
        Some((entry.playlist.clone(), self.tracks(&entry.songs)))
    }

    pub(crate) fn all_tracks(&self) -> Vec<Item> {
        (0..self.songs.len())
            .map(|at| self.track_item(at))
            .collect()
    }

    pub(crate) fn all_albums(&self) -> Vec<Item> {
        (0..self.albums.len())
            .map(|at| self.album_item(at))
            .collect()
    }

    pub(crate) fn all_artists(&self) -> Vec<Item> {
        self.artists
            .iter()
            .map(|entry| Item::Artist(entry.artist.clone()))
            .collect()
    }

    pub(crate) fn all_playlists(&self) -> Vec<Item> {
        self.playlists
            .iter()
            .map(|entry| Item::Playlist(entry.playlist.clone()))
            .collect()
    }

    /// The home page. `day` decides which albums are on it: the same ones
    /// all day, and others the next.
    pub(crate) fn home(&self, day: u64) -> Page {
        let mut newest: Vec<usize> = (0..self.songs.len()).collect();
        newest.sort_by_key(|at| Reverse(self.songs[*at].changed));
        let mut seen = HashSet::new();
        let recent = newest
            .into_iter()
            .filter_map(|at| {
                // An album once, and a track that is on none as itself.
                let album = self.songs[at].track.album.as_ref();
                match album.and_then(|album| self.album_at.get(album.id.as_ref()?)) {
                    Some(album) => seen.insert(*album).then(|| self.album_item(*album)),
                    None => Some(self.track_item(at)),
                }
            })
            .take(ON_A_SHELF)
            .collect();

        let mut some: Vec<usize> = (0..self.albums.len()).collect();
        some.sort_by_cached_key(|at| {
            digest(&[
                &day.to_le_bytes(),
                self.albums[*at].album.id.raw().as_bytes(),
            ])
        });
        let some = some.into_iter().take(ON_A_SHELF);
        let playlists = self.all_playlists().into_iter().take(ON_A_SHELF);
        Page {
            title: "Home".into(),
            shelves: shelves([
                ("Recently added", recent),
                (
                    "From your albums",
                    some.map(|at| self.album_item(at)).collect(),
                ),
                ("Playlists", playlists.collect()),
            ]),
        }
    }

    pub(crate) fn search(&self, query: &SearchQuery) -> SearchResults {
        let text = fold(&query.text);
        if text.is_empty() {
            return SearchResults::default();
        }
        let most = if query.filter.is_some() { MANY } else { A_FEW };
        let wants = |kind| query.filter.is_none_or(|filter| filter == kind);
        let mut found = Vec::new();
        if wants(SearchFilter::Tracks) {
            let songs = best(&self.songs, &text, most, |song| &song.words);
            found.push((
                "Songs",
                songs.map(|song| Item::Track(song.track.clone())).collect(),
            ));
        }
        if wants(SearchFilter::Albums) {
            let albums = best(&self.albums, &text, most, |entry| &entry.words);
            found.push((
                "Albums",
                albums.map(|e| Item::Album(e.album.clone())).collect(),
            ));
        }
        if wants(SearchFilter::Artists) {
            let artists = best(&self.artists, &text, most, |entry| &entry.words);
            found.push((
                "Artists",
                artists.map(|e| Item::Artist(e.artist.clone())).collect(),
            ));
        }
        if wants(SearchFilter::Playlists) {
            let playlists = best(&self.playlists, &text, most, |entry| &entry.words);
            found.push((
                "Playlists",
                playlists
                    .map(|e| Item::Playlist(e.playlist.clone()))
                    .collect(),
            ));
        }
        SearchResults {
            top: None,
            shelves: shelves(found),
        }
    }

    fn tracks(&self, places: &[usize]) -> Vec<Track> {
        places
            .iter()
            .map(|at| self.songs[*at].track.clone())
            .collect()
    }

    fn track_item(&self, at: usize) -> Item {
        Item::Track(self.songs[at].track.clone())
    }

    fn album_item(&self, at: usize) -> Item {
        Item::Album(self.albums[at].album.clone())
    }
}

/// The entries `text` finds, the closest first and otherwise in the order
/// they are in. Every word has to be somewhere, in any order.
fn best<'a, T>(
    entries: &'a [T],
    text: &str,
    most: usize,
    words: impl Fn(&T) -> &Words,
) -> impl Iterator<Item = &'a T> {
    let mut found: Vec<(u8, &T)> = entries
        .iter()
        .filter_map(|entry| {
            let Words { name, all } = words(entry);
            if !text.split(' ').all(|word| all.contains(word)) {
                return None;
            }
            let distance = if name == text {
                0
            } else if name.starts_with(text) {
                1
            } else if name.contains(text) {
                2
            } else {
                3
            };
            Some((distance, entry))
        })
        .collect();
    found.sort_by_key(|(distance, _)| *distance);
    found.into_iter().take(most).map(|(_, entry)| entry)
}

/// The shelves that have something on them.
fn shelves(all: impl IntoIterator<Item = (&'static str, Vec<Item>)>) -> Vec<Shelf> {
    all.into_iter()
        .filter(|(_, items)| !items.is_empty())
        .map(|(title, items)| Shelf {
            title: title.into(),
            items,
        })
        .collect()
}

fn places<T, K: Clone + Eq + std::hash::Hash>(
    entries: &[T],
    id: impl Fn(&T) -> &K,
) -> HashMap<K, usize> {
    entries
        .iter()
        .enumerate()
        .map(|(at, entry)| (id(entry).clone(), at))
        .collect()
}

fn song(
    provider: &ProviderId,
    record: &Record,
    folders: &Folders,
    art: Option<&Art>,
) -> Option<Song> {
    let tags = record.tags.as_ref()?;
    let id = digest(&[b"track", record.path.as_os_str().as_bytes()]);
    let title = tags.title.clone().or_else(|| name_of(&record.path))?;
    let artists = artist_refs(provider, &tags.artists);
    let album_artists = artist_refs(provider, &tags.album_artists);
    let album = tags.album.as_ref().map(|title| AlbumRef {
        id: AlbumId::new(provider.clone(), album_key(tags, title, &record.path)).ok(),
        title: title.clone(),
    });
    let by = album_artists.first().or(artists.first());
    let place = Place {
        no_artist: by.is_none(),
        artist: by.map(|artist| fold(&artist.name)).unwrap_or_default(),
        no_album: album.is_none(),
        album: album
            .as_ref()
            .map(|album| fold(&album.title))
            .unwrap_or_default(),
        disc: tags
            .disc
            .or_else(|| disc_of(record.path.parent()?))
            .unwrap_or(1),
        track: tags.track.unwrap_or(u32::MAX),
        title: fold(&title),
        path: record.path.clone(),
    };
    let others = artists
        .iter()
        .map(|artist| artist.name.as_str())
        .chain(album.as_ref().map(|album| album.title.as_str()));
    Some(Song {
        words: Words::new(&title, others),
        track: Track {
            id: TrackId::new(provider.clone(), id).ok()?,
            title,
            artists,
            album,
            duration: tags.length_ms.map(Duration::from_millis),
            artwork: artwork(record, folders, art),
            explicit: false,
            like: LikeStatus::Indifferent,
        },
        path: record.path.clone(),
        bitrate_kbps: tags.bitrate_kbps,
        changed: record.stamp.seconds,
        year: tags.year,
        album_artists,
        place,
    })
}

/// A file's name without its ending, for one that has no title.
fn name_of(path: &Path) -> Option<String> {
    crate::text::clean(&path.file_stem()?.to_string_lossy())
}

fn artist_refs(provider: &ProviderId, names: &[String]) -> Vec<ArtistRef> {
    names
        .iter()
        .map(|name| ArtistRef {
            id: ArtistId::new(
                provider.clone(),
                digest(&[b"artist", same_name(name).as_bytes()]),
            )
            .ok(),
            name: name.clone(),
        })
        .collect()
}

/// Which album a file belongs to, worked out from that file alone: its
/// album then keeps its id whatever happens to the files around it.
///
/// An album is a title and whose it is. Where the tags do not say whose, a
/// title alone would put every "Greatest Hits" into one album, and the
/// track's own artist would take a compilation apart, so the folder stands
/// in. The discs of one album share the folder they are in.
fn album_key(tags: &Tags, title: &str, path: &Path) -> String {
    let title = same_name(title);
    if tags.album_artists.is_empty() {
        let folder = path.parent().unwrap_or(path);
        let folder = folder
            .parent()
            .filter(|_| disc_of(folder).is_some())
            .unwrap_or(folder);
        digest(&[b"album in", title.as_bytes(), folder.as_os_str().as_bytes()])
    } else {
        let by = tags
            .album_artists
            .iter()
            .map(|name| same_name(name))
            .collect::<Vec<_>>()
            .join("\n");
        digest(&[b"album by", title.as_bytes(), by.as_bytes()])
    }
}

/// The picture for a file: the one beside it or else the one inside it.
/// Only a file in one of the folders or in the provider's own cache is
/// ever named, whatever the kept index says.
fn artwork(record: &Record, folders: &Folders, art: Option<&Art>) -> Artwork {
    let beside = record.cover.clone().filter(|cover| folders.hold(cover));
    let picture = beside.or_else(|| match &record.inside {
        Inside::Kept(name) => art?.path(name),
        Inside::NotLooked | Inside::Nothing => None,
    });
    Artwork(
        picture
            .and_then(|path| file_url(&path))
            .map(|url| Thumbnail {
                url,
                width: None,
                height: None,
            })
            .into_iter()
            .collect(),
    )
}

/// A path as an address, with everything that means something in one
/// written as `%xx`, bytes that are not UTF-8 included.
pub(crate) fn file_url(path: &Path) -> Option<String> {
    Url::from_file_path(path).ok().map(String::from)
}

/// The albums, by title.
fn albums_of(songs: &[Song]) -> Vec<AlbumEntry> {
    let mut grouped: HashMap<&AlbumId, Vec<usize>> = HashMap::new();
    for (at, song) in songs.iter().enumerate() {
        if let Some(id) = song.track.album.as_ref().and_then(|a| a.id.as_ref()) {
            grouped.entry(id).or_default().push(at);
        }
    }
    let mut albums: Vec<AlbumEntry> = grouped
        .into_iter()
        .filter_map(|(id, mut places)| {
            // Not by artist, as the library is: a compilation would lose
            // the order of its tracks.
            places.sort_by_key(|at| {
                let place = &songs[*at].place;
                (place.disc, place.track, &place.title, &place.path)
            });
            let first = &songs[*places.first()?];
            let artists = album_artists(places.iter().map(|at| &songs[*at]));
            let title = first.track.album.as_ref()?.title.clone();
            Some(AlbumEntry {
                words: Words::new(&title, artists.iter().map(|artist| artist.name.as_str())),
                album: Album {
                    id: id.clone(),
                    title,
                    artists,
                    year: places.iter().find_map(|at| songs[*at].year),
                    artwork: first_artwork(&places, songs),
                },
                songs: places,
            })
        })
        .collect();
    albums.sort_by(|a, b| (&a.words.name, &a.album.id).cmp(&(&b.words.name, &b.album.id)));
    albums
}

fn album_artists<'a>(mut songs: impl Iterator<Item = &'a Song>) -> Vec<ArtistRef> {
    let Some(first) = songs.next() else {
        return Vec::new();
    };
    if !first.album_artists.is_empty() {
        return first.album_artists.clone();
    }
    let ids = |song: &'a Song| song.track.artists.iter().map(|artist| &artist.id);
    if songs.all(|song| ids(song).eq(ids(first))) {
        first.track.artists.clone()
    } else {
        vec![ArtistRef {
            id: None,
            name: VARIOUS.into(),
        }]
    }
}

fn first_artwork(places: &[usize], songs: &[Song]) -> Artwork {
    places
        .iter()
        .map(|at| &songs[*at].track.artwork)
        .find(|artwork| !artwork.0.is_empty())
        .cloned()
        .unwrap_or_default()
}

/// Everyone credited with a track or an album, by name. Nothing here has a
/// portrait, so an artist is shown by the cover of one of their tracks.
fn artists_of(songs: &[Song], albums: &[AlbumEntry]) -> Vec<ArtistEntry> {
    #[derive(Default)]
    struct Credits {
        name: String,
        songs: Vec<usize>,
        albums: Vec<usize>,
    }
    let mut credits: HashMap<&ArtistId, Credits> = HashMap::new();
    let mut seen: HashSet<(&ArtistId, usize)> = HashSet::new();
    let on_album: HashMap<usize, usize> = albums
        .iter()
        .enumerate()
        .flat_map(|(album, entry)| entry.songs.iter().map(move |song| (*song, album)))
        .collect();
    for (at, song) in songs.iter().enumerate() {
        for (artist, plays) in song
            .track
            .artists
            .iter()
            .map(|artist| (artist, true))
            .chain(song.album_artists.iter().map(|artist| (artist, false)))
        {
            let Some(id) = &artist.id else { continue };
            let credits = credits.entry(id).or_default();
            if credits.name.is_empty() {
                credits.name.clone_from(&artist.name);
            }
            if plays && credits.songs.last() != Some(&at) {
                credits.songs.push(at);
            }
            if let Some(album) = on_album.get(&at)
                && seen.insert((id, *album))
            {
                credits.albums.push(*album);
            }
        }
    }
    let mut artists: Vec<ArtistEntry> = credits
        .into_iter()
        .map(|(id, credits)| ArtistEntry {
            words: Words::new(&credits.name, []),
            artist: Artist {
                id: id.clone(),
                name: credits.name,
                artwork: credits
                    .albums
                    .iter()
                    .map(|at| &albums[*at].album.artwork)
                    .find(|artwork| !artwork.0.is_empty())
                    .cloned()
                    .unwrap_or_else(|| first_artwork(&credits.songs, songs)),
            },
            songs: credits.songs,
            albums: credits.albums,
        })
        .collect();
    artists.sort_by(|a, b| (&a.words.name, &a.artist.id).cmp(&(&b.words.name, &b.artist.id)));
    artists
}

fn playlist(
    provider: &ProviderId,
    file: &PlaylistFile,
    by_path: &HashMap<&Path, usize>,
    songs: &[Song],
) -> Option<PlaylistEntry> {
    let places: Vec<usize> = file
        .tracks
        .iter()
        .filter_map(|path| by_path.get(path.as_path()).copied())
        .collect();
    let title = file.title.clone().or_else(|| name_of(&file.path))?;
    let id = digest(&[b"playlist", file.path.as_os_str().as_bytes()]);
    Some(PlaylistEntry {
        words: Words::new(&title, []),
        playlist: Playlist {
            id: PlaylistId::new(provider.clone(), id).ok()?,
            title,
            owner: None,
            track_count: u32::try_from(places.len()).ok(),
            artwork: first_artwork(&places, songs),
            editable: false,
        },
        songs: places,
    })
}
