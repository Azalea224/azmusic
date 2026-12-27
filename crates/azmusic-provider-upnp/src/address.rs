// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Which addresses a media server may be at, and which of the addresses
//! a server names are its own.
//!
//! The rules, all of them about numbers and none about names:
//!
//! - A server is at an address on the user's own network: a private one,
//!   a link-local one, or this computer ([`is_close_by`]). Anything on the
//!   network can answer a search and say it is a media server, and what
//!   it names must not make azmusic ask the internet anything.
//! - Everything a server is asked goes to the one number it was found
//!   at ([`Home`]). The port may be another, since a description names
//!   its own, but never the host. An address with a name in it is no
//!   server's own: a name is whatever the network's name server says it
//!   is at the moment it is asked.
//!
//! [`is_close_by`] says the same as `is_close_by` in the Jellyfin and
//! Subsonic crates' `address.rs` does of a number, with link-local added.
//! It is a copy to be made one when the three can share a place.

use std::net::IpAddr;

use url::{Host, Url};

/// The longest address that is read at all.
pub(crate) const MOST_ADDRESS: usize = 2048;

/// Whether a number is this computer's or one on a network of the user's
/// own.
pub(crate) fn is_close_by(ip: IpAddr) -> bool {
    match plain(ip) {
        IpAddr::V4(ip) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
    }
}

/// An IPv4 number written as an IPv6 one, as the IPv4 one it is.
pub(crate) fn plain(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        v4 => v4,
    }
}

/// The number an address is at, when it is written as one.
fn number_of(url: &Url) -> Option<IpAddr> {
    match url.host()? {
        Host::Ipv4(ip) => Some(IpAddr::V4(ip)),
        Host::Ipv6(ip) => Some(plain(IpAddr::V6(ip))),
        Host::Domain(_) => None,
    }
}

/// Where one server is: the number everything it is asked goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Home(IpAddr);

impl Home {
    /// The home of a server that answered from `ip`, if a server may be
    /// there at all.
    pub(crate) fn at(ip: IpAddr) -> Option<Self> {
        let ip = plain(ip);
        is_close_by(ip).then_some(Self(ip))
    }

    /// The home an address is in, if it is one a server may be at.
    pub(crate) fn of(url: &Url) -> Option<Self> {
        let home = Self::at(number_of(url)?)?;
        home.holds(url).then_some(home)
    }

    /// The number.
    #[cfg(test)]
    pub(crate) fn ip(self) -> IpAddr {
        self.0
    }

    /// Whether an address is this server's own: `http` or `https`, at this
    /// very number, with no user name or password in it.
    pub(crate) fn holds(self, url: &Url) -> bool {
        matches!(url.scheme(), "http" | "https")
            && url.username().is_empty()
            && url.password().is_none()
            && number_of(url) == Some(self.0)
    }

    /// An address a server gave, read against the address it was given
    /// under. `None` unless it comes out as one of the server's own.
    pub(crate) fn address(self, base: &Url, given: &str) -> Option<Url> {
        let given = given.trim();
        if given.is_empty() || given.len() > MOST_ADDRESS {
            return None;
        }
        let mut url = base.join(given).ok()?;
        url.set_fragment(None);
        self.holds(&url).then_some(url)
    }
}

/// What the user typed where a server's address goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Typed {
    /// Nothing, or `*`: look for servers.
    Look,
    /// A computer, with nothing said of where on it: that computer is
    /// searched. The port is the one a server there is preferred by.
    Computer { host: Named, port: Option<u16> },
    /// The address of a server's description.
    Description {
        host: Named,
        /// The address as typed, tidied. Its host is put in as a number
        /// before it is asked for.
        url: Url,
    },
}

/// A computer as it was typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Named {
    Number(IpAddr),
    /// A name, to be looked up once and used as a number from then on.
    Name(String),
}

