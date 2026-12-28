// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Requests to a Lyrion Music Server.
//!
//! What is asked goes as JSON to one address, `jsonrpc.js`; files and
//! covers have addresses of their own. A server its owner has given a
//! password wants it with every request, as HTTP Basic has it, and offers
//! nothing in its place: no session, no key. So the password itself is in
//! the `Authorization` header of every request to such a server, and
//! nowhere else. That header is only ever made by [`Session::header_for`],
//! which makes none for an address the password may not be sent to.
//!
//! No error here repeats the HTTP library's words, which have the address
//! in them, or the server's.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use azmusic_provider::{Later, ProviderError, Result};
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue, LOCATION, WWW_AUTHENTICATE};
use reqwest::{RequestBuilder, StatusCode};
use serde_json::{Value, json};
use tokio::time::timeout;
use url::Url;

use crate::items::text;
use crate::{address, save};

/// How long a server gets to take a connection, and to answer in full.
const CONNECT_WAIT: Duration = Duration::from_secs(10);
const WAIT: Duration = Duration::from_secs(30);

/// How long a connection is kept for the next request. The server closes
/// one after 75 seconds, and must not do so just as it is used again.
const KEEP: Duration = Duration::from_secs(30);

/// The most of a reply that is read. The longest are five hundred songs at
/// a time, some two hundred kilobytes.
const MOST_READ: usize = 16 * 1024 * 1024;

/// The most of a picture that is read. One of the size asked for is some
/// tens of kilobytes, but a server that cannot make it smaller gives the
/// original.
const MOST_OF_PICTURE: usize = 8 * 1024 * 1024;

/// How long a song may take to arrive in all. This is no judgement of a
/// slow line, only an end to one that would never have any.
const WAIT_FOR_SONG: Duration = Duration::from_secs(6 * 60 * 60);

/// How much blank is read in search of how a reply begins.
const ENOUGH_TO_TELL: usize = 1024;

/// How often looking for the server follows it to another address.
const MOST_MOVES: usize = 5;

/// How a cover is asked for: the most the window shows, in its own shape.
const COVER: &str = "cover_400x400_o";

/// The name and password a server wants.
pub(crate) struct Login {
    pub(crate) username: String,
    pub(crate) password: String,
}

impl Login {
    /// One that can be sent. HTTP Basic puts a colon between the two, and
    /// the server takes the first there is.
    pub(crate) fn new(username: String, password: String) -> Result<Self> {
        if username.contains(':') {
            return Err(ProviderError::Other(
                "A user name with a colon in it cannot be used with a Lyrion server.".into(),
            ));
        }
        if username.contains(char::is_control) || password.contains(char::is_control) {
            return Err(ProviderError::Other(
                "The user name or the password has a character in it that cannot be typed.".into(),
            ));
        }
        Ok(Self { username, password })
    }
}

/// Which songs are favourites, as far as is known.
#[derive(Default)]
struct Favourites {
    /// Their addresses, and when they were asked for.
    known: Option<(Instant, HashSet<String>)>,
    /// How often one was added or taken away here.
    changes: u64,
}

/// Where the user is signed in, and with what.
pub(crate) struct Session {
    pub(crate) base: Url,
    /// Nothing for a server that asks nobody who they are.
    pub(crate) login: Option<Login>,
    favourites: Mutex<Favourites>,
    /// The name each playlist was last shown under. A number can come to
    /// mean another playlist, and what changes one goes by what the user
    /// saw.
    playlists: Mutex<HashMap<u64, String>>,
}

impl fmt::Debug for Session {
    /// Prints nothing of the sign-in.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session").finish_non_exhaustive()
    }
}

