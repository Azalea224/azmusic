// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Fetching a song's cover to keep beside its saved audio.
//!
//! Everywhere else the interface loads covers itself, from the address
//! the service gives. A saved song is to look like itself with no network,
//! so here the picture is fetched once and written down. The request says
//! nothing about the listener: no cookies, no account. A cover that cannot
//! be had is no failure, only a song without one.

use std::path::PathBuf;
use std::time::Duration;

use azmusic_model::Artwork;
use azmusic_provider::SaveTarget;

use crate::catalog::is_picture_address;

/// How long the whole of it may take.
const WAIT: Duration = Duration::from_secs(15);

/// The most a cover may weigh. The service's are well under one megabyte.
const MOST: usize = 5 * 1024 * 1024;

/// Fetches the best picture of `artwork` and writes it where `target`
/// says. `None` when there is none, or none could be had.
pub(crate) async fn save(artwork: &Artwork, target: &SaveTarget) -> Option<PathBuf> {
    let address = best_address(artwork)?;
    let picture = match fetch(address, WAIT, MOST).await {
        Ok(picture) => picture,
        Err(why) => {
            tracing::debug!(why, "a saved song's cover could not be fetched");
            return None;
        }
    };
    let Some(path) = extension_of(&picture).and_then(|extension| target.cover(extension)) else {
        tracing::debug!("a saved song's cover is no picture azmusic knows");
        return None;
    };
    if let Err(error) = std::fs::write(&path, picture) {
        tracing::debug!(%error, "a saved song's cover could not be written");
        // What there is of it is half a picture.
        let _ = std::fs::remove_file(&path);
        return None;
    }
    Some(path)
}

/// The address of the largest picture that may be fetched.
fn best_address(artwork: &Artwork) -> Option<&str> {
    artwork
        .0
        .iter()
        .filter(|picture| is_picture_address(&picture.url))
        .max_by_key(|picture| picture.width.unwrap_or(0))
        .map(|picture| picture.url.as_str())
}

/// Asks for a picture and reads up to `most` bytes of it. The error says
/// which step failed and never repeats the address.
async fn fetch(address: &str, wait: Duration, most: usize) -> Result<Vec<u8>, &'static str> {
    let builder = reqwest::Client::builder()
        // The address was checked; where it would lead on to was not.
        .redirect(reqwest::redirect::Policy::none())
        .timeout(wait);
    #[cfg(test)]
    let builder = builder.no_proxy();
    let client = builder
        .build()
        .map_err(|_| "the network library did not start")?;
    let mut response = client
        .get(address)
        .send()
        .await
        .map_err(|_| "no answer from the service")?;
    if response.status() != reqwest::StatusCode::OK {
        return Err("the service did not give it out");
    }
    let mut picture = Vec::new();
    while let Some(some) = response
        .chunk()
        .await
        .map_err(|_| "the answer stopped halfway")?
    {
        if picture.len() + some.len() > most {
            return Err("it is too large");
        }
        picture.extend_from_slice(&some);
    }
    Ok(picture)
}

