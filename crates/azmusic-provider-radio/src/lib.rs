// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The built-in Internet radio provider.
//!
//! The stations come from the Radio Browser directory
//! (<https://www.radio-browser.info>), a list anyone may add to and anyone
//! may read, with no key and no account. A station is a track: it is
//! found by its name, played, queued and kept as one. What it plays is a
//! broadcast ([`StreamDescriptor::live`]): it has no length, there is
//! nowhere in it to seek to, and nothing follows it unasked.
//!
//! - [`directory`] asks the directory, as its own pages say a client
//!   should, and holds every request to a time and a size.
//! - [`station`] reads a station out of a reply. Anyone can write
//!   anything into the directory, so nothing of a row is believed as it
//!   comes: a name is cut and made one plain line, a picture is passed on
//!   only from an `https` address, and a station whose stream is not at
//!   an `http` or `https` address out on the internet is dropped.
//! - [`favourites`] keeps the stations the user likes in a file of the
//!   provider's own, since the directory has nobody to keep them for.
//!
//! The directory counts how often each station is listened to, and asks
//! every client to say when one is started. azmusic says so through
//! [`Provider::report_played`], which the core calls only while the user
//! has left "Add what I play to my history" on.

mod directory;
mod favourites;
mod station;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use azmusic_model::{
    Category, CategoryId, Item, LikeStatus, Page, ProviderId, SearchFilter, SearchQuery,
    SearchResults, Shelf, Track, TrackId,
};
use azmusic_provider::{
    Capabilities, Capability, LibrarySection, Playback, Provider, ProviderError, ResolveOptions,
    Result, SourceKind, StreamDescriptor,
};

use directory::Directory;
use favourites::Favourites;
use station::{Kind, Station};

/// How many stations a shelf of the first page holds, and a search or a
/// genre's or a country's page.
const ON_A_SHELF: &str = "24";
const ON_A_PAGE: &str = "100";

/// How many genres are offered: the directory has many thousands of
/// tags, most of them on one station.
const GENRES: &str = "60";

/// The longest search that is sent, in characters.
const SEARCH_LIMIT: usize = 100;

/// How long what the directory said of a station is gone by before it is
/// asked again, and how many stations are remembered.
const FRESH_FOR: Duration = Duration::from_secs(60 * 60);
const MOST_SEEN: usize = 4000;

/// Internet radio, through the Radio Browser directory.
pub struct RadioProvider {
    id: ProviderId,
    directory: Directory,
    favourites: Favourites,
    /// The country the user's language settings name, in two capital
    /// letters, for a shelf of that country's stations.
    country: Option<String>,
    /// The stations the directory listed lately, by id, and when.
    seen: Mutex<HashMap<String, (Instant, Station)>>,
}

impl std::fmt::Debug for RadioProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RadioProvider")
            .field("directory", &self.directory)
            .finish_non_exhaustive()
    }
}

impl RadioProvider {
    /// The provider's id.
    pub const ID: &'static str = "radio";

