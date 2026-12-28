// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The UPnP/DLNA provider: the music of a media server on the user's own
//! network, read as a control point of its ContentDirectory service.
//!
//! Written from two public specifications: the UPnP/1.1 Device
//! Architecture (searching, descriptions, actions) and the
//! ContentDirectory:1 service template (Browse, Search, and the lists
//! they answer with).
//!
//! - **One server at a time is the chosen one**, and choosing it is
//!   what signing in is here: a media server has no accounts. The window
//!   lists what a look found ([`Provider::sign_in_choices`], which is
//!   [`UpnpProvider::discover`]) and hands back the one picked
//!   ([`Credentials::Choice`], which is [`UpnpProvider::choose`]). A
//!   server that answers no search is chosen by its address
//!   ([`Credentials::Server`]): a computer's address searches that
//!   computer, the address of a description is asked for as it is, and
//!   `*` looks for servers and takes the only one found. The user name
//!   and password that type has room for are not asked for
//!   ([`Provider::server_sign_in`]) and not looked at, kept or sent.
//! - **The choice is remembered** by the server's own id, its name and
//!   where its description was, in the [`SecretStore`] the provider is
//!   given. None of that is a secret; it is kept there because that is
//!   where the application already keeps what belongs to one user and one
//!   source, tests and headless runs included. When the server is no
//!   longer where it was, it is searched for by its id.
//! - **A server found again is taken only at the address it was kept
//!   at.** The search for the chosen one names its id to everyone on
//!   the network, so anyone who hears it can answer with that id, and
//!   nothing in UPnP proves whose it is. An answer from the kept number
//!   is taken, on whatever port, since a server may come back on a new
//!   one. An answer from any other number is not: nothing is asked of
//!   whoever sent it, what is kept stays as it was, and the user is told
//!   to choose the server again, which is what
//!   [`AuthState::Expired`] has the window offer. That stands until they
//!   do, or until azmusic starts anew and looks where the server was.
//! - **Nothing is sent before something is asked.** Making the provider
//!   sends nothing. A search of the network goes out only when the user
//!   looks for servers, or when the chosen one has to be found again
//!   because a request for it came and it was not where it was; `ssdp`
//!   has what a search is.
//! - **A device is not trusted.** Everything asked of one goes to the
//!   number it was found at (`address`), with a time limit, a size limit
//!   and no redirect (`http`); what it sends is read with limits (`xml`,
//!   `didl`); an address it names elsewhere is dropped, a track's audio
//!   and a cover included, so nothing it says makes azmusic ask another
//!   machine; and the ids that go out are this provider's own (`known`).
//!   The audio engine is handed an address at the device and then goes
//!   where the device sends it: it follows a redirect and opens the
//!   entries of a playlist, and nothing that works on every mpv azmusic
//!   runs with holds it to the device (measured with mpv 0.42,
//!   2026-12-27). The server the user chose can so have the player ask
//!   another machine for something, without hearing the answer.
//! - **Only sound is listed**: audio items, and containers by their
//!   class. An album, an artist and a playlist open as such; any other
//!   container is a folder, which the model calls a category: a name that
//!   opens to a page. That is why [`Capability::Moods`] is advertised:
//!   it is what lets a folder be opened, and its list is the server's
//!   top folders.
//! - **Search and the library's lists are the server's own Search
//!   action.** A server that says it cannot search titles is not crawled
//!   in its place: searching it fails in words. The library's albums,
//!   artists, playlists and songs are a search by class, for a server
//!   that can do one.
//! - Lists are read [`PAGE`] rows at a time, up to a limit and for a
//!   limited time ([`Waits`]), since a server can hold any amount of
//!   music and take any time over it.
//! - Covers are fetched here and handed out as files (`covers`).
//!
//! It has met a stand-in written from the two specifications, and one
//! real server: MiniDLNA 1.3.3 in a container on this computer, on
//! 2026-12-26, where it was found by a search, chosen, read through and
//! through, and its five made-up songs fetched. It has met no other
//! server and no device on a real network: say so when changing it.
//! `a_real_server` in the tests is how it was done. The window has met
//! it headless, on 2026-12-27, with two stand-ins and their answers to a
//! search on the loopback interface of a network of its own: never
//! with a real server.
//!
//! azmusic is not affiliated with or endorsed by the Open Connectivity
//! Foundation or the Digital Living Network Alliance, whose
//! specifications UPnP/DLNA is.

mod address;
mod covers;
mod device;
mod didl;
mod http;
mod known;
mod ssdp;
#[cfg(test)]
mod tests;
mod xml;

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex, MutexGuard as StdGuard, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use azmusic_model::{
    Album, AlbumId, AlbumRef, Artist, ArtistId, ArtistRef, Artwork, Category, CategoryId, Item,
    LikeStatus, Page, Playlist, PlaylistId, ProviderId, SearchFilter, SearchQuery, SearchResults,
    Shelf, Thumbnail, Track, TrackId,
};
use azmusic_provider::{
    Account, AuthState, Capabilities, Capability, Credentials, LibrarySection, Needed, OwnServer,
    Playback, Provider, ProviderError, ResolveOptions, Result, SecretStore, ServerSignIn,
    SignInChoice, SignInMethod, SourceKind, StreamDescriptor,
};
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, MutexGuard, OnceCell};
use tokio::task::JoinSet;
use url::Url;

use address::{Named, Typed};
use covers::Covers;
use device::Device;
use didl::{Kind, Thing};
use http::{Http, MOST_OF_DESCRIPTION, Waits};
use known::Known;
use ssdp::Search;

/// The provider id that prefixes every id of a media server's things,
/// and the name the chosen server is kept under.
pub const PROVIDER_ID: &str = "upnp";

/// How many rows are asked for at a time.
const PAGE: usize = 200;

/// The most rows of one container that are read: an album, a playlist, a
/// folder. What is past that is not listed.
const MOST_OF_LIST: usize = 5_000;

/// The most of one part of the library that is read.
const MOST_OF_LIBRARY: usize = 2_000;

/// How many more requests one list may take than it has pages of
/// [`PAGE`] rows: a server may hand out fewer rows than it was asked for.
const MORE_ASKS: usize = 2;

/// How long a shelf of search results is beside the others.
const SHELF: usize = 20;

/// How many albums, artists or playlists a search for everything shows.
const FEW: usize = 10;

/// The longest text that is searched for, in characters.
const MOST_QUERY: usize = 100;

/// How many of the devices that answer a search are asked for their
/// description.
const MOST_FOUND: usize = 16;

/// How long all the descriptions of one search may take together.
const DESCRIBING: Duration = Duration::from_secs(6);

