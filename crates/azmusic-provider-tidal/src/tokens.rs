// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tokens: asking Tidal's token endpoint for them, and what is kept of a
//! sign-in between runs.
//!
//! A token is only ever sent in a request's body or its `Authorization`
//! header, never in an address, and nothing here puts one in an error or
//! a log line.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use azmusic_provider::ProviderError;
use serde::{Deserialize, Serialize};

use crate::http;

/// The most a token endpoint's answer may weigh.
const MOST_ANSWER: usize = 64 * 1024;
/// What an access token is taken to last when the answer does not say:
/// the documentation's examples all say a day, so an hour is careful.
const UNSAID_LIFE: Duration = Duration::from_secs(60 * 60);

/// What the token endpoint gave.
pub(crate) struct Granted {
    pub(crate) access_token: String,
    pub(crate) refresh_token: Option<String>,
    pub(crate) expires_in: Duration,
}

/// Why the token endpoint gave nothing.
#[derive(Debug)]
pub(crate) enum Denied {
    /// It answered no: the code, the refresh token or the application was
    /// not accepted. With its word for why, such as `invalid_grant`.
    Refused(String),
    /// It could not be asked, or did not answer in a way to read.
    Failed(ProviderError),
}

#[derive(Deserialize)]
struct Answer {
    access_token: Option<String>,
    refresh_token: Option<String>,
    expires_in: Option<u64>,
    error: Option<String>,
}

/// Posts `form` to the token endpoint. `basic` is an application's id and
/// secret, sent as the documentation shows for a token of the
/// application's own.
pub(crate) async fn ask(
    client: &reqwest::Client,
    token_url: &str,
    form: &[(&str, &str)],
    basic: Option<(&str, &str)>,
) -> Result<Granted, Denied> {
    let body = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(form)
        .finish();
    let mut request = client
        .post(token_url)
        .header(
            reqwest::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .header(reqwest::header::ACCEPT, "application/json")
        .body(body);
    if let Some((id, secret)) = basic {
        let both = openssl::base64::encode_block(format!("{id}:{secret}").as_bytes());
        request = request.header(reqwest::header::AUTHORIZATION, format!("Basic {both}"));
    }
    let response = request
        .send()
        .await
        .map_err(|error| Denied::Failed(http::unreachable(&error)))?;
    let status = response.status().as_u16();
    let body = http::read(response, MOST_ANSWER)
        .await
        .map_err(Denied::Failed)?;
    let answer: Option<Answer> = serde_json::from_slice(&body).ok();
    match status {
        200..=299 => {
            let Some(Answer {
                access_token: Some(access_token),
                refresh_token,
                expires_in,
                ..
            }) = answer
            else {
                return Err(Denied::Failed(ProviderError::Incompatible(
                    "Tidal's answer to the sign-in held no token".to_owned(),
                )));
            };
            Ok(Granted {
                access_token,
                refresh_token,
                expires_in: expires_in.map_or(UNSAID_LIFE, Duration::from_secs),
            })
        }
        400 | 401 | 403 => {
            // Tidal's word for it, cut down to what such a word is made of.
            let why: String = answer
                .and_then(|answer| answer.error)
                .unwrap_or_default()
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
                .take(40)
                .collect();
            Err(Denied::Refused(if why.is_empty() {
                format!("status {status}")
            } else {
                why
            }))
        }
        429 => Err(Denied::Failed(ProviderError::RateLimited)),
        _ => Err(Denied::Failed(ProviderError::Network(format!(
            "Tidal's sign-in answered with status {status}"
        )))),
    }
}

/// A sign-in as it is kept in the secret store, as JSON.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Kept {
    pub(crate) access_token: String,
    pub(crate) refresh_token: Option<String>,
    /// When the access token stops working, in seconds since 1970.
    pub(crate) expires_at: u64,
    /// Tidal's id for the user: how a playlist of their own is told.
    pub(crate) user_id: String,
    /// The name to show.
    pub(crate) name: String,
    /// The country the account is in, which catalogue requests name.
    pub(crate) country: Option<String>,
    /// The application the sign-in was given to. No other can use it.
    pub(crate) client_id: String,
}

impl std::fmt::Debug for Kept {
    /// Never prints a token.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Kept(<redacted>)")
    }
}

impl Kept {
    /// Whether the access token is about to stop working, or has.
    pub(crate) fn is_stale(&self) -> bool {
        self.expires_at <= now().saturating_add(60)
    }

    /// Takes a fresh access token, and a fresh refresh token if one came.
    pub(crate) fn renew(&mut self, granted: Granted) {
        self.access_token = granted.access_token;
        if granted.refresh_token.is_some() {
            self.refresh_token = granted.refresh_token;
        }
        self.expires_at = expiry(granted.expires_in);
    }
}

/// Seconds since 1970.
pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// When a token given now for `life` stops working.
pub(crate) fn expiry(life: Duration) -> u64 {
    now().saturating_add(life.as_secs())
}
