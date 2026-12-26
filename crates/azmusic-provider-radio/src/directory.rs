// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Requests to the Radio Browser directory.
//!
//! The directory is a handful of servers that anyone may ask, with no key
//! and no account. Its own pages ask three things of a client
//! (<https://api.radio-browser.info/howto>, read on 26 December 2026), and
//! this module is where each is done:
//!
//! - **Say who is asking**: every request names azmusic and its version
//!   in `User-Agent`.
//! - **Find the servers by looking up `all.api.radio-browser.info`, mix
//!   them, use the first, and go on to the next when a request fails.**
//!   The name is looked up for its addresses and a request goes to one
//!   of them under that same name, which every server answers to. The
//!   directory also suggests asking each address for its own name, to
//!   show a user; azmusic shows no server and so asks no such thing.
//! - **Tell the directory when a station is listened to**
//!   ([`Directory::count`]), which is how it knows what is popular.
//!
//! Nothing here is a secret, but a search is what somebody typed: a log
//! line names the kind of request and never its address.

use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use azmusic_provider::{ProviderError, Result};
use reqwest::StatusCode;
use serde_json::Value;
use tokio::sync::Mutex;
use tokio::time::timeout;
use url::Url;

/// The name all the directory's servers answer to.
const POOL: &str = "all.api.radio-browser.info";

/// How long a server gets to take a connection, to answer in full, and
/// how long one question may take with every server it was put to.
const CONNECT_WAIT: Duration = Duration::from_secs(5);
const WAIT: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 15 });
const WHOLE_WAIT: Duration = Duration::from_secs(30);

/// How long the name may take to be looked up.
const LOOKUP_WAIT: Duration = Duration::from_secs(10);

/// The most of a reply that is read. A hundred stations are some hundred
/// kilobytes, and every country there is a tenth of that.
const MOST_READ: usize = 4 * 1024 * 1024;

/// How many servers one question is put to before it is given up.
const MOST_TRIES: usize = 3;

/// How long the addresses the name gave are gone by. The directory's
/// servers come and go, and a new one is found by looking again.
const LOOK_AGAIN_AFTER: Duration = Duration::from_secs(60 * 60);

/// Looks up where the servers are: their addresses, in the order to try
/// them in.
type Lookup = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = Vec<SocketAddr>> + Send>> + Send + Sync>;

/// The directory, wherever it is.
pub(crate) struct Directory {
    place: Place,
}

enum Place {
    /// Several servers under one name, to be found and chosen among.
    Pool {
        /// The address every server is asked at: the name they share.
        base: Url,
        lookup: Lookup,
        servers: Mutex<Servers>,
    },
    /// One server at an address that was given.
    One { base: Url, client: reqwest::Client },
}

/// The servers of a pool, as far as they are known.
#[derive(Default)]
struct Servers {
    /// The ones still to be tried, the next one last.
    left: Vec<SocketAddr>,
    /// When they were looked up.
    looked_up: Option<Instant>,
    /// The one in use.
    current: Option<(SocketAddr, reqwest::Client)>,
}

impl std::fmt::Debug for Directory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let place = match &self.place {
            Place::Pool { .. } => "the directory's servers",
            Place::One { .. } => "one server",
        };
        f.debug_struct("Directory")
            .field("place", &place)
            .finish_non_exhaustive()
    }
}

/// Why one server did not answer a question.
enum Failed {
    /// In a way another server may not: it is not there, took too long,
    /// or is out of order.
    Here(ProviderError),
    /// In a way every server would.
    Everywhere(ProviderError),
}

impl Directory {
    /// The Radio Browser directory itself.
    pub(crate) fn pool() -> Self {
        let lookup: Lookup = Arc::new(|| Box::pin(look_up()));
        Self::pool_at(&format!("https://{POOL}"), lookup).expect("the directory's name is one")
    }

    /// Servers that share a name, found by `lookup`.
    fn pool_at(base: &str, lookup: Lookup) -> Option<Self> {
        Some(Self {
            place: Place::Pool {
                base: base_of(base)?,
                lookup,
                servers: Mutex::default(),
            },
        })
    }

    /// A directory at one address, for a stand-in on this computer:
    /// `http://127.0.0.1:<port>`. `None` for anything else.
    pub(crate) fn on_this_computer(address: &str) -> Option<Self> {
        let base = base_of(address)?;
        let here = matches!(
            base.host()?,
            url::Host::Ipv4(ip) if ip.is_loopback()
        ) || matches!(base.host()?, url::Host::Ipv6(ip) if ip.is_loopback());
        if !here {
            return None;
        }
        Some(Self {
            place: Place::One {
                base,
                client: client(None).ok()?,
            },
        })
    }

    /// Whether this is a stand-in on this computer and not the directory.
    pub(crate) fn is_here(&self) -> bool {
        matches!(self.place, Place::One { .. })
    }

