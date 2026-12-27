// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! A service's web addresses, worked out from patterns an add-on gives.
//!
//! An add-on cannot be asked a question that has to be answered at once,
//! so it says ahead of time what its addresses look like and azmusic
//! works them out itself. Both the patterns and the addresses come from
//! outside: neither is believed further than it is checked here.

use azmusic_model::{AlbumId, ArtistId, PlaylistId, ProviderId, TrackId};
use azmusic_provider::{Capability, LinkTarget, Needed, ServerSignIn, SignInMethod};

use crate::answers::{Words, plain};
use crate::wire::{Description, LinkKind, LinkPattern};

/// Where a track's id goes in the pattern of its address.
const PLACE: &str = "{id}";

/// The longest id taken from an address or put into one, in bytes.
const LONGEST_ID: usize = 128;

/// The longest pattern, host or path, in bytes.
const LONGEST_PATTERN: usize = 512;

/// The most kinds of address one source may list.
const MOST_LINKS: usize = 64;

/// Whether `pattern` can be the pattern of a track's address: `https`,
/// with a place for the id after the host, and nothing in it an address
/// cannot have.
pub(crate) fn is_track_pattern(pattern: &str) -> bool {
    // The id goes into the path or what follows it, never into the host.
    let host_is_fixed = pattern
        .strip_prefix("https://")
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(host, rest)| {
            !host.is_empty() && !host.contains(['{', '}', '@']) && rest.contains(PLACE)
        });
    pattern.len() <= LONGEST_PATTERN
        && host_is_fixed
        && pattern.bytes().all(|byte| byte.is_ascii_graphic())
}

/// Whether `link` can be the pattern of a page's address: a plain host
/// in lowercase, and a path that starts at the root and has no query in
/// it.
pub(crate) fn is_link_pattern(link: &LinkPattern) -> bool {
    let host = !link.host.is_empty()
        && link.host.len() <= 253
        && !link.host.starts_with(['.', '-'])
        && link
            .host
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-');
    let path = link.path.starts_with('/')
        && link.path.len() <= LONGEST_PATTERN
        && link
            .path
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && byte != b'?' && byte != b'#');
    host && path
}

/// Whether `address` is a page on the web that the window may open for
/// the user: `https`, with a host, and nothing in it that is no part of
/// an address. An add-on names the page a sign-in begins on.
pub(crate) fn is_web_page(address: &str) -> bool {
    address.len() <= 4096
        && address
            .strip_prefix("https://")
            .is_some_and(|rest| !rest.is_empty() && !rest.starts_with(['/', '?', '#']))
        && !address.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// Whether `address` is one a picture is loaded from: a page's rule.
/// The window's `Image` would as readily load a file, or anything else
/// Qt has a name for.
pub(crate) fn is_picture(address: &str) -> bool {
    is_web_page(address)
}

/// Whether the audio engine may be sent to `address`: `https`, or plain
/// `http` to exactly this computer (`127.0.0.1`, `localhost` or `[::1]`,
/// with a port or without), and nothing in it that is no part of an
/// address. mpv would as readily open a file or run another of its
/// protocols (`edl://`, `lavfi://`, `av://`).
///
/// The same rule as the engine's own for the parts of a stream in
/// pieces (`is_allowed` in `azmusic-audio`), written again here: the
/// two crates do not depend on each other. Change them together.
pub(crate) fn is_stream_address(address: &str) -> bool {
    if address
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return false;
    }
    let authority = |rest: &str| -> String {
        rest.split(['/', '?', '#'])
            .next()
            .unwrap_or_default()
            .to_owned()
    };
    if let Some(rest) = address.strip_prefix("https://") {
        return !authority(rest).is_empty();
    }
    let Some(rest) = address.strip_prefix("http://") else {
        return false;
    };
    let authority = authority(rest);
    ["127.0.0.1", "localhost", "[::1]"].iter().any(|host| {
        authority.strip_prefix(host).is_some_and(|port| {
            port.is_empty()
                || port.strip_prefix(':').is_some_and(|digits| {
                    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
                })
        })
    })
}

/// Whether `id` is one an address may carry: not empty, not long, and
/// with nothing in it that would end the path or begin another part of
/// it.
fn is_address_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= LONGEST_ID
        && !id.contains(['/', '?', '#'])
        && !id.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// The address of a track's page, from the pattern and the track's own
/// id. `None` for an id that cannot be written into an address as it is.
pub(crate) fn track_url(pattern: &str, raw: &str) -> Option<String> {
    let plain = is_address_id(raw) && raw.bytes().all(|byte| byte.is_ascii_graphic());
    (plain && is_track_pattern(pattern)).then(|| pattern.replace(PLACE, raw))
}

