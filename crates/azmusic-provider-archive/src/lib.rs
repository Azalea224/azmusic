// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Internet Archive provider: concerts and netlabel releases that were
//! put at archive.org to be listened to.
//!
//! - **Two collections and nothing else**: the Live Music Archive
//!   (`etree`), whose bands gave their word, and the netlabels
//!   (`netlabels`). The owner chose them on 2026-12-26, since rights
//!   differ item by item in the rest. It is enforced twice: a search can
//!   only be made inside them (`query`), and no track is handed out but
//!   from an item whose own description names one of them (`items`),
//!   whatever id was asked for.
//! - An item is an album and its recordings are the tracks. Each is there
//!   in several formats, of which one is picked (`items::Format`). A band's
//!   collection in the Live Music Archive is an artist. A label's is not:
//!   it is not who made the music.
//! - A track's id is the item's identifier and a digest of the name of the
//!   file it was put there as. It says nothing a request is made from but
//!   the identifier; the file is looked up in the item's description.
//! - **Some items are for listening only**, at the band's wish. They play
//!   and are never saved, and the user is told why.
//! - Nobody signs in. Requests say they are azmusic's (`http`).
//! - What describes an item is kept for ten minutes, so that a concert
//!   played through is asked about a few times and not once a track.
//!
//! The replies' shapes were read off a handful of real ones on 2026-12-26;
//! the tests run against a stand-in that gives trimmed copies of them.
//!
//! azmusic is not affiliated with or endorsed by the Internet Archive.

mod http;
mod items;
mod query;
mod save;
#[cfg(test)]
mod tests;

use std::cmp::Reverse;
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use async_trait::async_trait;
use azmusic_model::{
    Album, AlbumId, AlbumRef, Artist, ArtistId, ArtistRef, Artwork, Item, LikeStatus, Page,
    Playlist, PlaylistId, ProviderId, SearchFilter, SearchQuery, SearchResults, Shelf, Thumbnail,
    Track, TrackId,
};
use azmusic_provider::{
    Capabilities, Capability, LibrarySection, LinkTarget, Playback, Provider, ProviderError,
    ResolveOptions, Result, SaveTarget, SavedFile, SourceKind, StreamDescriptor,
};
use tokio::time::Instant;
use url::Url;

use http::{Http, Picture};
use items::{Collection, Described, Found, Kind, Listed, Recording, Refusal, Song};
use query::{Order, Part, Query};
use save::{Limits, Workplace};

/// The provider's id, which begins every id it gives out.
pub const PROVIDER_ID: &str = "archive";

/// How many descriptions of items are kept, and for how long.
const MOST_KEPT: usize = 16;
/// A cover larger than this is fetched for each song it is saved with.
const MOST_COVER_KEPT: usize = 1024 * 1024;
const KEPT_FOR: Duration = Duration::from_secs(10 * 60);

/// How many rows a search shows of each kind.
const BANDS_FOUND: u16 = 10;
const ITEMS_FOUND: u16 = 40;

/// The home page's two requests, and the most a shelf shows of either.
const HOME_ROWS: u16 = 100;
const HOME_SHELF: usize = 20;

/// How much of a band's collection its page shows. The largest hold many
/// thousand concerts; the rest of those is found by searching.
const MOST_CONCERTS: u16 = 500;
const MOST_PLAYED: u16 = 12;

/// One kept description.
#[derive(Debug)]
struct Kept {
    recording: Arc<Recording>,
    since: Instant,
}

/// The Internet Archive's live music and netlabels.
#[derive(Debug)]
pub struct ArchiveProvider {
    id: ProviderId,
    http: Http,
    /// The descriptions read lately, the newest last.
    kept: Mutex<VecDeque<Kept>>,
    /// The cover saved with a song last, and whose it is: the songs of a
    /// recording are saved one after another, and each has the same one.
    cover: Mutex<Option<(String, Picture)>>,
    limits: Limits,
}

impl ArchiveProvider {
    /// A provider that asks archive.org. It asks nothing until it is asked
    /// something. Fails only when the system's encryption library cannot
    /// be used.
    pub fn new() -> Result<Self> {
        Self::with(Http::new()?)
    }

