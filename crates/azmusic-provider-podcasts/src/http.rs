// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Asking the server a feed is on.
//!
//! No log line and no error names an address or repeats the HTTP library's
//! words, which would: a feed's address can be a paying listener's own.
//!
//! What a stranger named is asked by a client of its own, which looks
//! names up through [`Names`] and connects to nothing on the user's own
//! network: a public name can be pointed at any number.

use std::collections::HashSet;
use std::error::Error as StdError;
use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use azmusic_provider::ProviderError;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{
    ACCEPT, CONTENT_TYPE, ETAG, HeaderMap, HeaderName, IF_MODIFIED_SINCE, IF_NONE_MATCH,
    LAST_MODIFIED, LOCATION, RETRY_AFTER,
};
use reqwest::{Client, Response, StatusCode};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::address::{self, Place};

/// What azmusic calls itself, to whoever serves a feed or an episode.
pub(crate) const USER_AGENT: &str = concat!("azmusic/", env!("CARGO_PKG_VERSION"));

/// What is asked for. Many servers send a feed as whatever they like, so
/// nothing is refused by its kind.
const KINDS: &str = "application/rss+xml, application/atom+xml, application/xml;q=0.9, \
                     text/xml;q=0.9, */*;q=0.5";

/// How often a feed's address may send azmusic on to another. Feeds that
/// have moved from one host to the next do so two or three times.
const MOST_MOVES: usize = 5;

/// The longest `ETag` or date a server may have azmusic keep.
const LONGEST_MARK: usize = 512;

/// How long a feed is left alone after its server has answered, whatever
/// the answer was. It is the least there is between two requests for one
/// feed that nobody typed the address of.
pub(crate) const FLOOR: Duration = Duration::from_secs(30 * 60);

/// The same after no server could be reached at all, which is as a rule
/// this computer's own network, back in a moment.
const AFTER_SILENCE: Duration = Duration::from_secs(60);

/// The longest a server may ask to be left alone.
pub(crate) const LONGEST_WAIT: Duration = Duration::from_secs(24 * 60 * 60);

/// How long a server gets, and how much of its answer is read.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    /// To take the connection.
    pub(crate) connect: Duration,
    /// To send the next piece of its answer.
    pub(crate) silence: Duration,
    /// For everything, every redirect included.
    pub(crate) whole: Duration,
    /// In bytes. A feed that is longer is read this far: the newest
    /// episodes come first in nearly every one.
    pub(crate) read: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(10),
            silence: Duration::from_secs(15),
            whole: Duration::from_secs(60),
            read: 16 * 1024 * 1024,
        }
    }
}

/// What a server said a version of a feed is known by, to ask later
/// whether there is another.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Marks {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) etag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) modified: Option<String>,
}

/// What came back.
#[derive(Debug)]
pub(crate) enum Came {
    /// Nothing has changed since the marks were given.
    Same,
    /// This.
    Body(Box<Body>),
}

pub(crate) struct Body {
    /// Where it came from in the end.
    pub(crate) from: Place,
    /// The address to ask from now on: the one that was asked, or where
    /// that has moved for good.
    pub(crate) address: Place,
    pub(crate) marks: Marks,
    /// The encoding the server named.
    pub(crate) charset: Option<String>,
    pub(crate) bytes: Vec<u8>,
    /// Whether it was longer than is read.
    pub(crate) cut: bool,
}

impl std::fmt::Debug for Body {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Body")
            .field("bytes", &self.bytes.len())
            .field("cut", &self.cut)
            .finish_non_exhaustive()
    }
}

/// Why there is no feed, and how long to leave its server alone for it.
#[derive(Debug, Clone)]
pub(crate) struct Failure {
    pub(crate) error: ProviderError,
    pub(crate) wait: Duration,
    /// Whether no connection was taken at the address that was asked, so
    /// that nothing of it was said to anyone. Only then may the same be
    /// asked without encryption: whoever can spoil an encrypted
    /// connection on the way would otherwise be handed the address in the
    /// clear. When it is not certain, this is not set.
    pub(crate) nobody_there: bool,
}

