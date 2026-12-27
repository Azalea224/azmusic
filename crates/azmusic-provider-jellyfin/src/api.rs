// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Requests to a Jellyfin or an Emby server.
//!
//! The access token goes in a header and nowhere else: `Authorization` for
//! Jellyfin, `X-Emby-Token` for Emby. Both also take one in the address,
//! but addresses end up in the logs of whatever a request passes through.
//! No error made here holds the address a request went to, and none
//! repeats the HTTP library's words, which would.

use std::fmt;
use std::time::Duration;

use azmusic_provider::{Later, ProviderError, Result};
use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue, LOCATION};
use reqwest::{Method, StatusCode};
use serde::Deserialize;
use serde_json::Value;
use tokio::time::timeout;
use url::Url;

use crate::flavour::Flavour;
use crate::{address, save};

/// How long a server gets to take a connection, and to answer in full.
const CONNECT_WAIT: Duration = Duration::from_secs(10);
const WAIT: Duration = Duration::from_secs(30);

/// The most of a reply that is read. A full page of tracks is well under
/// one megabyte.
const MOST_READ: usize = 16 * 1024 * 1024;

/// How long a song may take to arrive in all. This is no judgement of a
/// slow line, only an end to one that would never have any.
const WAIT_FOR_SONG: Duration = Duration::from_secs(6 * 60 * 60);

/// How much blank is read in search of how a reply begins.
const ENOUGH_TO_TELL: usize = 1024;

/// The most of a cover that is read. One of the size asked for is some
/// tens of kilobytes.
const MOST_OF_PICTURE: usize = 8 * 1024 * 1024;

/// How often looking for the server follows it to another address.
const MOST_MOVES: usize = 5;

/// The header, and what is in it, in which Emby says why it refused.
const WHY: &str = "x-application-error-code";
const OUT_OF_HOURS: &str = "ParentalControl";

/// What the server knows this program by. The device is not the
/// computer's own name, which is nobody's business but the user's.
const CLIENT: &str = "azmusic";
const DEVICE: &str = "Linux";
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Headers that say who is asking.
pub(crate) type Headers = Vec<(&'static str, String)>;

/// Who is signed in, and where.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Session {
    pub(crate) flavour: Flavour,
    pub(crate) base: Url,
    pub(crate) token: String,
    pub(crate) user_id: String,
    pub(crate) device_id: String,
}

impl fmt::Debug for Session {
    /// Never prints the token.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session")
            .field("token", &"<redacted>")
            .finish_non_exhaustive()
    }
}

impl Session {
    /// The headers of a request made as this session, the key among them.
    pub(crate) fn headers(&self) -> Headers {
        self.flavour
            .headers(&self.device_id, Some((&self.user_id, &self.token)))
    }

    /// The address of something on this session's server.
    pub(crate) fn endpoint(&self, path: &[&str], query: &[(&str, &str)]) -> Url {
        self.flavour.endpoint(&self.base, path, query)
    }
}

/// The `Authorization` header Jellyfin reads: who is asking and, once
/// there is one, the token. Values are percent-encoded, as it expects, so
/// none can end its quotes early.
pub(crate) fn authorization(device_id: &str, token: Option<&str>) -> String {
    let mut header = format!("MediaBrowser {}", client(device_id));
    if let Some(token) = token {
        header.push_str(&format!(", Token=\"{}\"", encoded(token)));
    }
    header
}

/// The `X-Emby-Authorization` header, which says who is asking and never
/// holds the token. Emby's documentation gives the values in quotes and
/// says nothing of encoding; none of these needs any.
pub(crate) fn emby_authorization(device_id: &str, user_id: Option<&str>) -> String {
    let user = user_id.map(|id| format!("UserId=\"{}\", ", encoded(id)));
    format!("Emby {}{}", user.unwrap_or_default(), client(device_id))
}

