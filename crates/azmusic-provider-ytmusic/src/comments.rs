// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reading what listeners wrote under a song.
//!
//! The reply to a watch request names a "Comments" tab and gives nothing
//! to ask for it with. The web app makes the first token itself, from the
//! song's id, and asks `next` with it; [`first_token`] makes the same one.
//! Each reply then carries the token for the twenty comments after it.
//!
//! The reply comes in two halves. One lists the comments in order, each
//! as a row that holds only keys. The other, apart from it, is a batch of
//! records, and a comment's words, author and counts are in the record
//! whose key its row names. Both halves are searched for rather than
//! walked to, like the pages in `listing`.
//!
//! Only reading is done here. Replies are counted and not fetched.

use std::collections::HashMap;

use azmusic_model::{Comment, Comments};
use azmusic_provider::Result;
use serde_json::Value;

use crate::browse::{all_unreadable, read, text_of};
use crate::catalog::is_picture_address;

/// One comment and its replies, in the list of comments.
const THREAD: &str = "commentThreadRenderer";

/// The record that holds a comment's words.
const RECORD: &str = "commentEntityPayload";

/// The top of the list, which says how many comments there are. It also
/// holds the tokens of the two orders the comments can be put in.
const HEADER: &str = "commentsHeaderRenderer";

/// What stands at the end of a list that goes on.
const GOES_ON: &str = "continuationItemRenderer";

/// The token that asks for the first comments of a song, which the web
/// app builds the same way. `video_id` has been checked by the caller.
///
/// It is a small protocol-buffer message, written out as base64: the
/// song's id, twice, and the name of the part of the page the comments go
/// into.
pub(crate) fn first_token(video_id: &str) -> String {
    let id = video_id.as_bytes();
    // A length is one byte up to 127, and a song's id is far shorter.
    let length = |bytes: usize| u8::try_from(bytes).unwrap_or(u8::MAX);
    const SECTION: &[u8] = b"comments-section";

    let mut message = vec![0x12, length(id.len() + 2), 0x12, length(id.len())];
    message.extend_from_slice(id);
    message.extend_from_slice(&[0x18, 0x06]);
    // The second part holds the id again, wrapped once more with two
    // settings, then another setting and the section's name.
    message.extend_from_slice(&[0x32, length(id.len() + 12 + SECTION.len())]);
    message.extend_from_slice(&[0x22, length(id.len() + 6), 0x22, length(id.len())]);
    message.extend_from_slice(id);
    message.extend_from_slice(&[0x30, 0x00, 0x78, 0x02]);
    message.extend_from_slice(&[0x30, 0x00, 0x42, length(SECTION.len())]);
    message.extend_from_slice(SECTION);
    base64(&message)
}

/// Bytes as base64, with the usual alphabet and padding.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for group in bytes.chunks(3) {
        let bits = group.iter().enumerate().fold(0_u32, |bits, (at, byte)| {
            bits | (u32::from(*byte) << (16 - 8 * at))
        });
        for at in 0..4 {
            if at <= group.len() {
                let index = (bits >> (18 - 6 * at)) & 0x3f;
                text.push(char::from(ALPHABET[index as usize]));
            } else {
                text.push('=');
            }
        }
    }
    text
}

/// Whether `token` could be one the service handed out for more comments:
/// base64 in either alphabet, perhaps escaped for an address, and no
/// longer than they come. Checked before one that came back from outside
/// the provider is sent anywhere.
pub(crate) fn is_token(token: &str) -> bool {
    (1..=4096).contains(&token.len())
        && token.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'+' | b'/' | b'=' | b'%')
        })
}

/// Every value under `value` that is held under the name `key`, in order.
/// What is under any of the names in `apart` is not looked into.
fn find_all<'a>(value: &'a Value, key: &str, apart: &[&str], found: &mut Vec<&'a Value>) {
    match value {
        Value::Object(map) => {
            for (name, inner) in map {
                if name == key {
                    found.push(inner);
                } else if !apart.contains(&name.as_str()) {
                    find_all(inner, key, apart, found);
                }
            }
        }
        Value::Array(list) => {
            for inner in list {
                find_all(inner, key, apart, found);
            }
        }
        _ => {}
    }
}