/// How long after the chosen server was searched for in vain it is not
/// searched for again. A page asks several things at once, and each
/// would otherwise wait out a search of its own.
pub(crate) const HOLD_OFF: Duration = Duration::from_secs(20);

/// A media server that answered a search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The server's own id, which [`UpnpProvider::choose`] takes.
    pub udn: String,
    /// What it calls itself, made fit to show: one line of plain text.
    pub name: String,
    /// The address of its description, which signing in takes too. It is
    /// on the user's own network.
    pub address: String,
}

/// What is kept of the chosen server between runs, as JSON.
#[derive(Clone, Serialize, Deserialize)]
struct Kept {
    udn: String,
    name: String,
    /// Where its description was read last.
    location: String,
}

/// What a server's search can be asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Caps {
    /// By title.
    title: bool,
    /// By class: albums, artists, playlists, songs.
    class: bool,
}

/// A server that has answered in this run.
struct Server {
    device: Device,
    /// What its search can do, asked the first time it matters.
    caps: OnceCell<Caps>,
}

/// Where the provider stands.
enum Standing {
    /// What an earlier run kept has not been looked at yet.
    Unread,
    Nobody,
    Chosen {
        kept: Kept,
        /// The server, once it has answered in this run.
        server: Option<Arc<Server>>,
        /// When it was last searched for in vain.
        sought: Option<Instant>,
    },
    /// Something answered to the chosen server's id at another address
    /// than the one it was kept at. What is kept is as it was; the user
    /// is to choose again, and until they do the server is looked for
    /// where it was now and then, since it may only have been away for
    /// a moment while something else answered for it.
    Elsewhere {
        kept: Kept,
        /// When it was last looked for.
        since: Instant,
    },
}

/// What a search for the chosen server came to.
enum Sought {
    /// It is at the computer it was at.
    There(Box<Device>),
    /// Only another computer says it is the one.
    Elsewhere,
    Nowhere,
}

/// Where searches go and how long they listen. Only tests change it.
#[derive(Debug, Clone, Copy)]
struct Seeking {
    everyone: SocketAddr,
    port: u16,
    window: Duration,
    /// See [`Search::from`]: `None` but in a try by hand.
    from: Option<IpAddr>,
}

impl Default for Seeking {
    fn default() -> Self {
        Self {
            everyone: ssdp::EVERYONE,
            port: ssdp::PORT,
            window: ssdp::WINDOW,
            from: None,
        }
    }
}

/// What to list.
#[derive(Clone, Copy)]
enum Wanted<'a> {
    /// What is directly inside a container of the server's.
    Inside(&'a str),
    /// What the server finds for a search, anywhere on it.
    Matching(&'a str),
}

/// The UPnP/DLNA provider. See the crate's own words for what it does.
pub struct UpnpProvider {
    id: ProviderId,
    http: Http,
    secrets: Arc<dyn SecretStore>,
    covers: Covers,
    standing: Mutex<Standing>,
    /// Held through choosing a server, forgetting one, and finding the
    /// chosen one again, so that no two of those mix.
    changing: Mutex<()>,
    /// What the chosen server has listed.
    known: StdMutex<Known>,
    /// What the last look for servers found.
    found: StdMutex<Vec<Device>>,
    seeking: Seeking,
    waits: Waits,
}

impl std::fmt::Debug for UpnpProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UpnpProvider").finish_non_exhaustive()
    }
}

impl UpnpProvider {
    /// A provider that keeps which server was chosen in `secrets`, and
    /// looks there the first time it is asked for anything, and keeps
    /// covers in a folder inside `cache_dir`: with `None` there are no
    /// covers. Making it sends nothing to the network. Fails only when
    /// the system's encryption library cannot be used.
    pub fn new(secrets: Arc<dyn SecretStore>, cache_dir: Option<PathBuf>) -> Result<Self> {
        Self::with(secrets, cache_dir, Waits::default(), Seeking::default())
    }

    fn with(
        secrets: Arc<dyn SecretStore>,
        cache_dir: Option<PathBuf>,
        waits: Waits,
        seeking: Seeking,
    ) -> Result<Self> {
        Ok(Self {
            id: ProviderId::new(PROVIDER_ID)
                .map_err(|error| ProviderError::Other(error.to_string()))?,
            http: Http::new(waits)?,
            secrets,
            covers: Covers::new(cache_dir),
            standing: Mutex::new(Standing::Unread),
            changing: Mutex::default(),
            known: StdMutex::new(Known::new()),
            found: StdMutex::default(),
            seeking,
            waits,
        })
    }

    /// Looks for media servers on the network: one search, a few seconds
    /// long, and then a description asked of each device that answered,
    /// [`MOST_FOUND`] of them at most. Call it when the user asks to
    /// look, and at no other time: it is what
    /// [`Provider::sign_in_choices`] does here, which the core asks only
    /// as the window to sign in opens and when the user has it look
    /// again.
    pub async fn discover(&self) -> Result<Vec<Found>> {
        Ok(self.look().await?.iter().map(found).collect())
    }

    /// Makes a server that [`Self::discover`] found the chosen one, by
    /// its id. An id that was not among the last ones found is refused:
    /// nothing is asked of the network for it.
    pub async fn choose(&self, udn: &str) -> Result<Account> {
        let _changing = self.changing.lock().await;
        let device = self
            .found()
            .iter()
            .find(|device| device.udn == udn)
            .cloned()
            .ok_or_else(|| {
                ProviderError::Other(
                    "That media server is not among the ones found. Look for servers again.".into(),
                )
            })?;
        Ok(self.adopt(device).await)
    }