fn hold<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Session {
    /// Refuses one whose password would go where it must not.
    pub(crate) fn new(base: Url, login: Option<Login>) -> Result<Self> {
        if login.is_some() && !address::may_carry_a_password(&base) {
            return Err(not_in_the_open());
        }
        Ok(Self {
            base,
            login,
            favourites: Mutex::default(),
            playlists: Mutex::default(),
        })
    }

    /// The address of something on the server.
    pub(crate) fn address_of(&self, path: &[&str]) -> Url {
        address_of(&self.base, path)
    }

    /// The value of the `Authorization` header for an address on this
    /// server. `None` when the server wants none, and for any address that
    /// is not the server's own or that a password may not be sent to.
    pub(crate) fn header_for(&self, url: &Url) -> Option<String> {
        let login = self.login.as_ref()?;
        if url.origin() != self.base.origin() || !address::may_carry_a_password(url) {
            return None;
        }
        let pair = format!("{}:{}", login.username, login.password);
        Some(format!(
            "Basic {}",
            openssl::base64::encode_block(pair.as_bytes())
        ))
    }

    /// The favourites as they were known no longer than `within` ago.
    pub(crate) fn favourites(&self, within: Duration) -> Option<HashSet<String>> {
        hold(&self.favourites)
            .known
            .as_ref()
            .filter(|(at, _)| at.elapsed() < within)
            .map(|(_, songs)| songs.clone())
    }

    /// How often a favourite was added or taken away so far, to be looked
    /// at before the server is asked for them all.
    pub(crate) fn changes(&self) -> u64 {
        hold(&self.favourites).changes
    }

    /// Takes note of them all, unless one has changed since there were so
    /// many `changes`: what the server listed may be from before that.
    pub(crate) fn set_favourites(&self, songs: HashSet<String>, changes: u64) {
        let mut favourites = hold(&self.favourites);
        if favourites.changes == changes {
            favourites.known = Some((Instant::now(), songs));
        }
    }

    /// Takes note of one song, where the favourites are known at all.
    pub(crate) fn set_favourite(&self, song: &str, is_one: bool) {
        let mut favourites = hold(&self.favourites);
        favourites.changes += 1;
        if let Some((_, songs)) = favourites.known.as_mut() {
            if is_one {
                songs.insert(song.to_owned());
            } else {
                songs.remove(song);
            }
        }
    }

    pub(crate) fn saw_playlist(&self, number: u64, name: &str) {
        hold(&self.playlists).insert(number, name.to_owned());
    }

    pub(crate) fn seen_playlist(&self, number: u64) -> Option<String> {
        hold(&self.playlists).get(&number).cloned()
    }
}

fn address_of(base: &Url, path: &[&str]) -> Url {
    let mut url = base.clone();
    if let Ok(mut segments) = url.path_segments_mut() {
        segments.pop_if_empty().extend(path);
    }
    url
}

/// What a server said to a request that reached it.
#[derive(Debug)]
pub(crate) enum Answer {
    /// It did as it was asked, or found nothing: to many a question it
    /// cannot answer the server gives an empty result.
    Done(Value),
    /// It wants a name and password, and not the ones it got.
    Refused,
    /// It closed the connection without a word. That is how it says that
    /// something was wrong with what it was asked: an id it does not have,
    /// a setting that is missing, a command it does not know.
    Closed,
    /// Something else answered, or the server had a page for it.
    Strange(StatusCode),
}

/// One reply, as HTTP has it.
struct Reply {
    status: StatusCode,
    body: Vec<u8>,
    /// Where a redirect points.
    location: Option<String>,
    /// The kind of sign-in it asks for, in lower case.
    wants: Option<String>,
}

impl Reply {
    fn read(self) -> Result<Answer> {
        if self.status.is_success()
            && let Ok(mut whole) = serde_json::from_slice::<Value>(&self.body)
            && let Some(result) = whole.get_mut("result").filter(|result| result.is_object())
        {
            return Ok(Answer::Done(result.take()));
        }
        answer_of(self.status)
    }
}

