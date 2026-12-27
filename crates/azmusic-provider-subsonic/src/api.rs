// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Requests to a server that speaks the Subsonic API.
//!
//! The API has no header for a sign-in: it goes in the query of every
//! address. So an address made here is as good as a password and is
//! treated as one. It is never logged, and no error holds one, repeats the
//! HTTP library's words, which would, or repeats the server's, which
//! might. What a log line may name is the endpoint.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::OnceLock;
use std::time::Duration;

use azmusic_provider::{Later, ProviderError, Result};
use openssl::hash::{MessageDigest, hash};
use reqwest::StatusCode;
use reqwest::header::{CONTENT_TYPE, LOCATION};
use serde_json::Value;
use tokio::sync::OnceCell;
use tokio::time::timeout;
use url::Url;

use crate::items::{flag, list, number, text};
use crate::{address, save};

/// How long a server gets to take a connection, and to answer in full.
const CONNECT_WAIT: Duration = Duration::from_secs(10);
const WAIT: Duration = Duration::from_secs(30);

/// The most of a reply that is read. An album, a playlist and the starred
/// songs come whole, however many songs they hold.
const MOST_READ: usize = 32 * 1024 * 1024;

/// The most of a picture that is read. One of the size asked for is some
/// tens of kilobytes, but a server may give the original.
const MOST_OF_PICTURE: usize = 8 * 1024 * 1024;

/// How long a song may take to arrive in all. This is no judgement of a
/// slow line, only an end to one that would never have any.
const WAIT_FOR_SONG: Duration = Duration::from_secs(6 * 60 * 60);

/// How much blank is read in search of how a reply begins.
const ENOUGH_TO_TELL: usize = 1024;

/// The most that is read of a document that came in a song's place.
const MOST_OF_REFUSAL: usize = 64 * 1024;

/// How often looking for the server follows it to another address.
const MOST_MOVES: usize = 5;

/// The version of the API azmusic speaks, and the name it goes by.
const VERSION: &str = "1.16.1";
const CLIENT: &str = "azmusic";

/// The oldest version of the API a server may speak: 1.13 brought signing
/// in without sending the password.
const OLDEST: (u32, u32) = (1, 13);

/// The endpoint that does nothing but answer.
pub(crate) const PING: &str = "ping";

/// The endpoint that gives a song's file.
pub(crate) const DOWNLOAD: &str = "download";

/// How wide a cover is asked for, in pixels: the most the window shows.
const COVER_SIZE: &str = "400";

/// Who is signed in, and where.
pub(crate) struct Session {
    pub(crate) base: Url,
    pub(crate) user: String,
    pub(crate) salt: String,
    pub(crate) token: String,
    /// The OpenSubsonic extensions the server has, once it has been asked.
    pub(crate) extensions: OnceCell<BTreeSet<String>>,
    /// Whether the server is an Ampache, once one of its answers has said.
    /// It departs from the API in three things about playlists, which
    /// [`crate::SubsonicProvider::update_playlist`] and
    /// [`crate::items::Reader::playlist`] see to.
    is_ampache: OnceLock<bool>,
}

impl fmt::Debug for Session {
    /// Prints nothing of the sign-in.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session").finish_non_exhaustive()
    }
}

impl Session {
    pub(crate) fn new(base: Url, user: String, salt: String, token: String) -> Self {
        Self {
            base,
            user,
            salt,
            token,
            extensions: OnceCell::new(),
            is_ampache: OnceLock::new(),
        }
    }

    /// Whether the server is an Ampache. `None` before its first answer.
    pub(crate) fn is_ampache(&self) -> Option<bool> {
        self.is_ampache.get().copied()
    }

    /// The address of an endpoint with the sign-in in it. See the module's
    /// own words for what that makes it.
    pub(crate) fn signed(&self, endpoint: &str, query: &[(&str, &str)]) -> Url {
        let mut url = address_of(&self.base, endpoint, query);
        url.query_pairs_mut().extend_pairs([
            ("u", self.user.as_str()),
            ("t", self.token.as_str()),
            ("s", self.salt.as_str()),
        ]);
        url
    }
}