    /// Internet radio, with the stations the user keeps in `folder`
    /// (`$XDG_DATA_HOME/azmusic/radio` in the application). The folder is
    /// made when the first station is kept and nothing is read or asked
    /// here.
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self::of(Directory::pool(), folder.into(), country_of_this_computer())
    }

    /// The same against a stand-in for the directory on this computer, as
    /// a test or a headless trial has one: `http://127.0.0.1:<port>`.
    /// `None` for an address anywhere else. Only such a provider plays a
    /// station whose stream is on this computer too.
    pub fn with_directory(address: &str, folder: impl Into<PathBuf>) -> Option<Self> {
        let directory = Directory::on_this_computer(address)?;
        Some(Self::of(directory, folder.into(), None))
    }

    fn of(directory: Directory, folder: PathBuf, country: Option<String>) -> Self {
        let id = ProviderId::new(Self::ID).expect("static id is valid");
        let nearby = directory.is_here();
        Self {
            id,
            directory,
            favourites: Favourites::new(folder, nearby),
            country,
            seen: Mutex::default(),
        }
    }

    fn seen(&self) -> MutexGuard<'_, HashMap<String, (Instant, Station)>> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Remembers what the directory just said of some stations, so that
    /// playing or keeping one of them asks nothing more.
    fn note(&self, stations: &[Station]) {
        let mut seen = self.seen();
        if seen.len() + stations.len() > MOST_SEEN {
            seen.retain(|_, (at, _)| at.elapsed() < FRESH_FOR);
            if seen.len() + stations.len() > MOST_SEEN {
                seen.clear();
            }
        }
        let now = Instant::now();
        for station in stations {
            seen.insert(station.uuid.clone(), (now, station.clone()));
        }
    }

    /// The station's own id out of a track id: `NotFound` for another
    /// provider's track and for anything that is not an id of the
    /// directory's, which is then never sent to it.
    fn own<'a>(&self, track: &'a TrackId) -> Result<&'a str> {
        if track.provider() == &self.id && station::is_uuid(track.raw()) {
            Ok(track.raw())
        } else {
            Err(ProviderError::NotFound(track.to_string()))
        }
    }

    /// Asks the directory for a list of stations and remembers them.
    async fn stations(
        &self,
        what: &'static str,
        path: &[&str],
        query: &[(&str, &str)],
    ) -> Result<Vec<Station>> {
        let reply = self.directory.ask(what, path, query).await?;
        let stations = station::stations(&reply, self.directory.is_here());
        self.note(&stations);
        Ok(stations)
    }

    /// One station: as the directory listed it lately, else as it says
    /// now, else as it was kept, which is how a kept station plays while
    /// the directory is out of reach or after it dropped the station.
    async fn station(&self, uuid: &str) -> Result<Station> {
        let lately = self
            .seen()
            .get(uuid)
            .filter(|(at, _)| at.elapsed() < FRESH_FOR)
            .map(|(_, station)| station.clone());
        if let Some(station) = lately {
            return Ok(station);
        }
        let asked = self
            .stations("station", &["stations", "byuuid"], &[("uuids", uuid)])
            .await;
        let gone = match asked {
            Ok(found) => match found.into_iter().find(|station| station.uuid == uuid) {
                Some(station) => {
                    self.favourites.bring_up_to_date(&station).await;
                    return Ok(station);
                }
                None => ProviderError::NotFound(
                    "the radio directory no longer lists this station".into(),
                ),
            },
            Err(error) => error,
        };
        self.favourites.find(uuid).await.ok_or(gone)
    }

    /// Stations as rows, each marked if it is one the user keeps.
    async fn rows(&self, stations: &[Station]) -> Vec<Item> {
        let kept = self.favourites.ids().await;
        stations
            .iter()
            .filter_map(|station| station.track(&self.id, kept.contains(&station.uuid)))
            .map(Item::Track)
            .collect()
    }

    /// The stations the user keeps, as rows.
    async fn kept(&self) -> Result<Vec<Item>> {
        let stations = self.favourites.list().await?;
        Ok(stations
            .iter()
            .filter_map(|station| station.track(&self.id, true))
            .map(Item::Track)
            .collect())
    }

    /// The stations of a genre or a country, the most listened to first.
    async fn of_kind(&self, kind: &Kind, most: &str) -> Result<Vec<Station>> {
        let mut query = vec![
            ("order", "clickcount"),
            ("reverse", "true"),
            ("hidebroken", "true"),
            ("limit", most),
        ];
        match kind {
            Kind::Tag(tag) => query.extend([("tag", tag.as_str()), ("tagExact", "true")]),
            // "Use countrycode (ISO 3166-1 alpha-2), not the country
            // name", the directory says.
            Kind::Country(code) => query.push(("countrycode", code.as_str())),
        }
        self.stations("stations of a kind", &["stations", "search"], &query)
            .await
    }
}

/// The country the user's language settings name: the two letters after
/// the underscore in the first of `LC_ALL`, `LC_MESSAGES` and `LANG` that
/// is set. Nothing is asked of anyone for it.
fn country_of_this_computer() -> Option<String> {
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.is_empty())?;
    country_in(&locale)
}

/// The country in a locale's name: `PT` in `pt_PT.UTF-8@euro`.
fn country_in(locale: &str) -> Option<String> {
    let name = locale.split(['.', '@']).next()?;
    let (_, country) = name.split_once('_')?;
    (country.len() == 2 && country.bytes().all(|b| b.is_ascii_uppercase()))
        .then(|| country.to_owned())
}

