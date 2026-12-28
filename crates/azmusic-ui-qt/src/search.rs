// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The search results list.
//!
//! [`qobject::SearchModel`] is a Qt list model, so a QML `ListView` only
//! creates rows for the results on screen however long the list is.

// The CXX bridge declares foreign C++ types, which needs `unsafe` blocks.
#![allow(unsafe_code)]
// `QAbstractListModel` is an opaque C++ type and cannot derive `Debug`.
#![allow(missing_debug_implementations)]

use std::collections::HashMap;
use std::pin::Pin;

use azmusic_core::{Command, Event, Heard};
use azmusic_model::{ProviderId, SearchFilter, SearchQuery, Track, TrackId};
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QHash, QHashPair_i32_QByteArray, QList, QModelIndex, QString, QVariant};

use crate::cards::{Layout, Place, Spot};
use crate::context;
use crate::items::{self, Row};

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
            self: Pin<&mut SearchModel>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QList_i32,
        );

        /// The index of a row, for telling views which one changed.
        #[inherit]
        fn index(self: &SearchModel, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
    }

    extern "RustQt" {
        /// What the last search found. QML reaches it as the singleton
        /// `SearchModel` and uses it as a `ListView` model.
        ///
        /// A row is a track, an album, an artist or a playlist, with the
        /// roles listed at `items::role_names`. `filter` is `all`, `songs`,
        /// `albums`, `artists` or `playlists`. QML reads the properties and
        /// changes them only through `search` and `changeFilter`.
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element = "SearchModel"]
        #[qml_singleton]
        #[qproperty(QString, query)]
        #[qproperty(QString, filter)]
        #[qproperty(bool, busy)]
        #[qproperty(QString, error)]
        type SearchModel = super::SearchModelRust;

        /// Starts a search. Results replace the list when they arrive; an
        /// empty query clears it.
        #[qinvokable]
        fn search(self: Pin<&mut SearchModel>, text: &QString);

        /// Searches again for one kind of result only, or for everything.
        #[qinvokable]
        #[cxx_name = "changeFilter"]
        fn change_filter(self: Pin<&mut SearchModel>, filter: &QString);

        /// Another music source came on show: puts the search of the one
        /// before (`from`, its id) aside and takes up what was last
        /// searched for in the new one (`to`), or nothing, where the user
        /// was in it. The source is asked only if it had not answered
        /// when it was left, or if what it answered may no longer hold.
        #[qinvokable]
        #[cxx_name = "changeSource"]
        fn change_source(self: Pin<&mut SearchModel>, from: &QString, to: &QString);

        /// The results are about to give way to another source's: the
        /// view says where the user is with `notePlace`, before this
        /// returns.
        #[qsignal]
        #[cxx_name = "placeAsked"]
        fn place_asked(self: Pin<&mut SearchModel>);

        /// Where the user is, for `placeAsked`, as `PageModel.notePlace`
        /// takes it.
        #[qinvokable]
        #[cxx_name = "notePlace"]
        fn note_place(
            self: Pin<&mut SearchModel>,
            line: i32,
            past: f64,
            keyboard: i32,
            column: i32,
        );

        /// The results are ones the user was in before: the view goes to
        /// where they were.
        #[qsignal]
        #[cxx_name = "placeFound"]
        fn place_found(
            self: Pin<&mut SearchModel>,
            line: i32,
            past: f64,
            keyboard: i32,
            column: i32,
        );

        /// Plays the track on `row`, with the other tracks listed with it
        /// as the queue. Does nothing on a row that is not a track.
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

        /// Saves the track on `row` to play offline.
        #[qinvokable]
        #[cxx_name = "saveRow"]
        fn save_row(self: Pin<&mut SearchModel>, row: i32);

        /// Adds the track with this id to the offline playlist with
        /// this id. The track was on `row` when its menu was opened and
        /// is looked for by its id if the rows have changed since: the
        /// list of playlists is a window of its own, open after the menu.
        #[qinvokable]
        #[cxx_name = "addRowToOffline"]
        fn add_row_to_offline(
            self: Pin<&mut SearchModel>,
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
            self: Pin<&mut SearchModel>,
            row: i32,
            track_id: &QString,
            title: &QString,
        );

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
    impl cxx_qt::Initialize for SearchModel {}
}

