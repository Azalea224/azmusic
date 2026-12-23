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
use ytmapi_rs::query::{GetMethod, GetQuery, PostMethod, PostQuery, Query};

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

    /// Some of a song's comments: the first of them with the token made
    /// from the song's id, later ones with the token the reply before
    /// gave. Either way the token goes in the body, to the address that
    /// also answers what follows a song.
    pub(crate) fn comments(token: &str) -> Self {
        Self::new("next", json!({ "continuation": token }))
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

    /// Makes a playlist, with the tracks it starts with if there are any.
    pub(crate) fn playlist_create(
        title: &str,
        description: &str,
        privacy: azmusic_provider::PlaylistPrivacy,
        video_ids: &[&str],
    ) -> Self {
        use azmusic_provider::PlaylistPrivacy;
        let privacy = match privacy {
            PlaylistPrivacy::Private => "PRIVATE",
            PlaylistPrivacy::Unlisted => "UNLISTED",
            PlaylistPrivacy::Public => "PUBLIC",
        };
        let mut body = json!({
            "title": title,
            "description": description,
            "privacyStatus": privacy,
        });
        if !video_ids.is_empty() {
            body["videoIds"] = json!(video_ids);
        }
        Self::new("playlist/create", body)
    }

    /// Gives a playlist another title, another description, or both.
    pub(crate) fn playlist_edit(
        playlist: &str,
        title: Option<&str>,
        description: Option<&str>,
    ) -> Self {
        let mut actions = Vec::new();
        if let Some(title) = title {
            actions.push(json!({
                "action": "ACTION_SET_PLAYLIST_NAME",
                "playlistName": title,
            }));
        }
        if let Some(description) = description {
            actions.push(json!({
                "action": "ACTION_SET_PLAYLIST_DESCRIPTION",
                "playlistDescription": description,
            }));
        }
        Self::new(
            "browse/edit_playlist",
            json!({ "playlistId": playlist, "actions": actions }),
        )
    }

    /// Deletes a playlist.
    pub(crate) fn playlist_delete(playlist: &str) -> Self {
        Self::new("playlist/delete", json!({ "playlistId": playlist }))
    }

    /// What the web player asks about a track before it plays it. The
    /// reply says, among much else, where a play of it is reported.
    /// `signature_timestamp` is the day the player's code is taken to be
    /// from, which the service wants named.
    pub(crate) fn player(video_id: &str, signature_timestamp: u64) -> Self {
        Self::new(
            "player",
            json!({
                "videoId": video_id,
                "playbackContext": {
                    "contentPlaybackContext": { "signatureTimestamp": signature_timestamp },
                },
            }),
        )
    }
}

/// One request for an address the service itself gave, sent as the
/// account: how a play is reported. The address says whose play it is, so
/// it is never printed.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Ping {
    url: String,
}

impl Ping {
    /// A request for `url`, which the caller has checked is one the
    /// sign-in may be sent to and which already holds everything to ask.
    pub(crate) fn new(url: String) -> Self {
        Self { url }
    }
}

impl std::fmt::Debug for Ping {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Ping(<address not shown>)")
    }
}

impl ParseFrom<Ping> for Unread {
    fn parse_from(_: ProcessedResult<Ping>) -> ytmapi_rs::Result<Self> {
        Ok(Self)
    }
}

impl<A: AuthToken> Query<A> for Ping {
    type Output = Unread;
    type Method = GetMethod;
}

impl GetQuery for Ping {
    fn url(&self) -> &str {
        &self.url
    }