    fn with(http: Http) -> Result<Self> {
        Ok(Self {
            id: ProviderId::new(PROVIDER_ID)
                .map_err(|error| ProviderError::Other(error.to_string()))?,
            http,
            kept: Mutex::default(),
            cover: Mutex::default(),
            limits: Limits::default(),
        })
    }

    fn kept(&self) -> MutexGuard<'_, VecDeque<Kept>> {
        self.kept
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// An item's description, checked to be in one of the two collections.
    /// This is the only way to one.
    async fn recording(&self, identifier: &str) -> Result<Arc<Recording>> {
        if !items::is_identifier(identifier) {
            return Err(refused(Refusal::Missing));
        }
        {
            let mut kept = self.kept();
            kept.retain(|kept| kept.since.elapsed() < KEPT_FOR);
            if let Some(found) = kept
                .iter()
                .find(|kept| kept.recording.identifier == identifier)
            {
                return Ok(found.recording.clone());
            }
        }
        let url = self.http.address(["metadata", identifier]);
        let described: Described = self.http.json(url).await?;
        let recording = Arc::new(Recording::read(identifier, described).map_err(refused)?);
        let mut kept = self.kept();
        kept.retain(|kept| kept.recording.identifier != identifier);
        if kept.len() >= MOST_KEPT {
            kept.pop_front();
        }
        kept.push_back(Kept {
            recording: recording.clone(),
            since: Instant::now(),
        });
        Ok(recording)
    }

    /// A track by its id: the item it is in, and which of its songs.
    async fn find(&self, track: &TrackId) -> Result<(Arc<Recording>, Song)> {
        let missing = || ProviderError::NotFound(track.to_string());
        let raw = self.own(track.provider(), track.raw())?;
        let (identifier, key) = items::split_track(raw).ok_or_else(missing)?;
        let recording = self.recording(identifier).await?;
        let song = recording.song(key).ok_or_else(missing)?.clone();
        Ok((recording, song))
    }