/// What `url` points at, going by the first of `links` it fits. The
/// address is one another program handed over.
///
/// Only an `https` address is taken, and only for exactly a host that is
/// listed. What follows the listed path, up to a query or a fragment, is
/// the id; one slash at its end is let pass.
pub(crate) fn target(
    links: &[LinkPattern],
    provider: &ProviderId,
    url: &str,
) -> Option<LinkTarget> {
    let rest = url.trim().strip_prefix("https://")?;
    let (host, path) = rest.split_at(rest.find('/')?);
    let host = host.to_ascii_lowercase();
    let path = path.split(['?', '#']).next().unwrap_or(path);
    links.iter().find_map(|link| {
        if link.host != host || !is_link_pattern(link) {
            return None;
        }
        let id = path.strip_prefix(link.path.as_str())?;
        let id = id.strip_suffix('/').unwrap_or(id);
        if !is_address_id(id) {
            return None;
        }
        let provider = provider.clone();
        match link.kind {
            LinkKind::Track => TrackId::new(provider, id).ok().map(LinkTarget::Track),
            LinkKind::Album => AlbumId::new(provider, id).ok().map(LinkTarget::Album),
            LinkKind::Artist => ArtistId::new(provider, id).ok().map(LinkTarget::Artist),
            LinkKind::Playlist => PlaylistId::new(provider, id).ok().map(LinkTarget::Playlist),
        }
    })
}

/// A notice as it is shown to the user and kept as what they agreed
/// to: plain words in paragraphs, of a length, or none when nothing is
/// left of it.
pub(crate) fn notice(words: String) -> Option<String> {
    let mut words = words.trim().to_owned();
    plain(&mut words, Words::Notice);
    Some(words).filter(|words| !words.is_empty())
}

/// What a source has the search field say, as far as it is one line of
/// plain words, or `None` when nothing is left of it.
fn hint(words: String) -> Option<String> {
    let mut words = words.trim().to_owned();
    plain(&mut words, Words::Name);
    Some(words.trim().to_owned()).filter(|words| !words.is_empty())
}

/// A description with everything taken out that an add-on is not
/// offered or that is not what it should be:
///
/// - a player of its own ([`Capability::OwnPlayer`]), which cannot cross
///   the link;
/// - signing in out of a browser ([`SignInMethod::Browser`]), since the
///   link has no way to ask which browsers there are;
/// - a pattern that is none, and more kinds of address than
///   [`MOST_LINKS`];
/// - anything in the notice about saving that is not plain words in
///   paragraphs, and what of it is past the length a notice may have
///   ([`notice`]);
/// - a password said to be kept where none is asked for, a part of the
///   library that is listed twice, and anything in what the categories
///   are called that is not a few plain words ([`heading`]).
/// - anything in what the search field says that is not one line of
///   plain words.
pub(crate) fn tidied(said: Description) -> Description {
    let mut sign_in_methods = Vec::new();
    for method in said.sign_in_methods {
        if method != SignInMethod::Browser && !sign_in_methods.contains(&method) {
            sign_in_methods.push(method);
        }
    }
    Description {
        capabilities: said
            .capabilities
            .iter()
            .filter(|capability| *capability != Capability::OwnPlayer)
            .collect(),
        sign_in_methods,
        save_notice: said.save_notice.and_then(notice),
        track_url: said.track_url.filter(|pattern| is_track_pattern(pattern)),
        links: said
            .links
            .into_iter()
            .filter(is_link_pattern)
            .take(MOST_LINKS)
            .collect(),
        server_sign_in: ServerSignIn {
            password_kept: said.server_sign_in.password_kept
                && said.server_sign_in.password != Needed::Unused,
            ..said.server_sign_in
        },
        library_sections: said.library_sections.map(|sections| {
            let mut once = Vec::new();
            for section in sections {
                if !once.contains(&section) {
                    once.push(section);
                }
            }
            once
        }),
        categories_name: said.categories_name.and_then(heading),
        search_hint: said.search_hint.and_then(hint),
    }
}

/// What an add-on calls its categories, as it is shown above them and
/// under each: a few plain words on one line, or none when nothing is
/// left of them.
fn heading(words: String) -> Option<String> {
    let mut words = words;
    plain(&mut words, Words::Heading);
    let words = words.trim().to_owned();
    Some(words).filter(|words| !words.is_empty())
}

#[cfg(test)]
mod tests {
    use azmusic_provider::{Capabilities, LibrarySection};

    use super::*;

