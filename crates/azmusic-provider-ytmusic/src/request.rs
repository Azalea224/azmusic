// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Requests `ytmapi-rs` has no query for, or whose query it only offers
//! together with a parser of its own.
//!
//! [`Post`] is one request to the service's interface with a body given
//! here. `ytmapi-rs` still sends it, with the headers, client version and
//! sign-in it knows how to make; only what is asked is decided here.

use std::borrow::Cow;

use serde_json::{Map, Value, json};
use ytmapi_rs::ProcessedResult;
use ytmapi_rs::auth::AuthToken;
use ytmapi_rs::parse::ParseFrom;
use ytmapi_rs::query::{PostMethod, PostQuery, Query};

/// One request: where it goes and what it says.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Post {
    path: &'static str,
    body: Map<String, Value>,
    /// The token for the next part of a list, when this asks for one.
    continuation: Option<String>,
}

impl Post {
    fn new(path: &'static str, body: Value) -> Self {
        let body = match body {
            Value::Object(body) => body,
            _ => Map::new(),
        };
        Self {
            path,
            body,
            continuation: None,
        }
    }

    /// A page: the home page, a part of the library, a playlist.
    pub(crate) fn browse(page: &str) -> Self {
        Self::new("browse", json!({ "browseId": page }))
    }

    /// A page that is one of several views of the same page, told apart
    /// by a parameter: one mood or genre.
    pub(crate) fn browse_with(page: &str, params: &str) -> Self {
        Self::new("browse", json!({ "browseId": page, "params": params }))
    }

    /// The next part of a list, asked for by its token alone.
    pub(crate) fn more(token: &str) -> Self {
        Self::new("browse", json!({ "continuation": token }))
    }

    /// The next part of a list, asked for the older way: the same page
    /// again with the token in the address.
    pub(crate) fn browse_more(page: &str, token: &str) -> Self {
        let mut post = Self::browse(page);
        post.continuation = Some(token.to_owned());
        post
    }

    /// The searches the service offers for a partly typed one. `typed` is
    /// sent as it was typed, as the web app sends it.
    pub(crate) fn suggestions(typed: &str) -> Self {
        Self::new("music/get_search_suggestions", json!({ "input": typed }))
    }

    /// Who is signed in.
    pub(crate) fn account() -> Self {
        Self::new("account/account_menu", json!({}))
    }

    /// Likes a track, dislikes it or clears its rating.
    pub(crate) fn rate(video_id: &str, status: azmusic_model::LikeStatus) -> Self {
        use azmusic_model::LikeStatus;
        let path = match status {
            LikeStatus::Liked => "like/like",
            LikeStatus::Disliked => "like/dislike",
            LikeStatus::Indifferent => "like/removelike",
        };
        Self::new(path, json!({ "target": { "videoId": video_id } }))
    }

    /// Adds tracks to the end of a playlist.
    pub(crate) fn playlist_add(playlist: &str, video_ids: &[&str]) -> Self {
        let actions: Vec<Value> = video_ids
            .iter()
            .map(|id| json!({ "action": "ACTION_ADD_VIDEO", "addedVideoId": id }))
            .collect();
        Self::new(
            "browse/edit_playlist",
            json!({ "playlistId": playlist, "actions": actions }),
        )
    }

    /// Takes entries out of a playlist. An entry is a track together with
    /// the id of its place in the list, since a track can be in a playlist
    /// more than once.
    pub(crate) fn playlist_remove(playlist: &str, entries: &[(String, String)]) -> Self {
        let actions: Vec<Value> = entries
            .iter()
            .map(|(video_id, entry)| {
                json!({
                    "action": "ACTION_REMOVE_VIDEO",
                    "removedVideoId": video_id,
                    "setVideoId": entry,
                })
            })
            .collect();
        Self::new(
            "browse/edit_playlist",
            json!({ "playlistId": playlist, "actions": actions }),
        )
    }
}

/// What `ytmapi-rs` would parse a reply into. Replies to [`Post`] are read
/// by azmusic's own parsers from the raw text, so this holds nothing.
#[derive(Debug)]
pub(crate) struct Unread;

