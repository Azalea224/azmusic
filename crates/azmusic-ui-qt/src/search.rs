// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The search results list.
//!
//! [`qobject::SearchModel`] is a Qt list model, so a QML `ListView` only
//! creates rows for the tracks on screen however long the list is.

// The CXX bridge declares foreign C++ types, which needs `unsafe` blocks.
#![allow(unsafe_code)]
// `QAbstractListModel` is an opaque C++ type and cannot derive `Debug`.
#![allow(missing_debug_implementations)]

use std::pin::Pin;

use azmusic_core::Command;
use azmusic_model::{SearchQuery, Track};
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant};

use crate::{context, format};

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
        /// The tracks found by the last search. QML reaches it as the
        /// singleton `SearchModel` and uses it as a `ListView` model.
        ///
        /// Each row has the roles `title`, `artists`, `duration` (as text)
        /// and `explicit`. QML reads the properties and changes them only
        /// through `search`.
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element = "SearchModel"]
        #[qml_singleton]
        #[qproperty(QString, query)]
        #[qproperty(bool, busy)]
        #[qproperty(QString, error)]
        type SearchModel = super::SearchModelRust;

        /// Starts a search. Results replace the list when they arrive; an
        /// empty query clears it.
        #[qinvokable]
        fn search(self: Pin<&mut SearchModel>, text: &QString);

        /// Plays the track on `row`, with the rest of the results as the
        /// queue.
        #[qinvokable]
        fn play(self: Pin<&mut SearchModel>, row: i32);

        /// Puts the track on `row` in the queue, right after the one that
        /// is playing.
        #[qinvokable]
        #[cxx_name = "playNext"]
        fn play_next(self: Pin<&mut SearchModel>, row: i32);

        /// Adds the track on `row` to the end of the queue.
        #[qinvokable]
        fn enqueue(self: Pin<&mut SearchModel>, row: i32);

        /// Plays the track on `row`, followed by tracks like it.
        #[qinvokable]
        #[cxx_name = "startRadio"]
        fn start_radio(self: Pin<&mut SearchModel>, row: i32);

        #[qinvokable]
        #[cxx_override]
        fn data(self: &SearchModel, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &SearchModel) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &SearchModel, parent: &QModelIndex) -> i32;

        #[inherit]
        #[cxx_name = "beginResetModel"]
        unsafe fn begin_reset_model(self: Pin<&mut SearchModel>);

        #[inherit]
        #[cxx_name = "endResetModel"]
        unsafe fn end_reset_model(self: Pin<&mut SearchModel>);
    }

    impl cxx_qt::Threading for SearchModel {}
}

/// Role numbers. Qt reserves everything below `Qt::UserRole` (256).
mod role {
    pub(super) const TITLE: i32 = 256;
    pub(super) const ARTISTS: i32 = 257;
    pub(super) const DURATION: i32 = 258;
    pub(super) const EXPLICIT: i32 = 259;
}

/// Backing data for [`qobject::SearchModel`].
#[derive(Debug, Default)]
pub struct SearchModelRust {
    query: QString,
    busy: bool,
    error: QString,
    tracks: Vec<Track>,
    /// Counts searches, so a slow answer to an old query cannot overwrite a
    /// newer one.
    generation: u64,
}

