// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Requests to a Jellyfin server.
//!
//! The access token goes in the `Authorization` header and nowhere else.
//! Jellyfin also takes one in the address, but addresses end up in the
//! logs of whatever a request passes through. No error made here holds the
//! address a request went to, and none repeats the HTTP library's words,
//! which would.

use std::fmt;
use std::time::Duration;

use azmusic_provider::{ProviderError, Result};
use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderValue, LOCATION};
use reqwest::{Method, StatusCode};
use serde::Deserialize;
use serde_json::Value;
use tokio::time::timeout;
use url::Url;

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

/// The oldest Jellyfin that answers what is asked here: 10.9 brought
/// lyrics, renaming a playlist, and most of the paths used.
const OLDEST: (u32, u32) = (10, 9);

/// What the server knows this program by. The device is not the
/// computer's own name, which is nobody's business but the user's.
const CLIENT: &str = "azmusic";
const DEVICE: &str = "Linux";
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Who is signed in, and where.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Session {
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
    /// The `Authorization` header of a request made as this session.
    pub(crate) fn authorization(&self) -> String {
        authorization(&self.device_id, Some(&self.token))
    }
}

/// The `Authorization` header Jellyfin reads: who is asking and, once
/// there is one, the token. Values are percent-encoded, as it expects, so
/// none can end its quotes early.
pub(crate) fn authorization(device_id: &str, token: Option<&str>) -> String {
    let mut header = format!(
        "MediaBrowser Client=\"{}\", Device=\"{}\", DeviceId=\"{}\", Version=\"{}\"",
        encoded(CLIENT),
        encoded(DEVICE),
        encoded(device_id),
        encoded(VERSION),
    );
    if let Some(token) = token {
        header.push_str(&format!(", Token=\"{}\"", encoded(token)));
    }
    header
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
pub(crate) struct Http(reqwest::Client);

impl Http {
    /// Redirects are never followed by the client: one would carry a
    /// password or a token to wherever the server, or someone in between,
    /// points. [`Http::find_server`] follows them with nothing in hand.
    pub(crate) fn new() -> Result<Self> {
        let builder = reqwest::Client::builder()
            .user_agent(concat!("azmusic/", env!("CARGO_PKG_VERSION")))
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT_WAIT)
            .timeout(WAIT);
        #[cfg(test)]
        let builder = builder.no_proxy();
        builder.build().map(Self).map_err(|_| {
            ProviderError::Other("the encryption library for the network did not start".into())
        })
    }

    /// Sends a request and reads the reply.
    pub(crate) async fn send(
        &self,
        base: &Url,
        authorization: Option<&str>,
        ask: Ask<'_>,
    ) -> Result<Reply> {
        self.fetch(
            ask.method,
            endpoint(base, ask.path, ask.query),
            authorization,
            ask.body,
        )
        .await
    }

    async fn fetch(
        &self,
        method: Method,
        url: Url,
        authorization: Option<&str>,
        body: Option<Value>,
    ) -> Result<Reply> {
        let mut request = self
            .0
            .request(method, url)
            .header(ACCEPT, "application/json");
        if let Some(authorization) = authorization {
            request = request.header(AUTHORIZATION, sensitive(authorization)?);
        }
        if let Some(body) = body {
            request = request
                .header(CONTENT_TYPE, "application/json")
                .body(body.to_string());
        }
        let mut response = request.send().await.map_err(|error| unreachable(&error))?;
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
            if body.len() + chunk.len() > MOST_READ {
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

    /// Asks for a file on the server, whose reply is read as it comes in.
    /// It is given up on when nothing arrives for as long as `stall`.
    pub(crate) async fn open(
        &self,
        url: Url,
        authorization: &str,
        stall: Duration,
    ) -> Result<Incoming> {
        self.incoming(url, authorization, stall, WAIT_FOR_SONG)
            .await
    }

    /// A picture on the server. `None` for whatever else it answers.
    pub(crate) async fn picture(&self, url: Url, authorization: &str) -> Result<Option<Vec<u8>>> {
        let mut incoming = self.incoming(url, authorization, WAIT, WAIT).await?;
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
        authorization: &str,
        stall: Duration,
        whole: Duration,
    ) -> Result<Incoming> {
        let request = self
            .0
            .get(url)
            .header(ACCEPT, "*/*")
            .header(AUTHORIZATION, sensitive(authorization)?)
            .timeout(whole);
        let response = timeout(stall, request.send())
            .await
            .map_err(|_| stopped())?
            .map_err(|error| unreachable(&error))?;
        Ok(Incoming { response, stall })
    }

    /// Finds the Jellyfin server at what the user typed and gives the
    /// address to use from then on, before any password is sent. The rule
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
                "No Jellyfin server answered there over https. If yours has no https, type the \
                 address with http:// in front; your password is then sent unencrypted."
                    .into(),
            ));
        }
        Err(error)
    }

    /// Asks an address whether it is a Jellyfin server azmusic can talk
    /// to. A server that answers from elsewhere is followed there, but
    /// never from `https` to `http`, and never over `http` to another
    /// host.
    async fn knock(&self, base: &Url) -> Result<Url> {
        const PATH: [&str; 3] = ["System", "Info", "Public"];
        let not_one =
            || ProviderError::Other("There is no Jellyfin server at that address.".into());
        let mut at = endpoint(base, &PATH, &[]);
        for _ in 0..=MOST_MOVES {
            let reply = self.fetch(Method::GET, at.clone(), None, None).await?;
            if reply.status.is_redirection() {
                let next = reply
                    .location
                    .and_then(|to| at.join(&to).ok())
                    .ok_or_else(not_one)?;
                let safe = next.scheme() == "https"
                    || (next.scheme() == "http"
                        && at.scheme() == "http"
                        && next.host() == at.host());
                if !safe || !next.username().is_empty() || next.password().is_some() {
                    return Err(ProviderError::Other(
                        "The server sends azmusic on to an address that is not safe to follow."
                            .into(),
                    ));
                }
                at = next;
                continue;
            }
            if matches!(reply.status.as_u16(), 502..=504) {
                return Err(not_ready());
            }
            if !reply.status.is_success() {
                return Err(not_one());
            }
            let info: PublicInfo = reply.json().map_err(|_| not_one())?;
            let other_product = info
                .product_name
                .is_some_and(|name| !name.contains("Jellyfin"));
            if info.id.is_empty() || other_product {
                return Err(not_one());
            }
            if version(&info.version).is_some_and(|version| version < OLDEST) {
                return Err(ProviderError::Other(format!(
                    "This server's Jellyfin is too old: azmusic needs {}.{} or later.",
                    OLDEST.0, OLDEST.1
                )));
            }
            let path = at
                .path()
                .strip_suffix("/System/Info/Public")
                .ok_or_else(not_one)?
                .to_owned();
            at.set_path(&path);
            address::tidy(&mut at);
            return Ok(at);
        }
        Err(not_one())
    }
}