    fn tidal() -> ProviderId {
        ProviderId::new("tidal").expect("an id")
    }

    fn links() -> Vec<LinkPattern> {
        [
            ("tidal.com", "/browse/track/", LinkKind::Track),
            ("tidal.com", "/browse/album/", LinkKind::Album),
            ("tidal.com", "/browse/artist/", LinkKind::Artist),
            ("listen.tidal.com", "/playlist/", LinkKind::Playlist),
        ]
        .into_iter()
        .map(|(host, path, kind)| LinkPattern {
            host: host.into(),
            path: path.into(),
            kind,
        })
        .collect()
    }

    #[test]
    fn an_address_of_the_service_points_at_what_its_pattern_says() {
        let of = |url: &str| target(&links(), &tidal(), url);
        assert_eq!(
            of("https://tidal.com/browse/track/12345"),
            Some(LinkTarget::Track("tidal:12345".parse().unwrap()))
        );
        assert_eq!(
            of("https://tidal.com/browse/album/77"),
            Some(LinkTarget::Album("tidal:77".parse().unwrap()))
        );
        assert_eq!(
            of("https://TIDAL.com/browse/artist/9"),
            Some(LinkTarget::Artist("tidal:9".parse().unwrap()))
        );
        assert_eq!(
            of("https://listen.tidal.com/playlist/0a1b-2c3d"),
            Some(LinkTarget::Playlist("tidal:0a1b-2c3d".parse().unwrap()))
        );
        // What a share link carries after the id is left behind.
        assert_eq!(
            of("  https://tidal.com/browse/track/12345?u&si=tracker#t=3 "),
            Some(LinkTarget::Track("tidal:12345".parse().unwrap()))
        );
        assert_eq!(
            of("https://tidal.com/browse/track/12345/"),
            Some(LinkTarget::Track("tidal:12345".parse().unwrap()))
        );
    }

    #[test]
    fn an_address_that_is_not_the_services_points_at_nothing() {
        let long = format!("https://tidal.com/browse/track/{}", "1".repeat(129));
        for url in [
            "",
            "tidal.com/browse/track/1",
            "http://tidal.com/browse/track/1",
            "https://tidal.com",
            "https://tidal.com/",
            "https://tidal.com/browse/track/",
            "https://tidal.com/browse/track//",
            "https://tidal.com/browse/track/1/2",
            "https://tidal.com/browse/track/?id=1",
            "https://tidal.com/browse/track/1 2",
            "https://tidal.com/browse/track/1\n2",
            "https://tidal.com/browse/video/1",
            "https://tidal.com/playlist/1",
            "https://nottidal.com/browse/track/1",
            "https://tidal.com.evil.example/browse/track/1",
            "https://tidal.com@evil.example/browse/track/1",
            "https://evil.example/https://tidal.com/browse/track/1",
            "https://tidal.com:8443/browse/track/1",
            "https://user@tidal.com/browse/track/1",
            "file:///browse/track/1",
            long.as_str(),
        ] {
            assert_eq!(target(&links(), &tidal(), url), None, "{url:?}");
        }
        assert_eq!(
            target(&[], &tidal(), "https://tidal.com/browse/track/1"),
            None
        );
    }

    #[test]
    fn a_tracks_address_is_the_pattern_with_its_id() {
        let pattern = "https://tidal.com/browse/track/{id}";
        assert_eq!(
            track_url(pattern, "12345").as_deref(),
            Some("https://tidal.com/browse/track/12345")
        );
        assert_eq!(
            track_url("https://a.example/t?id={id}&again={id}", "x-1").as_deref(),
            Some("https://a.example/t?id=x-1&again=x-1")
        );
        for id in ["", "a/b", "a?b", "a#b", "a b", "a\nb", "ü"] {
            assert_eq!(track_url(pattern, id), None, "{id:?}");
        }
        assert_eq!(track_url(pattern, &"1".repeat(129)), None);
        for pattern in [
            "https://tidal.com/browse/track/",
            "http://tidal.com/browse/track/{id}",
            "file:///music/{id}",
            "https://{id}/steal",
            "https://a.{id}/steal/{id}",
            "https://tidal.com@{id}/{id}",
            "https://tidal.com{id}",
            "https:///{id}",
            "https://tidal.com/a b/{id}",
            "{id}",
        ] {
            assert!(!is_track_pattern(pattern), "{pattern}");
            assert_eq!(track_url(pattern, "1"), None, "{pattern}");
        }
    }

