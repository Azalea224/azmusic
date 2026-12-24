// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The browser's half of signing in.
//!
//! Tidal's developer platform signs a user in with the authorization code
//! flow and a proof key (PKCE): azmusic sends the browser to Tidal's own
//! page, Tidal sends it back to an address on this computer with a code,
//! and the code is exchanged for tokens. This file makes the proof key,
//! builds the address to open, and listens for that one redirect on
//! `127.0.0.1`. Nothing else is served, and the listener is gone as soon
//! as the redirect has come, the time has run out, or another sign-in has
//! begun.

use std::time::Duration;

use azmusic_provider::{ProviderError, Result};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use url::Url;

/// How much of a request the listener reads before giving up on it. A
/// redirect is one line and a browser's headers.
const MOST_REQUEST: usize = 16 * 1024;
/// How long one connection may take to send its request. A browser opens
/// connections it never uses.
const REQUEST_TIME: Duration = Duration::from_secs(5);
/// The longest authorization code taken.
const LONGEST_CODE: usize = 4096;
/// The port the browser comes back to unless another is named. It is one
/// no known service has, below those the system hands out by itself.
const PORT: u16 = 28417;

/// Where Tidal sends the browser back to: an address on this computer.
///
/// It has to be one the application is registered with on Tidal's
/// developer dashboard, letter by letter. OAuth 2.1, which Tidal says it
/// implements, matches such an address without its port; whether Tidal
/// does is not known, and other programs registered with it name a port
/// and keep to it. So the default has a port of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Redirect {
    localhost: bool,
    port: u16,
    path: String,
}

impl Default for Redirect {
    /// `http://127.0.0.1:28417/callback`.
    fn default() -> Self {
        Self {
            localhost: false,
            port: PORT,
            path: "/callback".to_owned(),
        }
    }
}

impl Redirect {
    /// Reads an address such as `http://127.0.0.1:8421/callback`. Only
    /// plain `http` on `127.0.0.1` or `localhost` is taken: the listener
    /// is never reachable from another computer. Without a port, or with
    /// port 0, any free port is used.
    pub fn parse(address: &str) -> Result<Self, String> {
        let url = Url::parse(address).map_err(|_| "that is not an address".to_owned())?;
        if url.scheme() != "http" {
            return Err("the address must start with http://".to_owned());
        }
        let localhost = match url.host_str() {
            Some("127.0.0.1") => false,
            Some("localhost") => true,
            _ => return Err("the address must be on 127.0.0.1 or localhost".to_owned()),
        };
        if !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err("the address may hold a port and a path, and nothing else".to_owned());
        }
        Ok(Self {
            localhost,
            port: url.port().unwrap_or(0),
            path: url.path().to_owned(),
        })
    }

    /// The address as it is to be registered with Tidal. Without a port
    /// of its own any port will do, and none is named.
    pub(crate) fn address(&self) -> String {
        let name = if self.localhost {
            "localhost"
        } else {
            "127.0.0.1"
        };
        match self.port {
            0 => format!("http://{name}{}", self.path),
            port => format!("http://{name}:{port}{}", self.path),
        }
    }

    /// The address as Tidal is told it, with the port that was bound.
    fn uri(&self, port: u16) -> String {
        let name = if self.localhost {
            "localhost"
        } else {
            "127.0.0.1"
        };
        format!("http://{name}:{port}{}", self.path)
    }
}

/// `bytes` random bytes, written so they can go into an address.
pub(crate) fn random(bytes: usize) -> Result<String> {
    let mut buffer = vec![0u8; bytes];
    openssl::rand::rand_bytes(&mut buffer)
        .map_err(|_| ProviderError::Other("the system gave no random numbers".to_owned()))?;
    Ok(base64url(&buffer))
}

/// The challenge that goes with a proof key: its SHA-256.
pub(crate) fn challenge(verifier: &str) -> String {
    base64url(&openssl::sha::sha256(verifier.as_bytes()))
}

/// Base64 with the alphabet for addresses and no padding.
fn base64url(bytes: &[u8]) -> String {
    openssl::base64::encode_block(bytes)
        .trim_end_matches('=')
        .replace('+', "-")
        .replace('/', "_")
}

/// What the browser came back with.
pub(crate) enum Redirected {
    /// The code to exchange for tokens.
    Code(String),
    /// Tidal's word for why not, such as `access_denied`.
    Refused(String),
}

impl std::fmt::Debug for Redirected {
    /// Never prints the code.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Code(_) => f.write_str("Redirected::Code(<redacted>)"),
            Self::Refused(why) => write!(f, "Redirected::Refused({why:?})"),
        }
    }
}