    /// Asks for one of the directory's lists and reads the answer as
    /// JSON. `what` names the kind of request for the log; `path` is the
    /// parts of the address after `json`, each written out as it stands.
    pub(crate) async fn ask(
        &self,
        what: &'static str,
        path: &[&str],
        query: &[(&str, &str)],
    ) -> Result<Value> {
        let body = match timeout(WHOLE_WAIT, self.get(what, path, query)).await {
            Ok(body) => body?,
            Err(_) => return Err(too_slow()),
        };
        serde_json::from_slice(&body).map_err(|_| unreadable())
    }

    /// Tells the directory that a station was started, which it counts
    /// once a day for an address. Its answer is of no use here.
    pub(crate) async fn count(&self, uuid: &str) -> Result<()> {
        match timeout(WHOLE_WAIT, self.get("count", &["url", uuid], &[])).await {
            Ok(done) => done.map(|_| ()),
            Err(_) => Err(too_slow()),
        }
    }

    async fn get(
        &self,
        what: &'static str,
        path: &[&str],
        query: &[(&str, &str)],
    ) -> Result<Vec<u8>> {
        let address = |base: &Url| {
            let mut url = base.clone();
            if let Ok(mut parts) = url.path_segments_mut() {
                // Each part is written out so that nothing in it is
                // taken for a part of its own.
                parts.pop_if_empty().push("json").extend(path);
            }
            if !query.is_empty() {
                url.query_pairs_mut().extend_pairs(query);
            }
            url
        };
        match &self.place {
            Place::One { base, client } => {
                tracing::debug!(what, "asking the stand-in for the radio directory");
                fetch(client, address(base))
                    .await
                    .map_err(|failed| match failed {
                        Failed::Here(error) | Failed::Everywhere(error) => error,
                    })
            }
            Place::Pool {
                base,
                lookup,
                servers,
            } => {
                let mut last = unreachable_error();
                for attempt in 0..MOST_TRIES {
                    let Some((server, client)) = next_server(base, lookup, servers).await else {
                        return Err(last);
                    };
                    tracing::debug!(what, attempt, "asking the radio directory");
                    match fetch(&client, address(base)).await {
                        Ok(body) => return Ok(body),
                        Err(Failed::Everywhere(error)) => return Err(error),
                        Err(Failed::Here(error)) => {
                            tracing::debug!(what, %error, "a server of the radio directory failed; trying the next");
                            let mut servers = servers.lock().await;
                            if servers
                                .current
                                .as_ref()
                                .is_some_and(|(current, _)| *current == server)
                            {
                                servers.current = None;
                            }
                            last = error;
                        }
                    }
                }
                Err(last)
            }
        }
    }
}

/// The server to ask: the one in use, or the next of those the name
/// gave, which is looked up when none are left or the answer is old.
async fn next_server(
    base: &Url,
    lookup: &Lookup,
    servers: &Mutex<Servers>,
) -> Option<(SocketAddr, reqwest::Client)> {
    let mut servers = servers.lock().await;
    let old = servers
        .looked_up
        .is_none_or(|at| at.elapsed() > LOOK_AGAIN_AFTER);
    if let Some(current) = &servers.current
        && !old
    {
        return Some(current.clone());
    }
    if servers.left.is_empty() || old {
        let mut found = timeout(LOOKUP_WAIT, lookup()).await.unwrap_or_default();
        // The next one is taken off the end.
        found.reverse();
        servers.left = found;
        servers.looked_up = Some(Instant::now());
        servers.current = None;
    }
    let host = base.host_str()?;
    while let Some(server) = servers.left.pop() {
        if let Ok(client) = client(Some((host, server))) {
            servers.current = Some((server, client.clone()));
            return Some((server, client));
        }
    }
    None
}

/// The addresses the directory's name leads to, mixed, so that its
/// servers share the work.
async fn look_up() -> Vec<SocketAddr> {
    let mut found: Vec<SocketAddr> = match tokio::net::lookup_host((POOL, 443)).await {
        Ok(found) => found.collect(),
        Err(_) => Vec::new(),
    };
    found.sort();
    found.dedup();
    shuffle(&mut found);
    found
}

/// Puts a list in an order nobody can tell beforehand. What decides is
/// the standard library's own random key for a table, which is new in
/// every one.
fn shuffle<T>(list: &mut [T]) {
    use std::hash::{BuildHasher, Hasher};
    let pick = |below: usize| {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_usize(below);
        // A remainder of a 64-bit number fits.
        usize::try_from(hasher.finish() % (below as u64)).unwrap_or(0)
    };
    for last in (1..list.len()).rev() {
        list.swap(last, pick(last + 1));
    }
}

/// An HTTP client: one that names azmusic, follows nobody anywhere else
/// and gives up in time. With a `server`, every request to that host goes
/// to that address.
fn client(server: Option<(&str, SocketAddr)>) -> Result<reqwest::Client> {
    let mut builder = reqwest::Client::builder()
        // "Send a descriptive http agent string", as the directory asks.
        .user_agent(concat!("azmusic/", env!("CARGO_PKG_VERSION")))
        .redirect(reqwest::redirect::Policy::none())
        .referer(false)
        .connect_timeout(CONNECT_WAIT)
        .timeout(WAIT);
    if let Some((host, address)) = server {
        builder = builder.resolve(host, address);
    }
    #[cfg(test)]
    let builder = builder.no_proxy();
    builder.build().map_err(|_| {
        ProviderError::Other("the encryption library for the network did not start".into())
    })
}