    #[test]
    fn only_a_page_on_the_web_is_one_to_open() {
        assert!(is_web_page("https://login.tidal.com/authorize?a=b&c=d"));
        for address in [
            "",
            "https://",
            "https:///etc/passwd",
            "http://login.tidal.com/",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "https://a.example/a b",
            "https://a.example/\nhttps://b.example",
            " https://a.example/",
        ] {
            assert!(!is_web_page(address), "{address:?}");
        }
        assert!(!is_web_page(&format!(
            "https://a.example/{}",
            "a".repeat(4096)
        )));
    }

    #[test]
    fn a_pattern_has_a_plain_host_and_a_path_from_the_root() {
        let pattern = |host: &str, path: &str| LinkPattern {
            host: host.into(),
            path: path.into(),
            kind: LinkKind::Track,
        };
        assert!(is_link_pattern(&pattern("tidal.com", "/browse/track/")));
        assert!(is_link_pattern(&pattern("a-b.example", "/")));
        for (host, path) in [
            ("", "/t/"),
            ("Tidal.com", "/t/"),
            ("tidal.com:443", "/t/"),
            ("user@tidal.com", "/t/"),
            ("tidal.com/x", "/t/"),
            (".tidal.com", "/t/"),
            ("tidal.com", ""),
            ("tidal.com", "t/"),
            ("tidal.com", "/t?id="),
            ("tidal.com", "/t#"),
            ("tidal.com", "/a b/"),
        ] {
            assert!(!is_link_pattern(&pattern(host, path)), "{host} {path}");
        }
    }

    #[test]
    fn what_an_add_on_is_not_offered_is_taken_out_of_what_it_says() {
        let said = Description {
            capabilities: Capabilities::none()
                .with(Capability::Search)
                .with(Capability::OwnPlayer),
            sign_in_methods: vec![
                SignInMethod::Browser,
                SignInMethod::Link,
                SignInMethod::Link,
                SignInMethod::PastedLink,
            ],
            save_notice: Some("  \n".into()),
            track_url: Some("javascript:{id}".into()),
            links: vec![
                LinkPattern {
                    host: "tidal.com".into(),
                    path: "/browse/track/".into(),
                    kind: LinkKind::Track,
                },
                LinkPattern {
                    host: "tidal.com".into(),
                    path: "browse".into(),
                    kind: LinkKind::Track,
                },
            ],
            server_sign_in: ServerSignIn {
                user: Needed::Optional,
                password: Needed::Unused,
                password_kept: true,
            },
            library_sections: Some(vec![
                LibrarySection::Liked,
                LibrarySection::Tracks,
                LibrarySection::Liked,
            ]),
            categories_name: Some(format!("Folders\u{1b}[31m\n{}", "x".repeat(200))),
            search_hint: Some(" Paste an\naddress\u{202e} ".into()),
        };
        let tidy = tidied(said);
        assert_eq!(
            tidy.capabilities,
            Capabilities::none().with(Capability::Search)
        );
        assert_eq!(
            tidy.sign_in_methods,
            [SignInMethod::Link, SignInMethod::PastedLink]
        );
        assert_eq!(tidy.save_notice, None);
        assert_eq!(tidy.track_url, None);
        assert_eq!(tidy.links.len(), 1);
        // Picking from a list crosses the link, as a call of its own.
        let picks = tidied(Description {
            sign_in_methods: vec![SignInMethod::Pick, SignInMethod::Server],
            ..Description::default()
        });
        assert_eq!(
            picks.sign_in_methods,
            [SignInMethod::Pick, SignInMethod::Server]
        );
        assert_eq!(
            tidy.server_sign_in,
            ServerSignIn {
                user: Needed::Optional,
                password: Needed::Unused,
                password_kept: false,
            }
        );
        assert_eq!(
            tidy.library_sections,
            Some(vec![LibrarySection::Liked, LibrarySection::Tracks])
        );
        let name = tidy.categories_name.expect("something is left of it");
        assert!(name.starts_with("Folders [31m x"), "{name:?}");
        assert!(!name.contains(char::is_control), "{name:?}");
        assert_eq!(name.chars().count(), 41, "forty and the mark of a cut");
        // Nothing but spaces is no name, and an empty list is a library
        // with nothing to show: it is kept as said.
        let bare = tidied(Description {
            library_sections: Some(Vec::new()),
            categories_name: Some(" \n ".into()),
            ..Description::default()
        });
        assert_eq!(bare.library_sections, Some(Vec::new()));
        assert_eq!(bare.categories_name, None);
        assert_eq!(tidy.search_hint.as_deref(), Some("Paste an address"));
        let blank = Description {
            search_hint: Some(" \n".into()),
            ..Description::default()
        };
        assert_eq!(tidied(blank).search_hint, None);
    }
}
