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
use std::sync::Arc;

use azmusic_core::{Command, Event};
use azmusic_model::{LikeStatus, Track, TrackId};
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{
    QByteArray, QHash, QHashPair_i32_QByteArray, QList, QModelIndex, QString, QVariant,
};
use tokio::sync::broadcast::error::RecvError;

use crate::context::{self, Context};
use crate::{format, items};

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

        include!("cxx-qt-lib/qlist.h");
        /// A list of role numbers.
        type QList_i32 = cxx_qt_lib::QList<i32>;
    }

    unsafe extern "RustQt" {
        /// Qt's signal that rows hold new values for some roles.
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut QueueModel>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QList_i32,
        );

        /// The index of a row, for telling views which one changed.
        #[inherit]
        fn index(self: &QueueModel, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
    }

    extern "RustQt" {
        /// The play queue. QML reaches it as the singleton `QueueModel` and
        /// uses it as a `ListView` model.
        ///
        /// Each row has the roles `title`, `artists`, `duration` (as text)
        /// and `explicit`, and `saved`, which says how its track stands
        /// with being saved to play offline (`no`, `waiting`, `saving`,
        /// `saved` or `failed`). `currentRow` is the row that is playing,
        /// or -1.
        /// `autoplay` says whether the queue carries on with similar tracks
        /// at its end. `dragRow` is the row being dragged to another
        /// place, or -1; it follows its track when the queue changes
        /// under the drag. QML reads the properties and changes them only
        /// through the functions below.
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element = "QueueModel"]
        #[qml_singleton]
        #[qproperty(f64, current_row, cxx_name = "currentRow")]
        #[qproperty(f64, length)]
        #[qproperty(bool, autoplay)]
        #[qproperty(f64, drag_row, cxx_name = "dragRow")]
        type QueueModel = super::QueueModelRust;

        /// Plays the track on `row`.
        #[qinvokable]
        fn play(self: Pin<&mut QueueModel>, row: i32);

        /// Takes the track on `row` out of the queue.
        #[qinvokable]
        fn remove(self: Pin<&mut QueueModel>, row: i32);

        /// The id of the track on `row`, or nothing for a row that is not
        /// there.
        #[qinvokable]
        #[cxx_name = "trackId"]
        fn track_id(self: &QueueModel, row: i32) -> QString;

        /// The id of the page of the first artist of the track on `row`
        /// who has one, and of its album's; nothing where there is none.
        #[qinvokable]
        #[cxx_name = "artistId"]
        fn artist_id(self: &QueueModel, row: i32) -> QString;
        #[qinvokable]
        #[cxx_name = "albumId"]
        fn album_id(self: &QueueModel, row: i32) -> QString;

        /// How the signed-in user has rated the track on `row`: `liked`,
        /// `disliked`, or nothing.
        #[qinvokable]
        fn rating(self: &QueueModel, row: i32) -> QString;

        /// Plays the track on `row` and then tracks like it, in place of
        /// the queue.
        #[qinvokable]
        #[cxx_name = "startRadio"]
        fn start_radio(self: Pin<&mut QueueModel>, row: i32);

        /// Moves the track on row `from` to row `to`.
        #[qinvokable]
        #[cxx_name = "moveRow"]
        fn move_row(self: Pin<&mut QueueModel>, from: i32, to: i32);

        /// Starts dragging the track on `row` to another place.
        #[qinvokable]
        #[cxx_name = "beginDrag"]
        fn begin_drag(self: Pin<&mut QueueModel>, row: i32);

        /// Ends the drag by putting the dragged track in front of the one
        /// on row `before` as the rows stand now, or at the end when
        /// `before` is the number of rows.
        #[qinvokable]
        #[cxx_name = "dropBefore"]
        fn drop_before(self: Pin<&mut QueueModel>, before: i32);

        /// Ends the drag with nothing moved.
        #[qinvokable]
        #[cxx_name = "cancelDrag"]
        fn cancel_drag(self: Pin<&mut QueueModel>);

        /// Stops and empties the queue.
        #[qinvokable]
        fn clear(self: Pin<&mut QueueModel>);

        /// Turns autoplay on or off.
        #[qinvokable]
        #[cxx_name = "changeAutoplay"]
        fn change_autoplay(self: Pin<&mut QueueModel>, on: bool);

        /// Saves the track on `row` to play offline.
        #[qinvokable]
        #[cxx_name = "saveRow"]
        fn save_row(self: Pin<&mut QueueModel>, row: i32);

        /// Adds the track with this id to the offline playlist with
        /// this id. The track was on `row` when its menu was opened and
        /// is looked for by its id if the rows have changed since: the
        /// list of playlists is a window of its own, open after the menu.
        #[qinvokable]
        #[cxx_name = "addRowToOffline"]
        fn add_row_to_offline(
            self: Pin<&mut QueueModel>,
            row: i32,
            track_id: &QString,
            playlist_id: &QString,
        );

        /// Makes an offline playlist with this title that holds the
        /// track with this id, which was on `row` when its menu was
        /// opened and is looked for by its id if the rows have changed
        /// since.
        #[qinvokable]
        #[cxx_name = "newOfflinePlaylist"]
        fn new_offline_playlist(
            self: Pin<&mut QueueModel>,
            row: i32,
            track_id: &QString,
            title: &QString,
        );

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
    pub(super) const SAVED: i32 = 260;
}

