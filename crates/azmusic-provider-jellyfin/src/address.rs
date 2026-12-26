// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The server's address as the user types it.
//!
//! The rule: an address with `https://` or `http://` in front is taken at
//! its word. One with neither is tried over `https`, and over plain `http`
//! only when the host is this computer, one in a private range of
//! addresses, or a `.local` name. For any other host the user has to type
//! `http://` themselves, because the password would cross the internet
//! where anyone on the way can read it, and leaving a scheme off is not
//! agreeing to that.
//!
//! Nothing else is an address: no other scheme, and no user name or
//! password inside it, which would end up wherever the address does.

use url::{Host, Url};

/// What to try, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Addresses {
    /// The address, or the `https` reading of one without a scheme.
    pub(crate) first: Url,
    /// The `http` reading, where the rule allows one.
    pub(crate) plain: Option<Url>,
    /// Whether the user left the scheme off.
    pub(crate) guessed: bool,
}

/// Reads what the user typed. The error is in words for the user and does
/// not repeat the address, which may hold a password. `server` is what
/// people call the server that is looked for.
pub(crate) fn read(typed: &str, server: &str) -> Result<Addresses, String> {
    const NOT_ONE: &str = "That is not the address of a server. Type one such as \
                           https://music.example.org or 192.168.1.20:8096.";
    let typed = typed.trim();
    if typed.is_empty() {
        return Err(format!("Type the address of your {server} server."));
    }
    let guessed = match typed.split_once("://") {
        Some((scheme, _)) => {
            if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
                return Err(format!(
                    "The address of a {server} server starts with https:// or http://."
                ));
            }
            false
        }
        None => true,
    };
    let whole = if guessed {
        format!("https://{typed}")
    } else {
        typed.to_owned()
    };
    let mut first = Url::parse(&whole).map_err(|_| NOT_ONE)?;
    if !first.username().is_empty() || first.password().is_some() {
        return Err(
            "Leave the user name and password out of the address and type them in their own fields."
                .into(),
        );
    }
    if first.host().is_none() {
        return Err(NOT_ONE.into());
    }
    tidy(&mut first);
    let plain = (guessed && is_close_by(&first))
        .then(|| {
            // Read afresh, so that a port nobody typed is http's own.
            let mut plain = Url::parse(&format!("http://{typed}")).ok()?;
            tidy(&mut plain);
            Some(plain)
        })
        .flatten();
    Ok(Addresses {
        first,
        plain,
        guessed,
    })
}

/// Leaves the part every request is built on: no query, no slash at the
/// end, and not the web client's own page, which is what someone copying
/// the address out of a browser brings along.
pub(crate) fn tidy(url: &mut Url) {
    url.set_query(None);
    url.set_fragment(None);
    let mut path = url.path().trim_end_matches('/');
    path = path.strip_suffix("/index.html").unwrap_or(path);
    path = path.strip_suffix("/web").unwrap_or(path);
    let path = path.trim_end_matches('/').to_owned();
    url.set_path(&path);
}

/// Whether the host is this computer or one on a network of the user's
/// own, by its name or number alone. A name with no dot in it could be
/// anything the network's name server likes, so it does not count.
fn is_close_by(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback() || ip.is_private(),
        Some(Host::Ipv6(ip)) => ip.is_loopback() || ip.is_unique_local(),
        Some(Host::Domain(name)) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            name == "localhost" || name.ends_with(".localhost") || name.ends_with(".local")
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(typed: &str) -> Result<Addresses, String> {
        super::read(typed, "Jellyfin")
    }

    fn first(typed: &str) -> String {
        read(typed).expect("an address").first.to_string()
    }

    fn plain(typed: &str) -> Option<String> {
        read(typed)
            .expect("an address")
            .plain
            .map(|url| url.to_string())
    }

    #[test]
    fn an_address_with_a_scheme_is_taken_at_its_word() {
        assert_eq!(first("https://music.example"), "https://music.example/");
        assert_eq!(
            first(" http://music.example:8096/ "),
            "http://music.example:8096/"
        );
        assert_eq!(
            first("HTTPS://music.example/jellyfin/"),
            "https://music.example/jellyfin"
        );
        // Even one that could be tried without encryption is not.
        assert_eq!(plain("https://192.168.1.20"), None);
        assert_eq!(plain("http://192.168.1.20"), None);
    }

    #[test]
    fn without_a_scheme_https_comes_first() {
        for (typed, wanted) in [
            ("music.example", "https://music.example/"),
            ("music.example:8096", "https://music.example:8096/"),
            ("music.example/jellyfin/", "https://music.example/jellyfin"),
            ("192.168.1.20:8096", "https://192.168.1.20:8096/"),
            ("[::1]:8096", "https://[::1]:8096/"),
        ] {
            assert_eq!(first(typed), wanted);
            assert!(read(typed).expect("an address").guessed);
        }
    }

    #[test]
    fn http_is_only_guessed_for_a_host_close_by() {
        for (typed, wanted) in [
            ("localhost:8096", "http://localhost:8096/"),
            ("127.0.0.1", "http://127.0.0.1/"),
            ("[::1]:8096", "http://[::1]:8096/"),
            ("10.1.2.3:8096", "http://10.1.2.3:8096/"),
            ("172.31.0.9:8096", "http://172.31.0.9:8096/"),
            ("192.168.1.20:8096/jf/", "http://192.168.1.20:8096/jf"),
            ("[fd12::7]:8096", "http://[fd12::7]:8096/"),
            ("Nas.local:8096", "http://nas.local:8096/"),
            // The port both schemes would have to share is kept.
            ("nas.local:443", "http://nas.local:443/"),
        ] {
            assert_eq!(plain(typed).as_deref(), Some(wanted), "{typed}");
        }
        for typed in [
            "music.example:8096",
            "8.8.8.8:8096",
            "172.32.0.9:8096",
            "[2001:db8::1]:8096",
            // Names made to look close by.
            "nas.local.example:8096",
            "localhost.example",
            "notlocal",
            "192.168.1.20.example",
            "nas:8096",
        ] {
            assert_eq!(plain(typed), None, "{typed}");
        }
    }

    #[test]
    fn what_is_not_a_servers_address_is_refused() {
        for typed in [
            "",
            "   ",
            "ftp://music.example",
            "file:///etc/passwd",
            "javascript://music.example",
            "https://",
            "http:music.example",
            "music example",
        ] {
            assert!(read(typed).is_err(), "{typed:?}");
        }
    }

    #[test]
    fn a_password_in_the_address_is_refused_and_not_repeated() {
        for typed in [
            "https://robin:hunter2@music.example",
            "robin:hunter2@192.168.1.20:8096",
            "https://robin@music.example",
        ] {
            let error = read(typed).expect_err("refused");
            assert!(!error.contains("hunter2") && !error.contains("robin"));
        }
    }

    #[test]
    fn the_web_clients_page_is_left_off() {
        for typed in [
            "https://music.example/jellyfin/web/index.html#!/home.html",
            "https://music.example/jellyfin/web/#/home?tab=1",
            "https://music.example/jellyfin/web",
            "https://music.example/jellyfin?a=b",
        ] {
            assert_eq!(first(typed), "https://music.example/jellyfin", "{typed}");
        }
        // A name that only ends the same way is a path like any other.
        assert_eq!(
            first("https://music.example/myweb"),
            "https://music.example/myweb"
        );
    }
}