/// What an answer without a result comes to, by its status.
pub(crate) fn answer_of(status: StatusCode) -> Result<Answer> {
    match status.as_u16() {
        300..=399 => Err(ProviderError::Other(
            "The Lyrion server has moved. Sign in again with its new address.".into(),
        )),
        401 => Ok(Answer::Refused),
        429 => Err(ProviderError::RateLimited),
        502..=504 => Err(not_ready()),
        _ => Ok(Answer::Strange(status)),
    }
}

/// A reply that is read as it comes in, for what is too large to hold.
pub(crate) struct Incoming {
    response: reqwest::Response,
    stall: Duration,
}

impl Incoming {
    pub(crate) fn status(&self) -> StatusCode {
        self.response.status()
    }

    /// How long the reply says it is, in bytes.
    pub(crate) fn length(&self) -> Option<u64> {
        self.response.content_length()
    }

    /// What kind of thing the reply says it is, in lower case and without
    /// what comes after the kind. Empty when it does not say.
    pub(crate) fn kind(&self) -> String {
        self.response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next())
            .map(|kind| kind.trim().to_ascii_lowercase())
            .unwrap_or_default()
    }

    /// Reads the next of it onto the end of `buffer`. `false` when that
    /// was all. A reply that ends before the length it gave is an error.
    pub(crate) async fn read_into(&mut self, buffer: &mut Vec<u8>) -> Result<bool> {
        let chunk = timeout(self.stall, self.response.chunk())
            .await
            .map_err(|_| stopped())?
            .map_err(|error| unreachable(&error))?;
        if let Some(chunk) = &chunk {
            buffer.extend_from_slice(chunk);
        }
        Ok(chunk.is_some())
    }

    /// Reads enough to tell a document from sound.
    pub(crate) async fn beginning(&mut self) -> Result<Vec<u8>> {
        let mut begun = Vec::new();
        while save::words(&begun).is_empty()
            && begun.len() < ENOUGH_TO_TELL
            && self.read_into(&mut begun).await?
        {}
        Ok(begun)
    }
}

/// What came of asking for a cover.
pub(crate) enum Picture {
    Here(Vec<u8>),
    /// The server says that it has none.
    None,
    /// It said something else, or nothing, which may pass.
    Failed,
}

/// What looking for a server found.
pub(crate) struct Found {
    pub(crate) base: Url,
    /// Whether it wants a name and password.
    pub(crate) asks: bool,
}

/// The HTTP client.
#[derive(Debug, Clone)]
pub(crate) struct Http {
    /// For a server on this computer or the user's own network, which no
    /// proxy is asked to reach: over plain `http` the proxy would read the
    /// password, and it could not get there as a rule.
    ///
    /// Both are made at the first request that needs them: making one
    /// reads the system's certificates, and a provider is made whether
    /// its source is on or not.
    close_by: Later<reqwest::Client>,
    /// For any other, by way of the proxy the system names, if any.
    far: Later<reqwest::Client>,
}

impl Http {
    /// Redirects are never followed by the client: one would lead the
    /// password to wherever the server, or someone in between, points.
    /// [`Http::find_server`] follows them with nothing in hand.
    pub(crate) fn new() -> Result<Self> {
        let client = |proxies: bool| {
            Later::new(move || {
                let builder = reqwest::Client::builder()
                    .user_agent(concat!("azmusic/", env!("CARGO_PKG_VERSION")))
                    .redirect(reqwest::redirect::Policy::none())
                    // The server takes a request that names a page it came
                    // from for one a web page made, and may refuse it.
                    .referer(false)
                    .pool_idle_timeout(KEEP)
                    .connect_timeout(CONNECT_WAIT)
                    .timeout(WAIT);
                let builder = if proxies { builder } else { builder.no_proxy() };
                builder.build().map_err(|_| {
                    ProviderError::Other(
                        "the encryption library for the network did not start".into(),
                    )
                })
            })
        };
        Ok(Self {
            close_by: client(false),
            far: client(true),
        })
    }

