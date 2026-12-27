// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Requests to archive.org.
//!
//! The archive asks automated clients to say who they are and to slow
//! down when told to ("Bots, LLMs, and Automated Access" in its developer
//! pages), so every request names azmusic and its version, a `429` is
//! believed for as long as it says, and nothing here is ever asked twice.
//!
//! `/download/` sends whoever asks on to the machine that holds the item.
//! Such a move is followed only over `https` and only to the archive's own
//! names.

use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use azmusic_provider::{Later, ProviderError, Result};
use reqwest::header::{CONTENT_TYPE, RETRY_AFTER};
use reqwest::{Response, StatusCode};
use serde::de::DeserializeOwned;
use tokio::time::{Instant, timeout};
use url::Url;

/// What every request says it is from, the audio engine's included.
pub(crate) const USER_AGENT: &str = concat!("azmusic/", env!("CARGO_PKG_VERSION"));

/// Where everything is asked for.
const HOME: &str = "https://archive.org/";

/// How long the archive gets to take a connection, and to answer in full.
const CONNECT_WAIT: Duration = Duration::from_secs(10);
const WAIT: Duration = Duration::from_secs(30);

/// The most of a reply that is read. What describes a concert is some tens
/// of kilobytes; the archive advises at most ten thousand files an item,
/// which is about four megabytes.
pub(crate) const MOST_READ: usize = 8 * 1024 * 1024;

/// The most of a picture that is read, and how long it may take. The
/// archive's tiles are some kilobytes.
const MOST_OF_PICTURE: usize = 4 * 1024 * 1024;
const WAIT_FOR_PICTURE: Duration = Duration::from_secs(15);

/// How often one request may be sent on to another address.
const MOST_MOVES: usize = 5;

/// How long nothing is asked after a `429` that does not say, and the
/// longest that one is believed.
const PAUSE: Duration = Duration::from_secs(60);
const LONGEST_PAUSE: Duration = Duration::from_secs(60 * 60);

/// A picture, and the ending its file gets.
pub(crate) type Picture = (Vec<u8>, &'static str);

#[derive(Debug)]
pub(crate) struct Http {
    /// Made at the first request: making one reads the system's
    /// certificates, and a provider is made whether its source is on or
    /// not.
    client: Later<reqwest::Client>,
    base: Url,
    /// Until when the archive wants to be left alone.
    paused: Mutex<Option<Instant>>,
}

impl Http {
    pub(crate) fn new() -> Result<Self> {
        let base = Url::parse(HOME).map_err(|error| ProviderError::Other(error.to_string()))?;
        Self::build(base, None)
    }

    /// One that asks a stand-in on this computer, which is then trusted
    /// as archive.org is.
    #[cfg(test)]
    pub(crate) fn asking(base: Url) -> Result<Self> {
        Self::build(base.clone(), Some(base))
    }

    fn build(base: Url, stand_in: Option<Url>) -> Result<Self> {
        let client = Later::new(move || {
            let stand_in = stand_in.clone();
            let builder = reqwest::Client::builder()
                .user_agent(USER_AGENT)
                .referer(false)
                .connect_timeout(CONNECT_WAIT)
                .redirect(reqwest::redirect::Policy::custom(move |attempt| {
                    let known = is_archive(attempt.url())
                        || stand_in
                            .as_ref()
                            .is_some_and(|base| base.origin() == attempt.url().origin());
                    // One that is not followed is the answer, and is no success.
                    if known && attempt.previous().len() <= MOST_MOVES {
                        attempt.follow()
                    } else {
                        attempt.stop()
                    }
                }));
            #[cfg(test)]
            let builder = builder.no_proxy();
            builder.build().map_err(|_| {
                ProviderError::Other("the encryption library for the network did not start".into())
            })
        });
        Ok(Self {
            client,
            base,
            paused: Mutex::default(),
        })
    }

    /// An address at the archive. Each part of the path is written so that
    /// it stays one part, whatever is in it.
    pub(crate) fn address<'a>(&self, path: impl IntoIterator<Item = &'a str>) -> Url {
        let mut url = self.base.clone();
        if let Ok(mut segments) = url.path_segments_mut() {
            segments.pop_if_empty().extend(path);
        }
        url
    }

    /// Reads a reply in JSON.
    pub(crate) async fn json<T: DeserializeOwned>(&self, url: Url) -> Result<T> {
        let response = self.send(url, WAIT, WAIT).await?;
        let body = read(response, MOST_READ).await?;
        serde_json::from_slice(&body)
            .map_err(|_| ProviderError::Incompatible("the reply could not be read".into()))
    }

    /// A picture, if there is one that can be told for what it is.
    pub(crate) async fn picture(&self, url: Url) -> Option<Picture> {
        let response = self
            .send(url, WAIT_FOR_PICTURE, WAIT_FOR_PICTURE)
            .await
            .ok()?;
        let bytes = read(response, MOST_OF_PICTURE).await.ok()?;
        let ending = match bytes.as_slice() {
            [0xff, 0xd8, 0xff, ..] => "jpg",
            [0x89, b'P', b'N', b'G', ..] => "png",
            [b'G', b'I', b'F', b'8', ..] => "gif",
            _ => return None,
        };
        Some((bytes, ending))
    }

    /// Asks for a file, whose reply is read as it comes in.
    pub(crate) async fn open(
        &self,
        url: Url,
        stall: Duration,
        whole: Duration,
    ) -> Result<Incoming> {
        let response = self.send(url, stall, whole).await?;
        // A part of the file, which nobody asked for, will not do.
        if response.status() != StatusCode::OK {
            return Err(ProviderError::Incompatible(
                "the Internet Archive sent only a part of the recording".into(),
            ));
        }
        Ok(Incoming { response, stall })
    }

    /// Sends one request and judges the answer by its status. `first` is
    /// how long it may take to begin, `whole` how long to arrive.
    async fn send(&self, url: Url, first: Duration, whole: Duration) -> Result<Response> {
        if self.pause().is_some_and(|until| until > Instant::now()) {
            return Err(ProviderError::RateLimited);
        }
        let request = self.client.made()?.get(url).timeout(whole).send();
        let response = timeout(first, request)
            .await
            .map_err(|_| slow())?
            .map_err(|error| unreachable(&error))?;
        let status = response.status();
        match status.as_u16() {
            200..=299 => Ok(response),
            300..=399 => Err(ProviderError::Incompatible(
                "the Internet Archive sent azmusic on to an address it does not follow".into(),
            )),
            401 | 403 => Err(ProviderError::Unplayable(
                "the Internet Archive does not give it out".into(),
            )),
            404 | 410 => Err(ProviderError::NotFound("at the Internet Archive".into())),
            429 => {
                let said = response
                    .headers()
                    .get(RETRY_AFTER)
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.trim().parse().ok())
                    .map_or(PAUSE, Duration::from_secs);
                *self.pause() = Some(Instant::now() + said.min(LONGEST_PAUSE));
                Err(ProviderError::RateLimited)
            }
            500..=599 => Err(ProviderError::Network(
                "the Internet Archive has trouble answering just now".into(),
            )),
            _ => Err(ProviderError::Incompatible(format!(
                "the Internet Archive answered with status {status}"
            ))),
        }
    }

    fn pause(&self) -> MutexGuard<'_, Option<Instant>> {
        self.paused
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Whether an address is the archive's own: `archive.org` or a name under
/// it, over `https`, at the usual port.
fn is_archive(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url
            .host_str()
            .is_some_and(|host| host == "archive.org" || host.ends_with(".archive.org"))
}