    /// None: `ytmapi-rs` adds what is given here to the address twice
    /// over, so the address comes complete.
    fn params(&self) -> Vec<(&str, Cow<'_, str>)> {
        Vec::new()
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
    fn comments_are_asked_for_with_a_token_in_the_body() {
        let post = Post::comments("abc");
        assert_eq!(post.path(), "next");
        assert_eq!(post.header()["continuation"], "abc");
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

    // The shapes below are the ones the web app is known to send. None of
    // them has met the service from here: there was no account to try
    // them with.

    #[test]
    fn a_playlist_is_made_with_its_title_and_who_may_see_it() {
        use azmusic_provider::PlaylistPrivacy;
        let post = Post::playlist_create("Evening", "", PlaylistPrivacy::Private, &[]);
        assert_eq!(post.path(), "playlist/create");
        let body = post.header();
        assert_eq!(body["title"], "Evening");
        assert_eq!(body["description"], "");
        assert_eq!(body["privacyStatus"], "PRIVATE");
        assert!(body.get("videoIds").is_none());

        let post = Post::playlist_create(
            "Evening",
            "Slow ones.",
            PlaylistPrivacy::Unlisted,
            &["aaaaaaaaaaa"],
        );
        let body = post.header();
        assert_eq!(body["description"], "Slow ones.");
        assert_eq!(body["privacyStatus"], "UNLISTED");
        assert_eq!(body["videoIds"], json!(["aaaaaaaaaaa"]));
        let public = Post::playlist_create("Evening", "", PlaylistPrivacy::Public, &[]);
        assert_eq!(public.header()["privacyStatus"], "PUBLIC");
    }

    #[test]
    fn a_playlist_is_renamed_and_described_by_actions_and_deleted_by_id() {
        let post = Post::playlist_edit("PL1", Some("Late evening"), None);
        assert_eq!(post.path(), "browse/edit_playlist");
        assert_eq!(post.header()["playlistId"], "PL1");
        assert_eq!(
            post.header()["actions"],
            json!([{ "action": "ACTION_SET_PLAYLIST_NAME", "playlistName": "Late evening" }])
        );
        let post = Post::playlist_edit("PL1", Some("Late evening"), Some(""));
        assert_eq!(
            post.header()["actions"][1],
            json!({ "action": "ACTION_SET_PLAYLIST_DESCRIPTION", "playlistDescription": "" })
        );

        let post = Post::playlist_delete("PL1");
        assert_eq!(post.path(), "playlist/delete");
        assert_eq!(
            post.header(),
            json!({ "playlistId": "PL1" }).as_object().unwrap().clone()
        );
    }

    #[test]
    fn a_track_is_asked_about_as_the_player_asks() {
        let post = Post::player("dQw4w9WgXcQ", 20_444);
        assert_eq!(post.path(), "player");
        assert_eq!(post.header()["videoId"], "dQw4w9WgXcQ");
        assert_eq!(
            post.header()["playbackContext"]["contentPlaybackContext"]["signatureTimestamp"],
            20_444
        );
    }

    /// Sends a ping to a stand-in on this computer, the way the provider
    /// sends one to the service, and gives back what arrived there.
    async fn ping_a_stand_in(path_and_query: &str) -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a free port");
        let port = listener.local_addr().expect("bound").port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("one request");
            let mut request = Vec::new();
            let mut buffer = [0_u8; 1024];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                let read = stream.read(&mut buffer).expect("readable");
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..read]);
            }
            stream
                .write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
                .expect("writable");
            String::from_utf8_lossy(&request).into_owned()
        });
        // A sign-in made up here: nothing is fetched to build it.
        let token: ytmapi_rs::auth::BrowserToken = serde_json::from_value(json!({
            "sapisid": "made-up",
            "client_version": "1.20261201.01.00",
            "cookies": "SAPISID=made-up; SID=also-made-up",
        }))
        .expect("a token");
        let client = ytmapi_rs::YtMusic::from_auth_token(token);
        let ping = Ping::new(format!("http://127.0.0.1:{port}{path_and_query}"));
        let reply = client
            .raw_json_query::<Ping>(ping)
            .await
            .expect("the stand-in answers");
        assert_eq!(reply, "", "nothing comes back from a ping");
        server.join().expect("the stand-in finished")
    }

    #[tokio::test]
    async fn a_ping_asks_once_for_exactly_its_address_as_the_account() {
        let asked = "/api/stats/playback?docid=abc&ei=x%2By&ver=2&c=WEB_REMIX&cpn=0123456789abcdef";
        let request = ping_a_stand_in(asked).await;
        let first = request.lines().next().expect("a request line");
        // Nothing added, nothing doubled, nothing escaped again.
        assert_eq!(first, format!("GET {asked} HTTP/1.1"));
        let lower = request.to_ascii_lowercase();
        assert!(lower.contains("\r\ncookie: sapisid=made-up; sid=also-made-up\r\n"));
        assert!(lower.contains("\r\nauthorization: sapisidhash "));
    }

    #[test]
    fn a_ping_is_its_address_and_nothing_more_and_is_never_printed() {
        let ping = Ping::new("https://s.youtube.com/api/stats/playback?docid=secret".into());
        assert_eq!(
            ping.url(),
            "https://s.youtube.com/api/stats/playback?docid=secret"
        );
        assert!(GetQuery::params(&ping).is_empty());
        assert!(!format!("{ping:?}").contains("secret"));
    }
}