/// Backing data for [`qobject::QueueModel`].
#[derive(Debug)]
pub struct QueueModelRust {
    current_row: f64,
    length: f64,
    autoplay: bool,
    drag_row: f64,
    /// The core's own list, not a copy.
    tracks: Arc<Vec<Track>>,
    /// The row being dragged: `drag_row` as a number to count with.
    dragged: Option<usize>,
    /// How many times the list has been made to match the core's queue.
    shown: u64,
    /// What `shown` was when a move was last asked for.
    move_asked: Option<u64>,
}

impl Default for QueueModelRust {
    fn default() -> Self {
        Self {
            current_row: -1.0,
            length: 0.0,
            autoplay: false,
            drag_row: -1.0,
            tracks: Arc::default(),
            dragged: None,
            shown: 0,
            move_asked: None,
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
    /// The old tracks with others in the place of some that stood
    /// together, as after a shuffle, which mixes what follows the track
    /// that plays, or with a song put in to play next.
    Replaced {
        /// Where the first of them was, and where the others begin.
        at: usize,
        /// How many went.
        gone: usize,
        /// How many came.
        come: usize,
    },
    /// Nothing is where it was at either end: views start again.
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
            replaced(old, new)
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
            replaced(old, new)
        }
    } else {
        replaced(old, new)
    }
}

/// The [`Change`] from `old` to `new` that leaves alone what the two begin
/// and end with. A view that starts again goes back to its first row,
/// away from the track that plays.
fn replaced(old: &[Track], new: &[Track]) -> Change {
    let alike = |(a, b): &(&Track, &Track)| a.id == b.id;
    let at = old.iter().zip(new).take_while(alike).count();
    let (old, new) = (&old[at..], &new[at..]);
    let after = old.iter().rev().zip(new.iter().rev());
    let after = after.take_while(alike).count();
    if at + after == 0 {
        return Change::Reset;
    }
    Change::Replaced {
        at,
        gone: old.len() - after,
        come: new.len() - after,
    }
}

/// The rows of `new` whose words differ from those the same track had
/// before `change`, as runs: the first and the last of each. The same song
/// may be read of two pages that do not put it alike. Rows that only `new`
/// has are left out, and after a reset every row is read again anyway.
fn reworded(old: &[Track], new: &[Track], change: &Change) -> Vec<(i32, i32)> {
    if *change == Change::Reset {
        return Vec::new();
    }
    let was = |row: usize| match *change {
        Change::Removed(at) if row >= at => Some(row + 1),
        Change::Moved { from, to } if row == to => Some(from),
        Change::Moved { from, to } if (from..to).contains(&row) => Some(row + 1),
        Change::Moved { from, to } if row > to && row <= from => Some(row - 1),
        Change::Replaced { at, gone, come } if row >= at + come => Some(row - come + gone),
        Change::Replaced { at, .. } if row >= at => None,
        _ => Some(row),
    };
    items::runs_of(new.iter().enumerate().map(|(row, new)| {
        was(row).and_then(|row| old.get(row)).is_some_and(|old| {
            old.title != new.title
                || old.duration != new.duration
                || old.explicit != new.explicit
                || !old
                    .artists
                    .iter()
                    .map(|artist| &artist.name)
                    .eq(new.artists.iter().map(|artist| &artist.name))
        })
    }))
}