impl cxx_qt::Initialize for qobject::SearchModel {
    /// Follows ratings and changes to playlists for as long as the model
    /// lives, so a row says whether its track is liked, and a playlist of
    /// the user's own keeps its title or goes, without the search being
    /// run again.
    fn initialize(self: Pin<&mut Self>) {
        let Some(context) = context::get() else {
            return;
        };
        let qt_thread = self.qt_thread();
        let mut events = context.app.listen();
        context.runtime.spawn(async move {
            loop {
                let queued = match events.recv().await {
                    Some(Heard::Event(
                        event @ (Event::Rated { .. }
                        | Event::SaveChanged { .. }
                        | Event::PlaylistEdited { title: Some(_), .. }
                        | Event::PlaylistDeleted(_)
                        | Event::AccountChanged(_)
                        | Event::SourceRefreshed(_)),
                    )) => qt_thread.queue(move |model| model.heard(event)),
                    Some(Heard::Event(_)) => continue,
                    // All of the above but how songs stand with being
                    // saved is still to come, and that can be read again.
                    Some(Heard::Missed) => qt_thread.queue(|model| model.saved_changed(None)),
                    None => break,
                };
                // Queuing fails once the model is destroyed.
                if queued.is_err() {
                    break;
                }
            }
        });
    }
}

impl qobject::SearchModel {
    /// Shows what the core says changed on the rows it is on.
    fn heard(mut self: Pin<&mut Self>, event: Event) {
        let mut roles = QList::<i32>::default();
        let changed = match event {
            Event::Rated { track, status } => {
                roles.append(items::LIKED_ROLE);
                roles.append(items::DISLIKED_ROLE);
                let mut state = self.as_mut().rust_mut();
                for left in state.left.values_mut() {
                    items::mark_rated(&mut left.rows, &track, status);
                }
                items::mark_rated(&mut state.rows, &track, status)
            }
            Event::SaveChanged { tracks, .. } => {
                self.saved_changed(Some(&tracks));
                return;
            }
            Event::PlaylistEdited {
                playlist,
                title: Some(title),
                ..
            } => {
                roles.append(items::TITLE_ROLE);
                let mut state = self.as_mut().rust_mut();
                for left in state.left.values_mut() {
                    items::rename_playlist(&mut left.rows, &playlist, &title);
                }
                items::rename_playlist(&mut state.rows, &playlist, &title)
            }
            Event::PlaylistDeleted(playlist) => {
                for left in self.as_mut().rust_mut().left.values_mut() {
                    for at in items::rows_showing_playlist(&left.rows, &playlist) {
                        left.rows.remove(at);
                    }
                }
                let gone = items::rows_showing_playlist(&self.rows, &playlist);
                if !gone.is_empty() {
                    // SAFETY: begin and end are called as a pair around
                    // the change, on the Qt thread, as QAbstractItemModel
                    // requires.
                    unsafe { self.as_mut().begin_reset_model() };
                    for at in gone {
                        self.as_mut().rust_mut().rows.remove(at);
                    }
                    unsafe { self.as_mut().end_reset_model() };
                }
                return;
            }
            // What was found is another account's, or was looked for
            // before the source changed what it has. On show it stays
            // under the user's eyes; gone back to, it is searched again.
            Event::AccountChanged(source) | Event::SourceRefreshed(source) => {
                let on_show = context::get().is_some_and(|context| context.source() == source);
                self.as_mut().rust_mut().outdated_by(&source, on_show);
                return;
            }
            _ => return,
        };
        for row in changed
            .into_iter()
            .filter_map(|row| i32::try_from(row).ok())
        {
            let index = self.index(row, 0, &QModelIndex::default());
            self.as_mut().data_changed(&index, &index, &roles);
        }
    }