impl qobject::SearchModel {
    /// Starts a search. See the bridge declaration.
    pub fn search(mut self: Pin<&mut Self>, text: &QString) {
        let text = text.to_string().trim().to_owned();
        let generation = self.generation + 1;
        self.as_mut().rust_mut().generation = generation;
        self.as_mut().set_query(QString::from(text.as_str()));
        self.as_mut().set_error(QString::default());

        if text.is_empty() {
            self.as_mut().replace(Vec::new());
            self.as_mut().set_busy(false);
            return;
        }
        let Some(context) = context::get() else {
            return;
        };

        self.as_mut().set_busy(true);
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            let result = context
                .app
                .search(&context.provider, &SearchQuery::new(text))
                .await;
            // The closure runs on the Qt thread. Queuing fails only if the
            // model is gone, in which case there is nobody to tell.
            let _ = qt_thread.queue(move |mut model| {
                if model.generation != generation {
                    return;
                }
                match result {
                    Ok(results) => model.as_mut().replace(results.tracks().cloned().collect()),
                    Err(error) => {
                        tracing::warn!(%error, "search failed");
                        model.as_mut().replace(Vec::new());
                        model.as_mut().set_error(QString::from(error.to_string()));
                    }
                }
                model.as_mut().set_busy(false);
            });
        });
    }

    /// Plays a row. See the bridge declaration.
    pub fn play(self: Pin<&mut Self>, row: i32) {
        let Ok(start) = usize::try_from(row) else {
            return;
        };
        if start >= self.tracks.len() {
            return;
        }
        let Some(context) = context::get() else {
            return;
        };
        let tracks = self.tracks.clone();
        context.runtime.spawn(async move {
            // Failures reach the interface as an `Event::Error` from the
            // core, so they are only logged here.
            if let Err(error) = context
                .app
                .dispatch(Command::PlayTracks { tracks, start })
                .await
            {
                tracing::warn!(%error, "could not start playback");
            }
        });
    }

    /// Sends the core a command about the track on `row`, if there is one.
    fn send_for_row(&self, row: i32, command: fn(Track) -> Command) {
        let track = usize::try_from(row)
            .ok()
            .and_then(|row| self.tracks.get(row));
        let (Some(track), Some(context)) = (track, context::get()) else {
            return;
        };
        let command = command(track.clone());
        context.runtime.spawn(async move {
            // Failures reach the interface as an `Event::Error` from the
            // core, so they are only logged here.
            if let Err(error) = context.app.dispatch(command).await {
                tracing::warn!(%error, "command failed");
            }
        });
    }

    /// Queues a row to play next. See the bridge declaration.
    pub fn play_next(self: Pin<&mut Self>, row: i32) {
        self.send_for_row(row, Command::PlayNext);
    }

    /// Adds a row to the end of the queue. See the bridge declaration.
    pub fn enqueue(self: Pin<&mut Self>, row: i32) {
        self.send_for_row(row, |track| Command::Enqueue(vec![track]));
    }

    /// Starts a radio from a row. See the bridge declaration.
    pub fn start_radio(self: Pin<&mut Self>, row: i32) {
        self.send_for_row(row, Command::StartRadio);
    }

    /// Swaps the whole list, telling attached views to rebuild.
    fn replace(mut self: Pin<&mut Self>, tracks: Vec<Track>) {
        // SAFETY: begin and end are called as a pair around the change, on
        // the Qt thread, as QAbstractItemModel requires.
        unsafe { self.as_mut().begin_reset_model() };
        self.as_mut().rust_mut().tracks = tracks;
        unsafe { self.as_mut().end_reset_model() };
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let track = usize::try_from(index.row())
            .ok()
            .and_then(|row| self.tracks.get(row));
        let Some(track) = track else {
            return QVariant::default();
        };
        match role {
            role::TITLE => QVariant::from(&QString::from(track.title.as_str())),
            role::ARTISTS => QVariant::from(&QString::from(track.artist_line())),
            role::DURATION => {
                let text = track.duration.map(format::clock).unwrap_or_default();
                QVariant::from(&QString::from(text))
            }
            role::EXPLICIT => QVariant::from(&track.explicit),
            _ => QVariant::default(),
        }
    }

    fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        let mut roles = QHash::<QHashPair_i32_QByteArray>::default();
        for (role, name) in [
            (role::TITLE, "title"),
            (role::ARTISTS, "artists"),
            (role::DURATION, "duration"),
            (role::EXPLICIT, "explicit"),
        ] {
            roles.insert_clone(&role, &QByteArray::from(name));
        }
        roles
    }

    fn row_count(&self, _parent: &QModelIndex) -> i32 {
        i32::try_from(self.tracks.len()).unwrap_or(i32::MAX)
    }
}