    /// The provider's own part of an id, if it is one of its own.
    fn own<'a>(&self, provider: &ProviderId, raw: &'a str) -> Result<&'a str> {
        if *provider == self.id {
            Ok(raw)
        } else {
            Err(ProviderError::NotFound(format!("{provider}:{raw}")))
        }
    }

    async fn ask(&self, query: &Query) -> Result<Vec<Listed>> {
        let mut url = self.http.address(["advancedsearch.php"]);
        url.query_pairs_mut().extend_pairs(query.pairs());
        let found: Found = self.http.json(url).await?;
        Ok(found.rows())
    }

    /// As [`Self::ask`], for a search that may have no words in it.
    async fn ask_if(&self, query: Option<Query>) -> Result<Vec<Listed>> {
        match query {
            Some(query) => self.ask(&query).await,
            None => Ok(Vec::new()),
        }
    }

    /// The archive's own picture of an item, at the one address it has for
    /// any. An item without a picture gets the archive's stand-in for one.
    fn picture(&self, identifier: &str) -> Url {
        self.http.address(["services", "img", identifier])
    }

    /// The picture to save with a song of an item: the one fetched for
    /// the song before when that was of the same item, and else asked
    /// for. One that could not be had is asked for again with the next
    /// song, and a large one is not kept.
    async fn cover_of(&self, identifier: &str) -> Option<Picture> {
        let lock = || self.cover.lock().unwrap_or_else(|gone| gone.into_inner());
        if let Some((whose, picture)) = &*lock()
            && whose == identifier
        {
            return Some(picture.clone());
        }
        let picture = self.http.picture(self.picture(identifier)).await;
        *lock() = picture
            .clone()
            .filter(|(bytes, _)| bytes.len() <= MOST_COVER_KEPT)
            .map(|picture| (identifier.to_owned(), picture));
        picture
    }

    fn artwork(&self, identifier: &str) -> Artwork {
        Artwork(vec![Thumbnail {
            url: self.picture(identifier).into(),
            width: None,
            height: None,
        }])
    }

    /// Where a song's file is: the archive's lasting address for it, and
    /// not that of the machine it leads to. "We move items to new servers
    /// all the time", says the archive, and asking it for the machine
    /// would be one more request for each song.
    fn address(&self, recording: &Recording, song: &Song) -> Url {
        self.http.address(
            ["download", recording.identifier.as_str()]
                .into_iter()
                .chain(items::parts_of(song)),
        )
    }

    /// Who made something. A link to a band is given where its collection
    /// is known.
    fn credits(&self, names: &[String], band: Option<&str>) -> Vec<ArtistRef> {
        names
            .iter()
            .enumerate()
            .map(|(place, name)| ArtistRef {
                id: band
                    .filter(|_| place == 0)
                    .and_then(|band| ArtistId::new(self.id.clone(), band).ok()),
                name: name.clone(),
            })
            .collect()
    }

    fn track_of(&self, recording: &Recording, song: &Song) -> Option<Track> {
        let raw = format!("{}/{}", recording.identifier, song.key);
        Some(Track {
            id: TrackId::new(self.id.clone(), raw).ok()?,
            title: song.title.clone(),
            artists: self.credits(&song.artists, recording.band.as_deref()),
            album: Some(AlbumRef {
                id: AlbumId::new(self.id.clone(), recording.identifier.as_str()).ok(),
                title: recording.title.clone(),
            }),
            duration: song.length,
            artwork: self.artwork(&recording.identifier),
            explicit: false,
            like: LikeStatus::Indifferent,
        })
    }

    /// A row of a search. `band` is the band whose page it is for.
    fn item(&self, row: Listed, band: Option<&str>) -> Option<Item> {
        let artwork = self.artwork(&row.identifier);
        Some(match row.kind {
            Kind::Band => Item::Artist(Artist {
                id: ArtistId::new(self.id.clone(), row.identifier).ok()?,
                name: row.title,
                artwork,
            }),
            Kind::Concert | Kind::Release => Item::Album(Album {
                id: AlbumId::new(self.id.clone(), row.identifier).ok()?,
                title: row.title,
                artists: self.credits(&row.creators, band),
                year: row.year,
                artwork,
            }),
        })
    }

    /// A shelf of rows, if there are any.
    fn shelf(
        &self,
        title: impl Into<String>,
        rows: impl IntoIterator<Item = Listed>,
        band: Option<&str>,
    ) -> Option<Shelf> {
        let items: Vec<Item> = rows
            .into_iter()
            .filter_map(|row| self.item(row, band))
            .collect();
        (!items.is_empty()).then(|| Shelf {
            title: title.into(),
            items,
        })
    }
}

/// Why an item was not opened, in words for the user.
fn refused(refusal: Refusal) -> ProviderError {
    ProviderError::NotFound(
        match refusal {
            Refusal::Missing => "the Internet Archive has nothing by that name",
            Refusal::Elsewhere => {
                "azmusic opens only concerts of the Live Music Archive and releases of the \
                 netlabels at the Internet Archive"
            }
        }
        .into(),
    )
}

/// What is said in place of saving from an item that is for listening
/// only.
fn stream_only() -> ProviderError {
    ProviderError::NotForSaving(
        "The Internet Archive offers this recording for listening only, so azmusic does not save \
         it."
        .into(),
    )
}

#[async_trait]
impl Provider for ArchiveProvider {
    fn id(&self) -> &ProviderId {
        &self.id
    }

    fn display_name(&self) -> &str {
        "Internet Archive"
    }

    fn kind(&self) -> SourceKind {
        SourceKind::Archive
    }

    fn capabilities(&self) -> Capabilities {
        [
            Capability::Home,
            Capability::Search,
            Capability::Catalog,
            Capability::TrackInfo,
            Capability::Saving,
        ]
        .into_iter()
        .collect()
    }

