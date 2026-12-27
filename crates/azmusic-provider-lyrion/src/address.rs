// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The server's address as the user types it.
//!
//! This is the Jellyfin and the Subsonic provider's rule and very nearly
//! their code: a change to the rule in one belongs in the others.
//!
//! The rule: an address with `https://` or `http://` in front is taken at
//! its word. One with neither is tried over `https`, and over plain `http`
//! only when the host is this computer, one in a private range of
//! addresses, or a `.local` name. For any other host the user has to type
//! `http://` themselves, because the sign-in, and the music, would cross
//! the internet where anyone on the way can read them, and leaving a scheme off is not
//! agreeing to that.
//!
//! A password has a rule of its own on top ([`may_carry_a_password`]). The
//! server takes nothing but the password itself, so whoever can read the
//! connection has it, and typing `http://` does not change that: over
//! plain `http` it goes only to a host the rule above lets one guess
//! `http` for, and to any other only over `https`.
//!
//! Nothing else is an address: no other scheme, and no user name or
//! password inside it, which would end up wherever the address does.

use azmusic_provider::OwnServer;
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
/// not repeat the address, which may hold a password.
pub(crate) fn read(typed: &str) -> Result<Addresses, &'static str> {
    const NOT_ONE: &str = "That is not the address of a server. Type one such as \
                           https://music.example.org or 192.168.1.20:9000.";
    let typed = typed.trim();
    if typed.is_empty() {
        return Err("Type the address of your Lyrion server.");
    }
    let guessed = match typed.split_once("://") {
        Some((scheme, _)) => {
            if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
                return Err("The address of a Lyrion server starts with https:// or http://.");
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
            "Leave the user name and password out of the address and type them in their own fields.",
        );
    }
    if first.host().is_none() {
        return Err(NOT_ONE);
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
/// end, and none of the server's own pages nor the address of its API,
/// which is what someone copying an address brings along.
pub(crate) fn tidy(url: &mut Url) {
    url.set_query(None);
    url.set_fragment(None);
    let mut path = url.path().trim_end_matches('/');
    for page in ["/index.html", "/home.html", "/material", "/jsonrpc.js"] {
        path = path
            .strip_suffix(page)
            .unwrap_or(path)
            .trim_end_matches('/');
    }
    let path = path.to_owned();
    url.set_path(&path);
}

/// Where a redirect met while looking for the server may be followed to.
///
/// The password goes to whatever is found, so it has to be the host the
/// user typed: a redirect may have been written by anyone on the way, and
/// `https` at another host only says that it is that other host. What may
/// change is the path, and `http` to `https`. The port changes only with
/// the latter, since one port hardly ever speaks both. The error is in
/// words for the user and says where it led by the host alone.
pub(crate) fn follow(from: &Url, to: Url) -> Result<Url, String> {
    const NOT_SAFE: &str = "The server sends azmusic on to an address that is not safe to follow.";
    let Some(host) = to
        .host_str()
        .filter(|_| matches!(to.scheme(), "https" | "http"))
    else {
        return Err(NOT_SAFE.into());
    };
    if to.host() != from.host() {
        return Err(format!(
            "The server sends azmusic on to another host, {}. If that is where your server is, \
             type that address yourself.",
            shown(host)
        ));
    }
    let encrypted = |url: &Url| url.scheme() == "https";
    if (encrypted(from) && !encrypted(&to)) || !to.username().is_empty() || to.password().is_some()
    {
        return Err(NOT_SAFE.into());
    }
    if encrypted(from) == encrypted(&to)
        && let (was, Some(port)) = (from.port_or_known_default(), to.port_or_known_default())
        && was != Some(port)
    {
        return Err(format!(
            "The server sends azmusic on to port {port} of the same host. If that is where your \
             server is, type the address with that port."
        ));
    }
    Ok(to)
}

/// A host as it is put into words. A long one loses its beginning: whose
/// it is stands at the end, and the beginning may be made to look like
/// anything.
fn shown(host: &str) -> String {
    const MOST: usize = 60;
    let plain: Vec<char> = host.chars().filter(char::is_ascii_graphic).collect();
    match plain.len().checked_sub(MOST) {
        None | Some(0) => plain.into_iter().collect(),
        Some(over) => format!("\u{2026}{}", plain[over..].iter().collect::<String>()),
    }
}

/// Whether a password may be sent there: over `https`, or to this computer
/// or one on a network of the user's own.
pub(crate) fn may_carry_a_password(url: &Url) -> bool {
    url.scheme() == "https" || (url.scheme() == "http" && is_close_by(url))
}

/// How the server at an address is asked. The requests and the audio both
/// go by this, so that they take the same road.
///
/// It draws a wider circle than [`is_close_by`], which says where a
/// password may go unencrypted and is strict for that reason. Here being
/// strict would hand the sign-in to the proxy.
pub(crate) fn own_server(url: &Url) -> OwnServer {
    OwnServer::at(url.host_str().unwrap_or_default())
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
            first(" http://music.example:9000/ "),
            "http://music.example:9000/"
        );
        assert_eq!(
            first("HTTPS://music.example/lms/"),
            "https://music.example/lms"
        );
        // Even one that could be tried without encryption is not.
        assert_eq!(plain("https://192.168.1.20"), None);
        assert_eq!(plain("http://192.168.1.20"), None);
    }

    #[test]
    fn without_a_scheme_https_comes_first() {
        for (typed, wanted) in [
            ("music.example", "https://music.example/"),
            ("music.example:9000", "https://music.example:9000/"),
            ("music.example/lms/", "https://music.example/lms"),
            ("192.168.1.20:9000", "https://192.168.1.20:9000/"),
            ("[::1]:9000", "https://[::1]:9000/"),
        ] {
            assert_eq!(first(typed), wanted);
            assert!(read(typed).expect("an address").guessed);
        }
    }

    #[test]
    fn http_is_only_guessed_for_a_host_close_by() {
        for (typed, wanted) in [
            ("localhost:9000", "http://localhost:9000/"),
            ("127.0.0.1", "http://127.0.0.1/"),
            ("[::1]:9000", "http://[::1]:9000/"),
            ("10.1.2.3:9000", "http://10.1.2.3:9000/"),
            ("172.31.0.9:9000", "http://172.31.0.9:9000/"),
            ("192.168.1.20:9000/lms/", "http://192.168.1.20:9000/lms"),
            ("[fd12::7]:9000", "http://[fd12::7]:9000/"),
            ("Nas.local:9000", "http://nas.local:9000/"),
            // The port both schemes would have to share is kept.
            ("nas.local:443", "http://nas.local:443/"),
        ] {
            assert_eq!(plain(typed).as_deref(), Some(wanted), "{typed}");
        }
        for typed in [
            "music.example:9000",
            "8.8.8.8:9000",
            "172.32.0.9:9000",
            "[2001:db8::1]:9000",
            // Names made to look close by.
            "nas.local.example:9000",
            "localhost.example",
            "notlocal",
            "192.168.1.20.example",
            "nas:9000",
        ] {
            assert_eq!(plain(typed), None, "{typed}");
        }
    }

    #[test]
    fn a_password_goes_only_where_nobody_else_reads_it() {
        for (address, may) in [
            ("https://music.example", true),
            ("https://192.168.1.20:9000", true),
            ("http://192.168.1.20:9000", true),
            ("http://127.0.0.1:9000", true),
            ("http://nas.local:9000", true),
            ("http://[::1]:9000", true),
            ("http://music.example", false),
            ("http://nas:9000", false),
            ("http://8.8.8.8:9000", false),
            ("http://nas.local.example:9000", false),
            ("ftp://127.0.0.1", false),
        ] {
            let url = Url::parse(address).expect("an address");
            assert_eq!(may_carry_a_password(&url), may, "{address}");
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
            "robin:hunter2@192.168.1.20:9000",
            "https://robin@music.example",
        ] {
            let error = read(typed).expect_err("refused");
            assert!(!error.contains("hunter2") && !error.contains("robin"));
        }
    }

    #[test]
    fn a_page_of_the_servers_and_its_api_are_left_off() {
        for typed in [
            "https://music.example/lms/material/#/home",
            "https://music.example/lms/material/index.html",
            "https://music.example/lms/jsonrpc.js",
            "https://music.example/lms?a=b",
        ] {
            assert_eq!(first(typed), "https://music.example/lms", "{typed}");
        }
        // A name that only ends the same way is a path like any other.
        assert_eq!(
            first("https://music.example/mymaterial"),
            "https://music.example/mymaterial"
        );
    }

    fn follow(from: &str, to: &str) -> Result<String, String> {
        let url = |text: &str| Url::parse(text).expect("an address");
        super::follow(&url(from), url(to)).map(|url| url.to_string())
    }

    #[test]
    fn a_redirect_is_followed_on_the_same_host_alone() {
        for (from, to) in [
            ("http://music.example/a", "http://music.example/b/a"),
            ("https://music.example/a", "https://music.example:443/b/a"),
            // To https the port changes as a rule.
            ("http://music.example/a", "https://music.example/a"),
            ("http://music.example:9000/a", "https://music.example/a"),
            (
                "http://music.example:9000/a",
                "https://MUSIC.example:8920/a",
            ),
        ] {
            assert!(follow(from, to).is_ok(), "{from} to {to}");
        }
        for (from, to) in [
            ("https://music.example/a", "http://music.example/a"),
            ("http://music.example/a", "http://robin@music.example/a"),
            ("http://music.example/a", "https://:x@music.example/a"),
            ("http://music.example/a", "ftp://music.example/a"),
            ("http://music.example/a", "javascript:alert(1)"),
        ] {
            let error = follow(from, to).expect_err("refused");
            assert!(error.contains("not safe"), "{from} to {to}: {error}");
        }
        for (from, to) in [
            ("http://music.example:9000/a", "http://music.example:9999/a"),
            ("https://music.example/a", "https://music.example:9999/a"),
        ] {
            let error = follow(from, to).expect_err("refused");
            assert!(error.contains("port 9999"), "{from} to {to}: {error}");
        }
    }

    #[test]
    fn a_redirect_to_another_host_is_refused_by_its_name_alone() {
        for from in ["http://music.example:9000/a", "https://music.example/a"] {
            for scheme in ["http", "https"] {
                let to = format!("{scheme}://robin:hunter2@elsewhere.example/path?key=1#part");
                let error = follow(from, &to).expect_err("refused");
                assert!(
                    error.contains("another host, elsewhere.example."),
                    "{error}"
                );
                for left_out in ["robin", "hunter2", "path", "key", "part"] {
                    assert!(!error.contains(left_out), "{error}");
                }
            }
        }
        // A name inside another is another, and a long one keeps its end.
        let to = format!("https://music.example.{}evil.example/", "a.".repeat(100));
        let error = follow("http://music.example/", &to).expect_err("refused");
        assert!(error.contains("a.evil.example."), "{error}");
        assert!(
            !error.contains("music.example.a") && error.len() < 250,
            "{error}"
        );
        // Letters that look like others are shown for what they are.
        let error = follow("http://music.example/", "https://mus\u{0456}c.example/");
        assert!(error.expect_err("refused").contains("xn--"));
    }
}