    fn known(&self) -> StdGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn found(&self) -> StdGuard<'_, Vec<Device>> {
        self.found.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Where the provider stands, with what an earlier run kept taken up.
    async fn standing(&self) -> MutexGuard<'_, Standing> {
        let mut standing = self.standing.lock().await;
        if matches!(*standing, Standing::Unread) {
            let kept = match self.secrets.load(PROVIDER_ID).await {
                Ok(kept) => kept.and_then(|text| serde_json::from_str::<Kept>(&text).ok()),
                Err(error) => {
                    tracing::warn!(%error, "could not look for the media server chosen earlier");
                    None
                }
            };
            *standing = match kept.filter(|kept| ssdp::is_udn(&kept.udn)) {
                Some(kept) => Standing::Chosen {
                    kept: Kept {
                        // It was made fit to show before it was kept, and
                        // what is kept can still be anything.
                        name: name_of(&kept.name),
                        ..kept
                    },
                    server: None,
                    sought: None,
                },
                None => Standing::Nobody,
            };
        }
        standing
    }

    /// The chosen server, found again first if it has not answered in
    /// this run.
    async fn server(&self) -> Result<Arc<Server>> {
        if let Some(server) = self.answering().await? {
            return Ok(server);
        }
        let _changing = self.changing.lock().await;
        self.connect().await
    }

    /// The chosen server if it has answered in this run. An error when
    /// none is chosen.
    async fn answering(&self) -> Result<Option<Arc<Server>>> {
        match &*self.standing().await {
            Standing::Chosen { server, .. } => Ok(server.clone()),
            Standing::Unread | Standing::Nobody => Err(ProviderError::AuthRequired),
            // What has the core show that a new sign-in is needed.
            Standing::Elsewhere { since, .. } if since.elapsed() < self.waits.hold_off => {
                Err(ProviderError::AuthExpired)
            }
            // Time to look where it was once more.
            Standing::Elsewhere { .. } => Ok(None),
        }
    }

    /// Finds the chosen server: where it was, or else by a search for
    /// its id, of which only an answer from the computer it was at is
    /// taken (the crate's own words say why). Called with `changing`
    /// held.
    async fn connect(&self) -> Result<Arc<Server>> {
        let hold_off = self.waits.hold_off;
        let (kept, was_elsewhere) = match &*self.standing().await {
            // Someone else found it while this waited its turn.
            Standing::Chosen {
                server: Some(server),
                ..
            } => return Ok(server.clone()),
            Standing::Chosen { kept, sought, .. } => {
                if sought.is_some_and(|at| at.elapsed() < hold_off) {
                    return Err(away(&kept.name));
                }
                (kept.clone(), false)
            }
            Standing::Unread | Standing::Nobody => return Err(ProviderError::AuthRequired),
            Standing::Elsewhere { kept, since } => {
                if since.elapsed() < hold_off {
                    return Err(ProviderError::AuthExpired);
                }
                (kept.clone(), true)
            }
        };
        let found = match self.where_it_was(&kept).await {
            Some(device) => Sought::There(Box::new(device)),
            None => self.search_for(&kept).await,
        };
        let mut standing = self.standing().await;
        if !matches!(
            &*standing,
            Standing::Chosen { .. } | Standing::Elsewhere { .. }
        ) {
            return Err(ProviderError::AuthRequired);
        }
        let device = match found {
            Sought::There(device) => *device,
            // Still not where it was: the user is to choose again, as
            // they were told when it was first found so.
            Sought::Elsewhere | Sought::Nowhere if was_elsewhere => {
                *standing = Standing::Elsewhere {
                    kept,
                    since: Instant::now(),
                };
                return Err(ProviderError::AuthExpired);
            }
            Sought::Elsewhere => {
                let name = kept.name.clone();
                *standing = Standing::Elsewhere {
                    kept,
                    since: Instant::now(),
                };
                tracing::warn!(
                    "the chosen media server is not where it was, and another address answers to \
                     its id: it has to be chosen again"
                );
                // In words this once; whoever asks next is told that the
                // sign-in is over, which the core listens for.
                return Err(elsewhere(&name));
            }
            Sought::Nowhere => {
                if let Standing::Chosen { sought, .. } = &mut *standing {
                    *sought = Some(Instant::now());
                }
                tracing::warn!("the chosen media server was not found on the network");
                return Err(away(&kept.name));
            }
        };
        let moved = kept.location != device.description.as_str();
        let kept = kept_of(&device);
        let found = Arc::new(Server {
            device,
            caps: OnceCell::new(),
        });
        if was_elsewhere {
            tracing::info!("the chosen media server is back where it was");
        }
        *standing = Standing::Chosen {
            kept: kept.clone(),
            server: Some(found.clone()),
            sought: None,
        };
        drop(standing);
        if moved {
            tracing::info!("the chosen media server is at another port of its computer");
            self.keep(&kept).await;
        }
        Ok(found)
    }

    /// The chosen server, if it is still where its description was.
    async fn where_it_was(&self, kept: &Kept) -> Option<Device> {
        let location = Url::parse(&kept.location).ok()?;
        // What is kept may have been written by anything.
        address::Home::of(&location)?;
        let devices = self.describe(&location).await.ok()?;
        devices.into_iter().find(|device| device.udn == kept.udn)
    }

    /// Searches the network for the chosen server by its id. Only the
    /// computer it was at is asked for a description.
    async fn search_for(&self, kept: &Kept) -> Sought {
        let search = Search {
            to: self.seeking.everyone,
            one: None,
            from: self.seeking.from,
            target: kept.udn.clone(),
            window: self.seeking.window,
        };
        let Ok(answers) = ssdp::search(&search).await else {
            return Sought::Nowhere;
        };
        let home = Url::parse(&kept.location)
            .ok()
            .and_then(|location| address::Home::of(&location));
        let (there, elsewhere): (Vec<_>, Vec<_>) = answers
            .into_iter()
            .partition(|answer| Some(answer.home) == home);
        if there.is_empty() && !elsewhere.is_empty() {
            return Sought::Elsewhere;
        }
        let devices = self.describe_all(there).await;
        devices
            .into_iter()
            .find(|device| device.udn == kept.udn)
            .map_or(Sought::Nowhere, |device| Sought::There(Box::new(device)))
    }

    /// Why the choice no longer holds, in words.
    async fn expired(&self) -> ProviderError {
        match &*self.standing().await {
            Standing::Elsewhere { kept, .. } => elsewhere(&kept.name),
            _ => ProviderError::AuthExpired,
        }
    }

    /// Forgets that the server answered, when a request to it could not
    /// be made: the next one looks for it afresh.
    async fn lost(&self, gone: &Arc<Server>) {
        if let Standing::Chosen { server, .. } = &mut *self.standing().await
            && server.as_ref().is_some_and(|now| Arc::ptr_eq(now, gone))
        {
            *server = None;
        }
    }

    /// The media servers a description names.
    async fn describe(&self, location: &Url) -> Result<Vec<Device>> {
        describe(&self.http, location).await
    }

    /// The media servers the devices that answered a search describe,
    /// each once, in the order they answered.
    async fn describe_all(&self, answers: Vec<ssdp::Answer>) -> Vec<Device> {
        let mut asking = JoinSet::new();
        for (place, answer) in answers.into_iter().take(MOST_FOUND).enumerate() {
            let http = self.http.clone();
            asking.spawn(async move {
                let devices = describe(&http, &answer.location).await.unwrap_or_default();
                (place, devices)
            });
        }
        let deadline = tokio::time::Instant::now() + DESCRIBING;
        let mut described = Vec::new();
        // Leaving this drops what is still being asked, which ends it.
        while let Ok(Some(done)) = tokio::time::timeout_at(deadline, asking.join_next()).await {
            described.extend(done.ok());
        }
        described.sort_by_key(|(place, _)| *place);
        let mut devices: Vec<Device> = Vec::new();
        for device in described.into_iter().flat_map(|(_, devices)| devices) {
            if !devices.iter().any(|known| known.udn == device.udn) {
                devices.push(device);
            }
        }
        devices
    }

    /// Searches the network for media servers and remembers what was
    /// found, for [`Self::choose`].
    async fn look(&self) -> Result<Vec<Device>> {
        let search = Search {
            to: self.seeking.everyone,
            one: None,
            from: self.seeking.from,
            target: ssdp::MEDIA_SERVER.to_owned(),
            window: self.seeking.window,
        };
        let answers = ssdp::search(&search).await.map_err(|_| cannot_search())?;
        let devices = self.describe_all(answers).await;
        *self.found() = devices.clone();
        Ok(devices)
    }

    /// The media servers at one computer: a search sent to everyone and
    /// to that computer, of which only that computer's answers are read.
    async fn look_at(&self, ip: IpAddr) -> Result<Vec<Device>> {
        let search = Search {
            to: self.seeking.everyone,
            one: Some(SocketAddr::new(ip, self.seeking.port)),
            from: self.seeking.from,
            target: ssdp::MEDIA_SERVER.to_owned(),
            window: self.seeking.window,
        };
        let answers = ssdp::search(&search).await.map_err(|_| cannot_search())?;
        Ok(self.describe_all(answers).await)
    }

    /// The number a computer is at. A name is looked up once here, and
    /// the number is what is used from then on.
    async fn number(&self, host: Named) -> Result<IpAddr> {
        let name = match host {
            Named::Number(ip) => return Ok(ip),
            Named::Name(name) => name,
        };
        looked_up(
            tokio::net::lookup_host((name.as_str(), 0)),
            self.waits.lookup,
        )
        .await
    }

    /// The server meant by what was typed where an address goes.
    async fn typed(&self, typed: &str) -> Result<Device> {
        let typed = address::read(typed).map_err(|words| ProviderError::Other(words.into()))?;
        match typed {
            Typed::Look => only(self.look().await?, || {
                ProviderError::Other(
                    "No media server answered on your network. If yours is switched on, type \
                     its address, such as 192.168.1.20, or the address of its description, such \
                     as http://192.168.1.20:8200/rootDesc.xml."
                        .into(),
                )
            }),
            Typed::Computer { host, port } => {
                let ip = self.number(host).await?;
                let mut devices = self.look_at(ip).await?;
                // A port that was typed picks among several, if it is
                // one of theirs.
                if let Some(port) = port
                    && devices.iter().any(|device| at_port(device, port))
                {
                    devices.retain(|device| at_port(device, port));
                }
                only(devices, || {
                    ProviderError::Other(
                        "No media server answered at that address. If one is there and does \
                         not answer a search, type the address of its description, such as \
                         http://192.168.1.20:8200/rootDesc.xml."
                            .into(),
                    )
                })
            }
            Typed::Description { host, url } => {
                let ip = self.number(host).await?;
                let location = address::at_number(&url, ip)
                    .filter(|location| address::Home::of(location).is_some())
                    .ok_or_else(|| ProviderError::Other(address::NOT_ON_THE_NETWORK.into()))?;
                only(self.describe(&location).await?, || {
                    ProviderError::Other(
                        "What is at that address does not describe a media server.".into(),
                    )
                })
            }
        }
    }

    /// Makes a server the chosen one and keeps the choice. Called with
    /// `changing` held.
    async fn adopt(&self, device: Device) -> Account {
        let kept = kept_of(&device);
        let account = account(&kept.name);
        *self.standing().await = Standing::Chosen {
            kept: kept.clone(),
            server: Some(Arc::new(Server {
                device,
                caps: OnceCell::new(),
            })),
            sought: None,
        };
        // Ids of another server's things stand for nothing now.
        self.known().clear();
        self.keep(&kept).await;
        account
    }

    /// Keeps the choice for the next run. Chosen all the same if that
    /// fails, until azmusic closes.
    async fn keep(&self, kept: &Kept) {
        let saved = match serde_json::to_string(kept) {
            Ok(text) => self
                .secrets
                .save(PROVIDER_ID, &text)
                .await
                .map_err(|error| error.to_string()),
            Err(_) => Err("it could not be written".to_owned()),
        };
        if let Err(error) = saved {
            tracing::warn!(%error, "the chosen media server could not be kept for next time");
        }
    }

    /// Invokes an action of the server's.
    async fn act(
        &self,
        server: &Arc<Server>,
        action: &str,
        arguments: &[(&str, &str)],
    ) -> Result<http::Answered> {
        let answer = self
            .http
            .act(&server.device.control, action, arguments)
            .await;
        if matches!(answer, Err(ProviderError::Network(_))) {
            self.lost(server).await;
        }
        answer
    }

    /// What the server's search can be asked.
    async fn caps(&self, server: &Arc<Server>) -> Result<Caps> {
        server
            .caps
            .get_or_try_init(|| async {
                let answer = self.act(server, "GetSearchCapabilities", &[]).await?;
                Ok(caps_of(answer.get("SearchCaps").unwrap_or_default()))
            })
            .await
            .copied()
    }

    /// Reads a list a page at a time, up to `most` rows and for as long
    /// as [`Waits::list`] in all. When that time is up it is the part
    /// that was read by then, if there is one.
    async fn list(
        &self,
        server: &Arc<Server>,
        wanted: Wanted<'_>,
        most: usize,
    ) -> Result<Vec<Thing>> {
        let device = &server.device;
        let deadline = tokio::time::Instant::now() + self.waits.list;
        let mut things = Vec::new();
        let mut start = 0;
        // A server that hands out a row at a time is not asked without end.
        for _ in 0..most.div_ceil(PAGE) + MORE_ASKS {
            if start >= most {
                break;
            }
            let (from, count) = (start.to_string(), PAGE.min(most - start));
            let asked = count.to_string();
            let paging = [
                ("Filter", "*"),
                ("StartingIndex", from.as_str()),
                ("RequestedCount", asked.as_str()),
                ("SortCriteria", ""),
            ];
            let (action, mut arguments) = match wanted {
                Wanted::Inside(object) => (
                    "Browse",
                    vec![("ObjectID", object), ("BrowseFlag", "BrowseDirectChildren")],
                ),
                Wanted::Matching(criteria) => (
                    "Search",
                    vec![("ContainerID", "0"), ("SearchCriteria", criteria)],
                ),
            };
            arguments.extend(paging);
            let asking = self.act(server, action, &arguments);
            let Ok(answer) = tokio::time::timeout_at(deadline, asking).await else {
                if start == 0 {
                    self.lost(server).await;
                    return Err(http::too_slow());
                }
                break;
            };
            let answer = answer?;
            // A server may pay no heed to how much it was asked for. All
            // it sent is taken then, up to what the list has room for,
            // and the next part begins after it: no row comes twice.
            let listed = didl::read(
                answer.get("Result").unwrap_or_default(),
                device.home,
                &device.control,
                most - start,
            );
            // What the server says it sent, where it says so believably;
            // else the rows that were there, and never fewer than those.
            let returned = answer
                .count("NumberReturned")
                .filter(|said| (1..=count).contains(said))
                .map_or(listed.rows, |said| said.max(listed.rows));
            // One that pays no heed to where a part begins either sends
            // the first one again, and has no more than that to give.
            if !listed.things.is_empty() && things.starts_with(&listed.things) {
                break;
            }
            let total = answer.count("TotalMatches").unwrap_or(0);
            things.extend(listed.things);
            start += returned;
            // A server that cannot say how much there is (a total of
            // nought) is asked until it has no more: it may hand out
            // fewer rows than were asked for.
            if returned == 0 || (total > 0 && start >= total) {
                return Ok(things);
            }
        }
        tracing::debug!(read = start, "a media server's list was cut short");
        Ok(things)
    }

    /// One thing of the server's, asked for by the server's own id.
    async fn one(&self, server: &Arc<Server>, object: &str, what: &str) -> Result<Thing> {
        let answer = self
            .act(
                server,
                "Browse",
                &[
                    ("ObjectID", object),
                    ("BrowseFlag", "BrowseMetadata"),
                    ("Filter", "*"),
                    ("StartingIndex", "0"),
                    ("RequestedCount", "0"),
                    ("SortCriteria", ""),
                ],
            )
            .await
            .map_err(|error| match error {
                ProviderError::NotFound(_) => ProviderError::NotFound(what.to_owned()),
                other => other,
            })?;
        let device = &server.device;
        didl::read(
            answer.get("Result").unwrap_or_default(),
            device.home,
            &device.control,
            PAGE,
        )
        .things
        .into_iter()
        .find(|thing| thing.object == object)
        .ok_or_else(|| ProviderError::NotFound(what.to_owned()))
    }

    /// The server's own id behind one of this provider's, if it was
    /// handed out in this run and is of the kind asked for.
    fn object(
        &self,
        provider: &ProviderId,
        raw: &str,
        fits: impl Fn(Kind) -> bool,
    ) -> Result<String> {
        self.known()
            .find(raw)
            .filter(|entry| provider == &self.id && fits(entry.kind))
            .map(|entry| entry.object.clone())
            .ok_or_else(|| ProviderError::NotFound(format!("{provider}:{raw}")))
    }

    /// Fails for an id of another provider's, before anything is asked.
    fn own(&self, provider: &ProviderId, raw: &str) -> Result<()> {
        if provider == &self.id {
            Ok(())
        } else {
            Err(ProviderError::NotFound(format!("{provider}:{raw}")))
        }
    }

    /// The rows of a list as items, each noted so that its id is known
    /// when it comes back, and with its cover fetched if it can be had.
    async fn items(&self, server: &Server, things: &[Thing]) -> Vec<Item> {
        let udn = &server.device.udn;
        let wanted = things.iter().filter_map(|thing| thing.cover.clone());
        let covers = self.covers.at_hand(&self.http, udn, wanted.collect()).await;
        let mut known = self.known();
        things
            .iter()
            .filter_map(|thing| {
                let raw = known.note(udn, &thing.object, thing.kind);
                self.item(raw, thing, &covers)
            })
            .collect()
    }

    fn item(&self, raw: String, thing: &Thing, covers: &HashMap<String, String>) -> Option<Item> {
        let artwork = Artwork(
            thing
                .cover
                .as_ref()
                .and_then(|cover| covers.get(cover.as_str()))
                .map(|file| Thumbnail {
                    url: file.clone(),
                    width: None,
                    height: None,
                })
                .into_iter()
                .collect(),
        );
        let artists = || -> Vec<ArtistRef> {
            thing
                .artists
                .iter()
                .map(|name| ArtistRef {
                    id: None,
                    name: name.clone(),
                })
                .collect()
        };
        let id = self.id.clone();
        Some(match thing.kind {
            Kind::Track => Item::Track(Track {
                id: TrackId::new(id, raw).ok()?,
                title: thing.title.clone(),
                artists: artists(),
                album: thing.album.as_ref().map(|title| AlbumRef {
                    id: None,
                    title: title.clone(),
                }),
                duration: thing.sound.as_ref()?.duration,
                artwork,
                explicit: false,
                like: LikeStatus::Indifferent,
            }),
            Kind::Album => Item::Album(Album {
                id: AlbumId::new(id, raw).ok()?,
                title: thing.title.clone(),
                artists: artists(),
                year: thing.year,
                artwork,
            }),
            Kind::Artist => Item::Artist(Artist {
                id: ArtistId::new(id, raw).ok()?,
                name: thing.title.clone(),
                artwork,
            }),
            Kind::Playlist => Item::Playlist(Playlist {
                id: PlaylistId::new(id, raw).ok()?,
                title: thing.title.clone(),
                owner: None,
                track_count: thing.children,
                artwork,
                editable: false,
            }),
            Kind::Folder => Item::Category(Category {
                id: CategoryId::new(id, raw).ok()?,
                title: thing.title.clone(),
                color: None,
            }),
        })
    }

    /// A container of the server's and what is directly inside it.
    async fn opened(
        &self,
        server: &Arc<Server>,
        object: &str,
        what: &str,
    ) -> Result<(Item, Vec<Item>)> {
        let (about, inside) = tokio::try_join!(
            self.one(server, object, what),
            self.list(server, Wanted::Inside(object), MOST_OF_LIST),
        )?;
        let mut items = self
            .items(server, std::slice::from_ref(&about))
            .await
            .into_iter();
        let about = items
            .next()
            .ok_or_else(|| ProviderError::NotFound(what.to_owned()))?;
        Ok((about, self.items(server, &inside).await))
    }

    /// The whole of one kind of thing on the server, by its class.
    async fn all_of(&self, server: &Arc<Server>, class: &str, kind: Kind) -> Result<Vec<Item>> {
        if !self.caps(server).await?.class {
            return Err(ProviderError::Other(
                "This media server cannot list its whole library: it has no search by kind. \
                 Its folders are on the Home page."
                    .into(),
            ));
        }
        let criteria = criteria(Some(class), None);
        let mut things = self
            .list(server, Wanted::Matching(&criteria), MOST_OF_LIBRARY)
            .await?;
        // A server may answer with more than it was asked for.
        things.retain(|thing| thing.kind == kind);
        Ok(self.items(server, &things).await)
    }
}