    /// Tells views that the saved state of these tracks changed, or, with
    /// none named, that any track's may have. The rows hold nothing of
    /// it: views read it from the core again.
    fn saved_changed(mut self: Pin<&mut Self>, tracks: Option<&[TrackId]>) {
        let mut roles = QList::<i32>::default();
        roles.append(items::SAVED_ROLE);
        for (first, last) in items::runs_showing(items::tracks_of(&self.rows), tracks) {
            let first = self.index(first, 0, &QModelIndex::default());
            let last = self.index(last, 0, &QModelIndex::default());
            self.as_mut().data_changed(&first, &last, &roles);
        }
    }
}

/// The search filter a name from QML stands for. Anything unknown, and
/// `all`, is a search for everything.
fn filter_named(name: &str) -> Option<SearchFilter> {
    match name {
        "songs" => Some(SearchFilter::Tracks),
        "albums" => Some(SearchFilter::Albums),
        "artists" => Some(SearchFilter::Artists),
        "playlists" => Some(SearchFilter::Playlists),
        "podcasts" => Some(SearchFilter::Podcasts),
        "episodes" => Some(SearchFilter::Episodes),
        _ => None,
    }
}

/// Backing data for [`qobject::SearchModel`].
#[derive(Debug)]
pub struct SearchModelRust {
    query: QString,
    filter: QString,
    busy: bool,
    error: QString,
    rows: Vec<Row>,
    /// Counts searches, so a slow answer to an old query cannot overwrite a
    /// newer one.
    generation: u64,
    /// Whether the source on show has changed since it was searched, so
    /// that it is asked again when it is left and gone back to.
    outdated: bool,
    /// What the view last said of where the user is.
    noted: Option<Place>,
    /// Where the user was in results that are being looked for again.
    returning: Option<Place>,
    /// The searches of the sources that are not on show, by source id.
    left: HashMap<String, Left>,
}

/// A search in a source the user has left for another.
#[derive(Debug, Default)]
struct Left {
    query: QString,
    filter: QString,
    rows: Vec<Row>,
    /// Where in them the user was.
    place: Place,
    /// Whether to search again when the source is gone back to: the
    /// answer was still to come, there was none, or it no longer holds.
    ask_again: bool,
}

impl SearchModelRust {
    /// Notes that what was found in `source` may not be what is found
    /// there now, whether it is `on_show` or was left.
    fn outdated_by(&mut self, source: &ProviderId, on_show: bool) {
        if let Some(left) = self.left.get_mut(source.as_str()) {
            left.rows.clear();
            left.ask_again = true;
        } else if on_show {
            self.outdated = true;
        }
    }

    /// What there is to keep of the search on show as its source is left,
    /// with the user at `place` in it, but for the rows, which go with a
    /// reset of the model.
    fn put_aside(&self, place: Place) -> Left {
        Left {
            query: self.query.clone(),
            filter: self.filter.clone(),
            rows: Vec::new(),
            place,
            ask_again: self.busy || self.outdated || !self.error.is_empty(),
        }
    }
}

impl Default for SearchModelRust {
    fn default() -> Self {
        Self {
            query: QString::default(),
            filter: QString::from("all"),
            busy: false,
            error: QString::default(),
            rows: Vec::new(),
            generation: 0,
            outdated: false,
            noted: None,
            returning: None,
            left: HashMap::new(),
        }
    }
}

impl qobject::SearchModel {
    /// Starts a search. See the bridge declaration.
    pub fn search(mut self: Pin<&mut Self>, text: &QString) {
        // What is found is looked at from its top.
        self.as_mut().rust_mut().returning = None;
        self.look_for(text);
    }