/// This program, this installation of it, and its version.
fn client(device_id: &str) -> String {
    format!(
        "Client=\"{}\", Device=\"{}\", DeviceId=\"{}\", Version=\"{}\"",
        encoded(CLIENT),
        encoded(DEVICE),
        encoded(device_id),
        encoded(VERSION),
    )
}

fn encoded(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The address of something on the server. Each part of the path is
/// encoded, so none can lead out of its place.
pub(crate) fn endpoint(base: &Url, path: &[&str], query: &[(&str, &str)]) -> Url {
    let mut url = base.clone();
    if let Ok(mut segments) = url.path_segments_mut() {
        segments.pop_if_empty().extend(path);
    }
    if !query.is_empty() {
        url.query_pairs_mut().extend_pairs(query);
    }
    url
}

/// What came back, whatever its status.
pub(crate) struct Reply {
    pub(crate) status: StatusCode,
    pub(crate) body: Vec<u8>,
    /// Where a redirect points.
    location: Option<String>,
    /// Whether Emby refused because the user is not let in at this time
    /// of day. It says so with the status of a token that has run out.
    pub(crate) out_of_hours: bool,
}

impl Reply {
    /// Reads the body as JSON. The parser's own words are left out: they
    /// can quote the reply.
    pub(crate) fn json<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_slice(&self.body)
            .map_err(|_| ProviderError::Incompatible("the reply could not be read".into()))
    }
}

/// A reply that is read as it comes in, for what is too large to hold.
pub(crate) struct Incoming {
    flavour: Flavour,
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
            .map_err(|_| stopped(self.flavour))?
            .map_err(|error| unreachable(self.flavour, &error))?;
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

/// One request, before it is known whom it is made as.
#[derive(Debug, Clone)]
pub(crate) struct Ask<'a> {
    pub(crate) method: Method,
    pub(crate) path: &'a [&'a str],
    pub(crate) query: &'a [(&'a str, &'a str)],
    pub(crate) body: Option<Value>,
}

impl<'a> Ask<'a> {
    pub(crate) fn get(path: &'a [&'a str]) -> Self {
        Self::new(Method::GET, path)
    }

    pub(crate) fn post(path: &'a [&'a str]) -> Self {
        Self::new(Method::POST, path)
    }

    pub(crate) fn delete(path: &'a [&'a str]) -> Self {
        Self::new(Method::DELETE, path)
    }

    fn new(method: Method, path: &'a [&'a str]) -> Self {
        Self {
            method,
            path,
            query: &[],
            body: None,
        }
    }

    pub(crate) fn with(mut self, query: &'a [(&'a str, &'a str)]) -> Self {
        self.query = query;
        self
    }

    pub(crate) fn sending(mut self, body: Value) -> Self {
        self.body = Some(body);
        self
    }
}

/// What a server says about itself to anyone.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PublicInfo {
    id: String,
    version: String,
    product_name: Option<String>,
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
    flavour: Flavour,
}