/// The extension for a picture, decided by how it begins and not by what
/// the service calls it. `None` for anything else.
fn extension_of(picture: &[u8]) -> Option<&'static str> {
    if picture.starts_with(b"\xff\xd8\xff") {
        Some("jpg")
    } else if picture.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if picture.starts_with(b"RIFF") && picture.get(8..12) == Some(b"WEBP") {
        Some("webp")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use azmusic_model::Thumbnail;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;
    use crate::browser::tests::Scratch;

    fn artwork(pictures: &[(&str, Option<u32>)]) -> Artwork {
        Artwork(
            pictures
                .iter()
                .map(|(url, width)| Thumbnail {
                    url: (*url).to_owned(),
                    width: *width,
                    height: *width,
                })
                .collect(),
        )
    }

    /// Something on this computer that answers one request with `reply`
    /// and then hangs up, or keeps the line open. Gives its address, and
    /// what it was asked.
    async fn answers(reply: Vec<u8>, hangs: bool) -> (String, tokio::task::JoinHandle<String>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}/cover", listener.local_addr().unwrap());
        let asked = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                request.push(stream.read_u8().await.unwrap());
            }
            // Whoever asked may hang up in the middle of it.
            let _ = stream.write_all(&reply).await;
            if hangs {
                std::future::pending::<()>().await;
            }
            String::from_utf8(request).unwrap()
        });
        (address, asked)
    }

    fn reply(status: &str, body: &[u8]) -> Vec<u8> {
        let mut reply = format!(
            "HTTP/1.1 {status}\r\nLocation: http://127.0.0.1:9/\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        reply.extend_from_slice(body);
        reply
    }

    const SOON: Duration = Duration::from_secs(10);

    #[test]
    fn the_largest_picture_with_a_safe_address_is_chosen() {
        let found = artwork(&[
            ("https://pictures.example/60", Some(60)),
            ("https://pictures.example/544", Some(544)),
            ("https://pictures.example/unknown", None),
            ("http://pictures.example/1000", Some(1000)),
            ("file:///home/someone/2000", Some(2000)),
        ]);
        assert_eq!(best_address(&found), Some("https://pictures.example/544"));
        assert_eq!(
            best_address(&artwork(&[("file:///etc/passwd", Some(1))])),
            None
        );
        assert_eq!(best_address(&artwork(&[])), None);
    }

    #[test]
    fn a_picture_is_known_by_how_it_begins() {
        assert_eq!(extension_of(b"\xff\xd8\xff\xe0rest"), Some("jpg"));
        assert_eq!(extension_of(b"\x89PNG\r\n\x1a\nrest"), Some("png"));
        assert_eq!(extension_of(b"RIFF\0\0\0\0WEBPrest"), Some("webp"));
        for other in [&b""[..], b"<svg>", b"<html>", b"RIFF\0\0\0\0WAVE", b"RIFF"] {
            assert_eq!(extension_of(other), None);
        }
    }

    #[tokio::test]
    async fn a_picture_is_asked_for_without_saying_who_asks() {
        let (address, asked) = answers(reply("200 OK", b"a picture"), false).await;
        assert_eq!(fetch(&address, SOON, 9).await, Ok(b"a picture".to_vec()));
        let asked = asked.await.unwrap().to_ascii_lowercase();
        assert!(asked.starts_with("get /cover http/1.1\r\n"), "{asked}");
        for header in ["cookie:", "authorization:", "referer:", "origin:"] {
            assert!(!asked.contains(header), "{asked}");
        }
    }

    #[tokio::test]
    async fn a_picture_that_is_too_large_late_or_elsewhere_is_given_up() {
        let (address, _) = answers(reply("200 OK", b"ten bytes!"), false).await;
        assert_eq!(fetch(&address, SOON, 9).await, Err("it is too large"));

        for status in ["302 Found", "404 Not Found", "204 No Content"] {
            let (address, _) = answers(reply(status, b""), false).await;
            assert_eq!(
                fetch(&address, SOON, 9).await,
                Err("the service did not give it out"),
                "{status}"
            );
        }

        let begins = b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nhalf".to_vec();
        let (address, _) = answers(begins, true).await;
        assert_eq!(
            fetch(&address, Duration::from_millis(300), 9).await,
            Err("the answer stopped halfway")
        );
    }

    #[tokio::test]
    async fn no_picture_to_fetch_is_no_cover() {
        let scratch = Scratch::new("cover");
        std::fs::create_dir_all(scratch.private()).unwrap();
        let target = SaveTarget::new(scratch.private(), "abc").unwrap();
        assert_eq!(save(&artwork(&[]), &target).await, None);
        // An address that may not be fetched, and one nobody answers at.
        for address in ["http://127.0.0.1:9/a", "https://127.0.0.1:9/a"] {
            assert_eq!(save(&artwork(&[(address, None)]), &target).await, None);
        }
        assert_eq!(scratch.left_behind(), 0);
    }
}
