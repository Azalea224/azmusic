// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Which addresses are asked for a feed, and which one may lead to
//! another.
//!
//! A feed's address can be as good as a password: a show with paying
//! listeners gives each their own. So no address is logged and no error
//! repeats one.
//!
//! What the user types may be on their own network. What a stranger
//! names, be it a redirect, a page, a feed or another program, may not:
//! a feed out in the world has no business making azmusic knock on the
//! router. That goes first by the name or the number in the address
//! ([`led_to`]), and then, for what this crate asks itself, by where the
//! name leads ([`Place`], and `http`, which looks it up). A name the user
//! typed may lead home. Behind a proxy it is the proxy that looks names
//! up, and only the first of the two holds.
//!
//! **An episode's audio is opened by the player and not by this crate**,
//! so for that only the address itself is looked at. The player goes
//! where it leads: it follows a redirect, and a public name may stand for
//! a number on the listener's own network. A feed can so have the player
//! ask an address there for something, of whose answer it hears nothing.
//! Do not write that an episode cannot reach the listener's network.

use std::net::{IpAddr, Ipv4Addr};

use url::{Host, Url};

use crate::text::digest;

/// The longest address that is taken up. The prefixes of the companies
/// that count listeners make some very long.
pub(crate) const LONGEST: usize = 4096;

/// The schemes podcast programs invented for links to feeds. What follows
/// is a feed's address, with or without a scheme of its own.
const FEED_SCHEMES: [&str; 4] = ["feed:", "podcast:", "pcast:", "itpc:"];

/// How the names end that only this computer or a network of the user's
/// own knows. Many systems call themselves `localhost.localdomain`.
const CLOSE_BY: [&str; 7] = [
    ".localhost",
    ".localdomain",
    ".localdomain6",
    ".local",
    ".lan",
    ".internal",
    ".home.arpa",
];

/// An address to ask, and on whose word.
#[derive(Clone)]
pub(crate) struct Place {
    pub(crate) url: Url,
    /// Whether the user named it. Its name may then lead to a number on
    /// their own network; one a stranger named may not.
    pub(crate) own: bool,
}

impl Place {
    /// An address the user named.
    pub(crate) fn own(url: Url) -> Self {
        Self { url, own: true }
    }

    /// An address that was named by anyone else.
    pub(crate) fn strangers(url: Url) -> Self {
        Self { url, own: false }
    }

    /// Where this one leads. It is as good as the user's own word while it
    /// stays on the host they named, or when that host is itself on their
    /// network; from there on it is a stranger's.
    pub(crate) fn leads_to(&self, to: Url) -> Self {
        let own = self.own && (is_close_by(&self.url) || self.url.host() == to.host());
        Self { url: to, own }
    }
}

/// What the user typed into the search.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Typed {
    /// Words to search for.
    Words,
    /// An address, in the readings to try in order.
    Address(Vec<Url>),
    /// An address that is not asked, and why, in words for the user.
    Refused(&'static str),
}

/// Tells an address from words.
pub(crate) fn read(typed: &str) -> Typed {
    let typed = typed.trim();
    if typed.is_empty() || typed.contains(char::is_whitespace) {
        return Typed::Words;
    }
    let (typed, meant) = match without_feed_scheme(typed) {
        Some(rest) => (rest, true),
        None => (typed, false),
    };
    let schemes: &[&str] = match typed.split_once("://") {
        Some((scheme, _)) if is_web(scheme) => &[""],
        Some(_) => return Typed::Refused("A podcast's address starts with https:// or http://."),
        // Encrypted first, and without only where nobody takes an
        // encrypted connection: see `Failure::nobody_there`.
        None if meant || looks_like_address(typed) => &["https://", "http://"],
        None => return Typed::Words,
    };
    if typed.len() > LONGEST {
        return Typed::Refused("That address is too long to be a podcast's.");
    }
    let mut readings = Vec::new();
    for scheme in schemes {
        let Ok(url) = Url::parse(&format!("{scheme}{typed}")) else {
            return Typed::Refused("That is not an address azmusic can read.");
        };
        if has_sign_in(&url) {
            return Typed::Refused(
                "azmusic does not take a podcast's address with a user name or a password in it.",
            );
        }
        readings.push(tidy(url));
    }
    Typed::Address(readings)
}

fn is_web(scheme: &str) -> bool {
    scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")
}

fn has_sign_in(url: &Url) -> bool {
    !url.username().is_empty() || url.password().is_some()
}

fn without_feed_scheme(typed: &str) -> Option<&str> {
    FEED_SCHEMES.iter().find_map(|scheme| {
        let start = typed.get(..scheme.len())?;
        start.eq_ignore_ascii_case(scheme).then(|| {
            let rest = &typed[scheme.len()..];
            rest.strip_prefix("//").unwrap_or(rest)
        })
    })
}

/// Whether something with no scheme and no space is an address all the
/// same: `shows.example/lamp`, but not `AC/DC` nor `vol.2`.
fn looks_like_address(typed: &str) -> bool {
    let Some((host, _)) = typed.split_once('/') else {
        return false;
    };
    let host = host.split_once(':').map_or(host, |(host, _)| host);
    host.rsplit_once('.').is_some_and(|(name, last)| {
        !name.is_empty() && last.len() >= 2 && last.bytes().all(|byte| byte.is_ascii_alphabetic())
    })
}

