// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What listeners wrote under a track.
//!
//! [`qobject::CommentsModel`] holds the comments of one track at a time:
//! the one the user opened them for. It asks only when told to, by
//! `open`, `more` and `reload`, and never because another track started:
//! few people read the comments, and asking for every track that plays
//! would be a request to the service each time for nothing.

// The CXX bridge declares foreign C++ types, which needs `unsafe` blocks.
#![allow(unsafe_code)]
// `QAbstractListModel` is an opaque C++ type and cannot derive `Debug`.
#![allow(missing_debug_implementations)]

use std::pin::Pin;

use azmusic_core::{Capability, Event};
use azmusic_model::{Comment, TrackId};
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant};
use tokio::sync::broadcast::error::RecvError;

use crate::context::{self, Context};

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!(<QtCore/QAbstractListModel>);
        /// Qt's base class for list models.
        type QAbstractListModel;

        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qvariant.h");
        /// Qt's dynamically typed value.
        type QVariant = cxx_qt_lib::QVariant;
        include!("cxx-qt-lib/qmodelindex.h");
        /// A position in a Qt model.
        type QModelIndex = cxx_qt_lib::QModelIndex;
        include!("cxx-qt-lib/qhash.h");
        /// The role-number-to-name table Qt models expose.
        type QHash_i32_QByteArray = cxx_qt_lib::QHash<cxx_qt_lib::QHashPair_i32_QByteArray>;
    }

    extern "RustQt" {
        /// The comments under one track. QML reaches it as the singleton
        /// `CommentsModel` and uses it as a `ListView` model.
        ///
        /// `available` says whether the service has comments to read at
        /// all. `trackId` is the track the comments are of, empty before
        /// any were opened, and `title` what QML called that track.
        /// `count` is how many comments the service says there are, as it
        /// writes it, or empty when it does not say. `busy` is set while
        /// the first comments are on their way and `loadingMore` while
        /// later ones are; `loaded` once an answer has come, which is
        /// what tells "no comments" from "not asked yet". `hasMore` says
        /// whether there are comments after the ones listed. `error` is
        /// why the first could not be read and `moreError` why later
        /// ones could not, each empty otherwise.
        ///
        /// Each row has `author`, `text`, `published` (its age, in the
        /// service's words), `likes` and `replies` (each in words, such
        /// as `600 likes`, or empty for none), `avatar` (a picture's
        /// address, or empty) and `byArtist` (whether whoever made the
        /// track wrote it). The text is a listener's own: draw it as
        /// plain text.
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element = "CommentsModel"]
        #[qml_singleton]
        #[qproperty(bool, available)]
        #[qproperty(QString, track_id, cxx_name = "trackId")]
        #[qproperty(QString, title)]
        #[qproperty(QString, count)]
        #[qproperty(bool, busy)]
        #[qproperty(bool, loaded)]
        #[qproperty(bool, loading_more, cxx_name = "loadingMore")]
        #[qproperty(bool, has_more, cxx_name = "hasMore")]
        #[qproperty(QString, error)]
        #[qproperty(QString, more_error, cxx_name = "moreError")]
        type CommentsModel = super::CommentsModelRust;

        /// Shows the comments of a track, asking the service for the
        /// first of them. `title` is what to call the track. Asked again
        /// for the track whose comments are already here, it does
        /// nothing: `reload` is for that.
        #[qinvokable]
        fn open(self: Pin<&mut CommentsModel>, track_id: &QString, title: &QString);

        /// Asks for the comments after the ones listed. Does nothing
        /// when there are none, or while some are on their way.
        #[qinvokable]
        fn more(self: Pin<&mut CommentsModel>);

        /// Asks for the track's comments again, from the first.
        #[qinvokable]
        fn reload(self: Pin<&mut CommentsModel>);

        #[qinvokable]
        #[cxx_override]
        fn data(self: &CommentsModel, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &CommentsModel) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &CommentsModel, parent: &QModelIndex) -> i32;

        #[inherit]
        #[cxx_name = "beginResetModel"]
        unsafe fn begin_reset_model(self: Pin<&mut CommentsModel>);

        #[inherit]
        #[cxx_name = "endResetModel"]
        unsafe fn end_reset_model(self: Pin<&mut CommentsModel>);

        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut CommentsModel>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );

        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut CommentsModel>);
    }

    impl cxx_qt::Threading for CommentsModel {}
    impl cxx_qt::Initialize for CommentsModel {}
}