/// The first piece of text under `value` held under the name `key`.
fn find_text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    match value {
        Value::Object(map) => map.iter().find_map(|(name, inner)| {
            if name == key {
                inner.as_str()
            } else {
                find_text(inner, key)
            }
        }),
        Value::Array(list) => list.iter().find_map(|inner| find_text(inner, key)),
        _ => None,
    }
}

/// A record as a comment. `None` when it has no words, no author or no id.
fn comment_from_record(record: &Value) -> Option<Comment> {
    let text = |place: &str| {
        record
            .pointer(place)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
    };
    let flag = |place: &str| {
        record
            .pointer(place)
            .and_then(Value::as_bool)
            .unwrap_or(false)
    };
    Some(Comment {
        id: text("/properties/commentId")?.to_owned(),
        author: text("/author/displayName")?.to_owned(),
        // A picture is fetched by the interface, so only an address that
        // is one is passed on.
        author_avatar: text("/author/avatarThumbnailUrl")
            .filter(|url| is_picture_address(url))
            .map(str::to_owned),
        by_artist: flag("/author/isArtist") || flag("/author/isCreator"),
        text: text("/properties/content/content")?.to_owned(),
        published: text("/properties/publishedTime")
            .unwrap_or_default()
            .to_owned(),
        likes: text("/toolbar/likeCountNotliked")
            .unwrap_or_default()
            .to_owned(),
        replies: text("/toolbar/replyCount").unwrap_or_default().to_owned(),
    })
}

/// Reads the reply to a request for a song's comments, the first of them
/// or a later part.
///
/// The comments keep the order their rows come in. A row whose record is
/// missing or cannot be read is skipped; the reply fails as a whole only
/// when it has rows and none of them could be read. A reply with no rows
/// is a song nobody has commented on, or one with comments switched off.
pub(crate) fn parse_comments(reply: &str) -> Result<Comments> {
    let reply = read(reply, "comments")?;

    let mut records = Vec::new();
    find_all(&reply, RECORD, &[], &mut records);
    // A row names its record by the record's key, and both carry the
    // comment's own id as well.
    let mut by_key: HashMap<&str, &Value> = HashMap::new();
    for record in records {
        for place in ["/key", "/properties/commentId"] {
            if let Some(name) = record.pointer(place).and_then(Value::as_str) {
                by_key.entry(name).or_insert(record);
            }
        }
    }

    let mut threads = Vec::new();
    find_all(&reply, THREAD, &[RECORD], &mut threads);
    let mut comments = Vec::new();
    let mut skipped = 0;
    for thread in threads {
        // The row's own keys, not those of a reply shown under it.
        let row = thread.get("commentViewModel").unwrap_or(thread);
        let comment = ["commentKey", "commentId"]
            .iter()
            .filter_map(|name| find_text(row, name))
            .find_map(|name| by_key.get(name))
            .and_then(|record| comment_from_record(record));
        match comment {
            Some(comment) => comments.push(comment),
            None => skipped += 1,
        }
    }
    all_unreadable(comments.len(), skipped, "comments")?;

    let mut headers = Vec::new();
    find_all(&reply, HEADER, &[THREAD, RECORD], &mut headers);
    let total = headers.first().and_then(|header| {
        // `318 Comments`: the figure is the first run.
        ["countText", "commentsCount"]
            .iter()
            .filter_map(|name| header.get(*name)?.pointer("/runs/0/text")?.as_str())
            .chain(
                // A count written as one piece of text.
                header
                    .pointer("/countText/simpleText")
                    .and_then(Value::as_str),
            )
            .map(str::trim)
            .find(|text| text.starts_with(|first: char| first.is_ascii_digit()))
            .map(|text| text.split_whitespace().next().unwrap_or(text).to_owned())
    });
    // Without a figure the header may still say something, such as that
    // there are none; that is not a count.
    if total.is_none()
        && let Some(header) = headers.first()
    {
        let said = text_of(header.get("countText"));
        if !said.trim().is_empty() {
            tracing::debug!(%said, "the comments' header gave no figure");
        }
    }

    // The token for the next comments ends the list of rows. Each row has
    // one of its own, for its replies, and the header has one for each
    // order, so neither is looked into.
    let mut ends = Vec::new();
    find_all(&reply, GOES_ON, &[THREAD, HEADER, RECORD], &mut ends);
    let more = ends
        .iter()
        .find_map(|end| find_text(end, "token"))
        .filter(|token| is_token(token))
        // A token can come escaped for an address, and is sent in a body.
        .map(|token| token.replace("%3D", "=").replace("%3d", "="));

    Ok(Comments {
        total,
        // Offering more after no comments at all would only loop.
        more: more.filter(|_| !comments.is_empty()),
        comments,
    })
}

