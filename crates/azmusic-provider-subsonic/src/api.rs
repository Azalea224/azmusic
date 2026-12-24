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
use std::time::Duration;

use azmusic_provider::{ProviderError, Result};
use openssl::hash::{MessageDigest, hash};
use reqwest::StatusCode;
use reqwest::header::LOCATION;
use serde_json::Value;
use tokio::sync::OnceCell;
use url::Url;

use crate::address;
use crate::items::{flag, list, number, text};

/// How long a server gets to take a connection, and to answer in full.
const CONNECT_WAIT: Duration = Duration::from_secs(10);
const WAIT: Duration = Duration::from_secs(30);

/// The most of a reply that is read. An album, a playlist and the starred
/// songs come whole, however many songs they hold.
const MOST_READ: usize = 32 * 1024 * 1024;

/// The most of a picture that is read. One of the size asked for is some
/// tens of kilobytes, but a server may give the original.
const MOST_OF_PICTURE: usize = 8 * 1024 * 1024;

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
        }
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
        let envelope = serde_json::from_slice::<Value>(&self.body)
            .ok()
            .and_then(|mut whole| whole.get_mut("subsonic-response").map(Value::take));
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

/// The HTTP client.
#[derive(Debug, Clone)]
pub(crate) struct Http(reqwest::Client);

impl Http {
    /// Redirects are never followed by the client: one would lead a
    /// sign-in to wherever the server, or someone in between, points.
    /// [`Http::find_server`] follows them with nothing in hand.
    pub(crate) fn new() -> Result<Self> {
        let builder = reqwest::Client::builder()
            .user_agent(concat!("azmusic/", env!("CARGO_PKG_VERSION")))
            .redirect(reqwest::redirect::Policy::none())
            // It would name the address a request came from to the next.
            .referer(false)
            .connect_timeout(CONNECT_WAIT)
            .timeout(WAIT);
        #[cfg(test)]
        let builder = builder.no_proxy();
        builder.build().map(Self).map_err(|_| {
            ProviderError::Other("the encryption library for the network did not start".into())
        })
    }

    /// Asks an endpoint as `session`.
    pub(crate) async fn ask(
        &self,
        session: &Session,
        endpoint: &str,
        query: &[(&str, &str)],
    ) -> Result<Answer> {
        self.fetch(session.signed(endpoint, query), MOST_READ)
            .await?
            .read()
    }

    /// A cover. `None` when the server has none by that id.
    pub(crate) async fn picture(&self, session: &Session, id: &str) -> Result<Option<Vec<u8>>> {
        let url = session.signed("getCoverArt", &[("id", id), ("size", COVER_SIZE)]);
        let reply = self.fetch(url, MOST_OF_PICTURE).await?;
        let is_answer = reply.body.trim_ascii_start().starts_with(b"{");
        if reply.status.is_success() && !is_answer {
            return Ok(Some(reply.body));
        }
        match reply.read()? {
            Answer::Failed(code) if refuses_sign_in(code) => Err(ProviderError::AuthExpired),
            _ => Ok(None),
        }
    }

    async fn fetch(&self, url: Url, most: usize) -> Result<Reply> {
        let mut response = self
            .0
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
    /// kind of refusal. A server that answers from elsewhere is followed
    /// there, but never from `https` to `http`, and never over `http` to
    /// another host.
    async fn knock(&self, base: &Url) -> Result<Url> {
        let not_one =
            || ProviderError::Other("There is no Subsonic server at that address.".into());
        let mut at = address_of(base, PING, &[]);
        for _ in 0..=MOST_MOVES {
            let reply = self.fetch(at.clone(), MOST_READ).await?;
            if reply.status.is_redirection() {
                let mut next = reply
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
            address::tidy(&mut at);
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
