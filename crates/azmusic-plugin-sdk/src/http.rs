// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

//! HTTPS requests to the hosts the plugin's manifest lists under
//! `permissions.network`.
//!
//! The host makes the request, and it is strict about it: HTTPS only, only
//! the listed hosts, redirects are not followed, a request that takes more
//! than ten seconds is given up, and a reply's body is cut off at 4 MiB.
//! The call does not return until the reply is in, and the plugin answers
//! nothing else meanwhile, so ask rarely and never in a loop. A plugin
//! that is being switched off is refused: in [`Plugin::stop`] every request
//! fails.
//!
//! [`Plugin::stop`]: crate::Plugin::stop
//!
//! ```no_run
//! use azmusic_plugin_sdk::http;
//!
//! let url = format!(
//!     "https://lrclib.net/api/search?{}",
//!     http::query(&[("track_name", "Clair de lune"), ("artist_name", "Debussy")]),
//! );
//! match http::get_text(&url, &[]) {
//!     Ok(json) => { /* parse it */ }
//!     Err(http::Error::Status(404)) => { /* nothing there */ }
//!     Err(error) => azmusic_plugin_sdk::warn!("no reply: {error}"),
//! }
//! ```

use std::fmt;

use crate::bindings::azmusic::plugin::http as host;

pub use host::{HttpError, Request, Response};

/// Why [`get_text`] has no text to give.
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// The request was refused or got no reply.
    Http(HttpError),
    /// The server answered with a status other than 2xx.
    Status(u16),
    /// The reply's body is not UTF-8 text.
    NotText,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Http(HttpError::NotAllowed(why)) => write!(f, "not allowed: {why}"),
            Self::Http(HttpError::Timeout) => f.write_str("timed out"),
            Self::Http(HttpError::Failed(why)) => write!(f, "failed: {why}"),
            Self::Status(status) => write!(f, "the server answered {status}"),
            Self::NotText => f.write_str("the reply is not text"),
        }
    }
}

impl std::error::Error for Error {}

/// Sends a request and waits for the reply.
///
/// A reply with an error status (404, 500) is still `Ok`: look at
/// [`Response::status`].
pub fn fetch(request: &Request) -> Result<Response, HttpError> {
    host::fetch(request)
}

/// Sends a GET request with the given headers.
pub fn get(url: &str, headers: &[(&str, &str)]) -> Result<Response, HttpError> {
    fetch(&Request {
        method: "GET".to_owned(),
        url: url.to_owned(),
        headers: headers
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect(),
        body: None,
    })
}

/// Sends a GET request and gives the reply's body as text, which is what a
/// JSON API answers with. Any status other than 2xx is an error.
pub fn get_text(url: &str, headers: &[(&str, &str)]) -> Result<String, Error> {
    let response = get(url, headers).map_err(Error::Http)?;
    text_of(response)
}

/// The body of a reply as text, if its status is 2xx.
fn text_of(response: Response) -> Result<String, Error> {
    if !(200..300).contains(&response.status) {
        return Err(Error::Status(response.status));
    }
    String::from_utf8(response.body).map_err(|_| Error::NotText)
}

/// Percent-encodes text for use as one part of a URL: a query value or a
/// path segment. Everything but letters, digits and `-._~` is encoded.
pub fn encode(text: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
    }
    out
}

/// Builds a query string, `a=1&b=2`, from names and values, encoding both.
/// The `?` is not included.
pub fn query(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(name, value)| format!("{}={}", encode(name), encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_everything_that_is_not_plain() {
        assert_eq!(encode("AZaz09-._~"), "AZaz09-._~");
        assert_eq!(encode("a b&c=d/e?f"), "a%20b%26c%3Dd%2Fe%3Ff");
        assert_eq!(encode("Beyoncé"), "Beyonc%C3%A9");
        assert_eq!(
            encode("夜に駆ける"),
            "%E5%A4%9C%E3%81%AB%E9%A7%86%E3%81%91%E3%82%8B"
        );
    }

    #[test]
    fn builds_a_query() {
        assert_eq!(
            query(&[("track_name", "Rock & Roll"), ("duration", "212")]),
            "track_name=Rock%20%26%20Roll&duration=212"
        );
        assert_eq!(query(&[]), "");
    }

    fn reply(status: u16, body: &[u8]) -> Response {
        Response {
            status,
            headers: Vec::new(),
            body: body.to_vec(),
        }
    }

    #[test]
    fn only_a_2xx_text_reply_is_text() {
        assert_eq!(text_of(reply(200, b"{}")), Ok("{}".to_owned()));
        assert_eq!(text_of(reply(404, b"{}")), Err(Error::Status(404)));
        assert_eq!(text_of(reply(301, b"")), Err(Error::Status(301)));
        assert_eq!(text_of(reply(200, &[0xff, 0xfe])), Err(Error::NotText));
    }

    #[test]
    fn errors_read_as_sentences() {
        assert_eq!(Error::Status(404).to_string(), "the server answered 404");
        assert_eq!(Error::Http(HttpError::Timeout).to_string(), "timed out");
    }
}