/// The header's value, marked as one that is not to be shown.
fn sensitive(authorization: &str) -> Result<HeaderValue> {
    let mut value = HeaderValue::from_str(authorization)
        .map_err(|_| ProviderError::Other("the sign-in cannot be sent".into()))?;
    value.set_sensitive(true);
    Ok(value)
}

/// The first two numbers of a version such as `10.11.4`.
fn version(text: &str) -> Option<(u32, u32)> {
    let mut parts = text.split('.');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

/// The server is there and not up to answering yet.
pub(crate) fn not_ready() -> ProviderError {
    ProviderError::Network("the Jellyfin server is not ready yet".into())
}

/// The server took the request, or sent a part, and then nothing more.
fn stopped() -> ProviderError {
    ProviderError::Network("the Jellyfin server stopped sending".into())
}

/// Why a server could not be reached, in words of azmusic's own.
fn unreachable(error: &reqwest::Error) -> ProviderError {
    let mut causes =
        std::iter::successors(std::error::Error::source(error), |cause| cause.source());
    let words = if error.is_timeout() {
        "the Jellyfin server took too long to answer"
    } else if causes.any(|cause| cause.to_string().contains("certificate")) {
        "this computer does not trust the Jellyfin server's certificate"
    } else if error.is_connect() {
        "the Jellyfin server could not be reached"
    } else {
        "the connection to the Jellyfin server broke off"
    };
    ProviderError::Network(words.into())
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(version("10.8.13").expect("a version") < OLDEST);
        for new in ["10.9.0", "10.11.4", "12.4.0"] {
            assert!(version(new).expect("a version") >= OLDEST, "{new}");
        }
        assert_eq!(version("nightly"), None);
    }

    #[test]
    fn debug_does_not_print_the_token() {
        let session = Session {
            base: Url::parse("https://music.example").expect("an address"),
            token: "hunter2".into(),
            user_id: "u".into(),
            device_id: "d".into(),
        };
        assert!(!format!("{session:?}").contains("hunter2"));
    }
}
