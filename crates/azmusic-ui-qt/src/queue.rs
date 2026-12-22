// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The play queue, as a list.
//!
//! [`qobject::QueueModel`] is a Qt list model over the core's queue. It
//! follows the core's events and tells attached views exactly what changed
//! where it can (tracks added at the end, one track removed), so a list the
//! user has scrolled stays where it is while music plays.

// The CXX bridge declares foreign C++ types, which needs `unsafe` blocks.
#![allow(unsafe_code)]
// `QAbstractListModel` is an opaque C++ type and cannot derive `Debug`.
#![allow(missing_debug_implementations)]

use std::pin::Pin;

use azmusic_core::{Command, Event};
use azmusic_model::Track;
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant};
use tokio::sync::broadcast::error::RecvError;

use crate::context::{self, Context};
use crate::format;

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
        /// The play queue. QML reaches it as the singleton `QueueModel` and
        /// uses it as a `ListView` model.
        ///
        /// Each row has the roles `title`, `artists`, `duration` (as text)
        /// and `explicit`. `currentRow` is the row that is playing, or -1.
        /// `autoplay` says whether the queue carries on with similar tracks
        /// at its end. QML reads the properties and changes them only
        /// through the functions below.
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element = "QueueModel"]
        #[qml_singleton]
        #[qproperty(f64, current_row, cxx_name = "currentRow")]
        #[qproperty(f64, length)]
        #[qproperty(bool, autoplay)]
        type QueueModel = super::QueueModelRust;

        /// Plays the track on `row`.
        #[qinvokable]
        fn play(self: Pin<&mut QueueModel>, row: i32);

        /// Takes the track on `row` out of the queue.
        #[qinvokable]
        fn remove(self: Pin<&mut QueueModel>, row: i32);

        /// Moves the track on row `from` to row `to`.
        #[qinvokable]
        #[cxx_name = "moveRow"]
        fn move_row(self: Pin<&mut QueueModel>, from: i32, to: i32);

        /// Stops and empties the queue.
        #[qinvokable]
        fn clear(self: Pin<&mut QueueModel>);

        /// Turns autoplay on or off.
        #[qinvokable]
        #[cxx_name = "changeAutoplay"]
        fn change_autoplay(self: Pin<&mut QueueModel>, on: bool);

        #[qinvokable]
        #[cxx_override]
        fn data(self: &QueueModel, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &QueueModel) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &QueueModel, parent: &QModelIndex) -> i32;

        #[inherit]
        #[cxx_name = "beginResetModel"]
        unsafe fn begin_reset_model(self: Pin<&mut QueueModel>);

        #[inherit]
        #[cxx_name = "endResetModel"]
        unsafe fn end_reset_model(self: Pin<&mut QueueModel>);

        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut QueueModel>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );

        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut QueueModel>);

        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut QueueModel>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );

        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut QueueModel>);

        #[inherit]
        #[cxx_name = "beginMoveRows"]
        unsafe fn begin_move_rows(
            self: Pin<&mut QueueModel>,
            source_parent: &QModelIndex,
            first: i32,
            last: i32,
            destination_parent: &QModelIndex,
            destination: i32,
        ) -> bool;

        #[inherit]
        #[cxx_name = "endMoveRows"]
        unsafe fn end_move_rows(self: Pin<&mut QueueModel>);
    }

    impl cxx_qt::Threading for QueueModel {}
    impl cxx_qt::Initialize for QueueModel {}
}

/// Role numbers. Qt reserves everything below `Qt::UserRole` (256).
mod role {
    pub(super) const TITLE: i32 = 256;
    pub(super) const ARTISTS: i32 = 257;
    pub(super) const DURATION: i32 = 258;
    pub(super) const EXPLICIT: i32 = 259;
}

/// Backing data for [`qobject::QueueModel`].
#[derive(Debug)]
pub struct QueueModelRust {
    current_row: f64,
    length: f64,
    autoplay: bool,
    tracks: Vec<Track>,
}

impl Default for QueueModelRust {
    fn default() -> Self {
        Self {
            current_row: -1.0,
            length: 0.0,
            autoplay: false,
            tracks: Vec::new(),
        }
    }
}

/// How one version of the queue differs from the one before, in the terms
/// a Qt view can be told about.
#[derive(Debug, PartialEq, Eq)]
enum Change {
    /// The same tracks in the same order.
    Same,
    /// The old tracks, then more.
    Appended,
    /// The old tracks without the one at this position.
    Removed(usize),
    /// The old tracks with one of them somewhere else.
    Moved {
        /// Where it was.
        from: usize,
        /// Where it is now.
        to: usize,
    },
    /// Anything else: views start again.
    Reset,
}