/// The media servers a description at `location` names.
async fn describe(http: &Http, location: &Url) -> Result<Vec<Device>> {
    let got = http.get(location.clone(), MOST_OF_DESCRIPTION).await?;
    if got.status.as_u16() != 200 {
        return Ok(Vec::new());
    }
    Ok(device::read(&String::from_utf8_lossy(&got.body), location))
}

/// The number a name was found to be at, of the user's own network. What
/// looks it up is the system's, which has no time limit that can be
/// relied on, and whoever chooses a server holds everything else up.
async fn looked_up<Found: Iterator<Item = SocketAddr>>(
    looking: impl Future<Output = std::io::Result<Found>>,
    limit: Duration,
) -> Result<IpAddr> {
    let found = tokio::time::timeout(limit, looking)
        .await
        .map_err(|_| {
            ProviderError::Other(
                "Looking up that name took too long. Type the media server's address as a \
                 number, such as 192.168.1.20."
                    .into(),
            )
        })?
        .map_err(|_| {
            ProviderError::Other("No computer of that name was found on your network.".into())
        })?;
    found
        .map(|at| address::plain(at.ip()))
        .filter(|ip| address::is_close_by(*ip))
        // Media servers are on IPv4 as a rule, whatever else a name also
        // leads to.
        .min_by_key(IpAddr::is_ipv6)
        .ok_or_else(|| ProviderError::Other(address::NOT_ON_THE_NETWORK.into()))
}