impl Failure {
    /// The server answered, and not with a feed.
    pub(crate) fn answered(words: &str) -> Self {
        Self {
            wait: FLOOR,
            ..Self::from(ProviderError::Other(words.into()))
        }
    }

    fn silent(words: &str) -> Self {
        Self {
            wait: AFTER_SILENCE,
            ..Self::from(ProviderError::Network(words.into()))
        }
    }
}

impl Failure {
    /// Whether the server gave no answer at all, for whatever reason.
    pub(crate) fn is_silence(&self) -> bool {
        self.wait == AFTER_SILENCE
    }
}

impl From<ProviderError> for Failure {
    fn from(error: ProviderError) -> Self {
        Self {
            error,
            wait: FLOOR,
            nobody_there: false,
        }
    }
}

/// Looks names up for the client that asks what strangers named, and
/// leaves out every number that is this computer's or on a network of the
/// user's own.
///
/// Where the user has a proxy, the name that is looked up is the proxy's,
/// which they chose and which is very often close by. So the rule is for
/// the names that were noted before they were asked for, and any other
/// can only be a proxy's.
#[derive(Debug, Default)]
struct Names {
    strangers: Mutex<HashSet<String>>,
}

impl Names {
    fn note(&self, url: &Url) {
        if let Some(host) = url.host_str() {
            let mut strangers = self
                .strangers
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if !strangers.contains(host) {
                strangers.insert(host.to_owned());
            }
        }
    }
}

/// A name a stranger gave leads to the user's own network, and nowhere
/// else.
#[derive(Debug)]
struct ClosesIn;

impl std::fmt::Display for ClosesIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the name leads to the user's own network")
    }
}

impl StdError for ClosesIn {}