/// A sign-in that has begun and not finished.
pub(crate) struct Pending {
    /// What the listener hears.
    pub(crate) redirected: oneshot::Receiver<Redirected>,
    /// The proof key the challenge was made from.
    pub(crate) verifier: String,
    /// The address Tidal was told to send the browser back to.
    pub(crate) redirect_uri: String,
    /// When the wait is over.
    pub(crate) deadline: tokio::time::Instant,
    listener: JoinHandle<()>,
}

impl std::fmt::Debug for Pending {
    /// Never prints the proof key.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pending")
            .field("redirect_uri", &self.redirect_uri)
            .finish_non_exhaustive()
    }
}

impl Drop for Pending {
    /// A sign-in that is over, however it ended, stops listening.
    fn drop(&mut self) {
        self.listener.abort();
    }
}

/// What beginning a sign-in needs to know.
pub(crate) struct Begin<'a> {
    pub(crate) authorize: &'a str,
    pub(crate) client_id: &'a str,
    pub(crate) scopes: &'a [&'a str],
    pub(crate) redirect: &'a Redirect,
    pub(crate) time: Duration,
}

/// Starts listening for the redirect and says which page to open.
pub(crate) async fn begin(begin: Begin<'_>) -> Result<(String, Pending)> {
    let verifier = random(48)?;
    let state = random(24)?;
    let listener = bind(begin.redirect.port).await?;
    let port = listener
        .local_addr()
        .map_err(|_| ProviderError::Other("the sign-in could not listen".to_owned()))?
        .port();
    let redirect_uri = begin.redirect.uri(port);

    let mut page = Url::parse(begin.authorize).map_err(|_| {
        ProviderError::Other("the address of Tidal's sign-in page is not one".to_owned())
    })?;
    page.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", begin.client_id)
        .append_pair("redirect_uri", &redirect_uri)
        .append_pair("scope", &begin.scopes.join(" "))
        .append_pair("code_challenge_method", "S256")
        .append_pair("code_challenge", &challenge(&verifier))
        .append_pair("state", &state);

    let (heard, redirected) = oneshot::channel();
    let path = begin.redirect.path.clone();
    let listener = tokio::spawn(listen(listener, path, state, heard));
    let pending = Pending {
        redirected,
        verifier,
        redirect_uri,
        deadline: tokio::time::Instant::now() + begin.time,
        listener,
    };
    Ok((page.into(), pending))
}

/// Binds the port on this computer alone. A sign-in given up a moment
/// ago may not have let go of a fixed port yet, so that is waited for
/// briefly.
async fn bind(port: u16) -> Result<TcpListener> {
    let mut tries = 0;
    loop {
        match TcpListener::bind(("127.0.0.1", port)).await {
            Ok(listener) => return Ok(listener),
            Err(error) if error.kind() == std::io::ErrorKind::AddrInUse && tries < 10 => {
                tries += 1;
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
                return Err(ProviderError::Other(format!(
                    "port {port} on this computer, which Tidal sends the sign-in back to, is in use by another program"
                )));
            }
            Err(_) => {
                return Err(ProviderError::Other(
                    "the sign-in could not listen on this computer".to_owned(),
                ));
            }
        }
    }
}

/// Answers connections until one of them is the redirect.
async fn listen(
    listener: TcpListener,
    path: String,
    state: String,
    heard: oneshot::Sender<Redirected>,
) {
    let (done, mut finished) = mpsc::channel::<Redirected>(1);
    loop {
        tokio::select! {
            redirected = finished.recv() => {
                if let Some(redirected) = redirected {
                    let _ = heard.send(redirected);
                }
                return;
            }
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => {
                    tokio::spawn(serve(stream, path.clone(), state.clone(), done.clone()));
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
            },
        }
    }
}

/// Reads one request and answers it with a line of plain text. Only the
/// redirect with the right `state` ends the wait: anything else on this
/// computer can reach the port, and must not be able to finish or spoil
/// a sign-in.
async fn serve(mut stream: TcpStream, path: String, state: String, done: mpsc::Sender<Redirected>) {
    let Ok(Some(target)) = tokio::time::timeout(REQUEST_TIME, request_target(&mut stream)).await
    else {
        return;
    };
    let (status, words, redirected) = judge(&target, &path, &state);
    let answer = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{words}",
        words.len()
    );
    let _ = stream.write_all(answer.as_bytes()).await;
    let _ = stream.shutdown().await;
    if let Some(redirected) = redirected {
        let _ = done.send(redirected).await;
    }
}

