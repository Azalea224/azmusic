// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Provider-namespaced identifiers.
//!
//! Every ID carries the provider it came from, so a queue can mix tracks from
//! several services and still know where to send each request. The text form
//! is `provider:opaque-id`, for example `ytmusic:dQw4w9WgXcQ`.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// Why an identifier could not be parsed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IdError {
    /// The provider part is empty or contains characters other than
    /// lowercase ASCII letters, digits and `-`.
    #[error("invalid provider id {0:?}: use lowercase letters, digits and '-'")]
    InvalidProvider(String),
    /// The text had no `:` separating provider and item id.
    #[error("id {0:?} is missing the 'provider:' prefix")]
    MissingProvider(String),
    /// The part after the `:` was empty.
    #[error("id {0:?} has an empty item part")]
    EmptyItem(String),
}

/// The short, stable name of a provider, such as `ytmusic`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ProviderId(String);

impl ProviderId {
    /// Creates a provider id, checking it is a lowercase slug.
    pub fn new(id: impl Into<String>) -> Result<Self, IdError> {
        let id = id.into();
        let valid = !id.is_empty()
            && id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if valid {
            Ok(Self(id))
        } else {
            Err(IdError::InvalidProvider(id))
        }
    }

    /// The id as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ProviderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for ProviderId {
    type Error = IdError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<ProviderId> for String {
    fn from(value: ProviderId) -> Self {
        value.0
    }
}

macro_rules! item_id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name {
            provider: ProviderId,
            id: String,
        }

        impl $name {
            /// Creates an id from a provider and that provider's own opaque id.
            pub fn new(provider: ProviderId, id: impl Into<String>) -> Result<Self, IdError> {
                let id = id.into();
                if id.is_empty() {
                    return Err(IdError::EmptyItem(format!("{provider}:")));
                }
                Ok(Self { provider, id })
            }

            /// The provider this item belongs to.
            pub fn provider(&self) -> &ProviderId {
                &self.provider
            }

            /// The provider's own id for the item, meaningless to anyone else.
            pub fn raw(&self) -> &str {
                &self.id
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}:{}", self.provider, self.id)
            }
        }

        impl FromStr for $name {
            type Err = IdError;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                let (provider, id) =
                    s.split_once(':').ok_or_else(|| IdError::MissingProvider(s.to_owned()))?;
                if id.is_empty() {
                    return Err(IdError::EmptyItem(s.to_owned()));
                }
                Ok(Self { provider: ProviderId::new(provider)?, id: id.to_owned() })
            }
        }

        impl TryFrom<String> for $name {
            type Error = IdError;
            fn try_from(value: String) -> Result<Self, Self::Error> {
                value.parse()
            }
        }

        impl From<$name> for String {
            fn from(value: $name) -> Self {
                value.to_string()
            }
        }
    };
}

item_id!(
    /// Identifies one playable track.
    TrackId
);
item_id!(
    /// Identifies an album, EP or single.
    AlbumId
);
item_id!(
    /// Identifies an artist or channel.
    ArtistId
);
item_id!(
    /// Identifies a playlist.
    PlaylistId
);
item_id!(
    /// Identifies a mood or a genre: one of the headings a service sorts
    /// its playlists under.
    CategoryId
);
item_id!(
    /// Identifies a podcast: a show, not one of its episodes. An episode
    /// plays as a track does and has a [`TrackId`].
    PodcastId
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_text() {
        let id: TrackId = "ytmusic:dQw4w9WgXcQ".parse().expect("valid id");
        assert_eq!(id.provider().as_str(), "ytmusic");
        assert_eq!(id.raw(), "dQw4w9WgXcQ");
        assert_eq!(id.to_string(), "ytmusic:dQw4w9WgXcQ");
    }

    #[test]
    fn keeps_colons_inside_the_item_part() {
        let id: PlaylistId = "subsonic:pl:42".parse().expect("valid id");
        assert_eq!(id.raw(), "pl:42");
    }

    #[test]
    fn rejects_malformed_ids() {
        assert_eq!(
            "no-prefix".parse::<TrackId>(),
            Err(IdError::MissingProvider("no-prefix".into()))
        );
        assert_eq!(
            "ytmusic:".parse::<TrackId>(),
            Err(IdError::EmptyItem("ytmusic:".into()))
        );
        assert_eq!(
            "YT Music:abc".parse::<TrackId>(),
            Err(IdError::InvalidProvider("YT Music".into()))
        );
    }

    #[test]
    fn serialises_as_a_plain_string() {
        let id: AlbumId = "ytmusic:MPREb_1".parse().expect("valid id");
        let json = serde_json::to_string(&id).expect("serialise");
        assert_eq!(json, "\"ytmusic:MPREb_1\"");
        let back: AlbumId = serde_json::from_str(&json).expect("deserialise");
        assert_eq!(back, id);
    }
}