/// Leaves off what never reaches a server.
fn tidy(mut url: Url) -> Url {
    url.set_fragment(None);
    url
}

/// Whether the host is this computer, one on a network of the user's own,
/// or a name only such a network knows.
pub(crate) fn is_close_by(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(ip)) => is_close_by_number(ip.into()),
        Some(Host::Ipv6(ip)) => is_close_by_number(ip.into()),
        Some(Host::Domain(name)) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            !name.contains('.') || CLOSE_BY.iter().any(|end| name.ends_with(end))
        }
        None => true,
    }
}

/// The same of a number, which may be what a name was found to stand for.
pub(crate) fn is_close_by_number(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_close_by_v4(ip),
        IpAddr::V6(ip) => {
            ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_unique_local()
                || ip.is_unicast_link_local()
                || ip.to_ipv4().is_some_and(is_close_by_v4)
        }
    }
}

fn is_close_by_v4(ip: Ipv4Addr) -> bool {
    let [first, second, ..] = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || first == 0
        // Shared by a provider's customers, and by private overlays.
        || (first == 100 && (64..128).contains(&second))
}

/// An address that `from` names, whole or relative to it, if it may be
/// asked: a redirect's, a page's feed, an episode's audio.
pub(crate) fn led_to(from: &Url, address: &str) -> Option<Url> {
    let address = address.trim();
    if address.is_empty() || address.len() > LONGEST {
        return None;
    }
    let to = from.join(address).ok()?;
    let safe = is_web(to.scheme()) && !has_sign_in(&to) && (is_close_by(from) || !is_close_by(&to));
    safe.then(|| tidy(to))
}

/// An address out of azmusic's own files, or `None` if it was tampered
/// with into something that is never asked.
pub(crate) fn kept(address: &str) -> Option<Url> {
    let url = Url::parse(address).ok()?;
    (is_web(url.scheme()) && !has_sign_in(&url)).then_some(url)
}

/// A picture's address, as a feed names it. Pictures are only ever
/// fetched over `https`; most hosts that are still named with `http`
/// answer to both.
pub(crate) fn picture(from: &Url, address: &str) -> Option<String> {
    let mut url = led_to(from, address)?;
    if url.scheme() == "http" {
        if url.port().is_some() {
            return None;
        }
        url.set_scheme("https").ok()?;
    }
    Some(url.into())
}

/// The id of the show whose feed is at an address. Over `http` or
/// `https`, it is the same show.
pub(crate) fn show_id(address: &Url) -> String {
    digest(&["show", &without_scheme(address)])
}

/// Whether two addresses are of one feed.
pub(crate) fn same(one: &Url, other: &Url) -> bool {
    without_scheme(one) == without_scheme(other)
}

fn without_scheme(url: &Url) -> String {
    let whole = tidy(url.clone());
    whole
        .as_str()
        .split_once("://")
        .map_or_else(|| whole.to_string(), |(_, rest)| rest.to_owned())
}

