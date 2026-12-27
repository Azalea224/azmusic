// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Where Jellyfin and Emby differ.
//!
//! Jellyfin began as a copy of Emby's server, and most of what is asked
//! of one is asked of the other in the same words. What is not is here,
//! or is asked of [`Flavour`] where it comes up.
//!
//! The Emby side was written on 2026-12-26 from what Emby publishes for
//! developers: the pages at <https://dev.emby.media/doc/restapi/> and the
//! API description in its SDK (version 4.10.2). **It has not met a real
//! server.**

use azmusic_provider::{Capabilities, Capability};
use url::Url;

use crate::api::{self, Headers};
use crate::items;

/// Which of the two servers a provider talks to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Flavour {
    Jellyfin,
    Emby,
}

impl Flavour {
    /// The provider's id, which is also the name its sign-in is kept
    /// under.
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Jellyfin => crate::PROVIDER_ID,
            Self::Emby => crate::EMBY_PROVIDER_ID,
        }
    }

    /// What people call it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Jellyfin => "Jellyfin",
            Self::Emby => "Emby",
        }
    }

    /// The oldest server that answers what is asked here. Jellyfin 10.9
    /// brought lyrics, renaming a playlist, and most of the paths used.
    /// For Emby it is the oldest whose API description was read; all that
    /// is asked is in there but who may see a playlist.
    pub(crate) fn oldest(self) -> (u32, u32) {
        match self {
            Self::Jellyfin => (10, 9),
            Self::Emby => (4, 1),
        }
    }

    /// Whether a server that calls itself this could be one of these. An
    /// Emby server does not say what it is.
    pub(crate) fn could_be(self, product: Option<&str>) -> bool {
        match self {
            Self::Jellyfin => product.is_none_or(|name| name.contains("Jellyfin")),
            Self::Emby => product.is_none_or(|name| name.contains("Emby")),
        }
    }

    /// Emby keeps two things for those who pay for its Premiere: downloads
    /// and showing lyrics. It documents no request for lyrics either, so
    /// neither is offered. Playing is not among them.
    pub(crate) fn capabilities(self) -> Capabilities {
        let both = Capabilities::none()
            .with(Capability::Auth)
            .with(Capability::Home)
            .with(Capability::Search)
            .with(Capability::Catalog)
            .with(Capability::TrackInfo)
            .with(Capability::Library)
            .with(Capability::History)
            .with(Capability::Rating)
            .with(Capability::PlaylistEditing)
            .with(Capability::Radio)
            .with(Capability::PlayReporting);
        match self {
            Self::Jellyfin => both.with(Capability::Lyrics).with(Capability::Saving),
            Self::Emby => both,
        }
    }

    /// The headers that say who is asking and, once there is one, hold the
    /// key. Jellyfin reads both from one; Emby wants the key in one of its
    /// own.
    pub(crate) fn headers(self, device_id: &str, signed_in: Option<(&str, &str)>) -> Headers {
        match self {
            Self::Jellyfin => vec![(
                "Authorization",
                api::authorization(device_id, signed_in.map(|(_, token)| token)),
            )],
            Self::Emby => {
                let mut headers = vec![(
                    "X-Emby-Authorization",
                    api::emby_authorization(device_id, signed_in.map(|(user, _)| user)),
                )];
                if let Some((_, token)) = signed_in {
                    headers.push(("X-Emby-Token", token.to_owned()));
                }
                headers
            }
        }
    }

    /// Whether a key can be sent as it is. Emby's goes into its header
    /// with nothing around it, so it must not be able to end the line or
    /// be read as two values.
    pub(crate) fn is_key(self, token: &str) -> bool {
        !token.is_empty()
            && (self == Self::Jellyfin
                || token
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"-._~".contains(&byte)))
    }

    /// Where the server may be at an address, in the order to look. Emby
    /// documents its API under `/emby`; an address in front of a server
    /// may lead there already.
    pub(crate) fn bases(self, typed: &Url) -> Vec<Url> {
        if self == Self::Jellyfin {
            return vec![typed.clone()];
        }
        let under = api::endpoint(typed, &["emby"], &[]);
        if typed.path().ends_with("/emby") {
            vec![typed.clone(), under]
        } else {
            vec![under, typed.clone()]
        }
    }

    /// The address of something on the server, with each name in the query
    /// spelled as the server's documentation spells it.
    pub(crate) fn endpoint(self, base: &Url, path: &[&str], query: &[(&str, &str)]) -> Url {
        let spelled: Vec<(String, &str)> = query
            .iter()
            .map(|(name, value)| (self.spelled(name), *value))
            .collect();
        let query: Vec<(&str, &str)> = spelled
            .iter()
            .map(|(name, value)| (name.as_str(), *value))
            .collect();
        api::endpoint(base, path, &query)
    }

    /// Jellyfin writes `startIndex` where Emby writes `StartIndex`.
    fn spelled(self, name: &str) -> String {
        let mut name = name.to_owned();
        if self == Self::Emby
            && let Some(first) = name.get_mut(..1)
        {
            first.make_ascii_uppercase();
        }
        name
    }

    /// An id as azmusic keeps it. Emby's are plain numbers on some
    /// versions and look like Jellyfin's on others; its description only
    /// says they are text.
    pub(crate) fn item_id(self, raw: &str) -> Option<String> {
        if self == Self::Emby && is_number(raw) {
            return Some(raw.to_owned());
        }
        items::item_id(raw)
    }

    /// Whether an id someone hands back could be one of the server's.
    pub(crate) fn is_item_id(self, raw: &str) -> bool {
        items::is_item_id(raw) || (self == Self::Emby && is_number(raw))
    }

    /// Where the signed-in user is described.
    pub(crate) fn me(self, user: &str) -> Vec<&str> {
        match self {
            Self::Jellyfin => vec!["Users", "Me"],
            Self::Emby => vec!["Users", user],
        }
    }

    /// Where one item is described.
    pub(crate) fn item<'a>(self, user: &'a str, raw: &'a str) -> Vec<&'a str> {
        match self {
            Self::Jellyfin => vec!["Items", raw],
            Self::Emby => vec!["Users", user, "Items", raw],
        }
    }

    /// Where an item is made a favourite.
    pub(crate) fn favourite<'a>(self, user: &'a str, raw: &'a str) -> Vec<&'a str> {
        match self {
            Self::Jellyfin => vec!["UserFavoriteItems", raw],
            Self::Emby => vec!["Users", user, "FavoriteItems", raw],
        }
    }

    /// Where an item is given a thumbs-down.
    pub(crate) fn rating<'a>(self, user: &'a str, raw: &'a str) -> Vec<&'a str> {
        match self {
            Self::Jellyfin => vec!["UserItems", raw, "Rating"],
            Self::Emby => vec!["Users", user, "Items", raw, "Rating"],
        }
    }

    /// A user's picture.
    pub(crate) fn face(self, base: &Url, user: &str, tag: &str) -> Url {
        match self {
            Self::Jellyfin => {
                self.endpoint(base, &["UserImage"], &[("userId", user), ("tag", tag)])
            }
            Self::Emby => {
                self.endpoint(base, &["Users", user, "Images", "Primary"], &[("tag", tag)])
            }
        }
    }

    /// What a picture's size is asked for with.
    pub(crate) fn picture_size(self) -> [&'static str; 2] {
        match self {
            Self::Jellyfin => ["fillWidth", "fillHeight"],
            Self::Emby => ["maxWidth", "maxHeight"],
        }
    }
}