/// The address of an endpoint, with nothing of a sign-in in it. An id only
/// ever goes in the query, encoded, so none can lead out of its place.
fn address_of(base: &Url, endpoint: &str, query: &[(&str, &str)]) -> Url {
    let mut url = base.clone();
    if let Ok(mut segments) = url.path_segments_mut() {
        segments
            .pop_if_empty()
            .extend(["rest", &format!("{endpoint}.view")]);
    }
    url.query_pairs_mut().extend_pairs(query).extend_pairs([
        ("v", VERSION),
        ("c", CLIENT),
        ("f", "json"),
    ]);
    url
}

/// What the API takes in place of a password: the MD5 of the password and
/// the salt after it, as the API lays down.
pub(crate) fn token(password: &str, salt: &str) -> Result<String> {
    hash(MessageDigest::md5(), format!("{password}{salt}").as_bytes())
        .map(|digest| hex(&digest))
        .map_err(|_| {
            ProviderError::Other(
                "This system's OpenSSL does not allow MD5, which signing in to a Subsonic server \
             needs."
                    .into(),
            )
        })
}

/// Thirty-two random bytes, in hexadecimal.
pub(crate) fn new_salt() -> Result<String> {
    let mut bytes = [0_u8; 32];
    openssl::rand::rand_bytes(&mut bytes)
        .map_err(|_| ProviderError::Other("the system gave no random numbers".into()))?;
    Ok(hex(&bytes))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// What a server said to a request that reached it.
#[derive(Debug)]
pub(crate) enum Answer {
    /// It did as it was asked. This is what was inside
    /// `subsonic-response`.
    Done(Value),
    /// `{}` and nothing else, with the HTTP status of a success. It is not
    /// the API's answer to anything, but all a Funkwhale (2.0.18) says to
    /// a play it has counted.
    Empty,
    /// It did not, with the API's number for why. This comes with the
    /// HTTP status of a success.
    Failed(u64),
    /// Something that is not the API's answered, as for an endpoint the
    /// server does not have.
    Strange(StatusCode),
}

/// One reply, as HTTP has it.
struct Reply {
    status: StatusCode,
    body: Vec<u8>,
    /// Where a redirect points.
    location: Option<String>,
}

impl Reply {
    fn read(self) -> Result<Answer> {
        let mut whole = serde_json::from_slice::<Value>(&self.body).ok();
        if self.status.is_success() && whole.as_ref().is_some_and(is_empty) {
            return Ok(Answer::Empty);
        }
        let envelope = whole
            .as_mut()
            .and_then(|whole| whole.get_mut("subsonic-response").map(Value::take));
        // Some servers do use the HTTP status as well; what the API says
        // is the more exact.
        if let Some(envelope) = envelope {
            return match text(&envelope, "status").as_deref() {
                Some("ok") => Ok(Answer::Done(envelope)),
                Some("failed") => Ok(Answer::Failed(
                    envelope
                        .get("error")
                        .and_then(|error| number(error, "code"))
                        .unwrap_or(0),
                )),
                _ => Err(ProviderError::Incompatible(
                    "the reply could not be read".into(),
                )),
            };
        }
        match self.status.as_u16() {
            300..=399 => Err(ProviderError::Other(
                "The Subsonic server has moved. Sign in again with its new address.".into(),
            )),
            429 => Err(ProviderError::RateLimited),
            502..=504 => Err(not_ready()),
            _ => Ok(Answer::Strange(self.status)),
        }
    }
}

fn is_empty(value: &Value) -> bool {
    value.as_object().is_some_and(serde_json::Map::is_empty)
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

    /// What the server said, for a reply that is not the song asked for.
    /// `begun` is what has been read of it already.
    pub(crate) async fn answer(mut self, begun: Vec<u8>) -> Result<Answer> {
        let status = self.status();
        let mut body = begun;
        // One that is longer is no answer of the API's, and is not read as
        // one: it ends in the middle.
        while body.len() < MOST_OF_REFUSAL && self.read_into(&mut body).await? {}
        Reply {
            status,
            body,
            location: None,
        }
        .read()
    }
}

/// What came of asking for a cover.
pub(crate) enum Picture {
    Here(Vec<u8>),
    /// The server says that it has none.
    None,
    /// It said something else, which may pass.
    Failed,
}

/// The HTTP client.
#[derive(Debug, Clone)]
pub(crate) struct Http {
    /// For a server on this computer or the user's own network, which no
    /// proxy is asked to reach: over plain `http` the proxy would read the
    /// sign-in, and it could not get there as a rule.
    ///
    /// Both are made at the first request that needs them: making one
    /// reads the system's certificates, and a provider is made whether
    /// its source is on or not.
    close_by: Later<reqwest::Client>,
    /// For any other, by way of the proxy the system names, if any.
    far: Later<reqwest::Client>,
}

impl Http {
    /// Redirects are never followed by the client: one would lead a
    /// sign-in to wherever the server, or someone in between, points.
    /// [`Http::find_server`] follows them with nothing in hand.
    pub(crate) fn new() -> Result<Self> {
        let client = |proxies: bool| {
            Later::new(move || {
                let builder = reqwest::Client::builder()
                    .user_agent(concat!("azmusic/", env!("CARGO_PKG_VERSION")))
                    .redirect(reqwest::redirect::Policy::none())
                    // It would name the address a request came from to the
                    // next.
                    .referer(false)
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

    /// Asks an endpoint as `session`.
    pub(crate) async fn ask(
        &self,
        session: &Session,
        endpoint: &str,
        query: &[(&str, &str)],
    ) -> Result<Answer> {
        let answer = self
            .fetch(session.signed(endpoint, query), MOST_READ)
            .await?
            .read()?;
        if let Answer::Done(envelope) = &answer {
            // OpenSubsonic servers say in every answer what they are.
            session
                .is_ampache
                .get_or_init(|| text(envelope, "type").as_deref() == Some("ampache"));
        }
        Ok(answer)
    }

    /// A cover.
    pub(crate) async fn picture(&self, session: &Session, id: &str) -> Result<Picture> {
        let url = session.signed("getCoverArt", &[("id", id), ("size", COVER_SIZE)]);
        let reply = self.fetch(url, MOST_OF_PICTURE).await?;
        let is_answer = reply.body.trim_ascii_start().starts_with(b"{");
        if reply.status.is_success() && !is_answer {
            return Ok(Picture::Here(reply.body));
        }
        match reply.read()? {
            Answer::Failed(code) if refuses_sign_in(code) => Err(ProviderError::AuthExpired),
            // Which number a cover that is not there gets differs from
            // server to server. Nought says only that something went wrong.
            Answer::Failed(1..) | Answer::Strange(StatusCode::NOT_FOUND | StatusCode::GONE) => {
                Ok(Picture::None)
            }
            _ => Ok(Picture::Failed),
        }
    }

    /// Asks for a song's file, whose reply is read as it comes in. It is
    /// given up on when nothing arrives for as long as `stall`.
    pub(crate) async fn open(
        &self,
        session: &Session,
        id: &str,
        stall: Duration,
    ) -> Result<Incoming> {
        // `download` is the original by its definition. Asking for that
        // by name as well, as `stream` is asked, is for a server set to
        // convert what it hands out.
        let url = session.signed(DOWNLOAD, &[("id", id), ("format", "raw")]);
        let request = self.client(&url)?.get(url).timeout(WAIT_FOR_SONG);
        let response = timeout(stall, request.send())
            .await
            .map_err(|_| stopped())?
            .map_err(|error| unreachable(&error))?;
        Ok(Incoming { response, stall })
    }

    async fn fetch(&self, url: Url, most: usize) -> Result<Reply> {
        let mut response = self
            .client(&url)?
            .get(url)
            .send()
            .await
            .map_err(|error| unreachable(&error))?;
        let status = response.status();
        let location = response
            .headers()
            .get(LOCATION)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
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
        Ok(Reply {
            status,
            body,
            location,
        })
    }

    /// Finds the server at what the user typed and gives the address to
    /// use from then on, before anything of a sign-in is sent. The rule
    /// for guessing a scheme is in [`address`].
    pub(crate) async fn find_server(&self, typed: &str) -> Result<Url> {
        let addresses =
            address::read(typed).map_err(|words| ProviderError::Other(words.to_owned()))?;
        let error = match self.knock(&addresses.first).await {
            Ok(base) => return Ok(base),
            Err(error) => error,
        };
        if let Some(plain) = &addresses.plain {
            return match self.knock(plain).await {
                Ok(base) => Ok(base),
                // What the encrypted try met says more if it met a server.
                Err(_) if !matches!(error, ProviderError::Network(_)) => Err(error),
                Err(second) => Err(second),
            };
        }
        if addresses.guessed && matches!(error, ProviderError::Network(_)) {
            return Err(ProviderError::Other(
                "No Subsonic server answered there over https. If yours has no https, type the \
                 address with http:// in front; whoever can read the connection can then use the \
                 server as you."
                    .into(),
            ));
        }
        Err(error)
    }

    /// Asks an address whether a server that speaks the API is there, by
    /// a request that names nobody: one answers that with the API's own
    /// kind of refusal. A redirect is followed only as far as
    /// [`address::follow`] lets it be, which is not to another host: the
    /// sign-in goes to whatever is found here.
    async fn knock(&self, base: &Url) -> Result<Url> {
        let not_one =
            || ProviderError::Other("There is no Subsonic server at that address.".into());
        let mut at = address_of(base, PING, &[]);
        for _ in 0..=MOST_MOVES {
            let reply = self.fetch(at.clone(), MOST_READ).await?;
            if reply.status.is_redirection() {
                let next = reply
                    .location
                    .and_then(|to| at.join(&to).ok())
                    .ok_or_else(not_one)?;
                let mut next = address::follow(&at, next).map_err(ProviderError::Other)?;
                // Not every redirect brings the query along.
                next.set_query(at.query());
                at = next;
                continue;
            }
            if matches!(reply.status.as_u16(), 502..=504) {
                return Err(not_ready());
            }
            let whole: Value = serde_json::from_slice(&reply.body).map_err(|_| not_one())?;
            let envelope = whole.get("subsonic-response").ok_or_else(not_one)?;
            if text(envelope, "version")
                .and_then(|text| version(&text))
                .is_some_and(|version| version < OLDEST)
            {
                return Err(too_old());
            }
            let path = at
                .path()
                .strip_suffix("/rest/ping.view")
                .ok_or_else(not_one)?
                .to_owned();
            at.set_path(&path);
            // Nothing more is taken off it: this is the address that answered.
            at.set_query(None);
            at.set_fragment(None);
            return Ok(at);
        }
        Err(not_one())
    }
}

/// The names of the extensions in the reply that lists them.
pub(crate) fn extensions(envelope: &Value) -> BTreeSet<String> {
    if flag(envelope, "openSubsonic") != Some(true) {
        return BTreeSet::new();
    }
    list(envelope, "openSubsonicExtensions")
        .iter()
        .filter_map(|extension| text(extension, "name"))
        .collect()
}

/// The first two numbers of a version such as `1.16.1`.
fn version(text: &str) -> Option<(u32, u32)> {
    let mut parts = text.split('.');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

/// Whether a failure is about who is asking: a wrong name or password, or
/// a kind of sign-in the server does not take.
pub(crate) fn refuses_sign_in(code: u64) -> bool {
    matches!(code, 40..=44)
}

pub(crate) fn too_old() -> ProviderError {
    ProviderError::Other(
        "This server is too old for azmusic: it can only be signed in to by sending it your \
         password with every request, which azmusic does not do."
            .into(),
    )
}

/// The server is there and not up to answering yet.
fn not_ready() -> ProviderError {
    ProviderError::Network("the Subsonic server is not ready yet".into())
}

/// The server took the request, or sent a part, and then nothing more.
fn stopped() -> ProviderError {
    ProviderError::Network("the Subsonic server stopped sending".into())
}

/// Why a server could not be reached, in words of azmusic's own: the
/// library's have the address in them.
fn unreachable(error: &reqwest::Error) -> ProviderError {
    let mut causes =
        std::iter::successors(std::error::Error::source(error), |cause| cause.source());
    let words = if error.is_timeout() {
        "the Subsonic server took too long to answer"
    } else if causes.any(|cause| cause.to_string().contains("certificate")) {
        "this computer does not trust the Subsonic server's certificate"
    } else if error.is_connect() {
        "the Subsonic server could not be reached"
    } else {
        "the connection to the Subsonic server broke off"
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
                let (status, place, body) = if target.starts_with(&format!("{mount}/rest/")) {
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
        let body =
            r#"{"subsonic-response":{"status":"failed","version":"1.16.1","error":{"code":10}}}"#;
        // The last two are what an address otherwise loses at its end.
        for mount in ["/music", "/app", "/rest"] {
            let address = mounted_at(mount, body).await;
            for typed in ["", mount] {
                let found = http.find_server(&format!("{address}{typed}")).await;
                let found = found.expect("it is found").to_string();
                assert_eq!(found, format!("{address}{mount}"), "{typed:?}");
            }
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
                    "http://127.0.0.1:4533",
                    "http://192.168.1.20:4533",
                    "http://nas.local:4533",
                    "http://nas:4533",
                    "http://nas.lan:4533",
                    "https://nas.lan",
                    "http://NAS.home.arpa:4533",
                    "http://music.internal",
                    "http://169.254.7.9:4533",
                    "http://[fe80::7]:4533",
                    "http://[::ffff:192.168.1.20]:4533",
                    "http://100.64.0.1:4533",
                ][..],
            ),
            (
                false,
                &[
                    "https://music.example",
                    "http://music.example:4533",
                    "https://nas.lan.example",
                    "http://8.8.8.8:4533",
                    "http://[::ffff:8.8.8.8]:4533",
                    "http://100.128.0.1:4533",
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

    fn session() -> Session {
        Session::new(
            Url::parse("https://music.example/sub").expect("an address"),
            "robin".into(),
            "c19b2d".into(),
            "26719a1196d2a940705a59634eb18eab".into(),
        )
    }

    #[test]
    fn the_token_is_the_one_in_the_apis_own_example() {
        assert_eq!(
            token("sesame", "c19b2d").expect("MD5 works"),
            "26719a1196d2a940705a59634eb18eab"
        );
    }

    #[test]
    fn a_salt_is_long_and_never_the_same() {
        let (one, other) = (new_salt().expect("random"), new_salt().expect("random"));
        assert_eq!(one.len(), 64);
        assert_ne!(one, other);
    }

    #[test]
    fn an_id_stays_in_the_query() {
        let url = session().signed("getSong", &[("id", "../x&u=else#y")]);
        assert_eq!(url.path(), "/sub/rest/getSong.view");
        assert_eq!(url.fragment(), None);
        let query: Vec<(String, String)> = url.query_pairs().into_owned().collect();
        assert_eq!(query[0], ("id".into(), "../x&u=else#y".into()));
        assert_eq!(query.iter().filter(|(name, _)| name == "u").count(), 1);
    }

    #[test]
    fn versions_are_compared_by_number() {
        assert!(version("1.8.0").expect("a version") < OLDEST);
        for new in ["1.13.0", "1.16.1", "2.0"] {
            assert!(version(new).expect("a version") >= OLDEST, "{new}");
        }
        assert_eq!(version("nightly"), None);
    }

    #[test]
    fn debug_prints_nothing_of_the_sign_in() {
        let shown = format!("{:?}", session());
        for secret in ["c19b2d", "26719a", "robin"] {
            assert!(!shown.contains(secret), "{shown}");
        }
    }
}