/// The one server of those found, or words about there being none or
/// several.
fn only(mut devices: Vec<Device>, none: impl FnOnce() -> ProviderError) -> Result<Device> {
    match devices.len() {
        0 => Err(none()),
        1 => Ok(devices.remove(0)),
        // Which they are is what the list of servers found is for.
        _ => Err(ProviderError::Other(
            "More than one media server answered. Look for servers and pick the one you want \
             from the list."
                .into(),
        )),
    }
}

/// Whether a server is at a port: its description or its actions.
fn at_port(device: &Device, port: u16) -> bool {
    [&device.description, &device.control]
        .iter()
        .any(|url| url.port_or_known_default() == Some(port))
}

fn found(device: &Device) -> Found {
    Found {
        udn: device.udn.clone(),
        name: device.name.clone(),
        address: device.description.to_string(),
    }
}

/// A server that was found, as something to pick in the window. Its id
/// is held to what an id may be when its description is read
/// (`ssdp::is_udn`), its name was made fit to show there, and its
/// address is one this provider took: all three are short and plain.
fn choice(found: Found) -> SignInChoice {
    SignInChoice {
        id: found.udn,
        name: found.name,
        detail: xml::clean(&found.address, SignInChoice::LONGEST),
    }
}

fn kept_of(device: &Device) -> Kept {
    Kept {
        udn: device.udn.clone(),
        name: device.name.clone(),
        location: device.description.to_string(),
    }
}