/// Where the track on `row` is after `change`. `None` when it is not in
/// the queue any more, or when the queue changed in a way that does not
/// say where it went.
fn follow(row: usize, change: &Change) -> Option<usize> {
    match *change {
        Change::Same | Change::Appended => Some(row),
        Change::Removed(at) if at == row => None,
        Change::Removed(at) => Some(if at < row { row - 1 } else { row }),
        Change::Moved { from, to } => Some(if row == from {
            to
        } else if from < row && row <= to {
            row - 1
        } else if to <= row && row < from {
            row + 1
        } else {
            row
        }),
        Change::Replaced { at, .. } if row < at => Some(row),
        Change::Replaced { at, gone, come } => (row >= at + gone).then(|| row - gone + come),
        Change::Reset => None,
    }
}

/// The row a track taken from row `from` ends on when it is dropped in
/// front of the one on row `before`, in a queue of `len` tracks; `before`
/// is `len` for the end. `None` when that is where it already is.
fn landing(from: usize, before: usize, len: usize) -> Option<usize> {
    if from >= len {
        return None;
    }
    let before = before.min(len);
    // Taking the track out moves everything behind it up by one.
    let to = if before > from { before - 1 } else { before };
    (to != from).then_some(to)
}

/// The page of the first of a track's artists who has one, or nothing.
fn artist_page(track: &Track) -> String {
    let mut pages = track.artists.iter().filter_map(|artist| artist.id.as_ref());
    pages.next().map(ToString::to_string).unwrap_or_default()
}

/// The page of a track's album, or nothing.
fn album_page(track: &Track) -> String {
    let page = track.album.as_ref().and_then(|album| album.id.as_ref());
    page.map(ToString::to_string).unwrap_or_default()
}