/// A whole number above zero, written as the server would.
fn is_number(raw: &str) -> bool {
    (1..=19).contains(&raw.len())
        && raw.bytes().all(|byte| byte.is_ascii_digit())
        && !raw.starts_with('0')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embys_key_is_in_a_header_of_its_own() {
        let headers = Flavour::Emby.headers("abc123", Some(("u1", "t0ken")));
        assert_eq!(headers.len(), 2);
        assert_eq!(headers[0].0, "X-Emby-Authorization");
        assert!(
            headers[0]
                .1
                .starts_with("Emby UserId=\"u1\", Client=\"azmusic\", Device=\"Linux\"")
        );
        assert!(!headers[0].1.contains("t0ken"));
        assert_eq!(headers[1], ("X-Emby-Token", "t0ken".to_owned()));

        let nobody = Flavour::Emby.headers("abc123", None);
        assert_eq!(nobody.len(), 1);
        assert!(!nobody[0].1.contains("UserId"));
    }

    #[test]
    fn a_key_that_would_not_stay_in_its_header_is_none() {
        assert!(Flavour::Emby.is_key("0123456789abcdef"));
        for bad in ["", "a b", "a,b", "a\r\nX-Other: b", "a\"b"] {
            assert!(!Flavour::Emby.is_key(bad), "{bad:?}");
        }
    }

    #[test]
    fn emby_is_looked_for_where_it_is_documented_to_be() {
        let bases = |typed: &str| -> Vec<String> {
            Flavour::Emby
                .bases(&Url::parse(typed).expect("an address"))
                .into_iter()
                .map(String::from)
                .collect()
        };
        assert_eq!(
            bases("http://192.168.1.20:8096"),
            ["http://192.168.1.20:8096/emby", "http://192.168.1.20:8096/"]
        );
        assert_eq!(
            bases("https://music.example/emby"),
            [
                "https://music.example/emby",
                "https://music.example/emby/emby"
            ]
        );
    }

    #[test]
    fn embys_ids_may_be_numbers() {
        assert_eq!(Flavour::Emby.item_id("4711").as_deref(), Some("4711"));
        assert!(Flavour::Emby.is_item_id("0123456789abcdef0123456789abcdef"));
        assert!(!Flavour::Jellyfin.is_item_id("4711"));
        for bad in ["", "0", "007", "-1", "4711/x", "12345678901234567890"] {
            assert!(!Flavour::Emby.is_item_id(bad), "{bad:?}");
            assert_eq!(Flavour::Emby.item_id(bad), None, "{bad:?}");
        }
    }
}