/// The address a `GET` request asks for. `None` for anything else.
async fn request_target(stream: &mut TcpStream) -> Option<String> {
    let mut request = Vec::new();
    let mut buffer = [0u8; 1024];
    while !request.windows(4).any(|window| window == b"\r\n\r\n") {
        if request.len() > MOST_REQUEST {
            return None;
        }
        match stream.read(&mut buffer).await {
            Ok(0) | Err(_) => return None,
            Ok(read) => request.extend_from_slice(&buffer[..read]),
        }
    }
    let request = String::from_utf8_lossy(&request);
    let mut line = request.lines().next()?.split(' ');
    (line.next()? == "GET").then_some(())?;
    line.next().map(str::to_owned)
}

/// What to answer a request with, and what it means for the sign-in.
fn judge(
    target: &str,
    path: &str,
    state: &str,
) -> (&'static str, &'static str, Option<Redirected>) {
    const NOT_FOUND: (&str, &str, Option<Redirected>) =
        ("404 Not Found", "There is nothing here.\n", None);
    // Only ever a path and a query; the base is there to parse them.
    let Ok(url) = Url::parse("http://127.0.0.1/").and_then(|base| base.join(target)) else {
        return NOT_FOUND;
    };
    if url.path() != path {
        return NOT_FOUND;
    }
    let find = |name: &str| {
        url.query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    };
    if find("state").as_deref() != Some(state) {
        return (
            "400 Bad Request",
            "This is not the sign-in azmusic is waiting for. Begin again from azmusic.\n",
            None,
        );
    }
    if let Some(error) = find("error") {
        // Tidal's word for it, cut down to what such a word is made of.
        let why: String = error
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
            .take(40)
            .collect();
        return (
            "200 OK",
            "Tidal did not sign you in. You can close this page and try again from azmusic.\n",
            Some(Redirected::Refused(why)),
        );
    }
    match find("code") {
        Some(code) if !code.is_empty() && code.len() <= LONGEST_CODE => (
            "200 OK",
            "Signed in. You can close this page and go back to azmusic.\n",
            Some(Redirected::Code(code)),
        ),
        _ => (
            "400 Bad Request",
            "Tidal sent no code to sign in with. Begin again from azmusic.\n",
            None,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_challenge_is_the_one_the_specification_gives() {
        // RFC 7636, appendix B.
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn random_text_is_fit_for_an_address_and_never_the_same() {
        let one = random(48).unwrap();
        let other = random(48).unwrap();
        assert_ne!(one, other);
        assert_eq!(one.len(), 64);
        assert!(
            one.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        );
    }

    #[test]
    fn a_redirect_is_only_ever_on_this_computer() {
        let redirect = Redirect::parse("http://127.0.0.1:8421/back").unwrap();
        assert_eq!(redirect.uri(8421), "http://127.0.0.1:8421/back");
        let any = Redirect::parse("http://localhost/callback").unwrap();
        assert_eq!(any.port, 0);
        assert_eq!(any.uri(5000), "http://localhost:5000/callback");
        assert_eq!(any.address(), "http://localhost/callback");
        // What the user is told to register is what Tidal is told.
        let usual = Redirect::default();
        assert_eq!(usual.address(), "http://127.0.0.1:28417/callback");
        assert_eq!(usual.uri(usual.port), usual.address());
        for refused in [
            "https://127.0.0.1/callback",
            "http://192.168.1.2:80/callback",
            "http://example.org/callback",
            "http://127.0.0.1/callback?next=1",
            "http://someone@127.0.0.1/callback",
            "callback",
        ] {
            assert!(Redirect::parse(refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn only_the_redirect_with_the_right_state_counts() {
        let judged = |target: &str| judge(target, "/callback", "s3");
        assert!(matches!(
            judged("/callback?code=abc&state=s3"),
            ("200 OK", _, Some(Redirected::Code(code))) if code == "abc"
        ));
        assert!(matches!(
            judged("/callback?state=s3&error=access_denied&error_description=No"),
            ("200 OK", _, Some(Redirected::Refused(why))) if why == "access_denied"
        ));
        for ignored in [
            "/callback?code=abc&state=other",
            "/callback?code=abc",
            "/callback?state=s3",
            "/callback?state=s3&code=",
            "/elsewhere?code=abc&state=s3",
            "/",
        ] {
            assert!(judged(ignored).2.is_none(), "{ignored}");
        }
    }

    #[test]
    fn debug_prints_no_code() {
        let text = format!("{:?}", Redirected::Code("the-code".into()));
        assert!(!text.contains("the-code"));
    }
}