/// Reads what the user typed. The error is in words for the user.
pub(crate) fn read(typed: &str) -> Result<Typed, &'static str> {
    const NOT_ONE: &str = "That is not the address of a media server. Type one such as \
                           192.168.1.20, or the address of its description, such as \
                           http://192.168.1.20:8200/rootDesc.xml.";
    let typed = typed.trim();
    if typed.is_empty() || typed == "*" {
        return Ok(Typed::Look);
    }
    if typed.len() > MOST_ADDRESS {
        return Err(NOT_ONE);
    }
    let whole = match typed.split_once("://") {
        Some((scheme, _)) => {
            if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
                return Err("The address of a media server starts with http://.");
            }
            typed.to_owned()
        }
        None => format!("http://{typed}"),
    };
    let mut url = Url::parse(&whole).map_err(|_| NOT_ONE)?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err("A media server on your network takes no user name or password.");
    }
    url.set_fragment(None);
    let host = match url.host().ok_or(NOT_ONE)? {
        Host::Ipv4(ip) => Named::Number(IpAddr::V4(ip)),
        Host::Ipv6(ip) => Named::Number(plain(IpAddr::V6(ip))),
        Host::Domain(name) => Named::Name(name.trim_end_matches('.').to_ascii_lowercase()),
    };
    if let Named::Number(ip) = host
        && !is_close_by(ip)
    {
        return Err(NOT_ON_THE_NETWORK);
    }
    if matches!(url.path(), "" | "/") && url.query().is_none() {
        return Ok(Typed::Computer {
            host,
            port: url.port(),
        });
    }
    if url.scheme() == "https" && matches!(host, Named::Name(_)) {
        return Err(
            "Type the server's address as a number, such as https://192.168.1.20:8200/…: a \
             name is looked up once and the number used from then on, which https cannot be \
             checked against.",
        );
    }
    Ok(Typed::Description { host, url })
}

/// What is said of an address that is not on a network of the user's own.
pub(crate) const NOT_ON_THE_NETWORK: &str = "That address is not on your own network. UPnP/DLNA \
                                             is for a media server at home: one at a private \
                                             address, or on this computer.";