/// Works out the [`Change`] from `old` to `new`, comparing track ids.
fn change(old: &[Track], new: &[Track]) -> Change {
    let same = |a: &[Track], b: &[Track]| a.iter().map(|t| &t.id).eq(b.iter().map(|t| &t.id));
    if same(old, new) {
        Change::Same
    } else if new.len() > old.len() && same(old, &new[..old.len()]) {
        Change::Appended
    } else if old.len() == new.len() + 1 {
        let at = old
            .iter()
            .zip(new)
            .position(|(a, b)| a.id != b.id)
            .unwrap_or(new.len());
        if same(&old[at + 1..], &new[at..]) {
            Change::Removed(at)
        } else {
            Change::Reset
        }
    } else if old.len() == new.len() {
        // One track moved if, between the first and the last row that
        // differ, the rest only shifted by one.
        let differs = |index: &usize| old[*index].id != new[*index].id;
        let first = (0..old.len()).find(differs).unwrap_or(0);
        let last = (0..old.len()).rfind(differs).unwrap_or(0);
        if old[first].id == new[last].id && same(&old[first + 1..=last], &new[first..last]) {
            Change::Moved {
                from: first,
                to: last,
            }
        } else if old[last].id == new[first].id && same(&old[first..last], &new[first + 1..=last]) {
            Change::Moved {
                from: last,
                to: first,
            }
        } else {
            Change::Reset
        }
    } else {
        Change::Reset
    }
}

/// A row number as Qt counts them.
fn qt_row(row: usize) -> i32 {
    i32::try_from(row).unwrap_or(i32::MAX)
}

/// A count as QML counts: rows and positions are far below the range where
/// a float stops being exact.
#[allow(clippy::cast_precision_loss)]
fn qml_number(count: usize) -> f64 {
    count as f64
}

impl cxx_qt::Initialize for qobject::QueueModel {
    /// Shows the queue as it is, then follows the core's events for as long
    /// as the object lives.
    fn initialize(mut self: Pin<&mut Self>) {
        let Some(context) = context::get() else {
            return;
        };
        self.as_mut()
            .show(context.app.queue(), context.app.snapshot().queue_index);
        self.as_mut()
            .set_autoplay(context.app.settings().playback.autoplay);

        let qt_thread = self.qt_thread();
        let mut events = context.app.subscribe();
        context.runtime.spawn(async move {
            loop {
                let queued = match events.recv().await {
                    Ok(Event::QueueChanged) => {
                        let (tracks, current) =
                            (context.app.queue(), context.app.snapshot().queue_index);
                        qt_thread.queue(move |model| model.show(tracks, current))
                    }
                    Ok(Event::SettingsChanged) => {
                        let autoplay = context.app.settings().playback.autoplay;
                        qt_thread.queue(move |model| model.set_autoplay(autoplay))
                    }
                    // Some events were missed, so start again from the truth.
                    Err(RecvError::Lagged(_)) => {
                        let (tracks, current) =
                            (context.app.queue(), context.app.snapshot().queue_index);
                        let autoplay = context.app.settings().playback.autoplay;
                        qt_thread.queue(move |mut model| {
                            model.as_mut().show(tracks, current);
                            model.set_autoplay(autoplay);
                        })
                    }
                    Ok(_) => Ok(()),
                    Err(RecvError::Closed) => break,
                };
                // Queuing fails once the object is destroyed.
                if queued.is_err() {
                    break;
                }
            }
        });
    }
}

impl qobject::QueueModel {
    /// Makes the list match the core's queue, telling attached views as
    /// little as explains the difference.
    fn show(mut self: Pin<&mut Self>, tracks: Vec<Track>, current: Option<usize>) {
        let root = QModelIndex::default();
        let old_len = self.tracks.len();
        // SAFETY (all blocks): each begin is paired with its end around the
        // change it announces, on the Qt thread, with the rows that change,
        // as QAbstractItemModel requires.
        match change(&self.tracks, &tracks) {
            Change::Same => {}
            Change::Appended => {
                unsafe {
                    self.as_mut().begin_insert_rows(
                        &root,
                        qt_row(old_len),
                        qt_row(tracks.len() - 1),
                    );
                }
                self.as_mut().rust_mut().tracks = tracks;
                unsafe { self.as_mut().end_insert_rows() };
            }
            Change::Removed(at) => {
                unsafe {
                    self.as_mut()
                        .begin_remove_rows(&root, qt_row(at), qt_row(at));
                }
                self.as_mut().rust_mut().tracks = tracks;
                unsafe { self.as_mut().end_remove_rows() };
            }
            Change::Moved { from, to } => {
                // Qt names the row the moved one goes in front of, counted
                // before the move.
                let before = if to > from { to + 1 } else { to };
                let moving = unsafe {
                    self.as_mut().begin_move_rows(
                        &root,
                        qt_row(from),
                        qt_row(from),
                        &root,
                        qt_row(before),
                    )
                };
                if moving {
                    self.as_mut().rust_mut().tracks = tracks;
                    unsafe { self.as_mut().end_move_rows() };
                } else {
                    unsafe { self.as_mut().begin_reset_model() };
                    self.as_mut().rust_mut().tracks = tracks;
                    unsafe { self.as_mut().end_reset_model() };
                }
            }
            Change::Reset => {
                unsafe { self.as_mut().begin_reset_model() };
                self.as_mut().rust_mut().tracks = tracks;
                unsafe { self.as_mut().end_reset_model() };
            }
        }
        let length = qml_number(self.tracks.len());
        self.as_mut().set_length(length);
        self.set_current_row(current.map_or(-1.0, qml_number));
    }