    fn client(&self, url: &Url) -> Result<&reqwest::Client> {
        if address::own_server(url).direct {
            self.close_by.made()
        } else {
            self.far.made()
        }
    }

    /// Asks the server something as `session`.
    pub(crate) async fn ask(&self, session: &Session, command: &[&str]) -> Result<Answer> {
        let url = session.address_of(&["jsonrpc.js"]);
        let request = signed(question(self.client(&url)?, &url, command), session, &url);
        match self.fetch(request, MOST_READ).await? {
            Some(reply) => reply.read(),
            None => Ok(Answer::Closed),
        }
    }

    /// A cover. Fails with [`ProviderError::AuthExpired`] when the server
    /// does not take the sign-in.
    pub(crate) async fn picture(&self, session: &Session, id: &str) -> Result<Picture> {
        let url = session.address_of(&["music", id, COVER]);
        let request = signed(self.client(&url)?.get(url.clone()), session, &url);
        let Some(reply) = self.fetch(request, MOST_OF_PICTURE).await? else {
            return Ok(Picture::Failed);
        };
        if reply.status == StatusCode::OK {
            return Ok(Picture::Here(reply.body));
        }
        match answer_of(reply.status)? {
            Answer::Refused => Err(ProviderError::AuthExpired),
            Answer::Strange(StatusCode::NOT_FOUND | StatusCode::GONE) => Ok(Picture::None),
            _ => Ok(Picture::Failed),
        }
    }

    /// Asks for a song's file, whose reply is read as it comes in. It is
    /// given up on when nothing arrives for as long as `stall`: for a song
    /// it does not have, the server says nothing and keeps the connection.
    pub(crate) async fn open(
        &self,
        session: &Session,
        url: &Url,
        stall: Duration,
    ) -> Result<Incoming> {
        let request = signed(self.client(url)?.get(url.clone()), session, url);
        let response = timeout(stall, request.timeout(WAIT_FOR_SONG).send())
            .await
            .map_err(|_| stopped())?
            .map_err(|error| unreachable(&error))?;
        Ok(Incoming { response, stall })
    }