/// A server's name as it is shown, whatever was kept as one.
fn name_of(kept: &str) -> String {
    Some(xml::clean(kept, 80))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Media server".to_owned())
}

/// The chosen server, as the account the window shows.
fn account(name: &str) -> Account {
    Account {
        name: name.to_owned(),
        avatar_url: None,
        premium: None,
    }
}

fn away(name: &str) -> ProviderError {
    ProviderError::Network(format!(
        "the media server {name} was not found on your network"
    ))
}

/// What is said when the chosen server's id is answered to elsewhere.
fn elsewhere(name: &str) -> ProviderError {
    ProviderError::Other(format!(
        "The media server {name} was not found where it was. If it has a new address, choose it \
         again in the window to sign in."
    ))
}

fn cannot_search() -> ProviderError {
    ProviderError::Network("this computer could not search the network".into())
}

/// What a server's list of searchable properties comes to.
fn caps_of(list: &str) -> Caps {
    let has = |property: &str| {
        list.split(',')
            .map(str::trim)
            .any(|known| known == "*" || known.eq_ignore_ascii_case(property))
    };
    Caps {
        title: has("dc:title"),
        class: has("upnp:class"),
    }
}

/// A search as the service template writes one: things of a class, with
/// a title that holds some text, or either alone.
fn criteria(class: Option<&str>, title: Option<&str>) -> String {
    let class = class.map(|class| format!("upnp:class derivedfrom \"{}\"", quoted(class)));
    let title = title.map(|title| format!("dc:title contains \"{}\"", quoted(title)));
    match (class, title) {
        (Some(class), Some(title)) => format!("{class} and {title}"),
        (Some(one), None) | (None, Some(one)) => one,
        (None, None) => "*".to_owned(),
    }
}

/// Text made fit to stand between the quotes of a search: a backslash
/// before each backslash and each quote, as the template's section 2.3.1
/// has it.
fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        if matches!(character, '\\' | '"') {
            out.push('\\');
        }
        out.push(character);
    }
    out
}

/// Shelves for a page, the empty ones left out.
fn shelves(shelves: Vec<(&str, Vec<Item>)>) -> Vec<Shelf> {
    shelves
        .into_iter()
        .filter(|(_, items)| !items.is_empty())
        .map(|(title, items)| Shelf {
            title: title.to_owned(),
            items,
        })
        .collect()
}

/// The tracks among some items.
fn tracks(items: Vec<Item>) -> Vec<Track> {
    items
        .into_iter()
        .filter_map(|item| match item {
            Item::Track(track) => Some(track),
            _ => None,
        })
        .collect()
}

/// What is inside a container, as the shelves of its page: what can be
/// opened first, then the songs.
fn page(title: &str, inside: Vec<Item>, folders: &str) -> Page {
    let (songs, others): (Vec<Item>, Vec<Item>) = inside
        .into_iter()
        .partition(|item| matches!(item, Item::Track(_)));
    Page {
        title: title.to_owned(),
        shelves: shelves(vec![(folders, others), ("Songs", songs)]),
    }
}

const ALBUMS: &str = "object.container.album.musicAlbum";
const ARTISTS: &str = "object.container.person.musicArtist";
const PLAYLISTS: &str = "object.container.playlistContainer";
const SONGS: &str = "object.item.audioItem";

#[async_trait]
impl Provider for UpnpProvider {
    fn id(&self) -> &ProviderId {
        &self.id
    }

    fn display_name(&self) -> &str {
        "UPnP/DLNA"
    }