/// Backing data for [`qobject::CommentsModel`].
#[derive(Debug, Default)]
pub struct CommentsModelRust {
    available: bool,
    track_id: QString,
    title: QString,
    count: QString,
    busy: bool,
    loaded: bool,
    loading_more: bool,
    has_more: bool,
    error: QString,
    more_error: QString,
    /// The track the comments are of.
    track: Option<TrackId>,
    comments: Vec<Comment>,
    /// What the last answer gave to ask for the next comments with.
    next: Option<String>,
    /// Counts requests, so an answer for a track the user has left, or
    /// from before a reload, changes nothing.
    generation: u64,
}

/// Role numbers. Qt reserves everything below `Qt::UserRole` (256).
mod role {
    pub(super) const AUTHOR: i32 = 256;
    pub(super) const TEXT: i32 = 257;
    pub(super) const PUBLISHED: i32 = 258;
    pub(super) const LIKES: i32 = 259;
    pub(super) const REPLIES: i32 = 260;
    pub(super) const AVATAR: i32 = 261;
    pub(super) const BY_ARTIST: i32 = 262;
}

/// A count as the service writes it (`600`, `1.2K`, or nothing), in
/// words: `600 likes`, `1 like`, or nothing for none.
fn counted(count: &str, one: &str, many: &str) -> String {
    match count.trim() {
        "" | "0" => String::new(),
        "1" => format!("1 {one}"),
        count => format!("{count} {many}"),
    }
}

/// What a comment holds for a role.
fn data_of(comment: &Comment, role: i32) -> QVariant {
    let text = |value: &str| QVariant::from(&QString::from(value));
    match role {
        role::AUTHOR => text(&comment.author),
        role::TEXT => text(&comment.text),
        role::PUBLISHED => text(&comment.published),
        role::LIKES => text(&counted(&comment.likes, "like", "likes")),
        role::REPLIES => text(&counted(&comment.replies, "reply", "replies")),
        role::AVATAR => text(comment.author_avatar.as_deref().unwrap_or_default()),
        role::BY_ARTIST => QVariant::from(&comment.by_artist),
        _ => QVariant::default(),
    }
}

/// The comments of `found` that are not listed yet. The service's parts
/// can overlap when a comment is written between two requests, and a
/// list must not show one twice.
fn fresh(listed: &[Comment], found: Vec<Comment>) -> Vec<Comment> {
    let mut fresh: Vec<Comment> = Vec::with_capacity(found.len());
    for comment in found {
        let known = listed
            .iter()
            .chain(fresh.iter())
            .any(|kept| kept.id == comment.id);
        if !known {
            fresh.push(comment);
        }
    }
    fresh
}

impl qobject::CommentsModel {
    /// Shows a track's comments. See the bridge declaration.
    pub fn open(mut self: Pin<&mut Self>, track_id: &QString, title: &QString) {
        let Ok(track) = track_id.to_string().parse::<TrackId>() else {
            return;
        };
        self.as_mut().set_title(title.clone());
        // Already here, or on their way. But comments whose next part could
        // not be read are asked for from the first: the place the service
        // gave to carry on from may be one it no longer takes (it belongs
        // to the session that got it), and "Try again" only repeats it.
        if self.track.as_ref() == Some(&track) && (self.loaded || self.busy) {
            if self.loaded && !self.busy && !self.loading_more && !self.more_error.is_empty() {
                self.load();
            }
            return;
        }
        self.as_mut().set_track_id(track_id.clone());
        self.as_mut().rust_mut().track = Some(track);
        self.load();
    }

    /// Asks again from the first. See the bridge declaration.
    pub fn reload(self: Pin<&mut Self>) {
        if self.track.is_some() {
            self.load();
        }
    }