/// One request, and its answer read to [`MOST_READ`].
async fn fetch(client: &reqwest::Client, url: Url) -> std::result::Result<Vec<u8>, Failed> {
    let mut response = client
        .get(url)
        .send()
        .await
        .map_err(|error| Failed::Here(not_reached(&error)))?;
    let status = response.status();
    if !status.is_success() {
        return Err(match status {
            StatusCode::NOT_FOUND => Failed::Everywhere(ProviderError::NotFound(
                "the radio directory does not have it".into(),
            )),
            StatusCode::TOO_MANY_REQUESTS => Failed::Everywhere(ProviderError::RateLimited),
            status if status.is_server_error() => Failed::Here(ProviderError::Network(
                "the radio directory is out of order".into(),
            )),
            _ => Failed::Everywhere(unreadable()),
        });
    }
    if response
        .content_length()
        .is_some_and(|length| length > MOST_READ as u64)
    {
        return Err(Failed::Everywhere(too_much()));
    }
    let mut body = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                if body.len() + chunk.len() > MOST_READ {
                    return Err(Failed::Everywhere(too_much()));
                }
                body.extend_from_slice(&chunk);
            }
            Ok(None) => return Ok(body),
            Err(error) => return Err(Failed::Here(not_reached(&error))),
        }
    }
}

/// The address a directory is asked at: `http` or `https`, a host, and
/// nothing after it.
fn base_of(address: &str) -> Option<Url> {
    let url = Url::parse(address).ok()?;
    let plain = matches!(url.scheme(), "http" | "https")
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(url.path(), "" | "/")
        && url.query().is_none()
        && url.fragment().is_none();
    plain.then_some(url)
}

/// Why a server could not be reached, in words of azmusic's own: the
/// library's have the address in them, and a search is in the address.
fn not_reached(error: &reqwest::Error) -> ProviderError {
    let mut causes =
        std::iter::successors(std::error::Error::source(error), |cause| cause.source());
    let words = if error.is_timeout() {
        "the radio directory took too long to answer"
    } else if causes.any(|cause| cause.to_string().contains("certificate")) {
        "this computer does not trust the radio directory's certificate"
    } else if error.is_connect() {
        "the radio directory could not be reached"
    } else {
        "the connection to the radio directory broke off"
    };
    ProviderError::Network(words.into())
}

fn unreachable_error() -> ProviderError {
    ProviderError::Network("the radio directory could not be reached".into())
}

fn too_slow() -> ProviderError {
    ProviderError::Network("the radio directory took too long to answer".into())
}

fn too_much() -> ProviderError {
    ProviderError::Incompatible("the radio directory sent more than azmusic reads".into())
}

fn unreadable() -> ProviderError {
    ProviderError::Incompatible("the radio directory's answer could not be read".into())
}

#[cfg(test)]
impl Directory {
    /// A pool under a made-up name, whose servers are at the addresses
    /// given, tried in that order.
    pub(crate) fn pool_for_test(base: &str, servers: Vec<SocketAddr>) -> Self {
        let lookup: Lookup = Arc::new(move || {
            let servers = servers.clone();
            Box::pin(async move { servers })
        });
        Self::pool_at(base, lookup).expect("a test names a base that is one")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_directory_is_asked_at_a_bare_address() {
        for good in [
            "https://all.api.radio-browser.info",
            "http://127.0.0.1:8080/",
        ] {
            assert!(base_of(good).is_some(), "{good}");
        }
        for bad in [
            "",
            "all.api.radio-browser.info",
            "file:///etc/passwd",
            "ftp://127.0.0.1/",
            "http://user:secret@127.0.0.1/",
            "http://127.0.0.1/json",
            "http://127.0.0.1/?a=b",
            "http://127.0.0.1/#a",
        ] {
            assert!(base_of(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn only_this_computer_stands_in_for_the_directory() {
        for here in [
            "http://127.0.0.1:8080",
            "http://127.0.0.9",
            "http://[::1]:9",
        ] {
            let directory = Directory::on_this_computer(here).expect(here);
            assert!(directory.is_here());
        }
        for elsewhere in [
            "http://localhost:8080",
            "http://192.168.1.4:8080",
            "https://all.api.radio-browser.info",
            "https://radio.example",
            "http://127.0.0.1.radio.example",
            "http://127.0.0.1@radio.example",
            "nothing",
        ] {
            assert!(
                Directory::on_this_computer(elsewhere).is_none(),
                "{elsewhere}"
            );
        }
        assert!(!Directory::pool().is_here());
    }

    #[test]
    fn a_shuffle_keeps_what_was_there() {
        let mut list: Vec<u32> = (0..50).collect();
        shuffle(&mut list);
        let mut sorted = list.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, (0..50).collect::<Vec<_>>());
        // Fifty things land in the order they came in once in more
        // tries than there are atoms.
        assert_ne!(list, sorted);
        shuffle::<u32>(&mut []);
        shuffle(&mut [1]);
    }
}