/// The name QML uses for a rating.
fn rating_name(like: LikeStatus) -> &'static str {
    match like {
        LikeStatus::Liked => "liked",
        LikeStatus::Disliked => "disliked",
        LikeStatus::Indifferent => "",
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
        // Before anything is read, or a change between the two is missed.
        let mut events = context.app.subscribe();
        self.as_mut()
            .show(context.app.queue(), context.app.snapshot().queue_index);
        self.as_mut()
            .set_autoplay(context.app.settings().playback.autoplay);

        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            loop {
                let queued = match events.recv().await {
                    // A rating is kept with the queued track, which the
                    // row's menu goes by, and changes nothing a row shows.
                    Ok(Event::QueueChanged | Event::Rated { .. }) => {
                        let (tracks, current) =
                            (context.app.queue(), context.app.snapshot().queue_index);
                        qt_thread.queue(move |model| model.show(tracks, current))
                    }
                    Ok(Event::SettingsChanged) => {
                        let autoplay = context.app.settings().playback.autoplay;
                        qt_thread.queue(move |model| model.set_autoplay(autoplay))
                    }
                    Ok(Event::SaveChanged { tracks, .. }) => {
                        qt_thread.queue(move |model| model.saved_changed(Some(&tracks)))
                    }
                    // Some events were missed, so start again from the truth.
                    Err(RecvError::Lagged(_)) => {
                        let (tracks, current) =
                            (context.app.queue(), context.app.snapshot().queue_index);
                        let autoplay = context.app.settings().playback.autoplay;
                        qt_thread.queue(move |mut model| {
                            model.as_mut().show(tracks, current);
                            model.as_mut().saved_changed(None);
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
    fn show(mut self: Pin<&mut Self>, tracks: Arc<Vec<Track>>, current: Option<usize>) {
        let root = QModelIndex::default();
        let old_len = self.tracks.len();
        // The same list has the same words too.
        let (change, reworded) = if Arc::ptr_eq(&self.tracks, &tracks) {
            (Change::Same, Vec::new())
        } else {
            let change = change(&self.tracks, &tracks);
            let reworded = reworded(&self.tracks, &tracks, &change);
            (change, reworded)
        };
        // A drag in progress goes on with the track it started with,
        // wherever that is now, and ends if the track is gone.
        let dragged = self.dragged.and_then(|row| follow(row, &change));
        let many = matches!(change, Change::Replaced { .. } | Change::Reset);
        // SAFETY (all blocks): each begin is paired with its end around the
        // change it announces, on the Qt thread, with the rows that change,
        // as QAbstractItemModel requires.
        match change {
            // The new list all the same, so that the old one can go.
            Change::Same => self.as_mut().rust_mut().tracks = tracks,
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
            Change::Replaced { at, gone, come } => {
                if gone > 0 {
                    let left = [&tracks[..at], &tracks[at + come..]].concat();
                    let last = qt_row(at + gone - 1);
                    unsafe {
                        self.as_mut().begin_remove_rows(&root, qt_row(at), last);
                    }
                    self.as_mut().rust_mut().tracks = Arc::new(left);
                    unsafe { self.as_mut().end_remove_rows() };
                }
                if come > 0 {
                    let last = qt_row(at + come - 1);
                    unsafe {
                        self.as_mut().begin_insert_rows(&root, qt_row(at), last);
                    }
                    self.as_mut().rust_mut().tracks = tracks;
                    unsafe { self.as_mut().end_insert_rows() };
                }
            }
            Change::Reset => {
                unsafe { self.as_mut().begin_reset_model() };
                self.as_mut().rust_mut().tracks = tracks;
                unsafe { self.as_mut().end_reset_model() };
            }
        }
        let mut roles = QList::<i32>::default();
        for role in [role::TITLE, role::ARTISTS, role::DURATION, role::EXPLICIT] {
            roles.append(role);
        }
        self.as_mut().rows_changed(&reworded, &roles);
        self.as_mut().rust_mut().shown += 1;
        self.as_mut().drag(dragged);
        let length = qml_number(self.tracks.len());
        self.as_mut().set_length(length);
        self.as_mut()
            .set_current_row(current.map_or(-1.0, qml_number));
        if many {
            // Said though the number may be the same: a list whose rows
            // went or that started again is not where it was, and brings
            // the track that plays back into view on this.
            self.current_row_changed();
        }
    }

    /// Tells views that the saved state of these tracks changed, or, with
    /// none named, that any track's may have: on the rows that hold them.
    /// The rows keep nothing of it: it is read from the core when a view
    /// asks.
    fn saved_changed(self: Pin<&mut Self>, tracks: Option<&[TrackId]>) {
        let mut roles = QList::<i32>::default();
        roles.append(role::SAVED);
        let runs = items::runs_showing(self.tracks.iter().map(Some), tracks);
        self.rows_changed(&runs, &roles);
    }

    /// Tells views that these roles changed on these runs of rows.
    fn rows_changed(mut self: Pin<&mut Self>, runs: &[(i32, i32)], roles: &QList<i32>) {
        for &(first, last) in runs {
            let first = self.index(first, 0, &QModelIndex::default());
            let last = self.index(last, 0, &QModelIndex::default());
            self.as_mut().data_changed(&first, &last, roles);
        }
    }

    /// The track on a row, if there is such a row.
    fn track_at(&self, row: i32) -> Option<&Track> {
        self.tracks.get(usize::try_from(row).ok()?)
    }

    /// Saves a row. See the bridge declaration.
    pub fn save_row(self: Pin<&mut Self>, row: i32) {
        let track = self.track_at(row).cloned();
        items::send_if(items::save_command(track.into_iter().collect()));
    }

    /// Adds a row to an offline playlist. See the bridge declaration.
    pub fn add_row_to_offline(
        self: Pin<&mut Self>,
        row: i32,
        track_id: &QString,
        playlist_id: &QString,
    ) {
        let track =
            items::track_named(self.tracks.iter().map(Some), row, &track_id.to_string()).cloned();
        items::send_if(items::offline_add_command(
            &playlist_id.to_string(),
            track.into_iter().collect(),
        ));
    }

    /// Makes an offline playlist of a row. See the bridge declaration.
    pub fn new_offline_playlist(
        self: Pin<&mut Self>,
        row: i32,
        track_id: &QString,
        title: &QString,
    ) {
        let track = items::track_named(self.tracks.iter().map(Some), row, &track_id.to_string());
        let Some(track) = track.cloned() else {
            tracing::warn!("the song to start an offline playlist with has left the queue");
            return;
        };
        items::send_if(items::offline_new_command(&title.to_string(), vec![track]));
    }

    /// Notes which row is being dragged, if any.
    fn drag(mut self: Pin<&mut Self>, row: Option<usize>) {
        self.as_mut().rust_mut().dragged = row;
        self.set_drag_row(row.map_or(-1.0, qml_number));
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

    /// The id of a row's track. See the bridge declaration.
    pub fn track_id(&self, row: i32) -> QString {
        QString::from(
            self.track_at(row)
                .map(|t| t.id.to_string())
                .unwrap_or_default(),
        )
    }

    /// The page of a row's artist. See the bridge declaration.
    pub fn artist_id(&self, row: i32) -> QString {
        QString::from(self.track_at(row).map(artist_page).unwrap_or_default())
    }

    /// The page of a row's album. See the bridge declaration.
    pub fn album_id(&self, row: i32) -> QString {
        QString::from(self.track_at(row).map(album_page).unwrap_or_default())
    }

    /// How a row's track is rated. See the bridge declaration.
    pub fn rating(&self, row: i32) -> QString {
        QString::from(self.track_at(row).map_or("", |t| rating_name(t.like)))
    }

    /// Starts a radio from a row. See the bridge declaration.
    pub fn start_radio(self: Pin<&mut Self>, row: i32) {
        if let Some((context, track)) = context::get().zip(self.track_at(row).cloned()) {
            Self::send(context, Command::StartRadio(track));
        }
    }

    /// Moves a row. See the bridge declaration.
    pub fn move_row(mut self: Pin<&mut Self>, from: i32, to: i32) {
        let Some(context) = context::get() else {
            return;
        };
        let row = |row: i32| {
            usize::try_from(row)
                .ok()
                .filter(|row| *row < self.tracks.len())
        };
        let (Some(from), Some(to)) = (row(from), row(to)) else {
            return;
        };
        // One move at a time. Rows are named by their place, and until
        // the list shows the last move those places are not the core's:
        // a second press of a held key would name another track.
        // A move the core would refuse (past the last row) changes
        // nothing, so the list would never show it and every later move
        // would wait for it.
        let rows = self.tracks.len();
        if from == to || from >= rows || to >= rows || self.move_asked == Some(self.shown) {
            return;
        }
        let shown = self.shown;
        self.as_mut().rust_mut().move_asked = Some(shown);
        Self::send(context, Command::MoveInQueue { from, to });
    }

    /// Starts a drag. See the bridge declaration.
    pub fn begin_drag(self: Pin<&mut Self>, row: i32) {
        let row = usize::try_from(row)
            .ok()
            .filter(|row| *row < self.tracks.len());
        self.drag(row);
    }

    /// Ends a drag with a move. See the bridge declaration.
    pub fn drop_before(mut self: Pin<&mut Self>, before: i32) {
        let landing = self
            .dragged
            .zip(usize::try_from(before).ok())
            .and_then(|(from, before)| Some((from, landing(from, before, self.tracks.len())?)));
        self.as_mut().drag(None);
        if let Some((from, to)) = landing {
            self.move_row(qt_row(from), qt_row(to));
        }
    }

    /// Ends a drag with nothing moved. See the bridge declaration.
    pub fn cancel_drag(self: Pin<&mut Self>) {
        self.drag(None);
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
            role::SAVED => QVariant::from(&QString::from(items::saved_now(&track.id))),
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
            (role::SAVED, "saved"),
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
    use azmusic_model::{AlbumId, AlbumRef, ArtistId, ArtistRef, Artwork};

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
        assert_eq!(change(&["a", "b"], &["c"]), Change::Reset);
        assert_eq!(change(&["a", "b"], &[]), Change::Reset);
        let replaced = |at, gone, come| Change::Replaced { at, gone, come };
        assert_eq!(
            change(&["a", "b", "c"], &["a", "b", "x"]),
            replaced(2, 1, 1)
        );
        assert_eq!(change(&["a", "b", "c"], &["a"]), replaced(1, 2, 0));
    }

    /// A list that is told to start again goes to its top. Shuffling, and
    /// putting a song in to play next, leave the track that plays and
    /// what came before it where they were, and the list with them.
    #[test]
    fn a_shuffle_and_a_song_played_next_leave_the_rows_before_them() {
        let change = |old: &[&str], new: &[&str]| change(&tracks(old), &tracks(new));
        let replaced = |at, gone, come| Change::Replaced { at, gone, come };
        let queue = ["a", "b", "c", "d", "e", "f"];
        // "b" plays.
        assert_eq!(
            change(&queue, &["a", "b", "f", "d", "c", "e"]),
            replaced(2, 4, 4)
        );
        assert_eq!(
            change(&queue, &["a", "b", "x", "c", "d", "e", "f"]),
            replaced(2, 0, 1)
        );
        assert_eq!(change(&["a", "b"], &["x", "a", "b"]), replaced(0, 0, 1));
    }

    /// Whatever the queue becomes, a view that does as it is told has the
    /// same rows, and a drag and the words of a row go by the same tracks.
    #[test]
    fn a_view_that_follows_a_change_has_the_new_rows() {
        let mut queues = vec![Vec::new()];
        for from in 0.. {
            let queue: &Vec<&str> = &queues[from];
            if queue.len() == 4 {
                break;
            }
            let longer = ["a", "b", "c"].map(|name| [queue.as_slice(), &[name]].concat());
            queues.extend(longer);
        }
        for (old, new) in queues
            .iter()
            .flat_map(|old| queues.iter().map(move |new| (old, new)))
        {
            let change = change(&tracks(old), &tracks(new));
            let mut view = old.clone();
            match change {
                Change::Same => {}
                Change::Appended => view.extend_from_slice(&new[old.len()..]),
                Change::Removed(at) => drop(view.remove(at)),
                Change::Moved { from, to } => {
                    let moved = view.remove(from);
                    view.insert(to, moved);
                }
                Change::Replaced { at, gone, come } => {
                    view.splice(at..at + gone, new[at..at + come].iter().copied());
                }
                Change::Reset => view.clone_from(new),
            }
            assert_eq!(&view, new, "{change:?} from {old:?}");
            for (row, name) in old.iter().enumerate() {
                if let Some(now) = follow(row, &change) {
                    assert_eq!(new.get(now), Some(name), "{change:?} from {old:?}");
                }
            }
            assert_eq!(reworded(&tracks(old), &tracks(new), &change), []);
        }
    }

    #[test]
    fn a_row_that_reads_otherwise_is_told_of() {
        let old = tracks(&["a", "b", "c", "d", "e", "f"]);
        // What no row shows is no change to one, nor is a row that is new.
        let mut new = tracks(&["a", "b", "c", "d", "e", "f", "g"]);
        new[0].like = LikeStatus::Liked;
        assert_eq!(reworded(&old, &new, &Change::Appended), []);
        assert_eq!(reworded(&old, &[], &Change::Reset), []);

        let artist = |name: &str| azmusic_model::ArtistRef {
            id: None,
            name: name.to_owned(),
        };
        new[0].title = "A".to_owned();
        new[1].duration = Some(std::time::Duration::from_secs(60));
        new[3].explicit = true;
        new[5].artists = vec![artist("one")];
        assert_eq!(change(&old, &new), Change::Appended);
        assert_eq!(
            reworded(&old, &new, &Change::Appended),
            [(0, 1), (3, 3), (5, 5)]
        );

        let mut old = new.clone();
        old[5].artists = vec![artist("one"), artist("two")];
        assert_eq!(change(&old, &new), Change::Same);
        assert_eq!(reworded(&old, &new, &Change::Same), [(5, 5)]);
    }

    /// Another page may hold the same songs but one, or have one of them
    /// elsewhere, and word them otherwise as well.
    #[test]
    fn a_row_that_reads_otherwise_is_told_of_where_one_went_or_moved() {
        for (before, after) in [("abcde", "acde"), ("abcde", "acdbe"), ("abcde", "adbce")] {
            let named = |names: &str| {
                let names: Vec<String> = names.chars().map(String::from).collect();
                tracks(&names.iter().map(String::as_str).collect::<Vec<_>>())
            };
            let (old, same) = (named(before), named(after));
            let change = change(&old, &same);
            assert_ne!(change, Change::Reset);
            assert_eq!(reworded(&old, &same, &change), [], "{after}");
            for row in 0..same.len() {
                let mut new = same.clone();
                new[row].title = "other words".to_owned();
                let told = i32::try_from(row).unwrap();
                assert_eq!(reworded(&old, &new, &change), [(told, told)], "{after}");
            }
        }
    }

    #[test]
    fn a_rows_menu_is_told_where_its_song_leads_and_how_it_is_rated() {
        let provider = || azmusic_model::ProviderId::new("fake").expect("valid");
        let mut track = tracks(&["a"]).remove(0);
        assert_eq!(artist_page(&track), "", "nobody named");
        assert_eq!(album_page(&track), "");
        track.artists = vec![
            ArtistRef {
                id: None,
                name: "A guest".to_owned(),
            },
            ArtistRef {
                id: Some(ArtistId::new(provider(), "band").expect("valid")),
                name: "The band".to_owned(),
            },
        ];
        track.album = Some(AlbumRef {
            id: Some(AlbumId::new(provider(), "record").expect("valid")),
            title: "The record".to_owned(),
        });
        assert_eq!(artist_page(&track), "fake:band", "the first with a page");
        assert_eq!(album_page(&track), "fake:record");
        let names = [
            LikeStatus::Liked,
            LikeStatus::Disliked,
            LikeStatus::Indifferent,
        ]
        .map(rating_name);
        assert_eq!(names, ["liked", "disliked", ""]);
    }

    #[test]
    fn a_dragged_row_follows_its_track() {
        assert_eq!(follow(2, &Change::Same), Some(2));
        // Radio adding to the end leaves every row where it was.
        assert_eq!(follow(2, &Change::Appended), Some(2));
        assert_eq!(follow(2, &Change::Removed(0)), Some(1));
        assert_eq!(follow(2, &Change::Removed(3)), Some(2));
        // The dragged track itself went: nothing is left to drop.
        assert_eq!(follow(2, &Change::Removed(2)), None);
        assert_eq!(follow(2, &Change::Reset), None);
        let moved = |from, to| Change::Moved { from, to };
        assert_eq!(follow(2, &moved(2, 0)), Some(0));
        assert_eq!(follow(2, &moved(2, 5)), Some(5));
        // A track from in front of it going behind it, and the reverse.
        assert_eq!(follow(2, &moved(0, 4)), Some(1));
        assert_eq!(follow(2, &moved(0, 2)), Some(1));
        assert_eq!(follow(2, &moved(4, 0)), Some(3));
        assert_eq!(follow(2, &moved(4, 2)), Some(3));
        // Moves that do not cross it.
        assert_eq!(follow(2, &moved(0, 1)), Some(2));
        assert_eq!(follow(2, &moved(3, 5)), Some(2));
        assert_eq!(follow(2, &moved(5, 3)), Some(2));
    }

    #[test]
    fn a_dragged_row_follows_what_the_list_was_told() {
        // Whatever one change does to the queue, the row `follow` gives
        // holds the track the drag began with.
        let old = ["a", "b", "c", "d", "e"];
        let cases: [&[&str]; 6] = [
            &["a", "b", "c", "d", "e", "f"],
            &["b", "c", "d", "e"],
            &["a", "b", "d", "e"],
            &["c", "a", "b", "d", "e"],
            &["b", "c", "d", "a", "e"],
            &["a", "e", "b", "c", "d"],
        ];
        for new in cases {
            let change = change(&tracks(&old), &tracks(new));
            for (row, name) in old.iter().enumerate() {
                let place = follow(row, &change);
                assert_eq!(
                    place,
                    new.iter().position(|other| other == name),
                    "{name} from {old:?} to {new:?}"
                );
            }
        }
    }

    #[test]
    fn a_drop_names_the_row_the_track_ends_on() {
        // In front of itself or of the next row: it stays.
        assert_eq!(landing(2, 2, 5), None);
        assert_eq!(landing(2, 3, 5), None);
        assert_eq!(landing(2, 0, 5), Some(0));
        assert_eq!(landing(2, 1, 5), Some(1));
        assert_eq!(landing(2, 4, 5), Some(3));
        // The end, and anything past it.
        assert_eq!(landing(2, 5, 5), Some(4));
        assert_eq!(landing(2, 9, 5), Some(4));
        assert_eq!(landing(4, 5, 5), None);
        assert_eq!(landing(0, 1, 1), None);
        // No such row to drag.
        assert_eq!(landing(5, 0, 5), None);
        assert_eq!(landing(0, 0, 0), None);
    }
}