    /// The page of an item, `/details/<identifier>`, whatever follows it.
    /// What the item is cannot be told from the address: one that is not
    /// for this source is refused when it is opened.
    fn link_target(&self, url: &str) -> Option<LinkTarget> {
        let url = Url::parse(url).ok()?;
        if !matches!(url.scheme(), "https" | "http")
            || !matches!(url.host_str()?, "archive.org" | "www.archive.org")
            || url.port().is_some()
        {
            return None;
        }
        let mut path = url.path_segments()?;
        let identifier = path
            .next()
            .filter(|first| *first == "details")
            .and_then(|_| path.next())
            .filter(|identifier| items::is_identifier(identifier))?;
        AlbumId::new(self.id.clone(), identifier)
            .ok()
            .map(LinkTarget::Album)
    }

    /// The page of the item the track is in, which plays it. The archive
    /// has an address for a single file's place on that page, but not one
    /// that can be made from an id alone.
    fn track_url(&self, track: &TrackId) -> Option<String> {
        let raw = self.own(track.provider(), track.raw()).ok()?;
        let (identifier, _) = items::split_track(raw)?;
        Some(format!("https://archive.org/details/{identifier}"))
    }

    async fn playback(&self, track: &TrackId, _options: &ResolveOptions) -> Result<Playback> {
        let (recording, song) = self.find(track).await?;
        let mut stream = StreamDescriptor::from_url(self.address(&recording, &song));
        // The archive wants to know who asks, and the engine says nothing
        // of its own.
        stream
            .headers
            .insert("User-Agent".into(), http::USER_AGENT.into());
        stream.codec = Some(song.format.codec().into());
        stream.bitrate_kbps = song.bitrate;
        stream.duration = song.length;
        Ok(Playback::Stream(stream))
    }

    async fn save(
        &self,
        track: &Track,
        target: &SaveTarget,
        _options: &ResolveOptions,
    ) -> Result<SavedFile> {
        let (recording, song) = self.find(&track.id).await?;
        if recording.stream_only {
            return Err(stream_only());
        }
        let audio = target.audio(song.format.ending()).ok_or_else(|| {
            ProviderError::Other("There is nowhere to save the recording.".into())
        })?;
        let limits = self.limits;
        let fetch = async {
            let url = self.address(&recording, &song);
            let mut incoming = self.http.open(url, limits.stall, limits.whole).await?;
            let workplace = Workplace::new(target)?;
            workplace.take_in(&mut incoming, limits.most).await?;
            Ok(workplace)
        };
        let workplace = tokio::time::timeout(limits.whole, fetch)
            .await
            .unwrap_or_else(|_| {
                Err(ProviderError::Network(
                    "the recording took too long to arrive".into(),
                ))
            })?;
        let cover = self.cover_of(&recording.identifier).await;
        workplace.finish(target, audio, cover).await
    }

    /// Four shelves from two requests: each lists both collections in one
    /// order, and is taken apart here.
    async fn home(&self) -> Result<Page> {
        let popular = Query::all(Part::Everything, Order::PopularThisWeek, HOME_ROWS);
        let added = Query::all(Part::Everything, Order::Added, HOME_ROWS);
        let (popular, added) = tokio::join!(self.ask(&popular), self.ask(&added));
        // One of them is still something to show.
        let (popular, added) = match (popular, added) {
            (Err(error), Err(_)) => return Err(error),
            (popular, added) => (popular.unwrap_or_default(), added.unwrap_or_default()),
        };
        let part = |rows: &[Listed], kind: Kind| -> Vec<Listed> {
            rows.iter()
                .filter(|row| row.kind == kind)
                .take(HOME_SHELF)
                .cloned()
                .collect()
        };
        let shelves = [
            ("Concerts of the week", part(&popular, Kind::Concert)),
            (
                "Netlabel releases of the week",
                part(&popular, Kind::Release),
            ),
            ("New in the Live Music Archive", part(&added, Kind::Concert)),
            ("New from the netlabels", part(&added, Kind::Release)),
        ];
        Ok(Page {
            title: "Internet Archive".into(),
            shelves: shelves
                .into_iter()
                .filter_map(|(title, rows)| self.shelf(title, rows, None))
                .collect(),
        })
    }