    /// Empties the list and asks for the track's first comments.
    fn load(mut self: Pin<&mut Self>) {
        let generation = self.generation + 1;
        self.as_mut().rust_mut().generation = generation;
        self.as_mut().rust_mut().next = None;
        // SAFETY: begin and end are called as a pair around the change, on
        // the Qt thread, as QAbstractItemModel requires.
        unsafe { self.as_mut().begin_reset_model() };
        self.as_mut().rust_mut().comments.clear();
        unsafe { self.as_mut().end_reset_model() };
        self.as_mut().set_count(QString::default());
        self.as_mut().set_error(QString::default());
        self.as_mut().set_more_error(QString::default());
        self.as_mut().set_has_more(false);
        self.as_mut().set_loading_more(false);
        self.as_mut().set_loaded(false);

        let (Some(context), Some(track)) = (context::get(), self.track.clone()) else {
            return;
        };
        self.as_mut().set_busy(true);
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            let result = context.app.comments(&track, None).await;
            // Queuing fails only if the model is gone.
            let _ = qt_thread.queue(move |mut model| {
                if model.generation != generation {
                    return;
                }
                model.as_mut().set_busy(false);
                match result {
                    Ok(found) => {
                        model
                            .as_mut()
                            .set_count(QString::from(found.total.unwrap_or_default()));
                        model.as_mut().set_has_more(found.more.is_some());
                        model.as_mut().rust_mut().next = found.more;
                        let comments = fresh(&[], found.comments);
                        // SAFETY: as above.
                        unsafe { model.as_mut().begin_reset_model() };
                        model.as_mut().rust_mut().comments = comments;
                        unsafe { model.as_mut().end_reset_model() };
                        model.as_mut().set_loaded(true);
                    }
                    Err(error) => {
                        tracing::warn!(%error, "could not read the comments");
                        model.as_mut().set_error(QString::from(error.to_string()));
                    }
                }
            });
        });
    }

    /// Asks for the next comments. See the bridge declaration.
    pub fn more(mut self: Pin<&mut Self>) {
        if self.busy || self.loading_more {
            return;
        }
        let (Some(context), Some(track), Some(next)) =
            (context::get(), self.track.clone(), self.next.clone())
        else {
            return;
        };
        let generation = self.generation;
        self.as_mut().set_more_error(QString::default());
        self.as_mut().set_loading_more(true);
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            let result = context.app.comments(&track, Some(&next)).await;
            let _ = qt_thread.queue(move |mut model| {
                if model.generation != generation {
                    return;
                }
                model.as_mut().set_loading_more(false);
                match result {
                    Ok(found) => {
                        let comments = fresh(&model.comments, found.comments);
                        // A part with nothing new in it would otherwise
                        // be offered for ever.
                        let more = found.more.filter(|_| !comments.is_empty());
                        model.as_mut().set_has_more(more.is_some());
                        model.as_mut().rust_mut().next = more;
                        model.as_mut().append(comments);
                    }
                    // The comments listed stay, and so does the way to
                    // ask again.
                    Err(error) => {
                        tracing::warn!(%error, "could not read more comments");
                        model
                            .as_mut()
                            .set_more_error(QString::from(error.to_string()));
                    }
                }
            });
        });
    }

    /// Adds comments to the end of the list.
    fn append(mut self: Pin<&mut Self>, comments: Vec<Comment>) {
        if comments.is_empty() {
            return;
        }
        let first = self.comments.len();
        let (Ok(from), Ok(to)) = (
            i32::try_from(first),
            i32::try_from(first + comments.len() - 1),
        ) else {
            return;
        };
        // SAFETY: begin and end are called as a pair around the change, on
        // the Qt thread, as QAbstractItemModel requires.
        unsafe {
            self.as_mut()
                .begin_insert_rows(&QModelIndex::default(), from, to);
        }
        self.as_mut().rust_mut().comments.extend(comments);
        unsafe { self.as_mut().end_insert_rows() };
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        usize::try_from(index.row())
            .ok()
            .and_then(|row| self.comments.get(row))
            .map(|comment| data_of(comment, role))
            .unwrap_or_default()
    }

    fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        let mut roles = QHash::<QHashPair_i32_QByteArray>::default();
        for (role, name) in [
            (role::AUTHOR, "author"),
            (role::TEXT, "text"),
            (role::PUBLISHED, "published"),
            (role::LIKES, "likes"),
            (role::REPLIES, "replies"),
            (role::AVATAR, "avatar"),
            (role::BY_ARTIST, "byArtist"),
        ] {
            roles.insert_clone(&role, &QByteArray::from(name));
        }
        roles
    }

    fn row_count(&self, _parent: &QModelIndex) -> i32 {
        i32::try_from(self.comments.len()).unwrap_or(i32::MAX)
    }
}