    fn kind(&self) -> SourceKind {
        SourceKind::Network
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::none()
            .with(Capability::Auth)
            .with(Capability::Home)
            .with(Capability::Moods)
            .with(Capability::Search)
            .with(Capability::Catalog)
            .with(Capability::TrackInfo)
            .with(Capability::Library)
    }

    /// Answers with where the server says the track's audio is, asked of
    /// it afresh: the address is the server's to change, and it is held
    /// to the server's own number each time (`didl` has which of several
    /// is taken). It is plain `http` on the user's network, with no
    /// header and nothing in it that is anyone's secret.
    ///
    /// The quality asked for changes nothing: the file is played as it
    /// is wherever the server offers it.
    async fn playback(&self, track: &TrackId, _options: &ResolveOptions) -> Result<Playback> {
        self.own(track.provider(), track.raw())?;
        let server = match self.server().await {
            // Of a song only the words are shown, so they are these.
            Err(ProviderError::AuthExpired) => return Err(self.expired().await),
            server => server?,
        };
        let object = self.object(track.provider(), track.raw(), |kind| kind == Kind::Track)?;
        let thing = self.one(&server, &object, &track.to_string()).await?;
        let sound = thing
            .sound
            .filter(|_| thing.kind == Kind::Track)
            .ok_or_else(|| {
                ProviderError::Unplayable("the media server has nothing to play it from".into())
            })?;
        let mut stream = StreamDescriptor::from_url(sound.url);
        // No proxy is ever asked for a server on the user's network.
        stream.own_server = Some(OwnServer { direct: true });
        stream.codec = sound
            .kind
            .split_once('/')
            .map(|(_, name)| name.trim_start_matches("x-").to_owned());
        stream.bitrate_kbps = sound.bitrate_kbps;
        stream.duration = sound.duration;
        Ok(Playback::Stream(stream))
    }

    /// The chosen server, as the one who is signed in. Answered from
    /// what is kept: the server is not asked whether it is still there
    /// until something is wanted of it. One that was then found to be
    /// answered for elsewhere has to be chosen again.
    async fn auth_state(&self) -> AuthState {
        match &*self.standing().await {
            Standing::Elsewhere { .. } => AuthState::Expired,
            Standing::Chosen { kept, .. } => AuthState::SignedIn(account(&kept.name)),
            Standing::Unread | Standing::Nobody => AuthState::SignedOut,
        }
    }

    /// Chooses a server: one of those the last look found, by its id,
    /// or by what was typed where its address goes. See the crate's own
    /// words. A user name and a password are dropped unread.
    async fn sign_in(&self, credentials: Credentials) -> Result<Account> {
        let address = match credentials {
            Credentials::Choice(udn) => return self.choose(&udn).await,
            Credentials::Server { address, .. } => address,
            _ => {
                return Err(ProviderError::Other(
                    "A UPnP/DLNA media server is picked from the ones found on your network, \
                     or chosen by its address there."
                        .into(),
                ));
            }
        };
        let _changing = self.changing.lock().await;
        let device = self.typed(&address).await?;
        Ok(self.adopt(device).await)
    }

    /// Forgets the chosen server. Nothing is told to the server: it
    /// never knew.
    async fn sign_out(&self) -> Result<()> {
        let _changing = self.changing.lock().await;
        *self.standing().await = Standing::Nobody;
        self.known().clear();
        self.found().clear();
        self.secrets
            .clear(PROVIDER_ID)
            .await
            .map_err(|error| ProviderError::Other(format!("forgotten, but {error}")))
    }

    /// Picking from what a look found comes first; the address is for a
    /// server that answers no search.
    fn sign_in_methods(&self) -> Vec<SignInMethod> {
        vec![SignInMethod::Pick, SignInMethod::Server]
    }

    /// A media server has no accounts: its address is all there is to
    /// give.
    fn server_sign_in(&self) -> ServerSignIn {
        ServerSignIn {
            user: Needed::Unused,
            password: Needed::Unused,
            password_kept: false,
        }
    }

    /// One search of the network: [`Self::discover`].
    async fn sign_in_choices(&self) -> Result<Vec<SignInChoice>> {
        let found = self.discover().await?;
        Ok(found.into_iter().map(choice).collect())
    }

    /// What [`Self::library`] answers, the albums first: a server has
    /// nothing that is liked or was played before.
    fn library_sections(&self) -> Vec<LibrarySection> {
        vec![
            LibrarySection::Albums,
            LibrarySection::Artists,
            LibrarySection::Playlists,
            LibrarySection::Tracks,
        ]
    }

    /// A category here is a folder of the server's.
    fn categories_name(&self) -> Option<String> {
        Some("Folders".into())
    }

    /// What is at the top of the server: its folders, and any songs that
    /// lie there.
    async fn home(&self) -> Result<Page> {
        let server = self.server().await?;
        let inside = self.list(&server, Wanted::Inside("0"), PAGE).await?;
        let items = self.items(&server, &inside).await;
        Ok(page("Home", items, "On this server"))
    }

    /// The server's top folders, and nothing else: the way into its
    /// tree.
    async fn moods(&self) -> Result<Page> {
        let server = self.server().await?;
        let inside = self.list(&server, Wanted::Inside("0"), PAGE).await?;
        let udn = &server.device.udn;
        let folders: Vec<Item> = {
            let mut known = self.known();
            inside
                .iter()
                .filter(|thing| thing.kind != Kind::Track)
                .filter_map(|thing| {
                    // Noted as what it is, and shown as a folder: here
                    // each is a way into the tree, whatever its class.
                    let raw = known.note(udn, &thing.object, thing.kind);
                    Some(Item::Category(Category {
                        id: CategoryId::new(self.id.clone(), raw).ok()?,
                        title: thing.title.clone(),
                        color: None,
                    }))
                })
                .collect()
        };
        Ok(Page {
            title: "Folders".into(),
            shelves: shelves(vec![("On this server", folders)]),
        })
    }

    /// A folder: what can be opened in it, and its songs.
    async fn category(&self, id: &CategoryId) -> Result<Page> {
        self.own(id.provider(), id.raw())?;
        let server = self.server().await?;
        let object = self.object(id.provider(), id.raw(), |kind| kind != Kind::Track)?;
        let what = id.to_string();
        let (about, inside) = tokio::try_join!(
            self.one(&server, &object, &what),
            self.list(&server, Wanted::Inside(&object), MOST_OF_LIST),
        )?;
        Ok(page(
            &about.title,
            self.items(&server, &inside).await,
            "Folders",
        ))
    }