    /// Sends a request and reads the reply. `None` when the server took it
    /// and closed the connection without one.
    async fn fetch(&self, request: RequestBuilder, most: usize) -> Result<Option<Reply>> {
        let mut response = match request.send().await {
            Ok(response) => response,
            Err(error) if is_closed(&error) => return Ok(None),
            Err(error) => return Err(unreachable(&error)),
        };
        let status = response.status();
        let header = |name| {
            response
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned)
        };
        let location = header(LOCATION);
        let wants = header(WWW_AUTHENTICATE).map(|wants| wants.to_ascii_lowercase());
        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| unreachable(&error))?
        {
            if body.len() + chunk.len() > most {
                return Err(ProviderError::Incompatible("the reply is too long".into()));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(Some(Reply {
            status,
            body,
            location,
            wants,
        }))
    }

    /// Finds the server at what the user typed and gives the address to
    /// use from then on, before anything of a sign-in is sent. The rule
    /// for guessing a scheme is in [`address`].
    pub(crate) async fn find_server(&self, typed: &str) -> Result<Found> {
        let addresses =
            address::read(typed).map_err(|words| ProviderError::Other(words.to_owned()))?;
        let error = match self.knock(&addresses.first).await {
            Ok(found) => return Ok(found),
            Err(error) => error,
        };
        if let Some(plain) = &addresses.plain {
            return match self.knock(plain).await {
                Ok(found) => Ok(found),
                // What the encrypted try met says more if it met a server.
                Err(_) if !matches!(error, ProviderError::Network(_)) => Err(error),
                Err(second) => Err(second),
            };
        }
        if addresses.guessed && matches!(error, ProviderError::Network(_)) {
            return Err(ProviderError::Other(
                "No Lyrion server answered there over https. If it is on your own network, give \
                 its number, such as 192.168.1.20:9000, or its name ending in .local."
                    .into(),
            ));
        }
        Err(error)
    }

    /// Asks an address whether a Lyrion server is there, by a question
    /// that names nobody. A redirect is followed only as far as
    /// [`address::follow`] lets it be, which is not to another host: the
    /// password goes to whatever is found here.
    async fn knock(&self, base: &Url) -> Result<Found> {
        let not_one = || ProviderError::Other("There is no Lyrion server at that address.".into());
        let mut at = address_of(base, &["jsonrpc.js"]);
        for _ in 0..=MOST_MOVES {
            let request = question(self.client(&at)?, &at, STATUS);
            let reply = self.fetch(request, MOST_READ).await?.ok_or_else(not_one)?;
            if reply.status.is_redirection() {
                let next = reply
                    .location
                    .and_then(|to| at.join(&to).ok())
                    .ok_or_else(not_one)?;
                at = address::follow(&at, next).map_err(ProviderError::Other)?;
                continue;
            }
            let asks = if reply.status == StatusCode::UNAUTHORIZED {
                // It says nothing of what it is until it knows who asks.
                if !reply.wants.is_some_and(|wants| wants.starts_with("basic")) {
                    return Err(ProviderError::Other(
                        "What answers there asks for a kind of sign-in that is not a Lyrion \
                         server's."
                            .into(),
                    ));
                }
                true
            } else {
                match reply.read()? {
                    Answer::Done(status) if is_lyrion(&status) => false,
                    _ => return Err(not_one()),
                }
            };
            let path = at
                .path()
                .strip_suffix("/jsonrpc.js")
                .ok_or_else(not_one)?
                .to_owned();
            at.set_path(&path);
            // Nothing more is taken off it: this is the address that answered.
            at.set_query(None);
            at.set_fragment(None);
            return Ok(Found { base: at, asks });
        }
        Err(not_one())
    }
}

/// The question a server answers with its version and what it holds.
pub(crate) const STATUS: &[&str] = &["serverstatus", "0", "0"];

/// Whether an answer to [`STATUS`] is one of a Lyrion server's.
pub(crate) fn is_lyrion(status: &Value) -> bool {
    text(status, "version").is_some_and(|version| version.starts_with(|c: char| c.is_ascii_digit()))
}

/// A question as the server takes it. The first of the two parameters is
/// the player a command is for, and azmusic has none.
fn question(client: &reqwest::Client, url: &Url, command: &[&str]) -> RequestBuilder {
    let body = json!({ "id": 1, "method": "slim.request", "params": ["", command] });
    client
        .post(url.clone())
        .header(CONTENT_TYPE, "application/json")
        .body(body.to_string())
}