#[cfg(test)]
mod tests {
    use azmusic_provider::ProviderError;
    use serde_json::json;

    use super::*;

    /// A trimmed recording of the reply to a request for a song's first
    /// comments, signed out. Every comment's words, author, channel,
    /// picture and id were replaced with made-up ones: the shape is the
    /// service's and nothing in it is anybody's.
    const RECORDED: &str = include_str!("fixtures/comments.json");

    /// The token was seen for a real song. This is the same message with
    /// a made-up id of the same length in the two places the song's stood,
    /// written out by other code than what is tested.
    #[test]
    fn builds_the_first_token_as_the_web_app_does() {
        assert_eq!(
            first_token("madeupSng01"),
            "Eg0SC21hZGV1cFNuZzAxGAYyJyIRIgttYWRldXBTbmcwMTAAeAIwAEIQY29tbWVudHMtc2VjdGlvbg=="
        );
        assert!(is_token(&first_token("madeupSng01")));
    }

    #[test]
    fn writes_base64_with_its_padding() {
        for (bytes, text) in [
            (&b""[..], ""),
            (b"a", "YQ=="),
            (b"ab", "YWI="),
            (b"abc", "YWJj"),
            (b"abcd", "YWJjZA=="),
            (b"\xfb\xff\xfe", "+//+"),
        ] {
            assert_eq!(base64(bytes), text);
        }
    }

    #[test]
    fn only_what_could_be_a_token_is_one() {
        assert!(is_token("Eg0SC3B6-_+/%3D%3D"));
        for bad in ["", "two words", "a\"b", "a&b=c", "{}"] {
            assert!(!is_token(bad), "{bad:?}");
        }
        assert!(!is_token(&"A".repeat(5000)));
    }

    #[test]
    fn reads_a_recorded_reply() {
        let comments = parse_comments(RECORDED).unwrap();
        assert_eq!(comments.total.as_deref(), Some("318"));
        // The token at the end of the list, unescaped: not a row's token
        // for its replies, and not one of the header's two orders.
        assert_eq!(comments.more.as_deref(), Some("MadeUpNextCommentsToken=="));

        let authors: Vec<_> = comments
            .comments
            .iter()
            .map(|comment| comment.author.as_str())
            .collect();
        assert_eq!(
            authors,
            [
                "@tape-hiss",
                "@lanternkeeper",
                "@mornings_only",
                "@fourtrack",
                "@quietcorner"
            ],
            "in the order the rows came"
        );

        let first = &comments.comments[0];
        assert_eq!(first.id, "UgxMADEUP000000000000001AaABAg");
        assert_eq!(
            first.text,
            "Found this on a late drive and had to pull over."
        );
        assert_eq!(first.published, "7 years ago");
        assert_eq!(
            (first.likes.as_str(), first.replies.as_str()),
            ("600", "13")
        );
        assert!(!first.by_artist);
        assert!(
            first
                .author_avatar
                .as_deref()
                .is_some_and(|url| url.starts_with("https://"))
        );

        // Line breaks are kept, a comment nobody answered has no count,
        // and the artist's own is marked.
        assert!(comments.comments[1].text.contains("\n\n"));
        assert_eq!(comments.comments[1].published, "2 years ago (edited)");
        assert_eq!(comments.comments[2].replies, "");
        assert!(comments.comments[3].by_artist);
    }