    /// Asks the source on show for `text`.
    fn look_for(mut self: Pin<&mut Self>, text: &QString) {
        let text = text.to_string().trim().to_owned();
        let generation = self.generation + 1;
        self.as_mut().rust_mut().generation = generation;
        self.as_mut().rust_mut().outdated = false;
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
        let query = SearchQuery {
            text,
            filter: filter_named(&self.filter.to_string()),
        };
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            let result = context.app.search(&context.source(), &query).await;
            // The closure runs on the Qt thread. Queuing fails only if the
            // model is gone, in which case there is nobody to tell.
            let _ = qt_thread.queue(move |mut model| {
                if model.generation != generation {
                    return;
                }
                let come = result.is_ok();
                match result {
                    Ok(results) => model.as_mut().replace(items::rows_of_search(results)),
                    Err(error) => {
                        tracing::warn!(%error, "search failed");
                        model.as_mut().replace(Vec::new());
                        model.as_mut().set_error(QString::from(error.to_string()));
                    }
                }
                model.as_mut().set_busy(false);
                if come {
                    model.come_back();
                }
            });
        });
    }

    /// Where the user is in the results, asked of the view. While those
    /// they are going back to have yet to come, or could not be had, it is
    /// where they were in them before.
    fn leaving(mut self: Pin<&mut Self>) -> Place {
        if let Some(place) = self.as_mut().rust_mut().returning.take() {
            return place;
        }
        if self.rows.is_empty() {
            return Place::default();
        }
        self.as_mut().rust_mut().noted = None;
        self.as_mut().place_asked();
        self.as_mut().rust_mut().noted.take().unwrap_or_default()
    }

    /// Notes where the user is. See the bridge declaration.
    pub fn note_place(mut self: Pin<&mut Self>, line: i32, past: f64, keyboard: i32, column: i32) {
        let view = Spot {
            line,
            past,
            keyboard,
            column,
        };
        let layout = Layout::of_rows(self.rows.len());
        let place = Place::noted(&self.rows, &layout, view, Vec::new());
        self.as_mut().rust_mut().noted = Some(place);
    }

    /// Has the view go to where the user was in the results.
    fn come_back(mut self: Pin<&mut Self>) {
        let Some(place) = self.as_mut().rust_mut().returning.take() else {
            return;
        };
        let layout = Layout::of_rows(self.rows.len());
        if let Some(spot) = place.find(&self.rows, &layout) {
            self.place_found(spot.line, spot.past, spot.keyboard, spot.column);
        }
    }

    /// Changes the filter and searches again. See the bridge declaration.
    pub fn change_filter(mut self: Pin<&mut Self>, filter: &QString) {
        if &self.filter == filter {
            return;
        }
        self.as_mut().set_filter(filter.clone());
        let query = self.query.clone();
        self.search(&query);
    }

    /// Changes to another source's search. See the bridge declaration.
    pub fn change_source(mut self: Pin<&mut Self>, from: &QString, to: &QString) {
        if from == to {
            return;
        }
        let next = self
            .as_mut()
            .rust_mut()
            .left
            .remove(&to.to_string())
            .unwrap_or_else(|| Left {
                filter: QString::from("all"),
                ..Left::default()
            });
        let place = self.as_mut().leaving();
        let mut left = self.put_aside(place);
        // What the source that is left has yet to answer is not shown
        // in this one.
        let generation = self.generation + 1;
        self.as_mut().rust_mut().generation = generation;
        // SAFETY: begin and end are called as a pair around the change, on
        // the Qt thread, as QAbstractItemModel requires.
        unsafe { self.as_mut().begin_reset_model() };
        left.rows = std::mem::replace(&mut self.as_mut().rust_mut().rows, next.rows);
        unsafe { self.as_mut().end_reset_model() };
        self.as_mut().rust_mut().left.insert(from.to_string(), left);
        self.as_mut().set_filter(next.filter);
        self.as_mut().set_query(next.query.clone());
        self.as_mut().set_error(QString::default());
        self.as_mut().set_busy(false);
        self.as_mut().rust_mut().outdated = false;
        self.as_mut().rust_mut().returning = Some(next.place);
        if next.ask_again {
            // Nothing is asked where nothing was searched for.
            self.look_for(&next.query);
        } else {
            self.come_back();
        }
    }

    /// Plays a row. See the bridge declaration.
    pub fn play(self: Pin<&mut Self>, row: i32) {
        if let Some((tracks, start)) = items::tracks_around(&self.rows, row) {
            items::send(vec![Command::PlayTracks { tracks, start }]);
        }
    }

    /// Sends the core a command about the track on `row`, if there is one.
    fn send_for_row(&self, row: i32, command: fn(Track) -> Command) {
        if let Some(track) = items::track_at(&self.rows, row) {
            items::send(vec![command(track.clone())]);
        }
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

    /// Saves a row. See the bridge declaration.
    pub fn save_row(self: Pin<&mut Self>, row: i32) {
        let track = items::track_at(&self.rows, row).cloned();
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
            items::track_named(items::tracks_of(&self.rows), row, &track_id.to_string()).cloned();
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
        let track = items::track_named(items::tracks_of(&self.rows), row, &track_id.to_string());
        let Some(track) = track.cloned() else {
            tracing::warn!("the song to start an offline playlist with is no longer listed");
            return;
        };
        items::send_if(items::offline_new_command(&title.to_string(), vec![track]));
    }

    /// Swaps the whole list, telling attached views to rebuild.
    fn replace(mut self: Pin<&mut Self>, rows: Vec<Row>) {
        // SAFETY: begin and end are called as a pair around the change, on
        // the Qt thread, as QAbstractItemModel requires.
        unsafe { self.as_mut().begin_reset_model() };
        self.as_mut().rust_mut().rows = rows;
        unsafe { self.as_mut().end_reset_model() };
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        usize::try_from(index.row())
            .ok()
            .map(|row| items::data_at(&self.rows, row, role))
            .unwrap_or_default()
    }

    fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        items::role_names()
    }

    fn row_count(&self, _parent: &QModelIndex) -> i32 {
        i32::try_from(self.rows.len()).unwrap_or(i32::MAX)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_have_names() {
        assert_eq!(filter_named("all"), None);
        assert_eq!(filter_named("songs"), Some(SearchFilter::Tracks));
        assert_eq!(filter_named("albums"), Some(SearchFilter::Albums));
        assert_eq!(filter_named("artists"), Some(SearchFilter::Artists));
        assert_eq!(filter_named("playlists"), Some(SearchFilter::Playlists));
        assert_eq!(filter_named("podcasts"), Some(SearchFilter::Podcasts));
        assert_eq!(filter_named("episodes"), Some(SearchFilter::Episodes));
        assert_eq!(filter_named("anything else"), None);
    }

    #[test]
    fn a_search_that_no_longer_holds_is_made_again_when_gone_back_to() {
        let named = |id: &str| ProviderId::new(id).expect("a provider id");
        let mut model = SearchModelRust {
            query: QString::from("rain"),
            ..SearchModelRust::default()
        };
        assert!(
            !model.put_aside(Place::default()).ask_again,
            "it was answered"
        );
        model.error = QString::from("sign in to use this");
        assert!(
            model.put_aside(Place::default()).ask_again,
            "a failure is not kept"
        );
        model.error = QString::default();
        model.busy = true;
        assert!(
            model.put_aside(Place::default()).ask_again,
            "it was not answered"
        );
        model.busy = false;

        // Another account, or another look at the folders: of a source
        // that was left, of one that has no search, and of the one here.
        let left = model.put_aside(Place::default());
        model.left.insert("one".to_owned(), left);
        let left = model.put_aside(Place::default());
        model.left.insert("two".to_owned(), left);
        model.outdated_by(&named("one"), false);
        assert!(model.left["one"].ask_again);
        assert!(!model.left["two"].ask_again);
        model.outdated_by(&named("three"), false);
        assert!(!model.outdated);
        model.outdated_by(&named("four"), true);
        assert!(model.put_aside(Place::default()).ask_again);
    }
}