    /// Bands, concerts and releases. The archive's search does not know
    /// the single recordings in an item, so there are never tracks.
    async fn search(&self, query: &SearchQuery) -> Result<SearchResults> {
        let wants = |filter: SearchFilter| query.filter.is_none_or(|wanted| wanted == filter);
        let words = |part: Part, filter: SearchFilter, rows: u16| {
            wants(filter)
                .then(|| Query::words(part, &query.text, rows))
                .flatten()
        };
        let (bands, concerts, releases) = tokio::try_join!(
            self.ask_if(words(Part::Bands, SearchFilter::Artists, BANDS_FOUND)),
            self.ask_if(words(Part::Concerts, SearchFilter::Albums, ITEMS_FOUND)),
            self.ask_if(words(Part::Releases, SearchFilter::Albums, ITEMS_FOUND)),
        )?;
        Ok(SearchResults {
            top: None,
            shelves: [
                ("Bands", bands),
                ("Concerts", concerts),
                ("Netlabel releases", releases),
            ]
            .into_iter()
            .filter_map(|(title, rows)| self.shelf(title, rows, None))
            .collect(),
        })
    }

    async fn track(&self, id: &TrackId) -> Result<Track> {
        let (recording, song) = self.find(id).await?;
        self.track_of(&recording, &song)
            .ok_or_else(|| ProviderError::NotFound(id.to_string()))
    }

    async fn album(&self, id: &AlbumId) -> Result<(Album, Vec<Track>)> {
        let raw = self.own(id.provider(), id.raw())?;
        let recording = self.recording(raw).await?;
        let album = Album {
            id: id.clone(),
            title: recording.title.clone(),
            artists: self.credits(&recording.creators, recording.band.as_deref()),
            year: recording.year,
            artwork: self.artwork(&recording.identifier),
        };
        let tracks = recording
            .songs
            .iter()
            .filter_map(|song| self.track_of(&recording, song))
            .collect();
        Ok((album, tracks))
    }

    /// A band of the Live Music Archive: what is played most, and its
    /// concerts by the year, the latest first.
    async fn artist(&self, id: &ArtistId) -> Result<(Artist, Page)> {
        let raw = self.own(id.provider(), id.raw())?;
        if !items::is_identifier(raw) {
            return Err(refused(Refusal::Missing));
        }
        // Without its files, but with what it is in.
        let about = self.http.address(["metadata", raw, "metadata"]);
        let collection: Collection = self.http.json(about).await?;
        let name = collection.band(raw).map_err(refused)?;
        let newest = Query::concerts_of(raw, Order::Newest, MOST_CONCERTS);
        let played = Query::concerts_of(raw, Order::Popular, MOST_PLAYED);
        let (newest, played) = tokio::try_join!(self.ask(&newest), self.ask(&played))?;

        let mut shelves = Vec::new();
        if newest.len() > usize::from(MOST_PLAYED) {
            shelves.extend(self.shelf("Most played", played, Some(raw)));
        }
        // The latest year first, and last what has none.
        let mut years: BTreeMap<Reverse<Option<u16>>, Vec<Listed>> = BTreeMap::new();
        for row in newest {
            years.entry(Reverse(row.year)).or_default().push(row);
        }
        for (Reverse(year), rows) in years {
            let title = year.map_or_else(|| "No date".to_owned(), |year| year.to_string());
            shelves.extend(self.shelf(title, rows, Some(raw)));
        }
        let artist = Artist {
            id: id.clone(),
            name: name.clone(),
            artwork: self.artwork(raw),
        };
        Ok((
            artist,
            Page {
                title: name,
                shelves,
            },
        ))
    }

    /// None: see [`Self::library`].
    fn library_sections(&self) -> Vec<LibrarySection> {
        Vec::new()
    }

    /// There is no account, and so none of the parts of a library. Each is
    /// refused as what it is.
    async fn library(&self, section: LibrarySection) -> Result<Vec<Item>> {
        Err(ProviderError::Unsupported(match section {
            LibrarySection::History => Capability::History,
            LibrarySection::Uploads => Capability::Uploads,
            _ => Capability::Library,
        }))
    }

    /// The archive has lists that people keep, which are out of this
    /// source's reach: nothing it gives out names one.
    async fn playlist(&self, id: &PlaylistId) -> Result<(Playlist, Vec<Track>)> {
        Err(ProviderError::NotFound(id.to_string()))
    }
}