    /// Asks the server's own Search action for titles that hold the
    /// text, each kind by its class. A server that cannot search titles
    /// is not searched some other way.
    async fn search(&self, query: &SearchQuery) -> Result<SearchResults> {
        if matches!(
            query.filter,
            Some(SearchFilter::Podcasts | SearchFilter::Episodes)
        ) {
            return Err(ProviderError::Unsupported(Capability::Podcasts));
        }
        let server = self.server().await?;
        let text = xml::clean(&query.text, MOST_QUERY);
        if text.is_empty() {
            return Ok(SearchResults::default());
        }
        let caps = self.caps(&server).await?;
        if !caps.title {
            return Err(ProviderError::Other(
                "This media server cannot search. Its folders are on the Home page.".into(),
            ));
        }
        let most = |filter, beside_others| match query.filter {
            None => beside_others,
            Some(only) if only == filter => PAGE,
            Some(_) => 0,
        };
        let wanted = [
            (Kind::Track, SONGS, most(SearchFilter::Tracks, SHELF)),
            (Kind::Album, ALBUMS, most(SearchFilter::Albums, FEW)),
            (Kind::Artist, ARTISTS, most(SearchFilter::Artists, FEW)),
            (
                Kind::Playlist,
                PLAYLISTS,
                most(SearchFilter::Playlists, FEW),
            ),
        ];
        let found: Vec<Vec<Thing>> = if caps.class {
            let each = wanted.map(|(kind, class, most)| {
                let criteria = criteria(Some(class), Some(&text));
                let server = &server;
                async move {
                    let mut things = self.list(server, Wanted::Matching(&criteria), most).await?;
                    things.retain(|thing| thing.kind == kind);
                    Ok::<_, ProviderError>(things)
                }
            });
            let [songs, albums, artists, playlists] = each;
            let (songs, albums, artists, playlists) =
                tokio::try_join!(songs, albums, artists, playlists)?;
            vec![songs, albums, artists, playlists]
        } else {
            // One search for everything with such a title, sorted here.
            let criteria = criteria(None, Some(&text));
            let all = self
                .list(&server, Wanted::Matching(&criteria), PAGE)
                .await?;
            wanted
                .iter()
                .map(|(kind, _, most)| {
                    let of_kind = all.iter().filter(|thing| thing.kind == *kind);
                    of_kind.take(*most).cloned().collect()
                })
                .collect()
        };
        let mut built = Vec::new();
        for (title, things) in ["Songs", "Albums", "Artists", "Playlists"]
            .into_iter()
            .zip(found)
        {
            built.push((title, self.items(&server, &things).await));
        }
        Ok(SearchResults {
            top: None,
            shelves: shelves(built),
        })
    }

    async fn track(&self, id: &TrackId) -> Result<Track> {
        self.own(id.provider(), id.raw())?;
        let server = self.server().await?;
        let object = self.object(id.provider(), id.raw(), |kind| kind == Kind::Track)?;
        let what = id.to_string();
        let thing = self.one(&server, &object, &what).await?;
        tracks(self.items(&server, &[thing]).await)
            .pop()
            .ok_or(ProviderError::NotFound(what))
    }

    /// An album's songs, in the order the server gives them. Anything
    /// else that lies in the album's container is not shown.
    async fn album(&self, id: &AlbumId) -> Result<(Album, Vec<Track>)> {
        self.own(id.provider(), id.raw())?;
        let server = self.server().await?;
        let object = self.object(id.provider(), id.raw(), |kind| kind == Kind::Album)?;
        let what = id.to_string();
        let (about, inside) = self.opened(&server, &object, &what).await?;
        let Item::Album(album) = about else {
            return Err(ProviderError::NotFound(what));
        };
        let mut songs = tracks(inside);
        for song in &mut songs {
            // A song in the album's own container is on that album.
            match &mut song.album {
                Some(named) if named.title == album.title => named.id = Some(album.id.clone()),
                Some(_) => {}
                none => {
                    *none = Some(AlbumRef {
                        id: Some(album.id.clone()),
                        title: album.title.clone(),
                    });
                }
            }
        }
        Ok((album, songs))
    }

    /// What lies in an artist's container: albums as a rule, and songs.
    async fn artist(&self, id: &ArtistId) -> Result<(Artist, Page)> {
        self.own(id.provider(), id.raw())?;
        let server = self.server().await?;
        let object = self.object(id.provider(), id.raw(), |kind| kind == Kind::Artist)?;
        let what = id.to_string();
        let (about, inside) = self.opened(&server, &object, &what).await?;
        let Item::Artist(artist) = about else {
            return Err(ProviderError::NotFound(what));
        };
        let (albums, rest): (Vec<Item>, Vec<Item>) = inside
            .into_iter()
            .partition(|item| matches!(item, Item::Album(_)));
        let (songs, folders): (Vec<Item>, Vec<Item>) = rest
            .into_iter()
            .partition(|item| matches!(item, Item::Track(_)));
        let page = Page {
            title: artist.name.clone(),
            shelves: shelves(vec![
                ("Albums", albums),
                ("Songs", songs),
                ("Folders", folders),
            ]),
        };
        Ok((artist, page))
    }

    /// A playlist's songs. It is the server's and cannot be changed from
    /// here.
    async fn playlist(&self, id: &PlaylistId) -> Result<(Playlist, Vec<Track>)> {
        self.own(id.provider(), id.raw())?;
        let server = self.server().await?;
        let object = self.object(id.provider(), id.raw(), |kind| kind == Kind::Playlist)?;
        let what = id.to_string();
        let (about, inside) = self.opened(&server, &object, &what).await?;
        let Item::Playlist(playlist) = about else {
            return Err(ProviderError::NotFound(what));
        };
        Ok((playlist, tracks(inside)))
    }

    /// The whole of the server's albums, artists, playlists or songs,
    /// where its search can find things by their class. It has nothing
    /// that is liked, played before or anyone's own.
    async fn library(&self, section: LibrarySection) -> Result<Vec<Item>> {
        let (class, kind) = match section {
            LibrarySection::Playlists => (PLAYLISTS, Kind::Playlist),
            LibrarySection::Tracks => (SONGS, Kind::Track),
            LibrarySection::Albums => (ALBUMS, Kind::Album),
            LibrarySection::Artists => (ARTISTS, Kind::Artist),
            LibrarySection::Liked => return Err(ProviderError::Unsupported(Capability::Rating)),
            LibrarySection::History => {
                return Err(ProviderError::Unsupported(Capability::History));
            }
            LibrarySection::Podcasts => {
                return Err(ProviderError::Unsupported(Capability::Podcasts));
            }
            LibrarySection::Uploads => {
                return Err(ProviderError::Unsupported(Capability::Uploads));
            }
        };
        let server = self.server().await?;
        self.all_of(&server, class, kind).await
    }
}