impl Http {
    /// Redirects are never followed by the client: one would carry a
    /// password or a token to wherever the server, or someone in between,
    /// points. [`Http::find_server`] follows them with nothing in hand.
    pub(crate) fn new(flavour: Flavour) -> Result<Self> {
        let client = |proxies: bool| {
            Later::new(move || {
                let builder = reqwest::Client::builder()
                    .user_agent(concat!("azmusic/", env!("CARGO_PKG_VERSION")))
                    .redirect(reqwest::redirect::Policy::none())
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
            flavour,
        })
    }

    fn client(&self, url: &Url) -> Result<&reqwest::Client> {
        if address::own_server(url).direct {
            self.close_by.made()
        } else {
            self.far.made()
        }
    }

    /// Sends a request and reads the reply.
    pub(crate) async fn send(&self, base: &Url, headers: &Headers, ask: Ask<'_>) -> Result<Reply> {
        self.fetch(
            ask.method,
            self.flavour.endpoint(base, ask.path, ask.query),
            headers,
            ask.body,
        )
        .await
    }

    async fn fetch(
        &self,
        method: Method,
        url: Url,
        headers: &Headers,
        body: Option<Value>,
    ) -> Result<Reply> {
        let mut request = self
            .client(&url)?
            .request(method, url)
            .headers(sensitive(headers)?)
            .header(ACCEPT, "application/json");
        if let Some(body) = body {
            request = request
                .header(CONTENT_TYPE, "application/json")
                .body(body.to_string());
        }
        let lost = |error| unreachable(self.flavour, &error);
        let mut response = request.send().await.map_err(lost)?;
        let status = response.status();
        let location = response
            .headers()
            .get(LOCATION)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let out_of_hours = self.flavour == Flavour::Emby
            && status == StatusCode::UNAUTHORIZED
            && response
                .headers()
                .get(WHY)
                .is_some_and(|why| why.as_bytes() == OUT_OF_HOURS.as_bytes());
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(lost)? {
            if body.len() + chunk.len() > MOST_READ {
                return Err(ProviderError::Incompatible("the reply is too long".into()));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(Reply {
            status,
            body,
            location,
            out_of_hours,
        })
    }

    /// Asks for a file on the server, whose reply is read as it comes in.
    /// It is given up on when nothing arrives for as long as `stall`.
    pub(crate) async fn open(
        &self,
        url: Url,
        headers: &Headers,
        stall: Duration,
    ) -> Result<Incoming> {
        self.incoming(url, headers, stall, WAIT_FOR_SONG).await
    }

    /// A picture on the server. `None` for whatever else it answers.
    pub(crate) async fn picture(&self, url: Url, headers: &Headers) -> Result<Option<Vec<u8>>> {
        let mut incoming = self.incoming(url, headers, WAIT, WAIT).await?;
        if incoming.status() != StatusCode::OK {
            return Ok(None);
        }
        let mut picture = Vec::new();
        while incoming.read_into(&mut picture).await? {
            if picture.len() > MOST_OF_PICTURE {
                return Ok(None);
            }
        }
        Ok(Some(picture))
    }

    async fn incoming(
        &self,
        url: Url,
        headers: &Headers,
        stall: Duration,
        whole: Duration,
    ) -> Result<Incoming> {
        let request = self
            .client(&url)?
            .get(url)
            .headers(sensitive(headers)?)
            .header(ACCEPT, "*/*")
            .timeout(whole);
        let response = timeout(stall, request.send())
            .await
            .map_err(|_| stopped(self.flavour))?
            .map_err(|error| unreachable(self.flavour, &error))?;
        Ok(Incoming {
            flavour: self.flavour,
            response,
            stall,
        })
    }

    /// Finds the server at what the user typed and gives the
    /// address to use from then on, before any password is sent. The rule
    /// for guessing a scheme is in [`address`].
    pub(crate) async fn find_server(&self, typed: &str) -> Result<Url> {
        let name = self.flavour.name();
        let addresses = address::read(typed, name).map_err(ProviderError::Other)?;
        let error = match self.look_for(&addresses.first).await {
            Ok(base) => return Ok(base),
            Err(error) => error,
        };
        if let Some(plain) = &addresses.plain {
            return match self.look_for(plain).await {
                Ok(base) => Ok(base),
                // What the encrypted try met says more if it met a server.
                Err(_) if !matches!(error, ProviderError::Network(_)) => Err(error),
                Err(second) => Err(second),
            };
        }
        if addresses.guessed && matches!(error, ProviderError::Network(_)) {
            return Err(ProviderError::Other(format!(
                "No {name} server answered there over https. If yours has no https, type the \
                 address with http:// in front; your password is then sent unencrypted."
            )));
        }
        Err(error)
    }

    /// Looks for the server at an address, and where else its API may be
    /// under it. What goes wrong at one of them says nothing of the next:
    /// a proxy may have the server at one and trouble of its own at the
    /// other. The first trouble met is told when none has it.
    async fn look_for(&self, typed: &Url) -> Result<Url> {
        let mut trouble = None;
        for base in self.flavour.bases(typed) {
            match self.knock(&base).await {
                Ok(Some(found)) => return Ok(found),
                Ok(None) => {}
                Err(error) => trouble = trouble.or(Some(error)),
            }
        }
        Err(trouble.unwrap_or_else(|| {
            ProviderError::Other(format!(
                "There is no {} server at that address.",
                self.flavour.name()
            ))
        }))
    }

    /// Asks an address whether it is a server azmusic can talk to; `None`
    /// when something else answers. A redirect is followed only as far as
    /// [`address::follow`] lets it be, which is not to another host: the
    /// password goes to whatever is found here.
    async fn knock(&self, base: &Url) -> Result<Option<Url>> {
        const PATH: [&str; 3] = ["System", "Info", "Public"];
        let name = self.flavour.name();
        let mut at = endpoint(base, &PATH, &[]);
        for _ in 0..=MOST_MOVES {
            let reply = self
                .fetch(Method::GET, at.clone(), &Headers::new(), None)
                .await?;
            if reply.status.is_redirection() {
                let Some(next) = reply.location.and_then(|to| at.join(&to).ok()) else {
                    return Ok(None);
                };
                at = address::follow(&at, next).map_err(ProviderError::Other)?;
                continue;
            }
            if matches!(reply.status.as_u16(), 502..=504) {
                return Err(not_ready(self.flavour));
            }
            if !reply.status.is_success() {
                return Ok(None);
            }
            let Ok(info) = reply.json::<PublicInfo>() else {
                return Ok(None);
            };
            if info.id.is_empty() || !self.flavour.could_be(info.product_name.as_deref()) {
                return Ok(None);
            }
            let oldest = self.flavour.oldest();
            if version(&info.version).is_some_and(|version| version < oldest) {
                return Err(ProviderError::Other(format!(
                    "This server's {name} is too old: azmusic needs {}.{} or later.",
                    oldest.0, oldest.1
                )));
            }
            let Some(path) = at.path().strip_suffix("/System/Info/Public") else {
                return Ok(None);
            };
            let path = path.to_owned();
            at.set_path(&path);
            // Nothing more is taken off it: this is the address that answered.
            at.set_query(None);
            at.set_fragment(None);
            return Ok(Some(at));
        }
        Ok(None)
    }
}

/// The headers with their values marked as ones that are not to be shown.
fn sensitive(headers: &Headers) -> Result<HeaderMap> {
    headers
        .iter()
        .map(|(name, value)| {
            let mut value = HeaderValue::from_str(value).ok()?;
            value.set_sensitive(true);
            Some((HeaderName::from_bytes(name.as_bytes()).ok()?, value))
        })
        .collect::<Option<_>>()
        .ok_or_else(|| ProviderError::Other("the sign-in cannot be sent".into()))
}

/// The first two numbers of a version such as `10.11.4`.
fn version(text: &str) -> Option<(u32, u32)> {
    let mut parts = text.split('.');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

/// The server is there and not up to answering yet.
pub(crate) fn not_ready(flavour: Flavour) -> ProviderError {
    ProviderError::Network(format!("the {} server is not ready yet", flavour.name()))
}

/// The server took the request, or sent a part, and then nothing more.
fn stopped(flavour: Flavour) -> ProviderError {
    ProviderError::Network(format!("the {} server stopped sending", flavour.name()))
}

/// Why a server could not be reached, in words of azmusic's own.
fn unreachable(flavour: Flavour, error: &reqwest::Error) -> ProviderError {
    let name = flavour.name();
    let mut causes =
        std::iter::successors(std::error::Error::source(error), |cause| cause.source());
    let words = if error.is_timeout() {
        format!("the {name} server took too long to answer")
    } else if causes.any(|cause| cause.to_string().contains("certificate")) {
        format!("this computer does not trust the {name} server's certificate")
    } else if error.is_connect() {
        format!("the {name} server could not be reached")
    } else {
        format!("the connection to the {name} server broke off")
    };
    ProviderError::Network(words)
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
        let body = r#"{"Id":"0123456789abcdef0123456789abcdef","Version":"10.11.4"}"#;
        for flavour in [Flavour::Jellyfin, Flavour::Emby] {
            let http = Http::new(flavour).expect("a client");
            // The last is what an address otherwise loses at its end.
            for mount in ["/music", "/web"] {
                let address = mounted_at(mount, body).await;
                for typed in ["", mount] {
                    let found = http.find_server(&format!("{address}{typed}")).await;
                    let found = found.expect("it is found").to_string();
                    let kept = format!("{address}{mount}");
                    assert!(
                        [kept.clone(), kept + "/emby"].contains(&found),
                        "{typed:?}: {found}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_request_and_its_audio_go_past_the_proxy_together() {
        let http = Http::new(Flavour::Jellyfin).expect("a client");
        let close_by = http.close_by.made().expect("a client");
        for (direct, addresses) in [
            (
                true,
                &[
                    "http://127.0.0.1:8096",
                    "http://192.168.1.20:8096",
                    "http://nas.local:8096",
                    "http://nas:8096",
                    "http://nas.lan:8096",
                    "https://nas.lan",
                    "http://NAS.home.arpa:8096",
                    "http://music.internal",
                    "http://169.254.7.9:8096",
                    "http://[fe80::7]:8096",
                    "http://[::ffff:192.168.1.20]:8096",
                    "http://100.64.0.1:8096",
                ][..],
            ),
            (
                false,
                &[
                    "https://music.example",
                    "http://music.example:8096",
                    "https://nas.lan.example",
                    "http://8.8.8.8:8096",
                    "http://[::ffff:8.8.8.8]:8096",
                    "http://100.128.0.1:8096",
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
            let http = Http::new(Flavour::Jellyfin).expect("a client");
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
    fn the_header_is_what_jellyfin_documents() {
        assert_eq!(
            authorization("abc123", Some("t0ken")),
            format!(
                "MediaBrowser Client=\"azmusic\", Device=\"Linux\", DeviceId=\"abc123\", \
                 Version=\"{VERSION}\", Token=\"t0ken\""
            )
        );
        assert!(!authorization("abc123", None).contains("Token"));
        // Nothing in a value ends its quotes or the line.
        assert!(authorization("a\",\r\n b", None).contains("DeviceId=\"a%22%2C%0D%0A%20b\""));
    }

    #[test]
    fn an_endpoint_stays_under_the_base_path() {
        let base = Url::parse("https://music.example/jellyfin").expect("an address");
        assert_eq!(
            endpoint(&base, &["Items", "a/../b"], &[("q", "x&y z")]).as_str(),
            "https://music.example/jellyfin/Items/a%2F..%2Fb?q=x%26y+z"
        );
        let bare = Url::parse("http://192.168.1.20:8096").expect("an address");
        assert_eq!(
            endpoint(&bare, &["Items"], &[]).as_str(),
            "http://192.168.1.20:8096/Items"
        );
    }

    #[test]
    fn versions_are_compared_by_number() {
        let oldest = Flavour::Jellyfin.oldest();
        assert!(version("10.8.13").expect("a version") < oldest);
        for new in ["10.9.0", "10.11.4", "12.4.0"] {
            assert!(version(new).expect("a version") >= oldest, "{new}");
        }
        assert_eq!(version("nightly"), None);
    }

    #[test]
    fn debug_does_not_print_the_token() {
        let session = Session {
            flavour: Flavour::Jellyfin,
            base: Url::parse("https://music.example").expect("an address"),
            token: "hunter2".into(),
            user_id: "u".into(),
            device_id: "d".into(),
        };
        assert!(!format!("{session:?}").contains("hunter2"));
    }
}