impl cxx_qt::Initialize for qobject::CommentsModel {
    /// Says whether there are comments to read, and goes on saying so
    /// as the track and the source on show change.
    fn initialize(mut self: Pin<&mut Self>) {
        let Some(context) = context::get() else {
            return;
        };
        // Before anything is read, or a change between the two is missed.
        let mut events = context.app.subscribe();
        let mut available = offered(context);
        self.as_mut().set_available(available);
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            loop {
                match events.recv().await {
                    Ok(Event::Player(_) | Event::SourceChanged) | Err(RecvError::Lagged(_)) => {}
                    Ok(_) => continue,
                    Err(RecvError::Closed) => break,
                }
                let now = offered(context);
                if now == available {
                    continue;
                }
                available = now;
                // Queuing fails once the model is destroyed.
                let queued = qt_thread.queue(move |model| model.set_available(now));
                if queued.is_err() {
                    break;
                }
            }
        });
    }
}

/// Whether comments can be read: those under the track that is playing
/// are its own source's to give, and with nothing playing it is the
/// source on show that is asked.
fn offered(context: &Context) -> bool {
    let source = context
        .app
        .snapshot()
        .track
        .map_or_else(|| context.source(), |track| track.id.provider().clone());
    context.app.can(&source, Capability::Comments)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comment(id: &str, likes: &str, replies: &str) -> Comment {
        Comment {
            id: id.to_owned(),
            author: "@tape-hiss".into(),
            author_avatar: None,
            by_artist: id == "artist",
            text: "<b>Not bold</b>".into(),
            published: "2 years ago (edited)".into(),
            likes: likes.to_owned(),
            replies: replies.to_owned(),
        }
    }

    fn said(comment: &Comment, role: i32) -> String {
        data_of(comment, role)
            .value::<QString>()
            .map(|text| text.to_string())
            .unwrap_or_default()
    }

    #[test]
    fn counts_are_written_in_words_and_left_out_when_there_are_none() {
        assert_eq!(counted("600", "like", "likes"), "600 likes");
        assert_eq!(counted("1", "like", "likes"), "1 like");
        assert_eq!(counted("1.2K", "reply", "replies"), "1.2K replies");
        assert_eq!(counted("", "like", "likes"), "");
        assert_eq!(counted(" 0 ", "like", "likes"), "");
    }

    #[test]
    fn a_comment_gives_qml_its_words_as_they_were_written() {
        let plain = comment("a", "12", "");
        assert_eq!(said(&plain, role::AUTHOR), "@tape-hiss");
        // Nothing is made of what looks like markup: the page draws it
        // as plain text.
        assert_eq!(said(&plain, role::TEXT), "<b>Not bold</b>");
        assert_eq!(said(&plain, role::PUBLISHED), "2 years ago (edited)");
        assert_eq!(said(&plain, role::LIKES), "12 likes");
        assert_eq!(said(&plain, role::REPLIES), "");
        assert_eq!(said(&plain, role::AVATAR), "");
        assert_eq!(data_of(&plain, role::BY_ARTIST), QVariant::from(&false));
        assert_eq!(
            data_of(&comment("artist", "", "1"), role::BY_ARTIST),
            QVariant::from(&true)
        );
        assert_eq!(said(&comment("b", "", "1"), role::REPLIES), "1 reply");
    }

    #[test]
    fn a_comment_that_comes_round_again_is_listed_once() {
        let listed = vec![comment("a", "", ""), comment("b", "", "")];
        let found = vec![
            comment("b", "", ""),
            comment("c", "", ""),
            comment("c", "", ""),
            comment("d", "", ""),
        ];
        let ids: Vec<_> = fresh(&listed, found)
            .into_iter()
            .map(|comment| comment.id)
            .collect();
        assert_eq!(ids, ["c", "d"]);
        assert!(fresh(&listed, vec![comment("a", "", "")]).is_empty());
    }
}