impl Resolve for Names {
    fn resolve(&self, name: Name) -> Resolving {
        let name = name.as_str().to_owned();
        let strangers = self
            .strangers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&name);
        Box::pin(async move {
            let mut found = look_up(&name).await?;
            if strangers && !found.is_empty() {
                found.retain(|at| !address::is_close_by_number(at.ip()));
                if found.is_empty() {
                    return Err(ClosesIn.into());
                }
            }
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

#[cfg(not(test))]
async fn look_up(name: &str) -> io::Result<Vec<SocketAddr>> {
    Ok(tokio::net::lookup_host((name, 0)).await?.collect())
}

/// In the tests no name is asked of anyone. Those under `at-home.example`
/// are public names that were pointed at this computer.
#[cfg(test)]
#[allow(clippy::unused_async)] // as the real one is
async fn look_up(name: &str) -> io::Result<Vec<SocketAddr>> {
    if name.ends_with(".at-home.example") {
        return Ok(vec![SocketAddr::from(([127, 0, 0, 1], 0))]);
    }
    Err(io::Error::other("no such host"))
}

pub(crate) struct Http {
    limits: Limits,
    /// Asks what the user named, by way of the proxy the system names, if
    /// any.
    own: Client,
    /// Asks what the user named on this computer or their own network,
    /// where a proxy as a rule cannot get. This one and the next are made
    /// when there first is such an address, since each client reads the
    /// system's certificates.
    at_home: OnceLock<Result<Client, ProviderError>>,
    /// Asks what anyone else named, wherever that is.
    strangers: OnceLock<Result<Client, ProviderError>>,
    names: Arc<Names>,
}

impl Http {
    /// The client follows no redirect by itself: every step is looked at
    /// by [`address::led_to`].
    pub(crate) fn new(limits: Limits) -> Result<Self, ProviderError> {
        Ok(Self {
            limits,
            // Nothing is ever noted in these, so they let every name be.
            own: Self::client(limits, Arc::default(), true)?,
            at_home: OnceLock::new(),
            strangers: OnceLock::new(),
            names: Arc::default(),
        })
    }

    fn client(limits: Limits, names: Arc<Names>, proxies: bool) -> Result<Client, ProviderError> {
        let builder = Client::builder()
            .user_agent(USER_AGENT)
            .redirect(reqwest::redirect::Policy::none())
            .referer(false)
            .dns_resolver(names)
            .connect_timeout(limits.connect)
            .read_timeout(limits.silence);
        // In the tests only the one about the proxy has any.
        #[cfg(test)]
        let proxies = proxies && std::env::var_os(tests::BY_PROXY).is_some();
        let builder = if proxies { builder } else { builder.no_proxy() };
        builder.build().map_err(|_| {
            ProviderError::Other("the encryption library for the network did not start".into())
        })
    }

    /// The client that may ask an address.
    fn client_for(&self, place: &Place) -> Result<&Client, ProviderError> {
        if place.own && !address::is_close_by(&place.url) {
            return Ok(&self.own);
        }
        let client = if place.own {
            self.at_home
                .get_or_init(|| Self::client(self.limits, Arc::default(), false))
        } else {
            self.names.note(&place.url);
            self.strangers
                .get_or_init(|| Self::client(self.limits, Arc::clone(&self.names), true))
        };
        client.as_ref().map_err(Clone::clone)
    }

    /// Asks an address, and where it leads. With `marks`, only for what is
    /// newer than what they were given with.
    pub(crate) async fn get(&self, address: &Place, marks: &Marks) -> Result<Came, Failure> {
        tokio::time::timeout(self.limits.whole, self.follow(address, marks))
            .await
            .unwrap_or_else(|_| Err(Failure::silent("the podcast's server took too long")))
    }

    async fn follow(&self, address: &Place, marks: &Marks) -> Result<Came, Failure> {
        let mut at = address.clone();
        // Where the address has moved for good, as long as every step so
        // far was one for good.
        let mut lasting = address.clone();
        let mut for_good = true;
        for step in 0..=MOST_MOVES {
            let client = self.client_for(&at)?;
            let mut request = client.get(at.url.clone()).header(ACCEPT, KINDS);
            for (name, value) in [
                (IF_NONE_MATCH, &marks.etag),
                (IF_MODIFIED_SINCE, &marks.modified),
            ] {
                if let Some(value) = value {
                    request = request.header(name, value);
                }
            }
            let response = request.send().await.map_err(|error| Failure {
                // Whoever led here was there.
                nobody_there: step == 0 && no_connection(&error),
                ..unreachable(&error)
            })?;
            let status = response.status();
            if status == StatusCode::NOT_MODIFIED {
                return Ok(Came::Same);
            }
            if status.is_redirection() {
                let to = header(response.headers(), &LOCATION)
                    .and_then(|to| address::led_to(&at.url, &to))
                    .ok_or_else(|| Failure::answered(NOT_FOLLOWED))?;
                at = at.leads_to(to);
                for_good &= matches!(status.as_u16(), 301 | 308);
                if for_good {
                    lasting = at.clone();
                }
                continue;
            }
            if !status.is_success() {
                return Err(refused(status, response.headers()));
            }
            return self
                .read(response, at, lasting)
                .await
                .map(|body| Came::Body(Box::new(body)));
        }
        Err(Failure::answered("The podcast's address leads in circles."))
    }

    async fn read(
        &self,
        mut response: Response,
        from: Place,
        address: Place,
    ) -> Result<Body, Failure> {
        let mark = |name| header(response.headers(), &name).filter(|it| it.len() <= LONGEST_MARK);
        let marks = Marks {
            etag: mark(ETAG),
            modified: mark(LAST_MODIFIED),
        };
        let charset = header(response.headers(), &CONTENT_TYPE).and_then(|kind| charset(&kind));
        let mut bytes = Vec::new();
        let mut cut = false;
        while let Some(piece) = response
            .chunk()
            .await
            .map_err(|error| unreachable(&error))?
        {
            let left = self.limits.read - bytes.len();
            bytes.extend_from_slice(&piece[..piece.len().min(left)]);
            if piece.len() > left {
                cut = true;
                break;
            }
        }
        Ok(Body {
            from,
            address,
            marks,
            charset,
            bytes,
            cut,
        })
    }
}

fn header(headers: &HeaderMap, name: &HeaderName) -> Option<String> {
    let value = headers.get(name)?.to_str().ok()?.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

/// The encoding in a `Content-Type`.
fn charset(kind: &str) -> Option<String> {
    kind.split(';').skip(1).find_map(|part| {
        let (name, value) = part.split_once('=')?;
        name.trim()
            .eq_ignore_ascii_case("charset")
            .then(|| value.trim().trim_matches('"').to_owned())
    })
}

/// What an answer that is no success means.
fn refused(status: StatusCode, headers: &HeaderMap) -> Failure {
    let words = match status.as_u16() {
        401 | 403 => "The podcast's server does not let azmusic have it.",
        404 | 410 => "There is no podcast at that address, or not any more.",
        429 => {
            return Failure {
                wait: asked_wait(headers),
                ..ProviderError::RateLimited.into()
            };
        }
        500..=599 => {
            return Failure {
                wait: asked_wait(headers),
                ..ProviderError::Network("the podcast's server has trouble".into()).into()
            };
        }
        _ => "The podcast's server gave an answer azmusic does not know.",
    };
    Failure::answered(words)
}

/// How long a server asks to be left alone, within reason.
fn asked_wait(headers: &HeaderMap) -> Duration {
    header(headers, &RETRY_AFTER)
        .and_then(|value| value.parse().ok())
        .map_or(FLOOR, Duration::from_secs)
        .clamp(FLOOR, LONGEST_WAIT)
}

/// What led to an error, one below the other.
fn causes(error: &reqwest::Error) -> impl Iterator<Item = &(dyn StdError + 'static)> {
    std::iter::successors(StdError::source(error), |cause| StdError::source(*cause))
}

/// Whether an error says for certain that the server took no connection.
///
/// `is_connect` alone does not: what goes wrong while the encryption is
/// agreed on, an untrusted certificate included, counts as connecting,
/// and so does a server that takes the connection and then says nothing.
/// So it is looked for that the step before that failed. The HTTP library
/// has only words for which step it was; should those change, this
/// answers `false` and a test fails.
fn no_connection(error: &reqwest::Error) -> bool {
    error.is_connect()
        && causes(error).any(|cause| {
            let refused = cause
                .source()
                .and_then(|below| below.downcast_ref::<io::Error>())
                .is_some_and(|below| {
                    use io::ErrorKind::{ConnectionRefused, TimedOut};
                    matches!(below.kind(), ConnectionRefused | TimedOut)
                });
            refused && cause.to_string() == "tcp connect error"
        })
}

const NOT_FOLLOWED: &str = "The podcast's address leads to one azmusic does not follow.";

/// Why a server could not be reached, in words of azmusic's own.
fn unreachable(error: &reqwest::Error) -> Failure {
    if causes(error).any(|cause| cause.is::<ClosesIn>()) {
        return Failure::answered(NOT_FOLLOWED);
    }
    Failure::silent(if error.is_timeout() {
        "the podcast's server took too long"
    } else if causes(error).any(|cause| cause.to_string().contains("certificate")) {
        "this computer does not trust the podcast's server"
    } else if error.is_connect() {
        "the podcast's server could not be reached"
    } else {
        "the connection to the podcast's server broke off"
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Set in the run of a test that is to use the system's proxy.
    pub(super) const BY_PROXY: &str = "AZMUSIC_TEST_ASKS_BY_PROXY";

    #[test]
    fn who_named_an_address_and_where_it_is_decide_how_it_is_asked() {
        let http = Http::new(Limits::default()).expect("a client");
        let place = |own, address: &str| Place {
            url: Url::parse(address).expect("an address"),
            own,
        };
        let is = |place: &Place, wanted: &OnceLock<Result<Client, ProviderError>>| {
            let client = http.client_for(place).expect("a client");
            let wanted = wanted.get().and_then(|made| made.as_ref().ok());
            wanted.is_some_and(|wanted| std::ptr::eq(client, wanted))
        };
        let at_home = [
            "http://192.168.1.20/feed",
            "http://169.254.7.9/feed",
            "http://[fe80::7]/feed",
            "http://100.64.0.1/feed",
            "https://nas.lan/feed",
        ];
        for address in at_home {
            assert!(is(&place(true, address), &http.at_home), "{address}");
        }
        for address in ["https://shows.example/feed", "http://8.8.8.8/feed"] {
            let client = http.client_for(&place(true, address)).expect("a client");
            assert!(std::ptr::eq(client, &http.own), "{address}");
        }
        // A stranger's word is held to the same whatever it names.
        for address in at_home.into_iter().chain(["https://shows.example/feed"]) {
            assert!(is(&place(false, address), &http.strangers), "{address}");
        }
    }

    /// The proxy a program is to use is in its environment, which a test
    /// cannot change for itself alone. So this one runs itself once more,
    /// with the variables set.
    #[tokio::test]
    async fn only_a_feed_the_user_has_at_home_is_asked_without_the_proxy() {
        let url = |address: &str| Url::parse(address).expect("an address");
        if std::env::var_os(BY_PROXY).is_some() {
            let http = Http::new(Limits::default()).expect("a client");
            let marks = Marks::default();
            // No name is asked of anyone here, and nothing listens there.
            for typed in [
                "http://home-1.localhost:9/",
                "http://home-2:9/",
                "http://home-3.lan:9/",
                "http://home-4.home.arpa:9/",
                "http://home-5.internal:9/",
                "http://home-6.local:9/",
                "http://127.0.0.1:9/home-7",
                "http://[::ffff:127.0.0.1]:9/home-8",
                "http://typed.example/",
            ] {
                let asked = http.get(&Place::own(url(typed)), &marks).await;
                assert!(asked.is_err(), "{typed}");
            }
            // What a stranger named is not looked for at home, whatever
            // it is called.
            for named in ["http://named.example/", "http://named.lan/"] {
                let asked = http.get(&Place::strangers(url(named)), &marks).await;
                assert!(asked.is_err(), "{named}");
            }
            return;
        }
        let proxy = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        let address = format!("http://{}", proxy.local_addr().expect("an address"));
        let (asked, heard) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            use std::io::{BufRead, BufReader, Write};
            for connection in proxy.incoming().map_while(Result::ok) {
                let mut lines = BufReader::new(&connection).lines();
                let wanted = lines.next().and_then(Result::ok);
                for _ in lines
                    .map_while(Result::ok)
                    .take_while(|line| !line.is_empty())
                {}
                let refused = "HTTP/1.1 502 No\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                let _ = (&connection).write_all(refused.as_bytes());
                if asked.send(wanted.unwrap_or_default()).is_err() {
                    break;
                }
            }
        });
        let mut again = std::process::Command::new(std::env::current_exe().expect("this test"));
        again.args([
            "--exact",
            "http::tests::only_a_feed_the_user_has_at_home_is_asked_without_the_proxy",
        ]);
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().to_lowercase().ends_with("_proxy") {
                again.env_remove(name);
            }
        }
        again.env(BY_PROXY, "1");
        for name in ["http_proxy", "https_proxy", "all_proxy"] {
            again.env(name, &address);
        }
        let ran = again.output().expect("it runs");
        assert!(
            ran.status.success(),
            "{}",
            String::from_utf8_lossy(&ran.stdout)
        );
        let asked: Vec<String> = heard.try_iter().collect();
        assert_eq!(
            asked,
            [
                "GET http://typed.example/ HTTP/1.1",
                "GET http://named.example/ HTTP/1.1",
                "GET http://named.lan/ HTTP/1.1",
            ]
        );
    }

    #[test]
    fn a_server_is_left_alone_for_as_long_as_it_asks_within_reason() {
        let wait = |value: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(RETRY_AFTER, value.parse().expect("a header"));
            asked_wait(&headers)
        };
        assert_eq!(wait("7200"), Duration::from_secs(7200));
        assert_eq!(wait("1"), FLOOR);
        assert_eq!(wait("999999999"), LONGEST_WAIT);
        assert_eq!(wait("Fri, 25 Dec 2026 21:00:00 GMT"), FLOOR);
    }

    #[test]
    fn an_encoding_is_read_out_of_the_kind() {
        assert_eq!(charset("text/xml; Charset=\"utf-8\""), Some("utf-8".into()));
        assert_eq!(charset("text/xml"), None);
    }
}