fn shelf(title: impl Into<String>, items: Vec<Item>) -> Option<Shelf> {
    (!items.is_empty()).then(|| Shelf {
        title: title.into(),
        items,
    })
}

#[async_trait]
impl Provider for RadioProvider {
    fn id(&self) -> &ProviderId {
        &self.id
    }

    fn display_name(&self) -> &str {
        "Internet radio"
    }

    fn kind(&self) -> SourceKind {
        SourceKind::Radio
    }

    fn capabilities(&self) -> Capabilities {
        [
            Capability::Home,
            Capability::Explore,
            Capability::Moods,
            Capability::Search,
            Capability::TrackInfo,
            Capability::Library,
            Capability::Rating,
            Capability::PlayReporting,
        ]
        .into_iter()
        .fold(Capabilities::none(), Capabilities::with)
    }

    async fn playback(&self, track: &TrackId, _options: &ResolveOptions) -> Result<Playback> {
        let station = self.station(self.own(track)?).await?;
        Ok(Playback::Stream(StreamDescriptor {
            live: true,
            codec: (!station.codec.is_empty()).then(|| station.codec.clone()),
            bitrate_kbps: (station.bitrate > 0).then_some(station.bitrate),
            ..StreamDescriptor::from_url(station.stream)
        }))
    }

    /// The stations the user keeps, the most listened to everywhere and
    /// in the user's country, and the most voted for. With the directory
    /// out of reach the kept stations are the whole page.
    async fn home(&self) -> Result<Page> {
        let working = [("hidebroken", "true")];
        let country = self
            .country
            .as_deref()
            .map(|code| Kind::Country(code.into()));
        let (clicked, voted, here) = tokio::join!(
            self.stations(
                "most listened to",
                &["stations", "topclick", ON_A_SHELF],
                &working
            ),
            self.stations(
                "most voted for",
                &["stations", "topvote", ON_A_SHELF],
                &working
            ),
            async {
                match &country {
                    Some(country) => self.of_kind(country, ON_A_SHELF).await.ok(),
                    None => None,
                }
            },
        );
        let kept = self.kept().await.unwrap_or_default();
        if kept.is_empty()
            && let (Err(error), Err(_)) = (&clicked, &voted)
        {
            return Err(error.clone());
        }
        let here = here.unwrap_or_default();
        // The country as the directory writes it, from its own stations.
        let named = here
            .iter()
            .map(|station| station.country.as_str())
            .find(|name| !name.is_empty())
            .map(|name| format!("Popular in {name}"));
        let shelves = [
            shelf("Your stations", kept),
            shelf(
                named.unwrap_or_else(|| "Popular near you".into()),
                self.rows(&here).await,
            ),
            shelf(
                "Most listened to",
                self.rows(&clicked.unwrap_or_default()).await,
            ),
            shelf(
                "Most voted for",
                self.rows(&voted.unwrap_or_default()).await,
            ),
        ];
        Ok(Page {
            title: "Internet radio".into(),
            shelves: shelves.into_iter().flatten().collect(),
        })
    }

    /// The stations somebody started a moment ago. The window has the
    /// way to the genres and countries on this page.
    async fn explore(&self) -> Result<Page> {
        let stations = self
            .stations(
                "listened to just now",
                &["stations", "lastclick", ON_A_SHELF],
                &[("hidebroken", "true")],
            )
            .await?;
        Ok(Page {
            title: "Explore".into(),
            shelves: shelf("Listened to just now", self.rows(&stations).await)
                .into_iter()
                .collect(),
        })
    }

    /// The genres with the most stations, and the countries.
    async fn moods(&self) -> Result<Page> {
        let (tags, countries) = tokio::join!(
            self.directory.ask(
                "genres",
                &["tags"],
                &[
                    ("order", "stationcount"),
                    ("reverse", "true"),
                    ("hidebroken", "true"),
                    ("limit", GENRES),
                ],
            ),
            self.directory.ask(
                "countries",
                &["countries"],
                &[("order", "name"), ("hidebroken", "true")],
            ),
        );
        let as_items = |kinds: Vec<Category>| kinds.into_iter().map(Item::Category).collect();
        let genres = tags.as_ref().map(|reply| station::tags(reply, &self.id));
        let countries = countries
            .as_ref()
            .map(|reply| station::countries(reply, &self.id));
        if let (Err(error), Err(_)) = (&genres, &countries) {
            return Err((*error).clone());
        }
        let shelves = [
            shelf("Genres", as_items(genres.unwrap_or_default())),
            shelf("Countries", as_items(countries.unwrap_or_default())),
        ];
        Ok(Page {
            title: "Genres and countries".into(),
            shelves: shelves.into_iter().flatten().collect(),
        })
    }