    /// Sends a command to the core without blocking the Qt thread.
    fn send(context: &'static Context, command: Command) {
        context.runtime.spawn(async move {
            // Failures reach the interface as an `Event::Error` from the
            // core, so they are only logged here.
            if let Err(error) = context.app.dispatch(command).await {
                tracing::warn!(%error, "queue command failed");
            }
        });
    }

    /// The command for a row, if the row exists.
    fn for_row(&self, row: i32, command: fn(usize) -> Command) {
        let Some(context) = context::get() else {
            return;
        };
        if let Some(row) = usize::try_from(row)
            .ok()
            .filter(|row| *row < self.tracks.len())
        {
            Self::send(context, command(row));
        }
    }

    /// Plays a row. See the bridge declaration.
    pub fn play(self: Pin<&mut Self>, row: i32) {
        self.for_row(row, Command::JumpTo);
    }

    /// Removes a row. See the bridge declaration.
    pub fn remove(self: Pin<&mut Self>, row: i32) {
        self.for_row(row, Command::RemoveFromQueue);
    }

    /// Moves a row. See the bridge declaration.
    pub fn move_row(self: Pin<&mut Self>, from: i32, to: i32) {
        let Some(context) = context::get() else {
            return;
        };
        let row = |row: i32| {
            usize::try_from(row)
                .ok()
                .filter(|row| *row < self.tracks.len())
        };
        if let (Some(from), Some(to)) = (row(from), row(to)) {
            Self::send(context, Command::MoveInQueue { from, to });
        }
    }

    /// Empties the queue. See the bridge declaration.
    pub fn clear(self: Pin<&mut Self>) {
        if let Some(context) = context::get() {
            Self::send(context, Command::ClearQueue);
        }
    }

    /// Turns autoplay on or off. See the bridge declaration.
    pub fn change_autoplay(self: Pin<&mut Self>, on: bool) {
        if let Some(context) = context::get() {
            Self::send(context, Command::SetAutoplay(on));
        }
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
        qt_row(self.tracks.len())
    }
}

#[cfg(test)]
mod tests {
    use azmusic_model::{Artwork, LikeStatus};

    use super::*;

    fn tracks(ids: &[&str]) -> Vec<Track> {
        ids.iter()
            .map(|raw| Track {
                id: format!("fake:{raw}").parse().expect("valid id"),
                title: (*raw).to_owned(),
                artists: Vec::new(),
                album: None,
                duration: None,
                artwork: Artwork::default(),
                explicit: false,
                like: LikeStatus::Indifferent,
            })
            .collect()
    }

    #[test]
    fn names_the_smallest_change_a_view_can_be_told() {
        let change = |old: &[&str], new: &[&str]| change(&tracks(old), &tracks(new));
        assert_eq!(change(&["a", "b"], &["a", "b"]), Change::Same);
        assert_eq!(change(&[], &[]), Change::Same);
        assert_eq!(change(&["a"], &["a", "b", "c"]), Change::Appended);
        assert_eq!(change(&[], &["a"]), Change::Appended);
        assert_eq!(change(&["a", "b", "c"], &["b", "c"]), Change::Removed(0));
        assert_eq!(change(&["a", "b", "c"], &["a", "c"]), Change::Removed(1));
        assert_eq!(change(&["a", "b", "c"], &["a", "b"]), Change::Removed(2));
        assert_eq!(change(&["a"], &[]), Change::Removed(0));
        // The same track twice: removing either leaves the same list.
        assert_eq!(change(&["a", "a"], &["a"]), Change::Removed(1));
        let moved = |from, to| Change::Moved { from, to };
        assert_eq!(change(&["a", "b"], &["b", "a"]), moved(0, 1));
        assert_eq!(
            change(&["a", "b", "c", "d"], &["a", "d", "b", "c"]),
            moved(3, 1)
        );
        assert_eq!(
            change(&["a", "b", "c", "d"], &["b", "c", "d", "a"]),
            moved(0, 3)
        );
        assert_eq!(
            change(&["a", "b", "c", "d"], &["a", "c", "b", "d"]),
            moved(1, 2)
        );
        assert_eq!(
            change(&["a", "b", "c", "d"], &["d", "c", "b", "a"]),
            Change::Reset
        );
        assert_eq!(change(&["a", "b", "c"], &["a", "b", "x"]), Change::Reset);
        assert_eq!(change(&["a", "b"], &["c"]), Change::Reset);
        assert_eq!(change(&["a", "b", "c"], &["a"]), Change::Reset);
        assert_eq!(change(&["a", "b"], &["x", "a", "b"]), Change::Reset);
    }
}
