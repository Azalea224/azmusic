// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The few things every request shares: the client, a limit on what is
//! read, and errors in fixed words.

use std::time::Duration;

use azmusic_provider::{ProviderError, Result};

/// How long one request may take, start to finish.
const REQUEST_TIME: Duration = Duration::from_secs(20);
/// How long connecting may take.
const CONNECT_TIME: Duration = Duration::from_secs(10);

/// The client every request goes through. No redirect is followed: an
/// answer that sends us elsewhere would take the token along. `None`
/// when the system's TLS cannot be set up, which every request then says.
pub(crate) fn client() -> Option<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(REQUEST_TIME)
        .connect_timeout(CONNECT_TIME)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("azmusic/", env!("CARGO_PKG_VERSION")))
        .build()
        .ok()
}

/// A request that did not get an answer, in fixed words: the library's
/// own text names the address.
pub(crate) fn unreachable(error: &reqwest::Error) -> ProviderError {
    ProviderError::Network(
        if error.is_timeout() {
            "Tidal did not answer in time"
        } else if error.is_connect() {
            "Tidal could not be reached"
        } else {
            "the request to Tidal failed"
        }
        .to_owned(),
    )
}

/// The whole of an answer's body, up to `most` bytes.
pub(crate) async fn read(mut response: reqwest::Response, most: usize) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                if body.len() + chunk.len() > most {
                    return Err(ProviderError::Incompatible(
                        "Tidal's answer was larger than any it should give".to_owned(),
                    ));
                }
                body.extend_from_slice(&chunk);
            }
            Ok(None) => return Ok(body),
            Err(error) => return Err(unreachable(&error)),
        }
    }
}