impl ParseFrom<Post> for Unread {
    fn parse_from(_: ProcessedResult<Post>) -> ytmapi_rs::Result<Self> {
        Ok(Self)
    }
}

impl<A: AuthToken> Query<A> for Post {
    type Output = Unread;
    type Method = PostMethod;
}

impl PostQuery for Post {
    fn header(&self) -> Map<String, Value> {
        self.body.clone()
    }

    fn params(&self) -> Vec<(&str, Cow<'_, str>)> {
        match &self.continuation {
            Some(token) => vec![
                ("ctoken", token.as_str().into()),
                ("continuation", token.as_str().into()),
            ],
            None => Vec::new(),
        }
    }

    fn path(&self) -> &str {
        self.path
    }
}

#[cfg(test)]
mod tests {
    use azmusic_model::LikeStatus;

    use super::*;

    #[test]
    fn a_page_is_asked_for_by_its_id() {
        let post = Post::browse("FEmusic_home");
        assert_eq!(post.path(), "browse");
        assert_eq!(post.header()["browseId"], "FEmusic_home");
        assert!(post.params().is_empty());
    }

    #[test]
    fn a_view_of_a_page_is_asked_for_by_its_id_and_parameter() {
        let post = Post::browse_with("FEmusic_moods_and_genres_category", "ggMPOg1uX1JO");
        assert_eq!(post.path(), "browse");
        assert_eq!(
            post.header()["browseId"],
            "FEmusic_moods_and_genres_category"
        );
        assert_eq!(post.header()["params"], "ggMPOg1uX1JO");
        assert!(post.params().is_empty());
    }

    #[test]
    fn more_of_a_list_is_asked_for_either_way() {
        let post = Post::more("abc");
        assert_eq!(post.header()["continuation"], "abc");
        assert!(post.params().is_empty());

        let post = Post::browse_more("FEmusic_home", "abc");
        assert_eq!(post.header()["browseId"], "FEmusic_home");
        let params = post.params();
        assert!(params.contains(&("ctoken", "abc".into())));
        assert!(params.contains(&("continuation", "abc".into())));
    }

    #[test]
    fn a_partly_typed_search_is_sent_as_it_was_typed() {
        let post = Post::suggestions("daft pu ");
        assert_eq!(post.path(), "music/get_search_suggestions");
        assert_eq!(post.header()["input"], "daft pu ");
        assert_eq!(post.header().len(), 1);
        assert!(post.params().is_empty());
    }

    #[test]
    fn each_rating_has_its_own_address() {
        let paths: Vec<_> = [
            LikeStatus::Liked,
            LikeStatus::Disliked,
            LikeStatus::Indifferent,
        ]
        .into_iter()
        .map(|status| Post::rate("dQw4w9WgXcQ", status).path)
        .collect();
        assert_eq!(paths, ["like/like", "like/dislike", "like/removelike"]);
        let post = Post::rate("dQw4w9WgXcQ", LikeStatus::Liked);
        assert_eq!(post.header()["target"]["videoId"], "dQw4w9WgXcQ");
    }

    #[test]
    fn playlist_edits_name_each_track() {
        let add = Post::playlist_add("PL1", &["aaaaaaaaaaa", "bbbbbbbbbbb"]);
        assert_eq!(add.path(), "browse/edit_playlist");
        assert_eq!(add.header()["playlistId"], "PL1");
        assert_eq!(add.header()["actions"][1]["addedVideoId"], "bbbbbbbbbbb");
        assert_eq!(add.header()["actions"][0]["action"], "ACTION_ADD_VIDEO");

        let remove = Post::playlist_remove("PL1", &[("aaaaaaaaaaa".into(), "E1".into())]);
        let action = &remove.header()["actions"][0];
        assert_eq!(action["action"], "ACTION_REMOVE_VIDEO");
        assert_eq!(action["removedVideoId"], "aaaaaaaaaaa");
        assert_eq!(action["setVideoId"], "E1");
    }
}