    async fn category(&self, id: &CategoryId) -> Result<Page> {
        let kind = Some(id)
            .filter(|id| id.provider() == &self.id)
            .and_then(|id| Kind::of(id.raw()))
            .ok_or_else(|| ProviderError::NotFound(id.to_string()))?;
        let stations = self.of_kind(&kind, ON_A_PAGE).await?;
        let title = match &kind {
            Kind::Tag(tag) => station::capitalised(tag),
            Kind::Country(code) => stations
                .iter()
                .map(|station| station.country.as_str())
                .find(|name| !name.is_empty())
                .unwrap_or(code)
                .to_owned(),
        };
        Ok(Page {
            title,
            shelves: shelf("Stations", self.rows(&stations).await)
                .into_iter()
                .collect(),
        })
    }

    /// Stations by a part of their name, the most listened to first. A
    /// search for albums, artists or playlists finds nothing: a station
    /// is a track.
    async fn search(&self, query: &SearchQuery) -> Result<SearchResults> {
        let text = station::plain(&query.text, SEARCH_LIMIT);
        let text = text.trim_end_matches('…');
        if text.is_empty() || !matches!(query.filter, None | Some(SearchFilter::Tracks)) {
            return Ok(SearchResults::default());
        }
        let stations = self
            .stations(
                "search",
                &["stations", "search"],
                &[
                    ("name", text),
                    ("order", "clickcount"),
                    ("reverse", "true"),
                    ("hidebroken", "true"),
                    ("limit", ON_A_PAGE),
                ],
            )
            .await?;
        Ok(SearchResults {
            top: None,
            shelves: shelf("Stations", self.rows(&stations).await)
                .into_iter()
                .collect(),
        })
    }

    async fn track(&self, id: &TrackId) -> Result<Track> {
        let uuid = self.own(id)?;
        let station = self.station(uuid).await?;
        let kept = self.favourites.find(uuid).await.is_some();
        station
            .track(&self.id, kept)
            .ok_or_else(|| ProviderError::NotFound(id.to_string()))
    }

    /// One part: the stations the user keeps, which [`Self::library`]
    /// also answers as the library's tracks, and which are shown once.
    fn library_sections(&self) -> Vec<LibrarySection> {
        vec![LibrarySection::Liked]
    }

    /// A category here is a genre or a country, and none is a mood.
    fn categories_name(&self) -> Option<String> {
        Some("Genres & countries".into())
    }

    /// The stations the user keeps are the liked ones, and the tracks of
    /// the library. It has no playlists, albums or artists.
    async fn library(&self, section: LibrarySection) -> Result<Vec<Item>> {
        let missing = match section {
            LibrarySection::Liked | LibrarySection::Tracks => return self.kept().await,
            LibrarySection::Playlists | LibrarySection::Albums | LibrarySection::Artists => {
                return Ok(Vec::new());
            }
            LibrarySection::History => Capability::History,
            LibrarySection::Podcasts => Capability::Podcasts,
            LibrarySection::Uploads => Capability::Uploads,
        };
        Err(ProviderError::Unsupported(missing))
    }

    /// A liked station is kept; one that is no longer liked, or is
    /// disliked, is let go of.
    async fn rate(&self, track: &TrackId, status: LikeStatus) -> Result<()> {
        let uuid = self.own(track)?;
        match status {
            LikeStatus::Liked => {
                let station = self.station(uuid).await?;
                self.favourites.keep(station).await
            }
            LikeStatus::Indifferent | LikeStatus::Disliked => self.favourites.let_go(uuid).await,
        }
    }

    /// Tells the directory that a station was started. "Send /json/url
    /// requests for every click the user makes", its pages ask: "this
    /// helps to mark stations as popular and makes the database more
    /// useful to other people." It counts one a day for an address.
    async fn report_played(&self, track: &TrackId) -> Result<()> {
        self.directory.count(self.own(track)?).await
    }
}