/// Whether a link another program hands over is to a feed, going by the
/// address alone: by a scheme only podcast programs use, or by the ways a
/// feed's address commonly ends.
///
/// The answer is the readings to try, as [`read`] gives them, and holds
/// at least one.
pub(crate) fn feed_link(link: &str) -> Option<Vec<Url>> {
    let link = link.trim();
    let Typed::Address(readings) = read(link) else {
        return None;
    };
    let url = readings.first()?;
    // Other programs pass on what web pages hold.
    if is_close_by(url) {
        return None;
    }
    if without_feed_scheme(link).is_some() {
        return Some(readings);
    }
    let last = url.path().trim_end_matches('/').rsplit('/').next()?;
    let last = last.to_ascii_lowercase();
    let is_feed = [".rss", ".xml", ".atom"]
        .iter()
        .any(|end| last.ends_with(end))
        || matches!(last.as_str(), "rss" | "feed" | "atom");
    (link.contains("://") && is_feed).then_some(readings)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).expect("an address")
    }

    fn readings(typed: &str) -> Vec<String> {
        match read(typed) {
            Typed::Address(urls) => urls.into_iter().map(Into::into).collect(),
            other => panic!("{typed} is an address, but was {other:?}"),
        }
    }

    #[test]
    fn an_address_is_told_from_words() {
        for (typed, wanted) in [
            (
                "https://a.example/f.xml#x",
                &["https://a.example/f.xml"][..],
            ),
            (" HTTP://a.example/f ", &["http://a.example/f"]),
            ("feed:https://a.example/f", &["https://a.example/f"]),
            (
                "feed://a.example/f",
                &["https://a.example/f", "http://a.example/f"],
            ),
            (
                "itpc://a.example",
                &["https://a.example/", "http://a.example/"],
            ),
            (
                "a.example/f",
                &["https://a.example/f", "http://a.example/f"],
            ),
            ("http://192.168.1.4:8080/f", &["http://192.168.1.4:8080/f"]),
        ] {
            assert_eq!(readings(typed), wanted, "{typed}");
        }
        for typed in [
            "",
            "lamp",
            "AC/DC",
            "vol.2/3",
            "a.example",
            "see https://a.example/f",
            "1.5",
        ] {
            assert_eq!(read(typed), Typed::Words, "{typed}");
        }
    }

    #[test]
    fn an_address_that_is_not_asked_says_why_and_repeats_nothing() {
        for typed in [
            "file:///etc/passwd",
            "feed:file:///etc/passwd",
            "ftp://a.example/f",
            "https://robin:hunter2@a.example/f",
            "https://",
        ] {
            match read(typed) {
                Typed::Refused(why) => assert!(!why.contains("hunter2"), "{why}"),
                other => panic!("{typed} is refused, but was {other:?}"),
            }
        }
        let long = format!("https://a.example/{}", "x".repeat(LONGEST));
        assert!(matches!(read(&long), Typed::Refused(_)));
    }

    #[test]
    fn a_stranger_leads_nowhere_on_the_users_own_network() {
        let public = url("https://shows.example/lamp/feed.xml");
        for (named, wanted) in [
            ("/a.mp3", "https://shows.example/a.mp3"),
            ("a.mp3?b=1&c=2", "https://shows.example/lamp/a.mp3?b=1&c=2"),
            ("//cdn.example/a.mp3", "https://cdn.example/a.mp3"),
            ("http://cdn.example/a.mp3 ", "http://cdn.example/a.mp3"),
        ] {
            let led = led_to(&public, named).map(String::from);
            assert_eq!(led.as_deref(), Some(wanted), "{named}");
        }
        for named in [
            "",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/xml,<rss/>",
            "http://localhost/",
            "http://localhost.:80/",
            "http://localhost.localdomain/",
            "http://LocalHost.LocalDomain./",
            "http://127.0.0.1:631/",
            "http://2130706433/",
            "http://0x7f.1/",
            "http://0.0.0.0/",
            "http://10.0.0.1/",
            "http://192.168.1.1/reboot",
            "http://169.254.169.254/latest",
            "http://100.100.1.1/",
            "http://[::1]/",
            "http://[::ffff:192.168.1.1]/",
            "http://[fe80::1]/",
            "http://[fd12::7]/",
            "http://router/",
            "http://nas.local/",
            "http://robin:hunter2@cdn.example/a.mp3",
        ] {
            assert_eq!(led_to(&public, named), None, "{named}");
        }
        // The user's own feed may name what is beside it.
        let own = url("http://192.168.1.4/feed.xml");
        assert!(led_to(&own, "/a.mp3").is_some());
        assert!(led_to(&own, "http://nas.local/a.mp3").is_some());
        assert!(led_to(&own, "file:///etc/passwd").is_none());
    }

    #[test]
    fn the_users_word_holds_for_the_host_they_named_and_no_further() {
        let typed = Place::own(url("http://shows.example/feed"));
        let same = typed.leads_to(url("https://shows.example/new"));
        assert!(same.own);
        let other = same.leads_to(url("https://cdn.example/feed"));
        assert!(!other.own);
        assert!(!other.leads_to(url("https://shows.example/feed")).own);
        assert!(!other.leads_to(url("https://cdn.example/new")).own);
        // What is on their own network is theirs, and so is its word.
        let home = Place::own(url("http://192.168.1.4/feed"));
        assert!(home.leads_to(url("http://nas.example/feed")).own);
        let linked = Place::strangers(url("https://shows.example/feed"));
        assert!(!linked.leads_to(url("https://shows.example/new")).own);
    }

    #[test]
    fn a_picture_is_only_named_with_https() {
        let feed = url("http://shows.example/feed.xml");
        assert_eq!(
            picture(&feed, "/lamp.jpg").as_deref(),
            Some("https://shows.example/lamp.jpg")
        );
        assert_eq!(picture(&feed, "http://shows.example:8080/lamp.jpg"), None);
        assert_eq!(picture(&feed, "file:///etc/passwd"), None);
    }

    #[test]
    fn a_show_is_the_same_over_http_and_https() {
        let id = show_id(&url("https://shows.example/feed?id=1"));
        assert_eq!(id, show_id(&url("http://shows.example/feed?id=1#top")));
        assert_ne!(id, show_id(&url("https://shows.example/feed?id=2")));
    }

    #[test]
    fn a_link_to_a_feed_is_told_by_its_address() {
        for link in [
            "feed://shows.example/lamp",
            "podcast:https://shows.example/lamp",
            "https://shows.example/lamp.xml",
            "https://shows.example/lamp/feed/",
            "http://shows.example/rss?id=7",
        ] {
            assert!(feed_link(link).is_some(), "{link}");
        }
        for link in [
            "https://shows.example/lamp",
            "https://shows.example/feedback",
            "shows.example/feed",
            "feed://localhost/lamp",
            "http://192.168.1.1/config.xml",
            "file:///home/robin/lamp.xml",
            "lamp",
        ] {
            assert_eq!(feed_link(link), None, "{link}");
        }
    }
}
