// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Where a request may be led, and how far a sign-in goes along.
//!
//! *Home* is the server a stream is from: its host, scheme and port as the
//! provider gave them. A redirect from `http` to `https` on the same host
//! is still home, on whatever port, and home is the `https` one from then
//! on. Anywhere else is followed with nothing of the sign-in, and once a
//! request has been away from home nothing brings the sign-in back:
//! whoever it was led to chose where it went next.

use url::Url;

/// How often one request is led on before it is given up.
const MOST_MOVES: usize = 8;

/// Somewhere a request begins.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct Place {
    pub(super) url: Url,
    /// Whether this is home, and is asked with the sign-in.
    pub(super) home: bool,
}

/// One request on its way.
pub(super) struct Road {
    at: Url,
    /// Home, for as long as the request has not been led away from it.
    home: Option<Url>,
    moves: usize,
}

/// A redirect that is not followed.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct NotFollowed;

impl Road {
    pub(super) fn from(place: &Place) -> Self {
        Self {
            at: place.url.clone(),
            home: place.home.then(|| place.url.clone()),
            moves: 0,
        }
    }

    pub(super) fn at(&self) -> &Url {
        &self.at
    }

    /// Whether the request is at home, and so has the sign-in with it.
    pub(super) fn is_home(&self) -> bool {
        self.home.is_some()
    }

    /// Goes where a redirect says.
    pub(super) fn follow(&mut self, location: &str) -> Result<(), NotFollowed> {
        self.moves += 1;
        if self.moves > MOST_MOVES {
            return Err(NotFollowed);
        }
        let place = self.lead_to(location).ok_or(NotFollowed)?;
        self.home = place.home.then(|| place.url.clone());
        self.at = place.url;
        Ok(())
    }

    /// What an address means that is given here, by a redirect or in a
    /// playlist. `None` for one that is not to be asked at all.
    pub(super) fn lead_to(&self, address: &str) -> Option<Place> {
        let url = self.at.join(address).ok()?;
        // What was encrypted stays so, whoever says otherwise.
        let is_no_worse = url.scheme() == "https" || self.at.scheme() == "http";
        let home = self
            .home
            .as_ref()
            .is_some_and(|home| is_same_server(home, &url));
        (is_web_address(&url) && is_no_worse).then_some(Place { url, home })
    }
}

/// Whether an address is one of the web, with no user name or password
/// inside it.
pub(super) fn is_web_address(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none()
}

/// Whether what is for `home` may be sent to `to`.
fn is_same_server(home: &Url, to: &Url) -> bool {
    home.host() == to.host()
        && match (home.scheme(), to.scheme()) {
            // One port hardly ever speaks both, so this may change it.
            ("http", "https") => true,
            (was, is) => was == is && home.port_or_known_default() == to.port_or_known_default(),
        }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn road(from: &str) -> Road {
        Road::from(&Place {
            url: from.parse().unwrap(),
            home: true,
        })
    }

    /// Where the redirects lead, and whether the sign-in is still along.
    fn led(from: &str, by: &[&str]) -> Result<(String, bool), NotFollowed> {
        let mut road = road(from);
        for location in by {
            road.follow(location)?;
        }
        Ok((road.at().to_string(), road.is_home()))
    }

    #[test]
    fn the_sign_in_goes_along_on_the_same_server() {
        for (from, by, to) in [
            ("http://a.example/1", "/2", "http://a.example/2"),
            ("http://a.example/x/1", "2?a=b", "http://a.example/x/2?a=b"),
            (
                "http://a.example/1",
                "http://a.example:80/",
                "http://a.example/",
            ),
            (
                "http://a.example:81/1",
                "//A.example:81/2",
                "http://a.example:81/2",
            ),
            (
                "http://a.example/1",
                "https://a.example/1",
                "https://a.example/1",
            ),
            (
                "http://192.168.1.2:8096/1",
                "https://192.168.1.2:8920/1",
                "https://192.168.1.2:8920/1",
            ),
            ("http://[::1]/1", "https://[0:0::1]/1", "https://[::1]/1"),
        ] {
            assert_eq!(led(from, &[by]), Ok((to.into(), true)), "{from} {by}");
        }
    }

    #[test]
    fn it_stays_behind_everywhere_else() {
        for (from, by) in [
            ("http://a.example/1", "http://b.example/1"),
            ("http://a.example/1", "https://b.example/1"),
            ("https://a.example/1", "https://b.example/1"),
            // Another port is another server.
            ("http://a.example/1", "http://a.example:81/1"),
            ("https://a.example/1", "https://a.example:444/1"),
            // Names made to look alike, and another way to write a host.
            ("http://a.example/1", "http://a.example.b.example/1"),
            ("http://a.example/1", "http://x.a.example/1"),
            ("http://a.example/1", "http://a.example./1"),
            ("http://127.0.0.1/1", "http://localhost/1"),
            ("http://127.0.0.1/1", "http://[::ffff:127.0.0.1]/1"),
        ] {
            assert_eq!(led(from, &[by]).map(|(_, home)| home), Ok(false), "{by}");
        }
    }

    #[test]
    fn nothing_brings_it_back() {
        let there_and_back = ["http://b.example/", "http://a.example/2"];
        assert_eq!(
            led("http://a.example/1", &there_and_back),
            Ok(("http://a.example/2".into(), false))
        );
        // Nor in a playlist somebody else wrote.
        let mut away = road("http://a.example/1");
        away.follow("http://b.example/list").unwrap();
        assert!(!away.lead_to("http://a.example/1").unwrap().home);
        // What was once away is asked for that way from the start.
        let place = away.lead_to("http://b.example/part").unwrap();
        assert!(!Road::from(&place).is_home());
    }

    #[test]
    fn once_encrypted_it_stays_encrypted() {
        for by in [
            &["http://a.example/1"][..],
            &["http://b.example/1"],
            &["https://b.example/1", "http://b.example/1"],
        ] {
            assert_eq!(led("https://a.example/1", by), Err(NotFollowed), "{by:?}");
        }
        let by = ["https://a.example:8/1", "http://a.example/1"];
        assert_eq!(led("http://a.example/1", &by), Err(NotFollowed));
        // Home is the encrypted one from then on, at that port.
        let by = ["https://a.example:8/1", "https://a.example:9/1"];
        assert_eq!(
            led("http://a.example/1", &by).map(|(_, home)| home),
            Ok(false)
        );
        assert!(
            road("https://a.example/1")
                .lead_to("http://a.example/")
                .is_none()
        );
    }

    #[test]
    fn only_the_web_is_asked_and_nobody_is_signed_in_by_an_address() {
        for by in [
            "file:///etc/passwd",
            "ftp://a.example/1",
            "data:audio/wav,a",
            "edl://x",
            "http://robin@a.example/1",
            "http://:pw@a.example/1",
            "http://",
        ] {
            assert_eq!(led("http://a.example/1", &[by]), Err(NotFollowed), "{by}");
        }
    }

    #[test]
    fn a_circle_comes_to_an_end() {
        assert!(led("http://a.example/1", &["/1"; MOST_MOVES]).is_ok());
        assert_eq!(
            led("http://a.example/1", &["/1"; MOST_MOVES + 1]),
            Err(NotFollowed)
        );
    }
}