/// An address with a number put in where its name was.
pub(crate) fn at_number(url: &Url, ip: IpAddr) -> Option<Url> {
    let mut url = url.clone();
    url.set_ip_host(ip).ok()?;
    Some(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().expect("a number")
    }

    fn url(text: &str) -> Url {
        Url::parse(text).expect("an address")
    }

    #[test]
    fn only_the_users_own_network_is_close_by() {
        for near in [
            "127.0.0.1",
            "127.8.9.10",
            "10.1.2.3",
            "172.16.0.1",
            "172.31.255.254",
            "192.168.1.20",
            "169.254.7.7",
            "::1",
            "fd12::7",
            "fe80::1",
            "::ffff:192.168.1.20",
        ] {
            assert!(is_close_by(ip(near)), "{near}");
        }
        for far in [
            "8.8.8.8",
            "172.32.0.1",
            "192.169.1.1",
            "100.64.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "239.255.255.250",
            "2001:db8::1",
            "::ffff:8.8.8.8",
            "::",
        ] {
            assert!(!is_close_by(ip(far)), "{far}");
        }
    }

    #[test]
    fn a_server_has_no_home_out_on_the_internet() {
        assert!(Home::at(ip("192.168.1.20")).is_some());
        assert!(Home::at(ip("8.8.8.8")).is_none());
        assert!(Home::of(&url("http://192.168.1.20:8200/rootDesc.xml")).is_some());
        for elsewhere in [
            "http://8.8.8.8/rootDesc.xml",
            "http://nas.local:8200/rootDesc.xml",
            "http://localhost:8200/rootDesc.xml",
            "ftp://192.168.1.20/rootDesc.xml",
            "file:///etc/passwd",
            "http://robin:hunter2@192.168.1.20/rootDesc.xml",
        ] {
            assert!(Home::of(&url(elsewhere)).is_none(), "{elsewhere}");
        }
    }

    #[test]
    fn only_addresses_at_the_same_number_are_a_servers_own() {
        let home = Home::at(ip("192.168.1.20")).expect("a home");
        let base = url("http://192.168.1.20:8200/rootDesc.xml");
        for (given, wanted) in [
            ("/ctl/ContentDir", "http://192.168.1.20:8200/ctl/ContentDir"),
            ("ctl", "http://192.168.1.20:8200/ctl"),
            (
                "http://192.168.1.20:8200/MediaItems/22.mp3",
                "http://192.168.1.20:8200/MediaItems/22.mp3",
            ),
            // Another port of the same computer is still that computer.
            (
                "http://192.168.1.20:49152/a.mp3?x=1#there",
                "http://192.168.1.20:49152/a.mp3?x=1",
            ),
            ("https://192.168.1.20/a.mp3", "https://192.168.1.20/a.mp3"),
            (
                "http://[::ffff:192.168.1.20]:8200/a.mp3",
                "http://[::ffff:c0a8:114]:8200/a.mp3",
            ),
        ] {
            assert_eq!(
                home.address(&base, given).as_ref().map(Url::as_str),
                Some(wanted),
                "{given}"
            );
        }
        let long = format!("/{}", "a".repeat(MOST_ADDRESS));
        for given in [
            "",
            "   ",
            "http://192.168.1.21:8200/a.mp3",
            "http://8.8.8.8/a.mp3",
            "http://music.example/a.mp3",
            "//music.example/a.mp3",
            "http://192.168.1.20.example/a.mp3",
            "http://192.168.1.20@music.example/a.mp3",
            "http://robin@192.168.1.20/a.mp3",
            "http://nas.local:8200/a.mp3",
            "http://localhost:8200/a.mp3",
            "http://127.0.0.1:8200/a.mp3",
            "file:///etc/passwd",
            "ftp://192.168.1.20/a.mp3",
            "rtsp://192.168.1.20/a",
            "javascript:alert(1)",
            "data:audio/mpeg;base64,AAAA",
            long.as_str(),
        ] {
            assert_eq!(home.address(&base, given), None, "{given}");
        }
    }

    #[test]
    fn nothing_typed_means_look() {
        for typed in ["", "   ", "*", " * "] {
            assert_eq!(read(typed), Ok(Typed::Look), "{typed:?}");
        }
    }

    #[test]
    fn a_computer_is_told_from_a_description() {
        let number = |text: &str| Named::Number(ip(text));
        for (typed, host, port) in [
            ("192.168.1.20", number("192.168.1.20"), None),
            ("192.168.1.20:8200", number("192.168.1.20"), Some(8200)),
            (
                "http://192.168.1.20:8200/",
                number("192.168.1.20"),
                Some(8200),
            ),
            ("[fd12::7]", number("fd12::7"), None),
            ("Nas.Local.", Named::Name("nas.local".into()), None),
            ("nas:8200", Named::Name("nas".into()), Some(8200)),
        ] {
            assert_eq!(read(typed), Ok(Typed::Computer { host, port }), "{typed}");
        }
        for (typed, wanted) in [
            (
                "192.168.1.20:8200/rootDesc.xml",
                "http://192.168.1.20:8200/rootDesc.xml",
            ),
            (
                " HTTP://192.168.1.20:8200/rootDesc.xml#top ",
                "http://192.168.1.20:8200/rootDesc.xml",
            ),
            ("http://nas.local/d?x=1", "http://nas.local/d?x=1"),
            ("https://10.0.0.2/desc.xml", "https://10.0.0.2/desc.xml"),
        ] {
            match read(typed) {
                Ok(Typed::Description { url, .. }) => assert_eq!(url.as_str(), wanted),
                other => panic!("{typed}: {other:?}"),
            }
        }
    }

    #[test]
    fn what_is_no_servers_address_is_refused() {
        for typed in [
            "ftp://192.168.1.20",
            "file:///etc/passwd",
            "http://",
            "8.8.8.8",
            "http://8.8.8.8:8200/rootDesc.xml",
            "[2001:db8::1]",
            "robin:hunter2@192.168.1.20",
            "http://robin@192.168.1.20/rootDesc.xml",
            "https://nas.local/desc.xml",
            "a server",
        ] {
            assert!(read(typed).is_err(), "{typed:?}");
        }
        let error = read("robin:hunter2@192.168.1.20").expect_err("refused");
        assert!(!error.contains("hunter2") && !error.contains("robin"));
    }

    #[test]
    fn a_name_is_replaced_by_its_number() {
        let typed = url("http://nas.local:8200/rootDesc.xml?x=1");
        assert_eq!(
            at_number(&typed, ip("192.168.1.20"))
                .expect("an address")
                .as_str(),
            "http://192.168.1.20:8200/rootDesc.xml?x=1"
        );
        assert_eq!(
            at_number(&typed, ip("fd12::7"))
                .expect("an address")
                .as_str(),
            "http://[fd12::7]:8200/rootDesc.xml?x=1"
        );
    }
}