async fn read(mut response: Response, most: usize) -> Result<Vec<u8>> {
    let too_long = || ProviderError::Incompatible("the reply is too long".into());
    if response
        .content_length()
        .is_some_and(|length| length > most as u64)
    {
        return Err(too_long());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| unreachable(&error))?
    {
        if body.len() + chunk.len() > most {
            return Err(too_long());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// A file on its way.
pub(crate) struct Incoming {
    response: Response,
    stall: Duration,
}

impl Incoming {
    /// How long the reply says it is, in bytes.
    pub(crate) fn length(&self) -> Option<u64> {
        self.response.content_length()
    }

    /// Whether the reply calls itself a page and not sound.
    pub(crate) fn is_text(&self) -> bool {
        self.response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|kind| kind.trim_start().to_ascii_lowercase().starts_with("text/"))
    }

    /// Reads the next of it onto the end of `buffer`. `false` when that
    /// was all. A reply that ends before the length it gave is an error.
    pub(crate) async fn read_into(&mut self, buffer: &mut Vec<u8>) -> Result<bool> {
        let chunk = timeout(self.stall, self.response.chunk())
            .await
            .map_err(|_| slow())?
            .map_err(|error| unreachable(&error))?;
        if let Some(chunk) = &chunk {
            buffer.extend_from_slice(chunk);
        }
        Ok(chunk.is_some())
    }
}

fn slow() -> ProviderError {
    ProviderError::Network("the Internet Archive took too long to answer".into())
}

fn unreachable(error: &reqwest::Error) -> ProviderError {
    if error.is_timeout() {
        slow()
    } else if error.is_connect() {
        ProviderError::Network("the Internet Archive could not be reached".into())
    } else {
        ProviderError::Network("the connection to the Internet Archive broke off".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_archives_own_addresses_are_followed() {
        for (address, own) in [
            ("https://archive.org/download/a/b.mp3", true),
            ("https://ia800403.us.archive.org/35/items/a/b.mp3", true),
            ("https://dn801701.us.archive.org/0/items/a/b.mp3", true),
            ("http://ia800403.us.archive.org/35/items/a/b.mp3", false),
            ("https://archive.org.example/a", false),
            ("https://notarchive.org/a", false),
            ("https://someone@archive.org/a", false),
            ("https://archive.org:8443/a", false),
            ("https://127.0.0.1/a", false),
            ("file:///etc/passwd", false),
        ] {
            let url = Url::parse(address).expect("an address");
            assert_eq!(is_archive(&url), own, "{address}");
        }
    }

    #[test]
    fn a_name_stays_one_part_of_the_path() {
        let http = Http::new().expect("a client");
        let url = http.address(["download", "show", "a?b#c%2F/d é.mp3"]);
        assert_eq!(
            url.as_str(),
            "https://archive.org/download/show/a%3Fb%23c%252F%2Fd%20%C3%A9.mp3"
        );
    }
}