    /// A reply with these rows and these records, wrapped the way a later
    /// part is.
    fn reply_with(rows: Value, records: Value) -> String {
        json!({
            "onResponseReceivedEndpoints": [{ "appendContinuationItemsAction": {
                "continuationItems": rows } }],
            "frameworkUpdates": { "entityBatchUpdate": { "mutations": records } },
        })
        .to_string()
    }

    fn row(key: &str) -> Value {
        json!({ "commentThreadRenderer": {
            "replies": { "commentRepliesRenderer": { "subThreads": [{
                "continuationItemRenderer": { "continuationEndpoint": {
                    "continuationCommand": { "token": "replies" } } } }] } },
            "commentViewModel": { "commentViewModel": { "commentKey": key } },
        }})
    }

    fn record(key: &str, author: &str, words: &str) -> Value {
        json!({ "entityKey": key, "payload": { "commentEntityPayload": {
            "key": key,
            "properties": {
                "commentId": format!("id-{key}"),
                "content": { "content": words },
                "publishedTime": "1 day ago",
            },
            "author": { "displayName": author, "avatarThumbnailUrl": "javascript:alert(1)" },
            "toolbar": { "likeCountNotliked": " ", "replyCount": "" },
        }}})
    }

    #[test]
    fn a_later_part_is_read_and_rows_keep_their_order_whatever_the_records_do() {
        let reply = reply_with(
            json!([
                row("b"),
                row("missing"),
                row("a"),
                row("empty"),
                { "continuationItemRenderer": { "continuationEndpoint": {
                    "continuationCommand": { "token": "next%3D" } } } },
            ]),
            json!([
                record("a", "@first", "written first, listed second"),
                record("empty", "@nobody", "  "),
                record("b", "@second", "written second, listed first"),
            ]),
        );
        let comments = parse_comments(&reply).unwrap();
        let authors: Vec<_> = comments
            .comments
            .iter()
            .map(|comment| comment.author.as_str())
            .collect();
        // The row with no record and the one with no words are skipped.
        assert_eq!(authors, ["@second", "@first"]);
        assert_eq!(comments.total, None, "a later part has no header");
        assert_eq!(comments.more.as_deref(), Some("next="));
        // An address that is not one is not passed on as a picture.
        assert_eq!(comments.comments[0].author_avatar, None);
        assert_eq!(comments.comments[0].likes, "");
    }

    #[test]
    fn a_row_is_matched_by_the_comments_id_when_the_keys_differ() {
        let mut thread = row("renamed");
        thread["commentThreadRenderer"]["commentViewModel"]["commentViewModel"]["commentId"] =
            json!("id-a");
        let reply = reply_with(
            json!([thread]),
            json!([record("a", "@first", "still here")]),
        );
        let comments = parse_comments(&reply).unwrap();
        assert_eq!(comments.comments.len(), 1);
        assert_eq!(comments.more, None, "a row's own token is for its replies");
    }

    #[test]
    fn no_comments_is_empty_and_rows_nobody_can_read_are_an_incompatibility() {
        // Nobody has written anything, or comments are switched off.
        let none = json!({ "onResponseReceivedEndpoints": [{ "reloadContinuationItemsCommand": {
            "continuationItems": [{ "commentsHeaderRenderer": {
                "countText": { "runs": [{ "text": "Comments are turned off." }] },
                "createRenderer": { "prepareAccountEndpoint": { "signInEndpoint": {} } },
            }}] } }] });
        assert_eq!(
            parse_comments(&none.to_string()).unwrap(),
            Comments::default()
        );
        assert_eq!(parse_comments("{}").unwrap(), Comments::default());

        // Rows are there, and the words are nowhere to be found.
        let changed = reply_with(json!([row("a"), row("b")]), json!([]));
        assert!(matches!(
            parse_comments(&changed),
            Err(ProviderError::Incompatible(_))
        ));
        assert!(matches!(
            parse_comments("<html>"),
            Err(ProviderError::Incompatible(_))
        ));
        let refused = json!({ "error": { "code": 429, "message": "slow down" } });
        assert!(matches!(
            parse_comments(&refused.to_string()),
            Err(ProviderError::RateLimited)
        ));
    }
}