/// Puts the sign-in on a request, where the server wants one.
fn signed(request: RequestBuilder, session: &Session, url: &Url) -> RequestBuilder {
    let header = session
        .header_for(url)
        .and_then(|header| HeaderValue::try_from(header).ok());
    match header {
        Some(mut header) => {
            // What logs headers leaves out the value of one marked so.
            header.set_sensitive(true);
            request.header(AUTHORIZATION, header)
        }
        None => request,
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Why a password is not sent over a connection others can read.
pub(crate) fn not_in_the_open() -> ProviderError {
    ProviderError::Other(
        "This server asks for a password, and Lyrion takes nothing but the password itself, which \
         anyone on the way could read without https. azmusic sends it only over https, or to a \
         server on your own network: give its number, such as 192.168.1.20:9000, or its name \
         ending in .local."
            .into(),
    )
}

/// The server is there and not up to answering yet.
fn not_ready() -> ProviderError {
    ProviderError::Network("the Lyrion server is not ready yet".into())
}

/// The server took the request, or sent a part, and then nothing more.
fn stopped() -> ProviderError {
    ProviderError::Network("the Lyrion server stopped sending".into())
}

fn causes(error: &reqwest::Error) -> impl Iterator<Item = &(dyn std::error::Error + 'static)> {
    std::iter::successors(std::error::Error::source(error), |cause| cause.source())
}

/// Whether the server took the request and hung up without a reply.
fn is_closed(error: &reqwest::Error) -> bool {
    !error.is_timeout()
        && !error.is_connect()
        && causes(error).any(|cause| {
            cause
                .to_string()
                .contains("connection closed before message completed")
        })
}

/// Why a server could not be reached, in words of azmusic's own: the
/// library's have the address in them.
fn unreachable(error: &reqwest::Error) -> ProviderError {
    let words = if error.is_timeout() {
        "the Lyrion server took too long to answer"
    } else if causes(error).any(|cause| cause.to_string().contains("certificate")) {
        "this computer does not trust the Lyrion server's certificate"
    } else if error.is_connect() {
        "the Lyrion server could not be reached"
    } else {
        "the connection to the Lyrion server broke off"
    };
    ProviderError::Network(words.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server that has all it has under `mount`, says `body` there and
    /// sends whoever asks elsewhere on to it.
    async fn mounted_at(mount: &'static str, body: &'static str) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await;
        let listener = listener.expect("a port");
        let address = format!("http://{}", listener.local_addr().expect("an address"));
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut head = vec![0; 8192];
                let got = stream.read(&mut head).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&head[..got]).into_owned();
                let target = head.split(' ').nth(1).unwrap_or("/");
                let (status, place, body) = if target.starts_with(&format!("{mount}/")) {
                    ("200 OK", String::new(), body)
                } else {
                    ("307 Moved", format!("Location: {mount}{target}\r\n"), "")
                };
                let reply = format!(
                    "HTTP/1.1 {status}\r\n{place}Content-Length: {}\r\n\
                     Connection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes()).await;
            }
        });
        address
    }

    #[tokio::test]
    async fn a_server_is_kept_at_the_address_that_answered() {
        let http = Http::new().expect("a client");
        let body = r#"{"id":1,"result":{"version":"9.1.1"}}"#;
        // The last is what an address otherwise loses at its end.
        for mount in ["/music", "/material"] {
            let address = mounted_at(mount, body).await;
            for typed in ["", mount] {
                let found = http.find_server(&format!("{address}{typed}")).await;
                let found = found.expect("it is found").base.to_string();
                assert_eq!(found, format!("{address}{mount}"), "{typed:?}");
            }
        }
    }

    /// The proxy a program is to use is in its environment, which a test
    /// cannot change for itself alone. So this one runs itself once more,
    /// with the variables set.
    #[tokio::test]
    async fn a_server_close_by_is_asked_without_the_proxy() {
        const AGAIN: &str = "AZMUSIC_TEST_ASKS_BY_PROXY";
        if std::env::var_os(AGAIN).is_some() {
            let http = Http::new().expect("a client");
            crate::tests::saves_from_where_only_the_wider_rule_reaches().await;
            for typed in [
                "http://127.0.0.1:9",
                "http://[::1]:9",
                "http://music.invalid",
            ] {
                assert!(http.find_server(typed).await.is_err(), "{typed}");
            }
            return;
        }
        let proxy = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        let address = format!("http://{}", proxy.local_addr().expect("an address"));
        let (asked, heard) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            use std::io::{BufRead, BufReader, Write};
            for connection in proxy.incoming().map_while(std::result::Result::ok) {
                let mut lines = BufReader::new(&connection).lines();
                let wanted = lines.next().and_then(std::result::Result::ok);
                for _ in lines
                    .map_while(std::result::Result::ok)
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
            "api::tests::a_server_close_by_is_asked_without_the_proxy",
        ]);
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().to_lowercase().ends_with("_proxy") {
                again.env_remove(name);
            }
        }
        again.env(AGAIN, "1");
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
        assert!(
            !asked.is_empty(),
            "the proxy is there for a server elsewhere"
        );
        for asked in asked {
            assert!(asked.contains("http://music.invalid/"), "{asked}");
        }
    }

    #[test]
    fn a_request_and_its_audio_go_past_the_proxy_together() {
        let http = Http::new().expect("a client");
        let close_by = http.close_by.made().expect("a client");
        for (direct, addresses) in [
            (
                true,
                &[
                    "http://127.0.0.1:9000",
                    "http://192.168.1.20:9000",
                    "http://nas.local:9000",
                    "http://nas:9000",
                    "http://nas.lan:9000",
                    "https://nas.lan",
                    "http://NAS.home.arpa:9000",
                    "http://music.internal",
                    "http://169.254.7.9:9000",
                    "http://[fe80::7]:9000",
                    "http://[::ffff:192.168.1.20]:9000",
                    "http://100.64.0.1:9000",
                ][..],
            ),
            (
                false,
                &[
                    "https://music.example",
                    "http://music.example:9000",
                    "https://nas.lan.example",
                    "http://8.8.8.8:9000",
                    "http://[::ffff:8.8.8.8]:9000",
                    "http://100.128.0.1:9000",
                ],
            ),
        ] {
            let mut wrong = Vec::new();
            for address in addresses {
                let url = Url::parse(address).expect("an address");
                let client = http.client(&url).expect("a client");
                if std::ptr::eq(client, close_by) != direct {
                    wrong.push(("request", address));
                }
                if address::own_server(&url).direct != direct {
                    wrong.push(("audio", address));
                }
            }
            assert!(wrong.is_empty(), "not {direct}: {wrong:?}");
        }
    }

    fn session(base: &str) -> Result<Session> {
        let login = Login::new("robin".into(), "se:same".into())?;
        Session::new(Url::parse(base).expect("an address"), Some(login))
    }

    #[test]
    fn the_password_is_for_the_servers_own_addresses() {
        let session = session("https://music.example/lms").expect("it may");
        let header = |url: &str| session.header_for(&Url::parse(url).expect("an address"));
        assert_eq!(
            header("https://music.example/lms/jsonrpc.js").as_deref(),
            Some("Basic cm9iaW46c2U6c2FtZQ==")
        );
        for elsewhere in [
            "http://music.example/lms/jsonrpc.js",
            "https://music.example:9000/lms/jsonrpc.js",
            "https://other.example/lms/jsonrpc.js",
        ] {
            assert_eq!(header(elsewhere), None, "{elsewhere}");
        }
    }

    #[test]
    fn there_is_no_session_with_a_password_in_the_open() {
        assert!(session("http://192.168.1.20:9000").is_ok());
        let error = session("http://music.example").expect_err("refused");
        assert!(error.to_string().contains("https"), "{error}");
        assert!(!error.to_string().contains("se:same"));
        // Without one there is nothing to keep back.
        let open = Url::parse("http://music.example").expect("an address");
        assert!(Session::new(open, None).is_ok());
    }

    #[test]
    fn a_name_the_server_would_cut_is_refused() {
        for (username, password) in [("ro:bin", "x"), ("robin\n", "x"), ("robin", "x\r\nA: b")] {
            assert!(Login::new(username.into(), password.into()).is_err());
        }
    }

    #[test]
    fn debug_prints_nothing_of_the_sign_in() {
        let shown = format!("{:?}", session("https://music.example").expect("it may"));
        for secret in ["robin", "se:same", "cm9iaW"] {
            assert!(!shown.contains(secret), "{shown}");
        }
    }

    #[test]
    fn a_path_stays_under_the_servers() {
        let base = Url::parse("https://music.example/lms/").expect("an address");
        assert_eq!(
            address_of(&base, &["music", "../x?y", COVER]).as_str(),
            "https://music.example/lms/music/..%2Fx%3Fy/cover_400x400_o"
        );
    }
}
