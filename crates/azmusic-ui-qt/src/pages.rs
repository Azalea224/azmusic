// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The catalogue page that is open: an album, an artist or a playlist.
//!
//! [`qobject::PageModel`] holds one page at a time and remembers the ones
//! opened before it, so the interface can go back.

// The CXX bridge declares foreign C++ types, which needs `unsafe` blocks.
#![allow(unsafe_code)]
// `QAbstractListModel` is an opaque C++ type and cannot derive `Debug`.
#![allow(missing_debug_implementations)]

use std::pin::Pin;

use azmusic_core::{Command, CoreError, PageRef};
use azmusic_model::{Item, Track};
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant};

use crate::context::{self, Context};
use crate::items::{self, Row};

/// The width, in pixels, the picture at the top of a page is asked for at.
const HEADER_ART_PX: u32 = 400;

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
        /// The open page. QML reaches it as the singleton `PageModel` and
        /// uses it as a `ListView` model for what the page lists.
        ///
        /// `kind` is `album`, `artist` or `playlist`, or empty before a
        /// page is opened. `title`, `subtitle` and `art` (a picture's
        /// address) describe the page; `playable` says whether it has
        /// tracks to play. The rows have the roles listed at
        /// `items::role_names`. QML reads the properties and changes them
        /// only through the functions below.
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element = "PageModel"]
        #[qml_singleton]
        #[qproperty(QString, kind)]
        #[qproperty(QString, title)]
        #[qproperty(QString, subtitle)]
        #[qproperty(QString, art)]
        #[qproperty(bool, playable)]
        #[qproperty(bool, busy)]
        #[qproperty(QString, error)]
        #[qproperty(bool, can_go_back, cxx_name = "canGoBack")]
        type PageModel = super::PageModelRust;

        /// Opens a page. `kind` is `album`, `artist` or `playlist` and `id`
        /// the id a row gave as `pageId`, `artistId` or `albumId`. The
        /// page that was open can be returned to with `back`.
        #[qinvokable]
        fn open(self: Pin<&mut PageModel>, kind: &QString, id: &QString);

        /// Returns to the page that was open before this one.
        #[qinvokable]
        fn back(self: Pin<&mut PageModel>);

        /// Asks for the open page again, after a failure.
        #[qinvokable]
        fn reload(self: Pin<&mut PageModel>);

        /// Forgets every page, as when the user leaves for another part of
        /// the window.
        #[qinvokable]
        fn close(self: Pin<&mut PageModel>);

        /// Plays the track on `row`, with the tracks listed with it as the
        /// queue. Does nothing on a row that is not a track.
        #[qinvokable]
        fn play(self: Pin<&mut PageModel>, row: i32);

        /// Plays every track on the page from the first, shuffled or not.
        #[qinvokable]
        #[cxx_name = "playAll"]
        fn play_all(self: Pin<&mut PageModel>, shuffled: bool);

        /// Adds every track on the page to the end of the queue.
        #[qinvokable]
        #[cxx_name = "enqueueAll"]
        fn enqueue_all(self: Pin<&mut PageModel>);

        /// Puts the track on `row` in the queue, right after the one that
        /// is playing.
        #[qinvokable]
        #[cxx_name = "playNext"]
        fn play_next(self: Pin<&mut PageModel>, row: i32);

        /// Adds the track on `row` to the end of the queue.
        #[qinvokable]
        fn enqueue(self: Pin<&mut PageModel>, row: i32);

        /// Plays the track on `row`, followed by tracks like it.
        #[qinvokable]
        #[cxx_name = "startRadio"]
        fn start_radio(self: Pin<&mut PageModel>, row: i32);

        #[qinvokable]
        #[cxx_override]
        fn data(self: &PageModel, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &PageModel) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &PageModel, parent: &QModelIndex) -> i32;

        #[inherit]
        #[cxx_name = "beginResetModel"]
        unsafe fn begin_reset_model(self: Pin<&mut PageModel>);

        #[inherit]
        #[cxx_name = "endResetModel"]
        unsafe fn end_reset_model(self: Pin<&mut PageModel>);
    }

    impl cxx_qt::Threading for PageModel {}
}

/// Backing data for [`qobject::PageModel`].
#[derive(Debug, Default)]
pub struct PageModelRust {
    kind: QString,
    title: QString,
    subtitle: QString,
    art: QString,
    playable: bool,
    busy: bool,
    error: QString,
    can_go_back: bool,
    rows: Vec<Row>,
    /// The page that is open or being opened.
    current: Option<PageRef>,
    /// The pages opened before it, oldest first.
    history: Vec<PageRef>,
    /// Counts requests, so a slow answer for a page the user has left
    /// cannot replace the one they went to.
    generation: u64,
}

/// A page as the interface shows it.
#[derive(Debug, Default, PartialEq)]
struct Shown {
    title: String,
    subtitle: String,
    art: String,
    rows: Vec<Row>,
}

/// The name QML uses for a kind of page.
fn kind_name(page: &PageRef) -> &'static str {
    match page {
        PageRef::Album(_) => "album",
        PageRef::Artist(_) => "artist",
        PageRef::Playlist(_) => "playlist",
    }
}

/// The page a kind and an id from QML stand for.
fn page_named(kind: &str, id: &str) -> Option<PageRef> {
    match kind {
        "album" => id.parse().ok().map(PageRef::Album),
        "artist" => id.parse().ok().map(PageRef::Artist),
        "playlist" => id.parse().ok().map(PageRef::Playlist),
        _ => None,
    }
}

/// A plain list of tracks as rows under no heading.
fn track_rows(tracks: Vec<Track>) -> Vec<Row> {
    tracks
        .into_iter()
        .map(|track| Row {
            item: Item::Track(track),
            section: String::new(),
        })
        .collect()
}

/// Fetches a page through the App and lays it out.
async fn load(context: &Context, page: &PageRef) -> Result<Shown, CoreError> {
    Ok(match page {
        PageRef::Album(id) => {
            let (album, tracks) = context.app.album(id).await?;
            let artists: Vec<_> = album.artists.iter().map(|a| a.name.as_str()).collect();
            Shown {
                title: album.title,
                subtitle: items::line([
                    Some("Album".to_owned()),
                    Some(artists.join(", ")),
                    album.year.map(|year| year.to_string()),
                    Some(items::song_count(tracks.len())),
                ]),
                art: items::art_url(&album.artwork, HEADER_ART_PX),
                rows: track_rows(tracks),
            }
        }
        PageRef::Artist(id) => {
            let (artist, page) = context.app.artist(id).await?;
            Shown {
                title: artist.name,
                subtitle: "Artist".to_owned(),
                art: items::art_url(&artist.artwork, HEADER_ART_PX),
                rows: items::rows_of(page.shelves),
            }
        }
        PageRef::Playlist(id) => {
            let (playlist, tracks) = context.app.playlist(id).await?;
            // The count the service gives is of the whole playlist; the
            // tracks here may be only its first page.
            let count = playlist
                .track_count
                .map_or(tracks.len(), |count| count as usize);
            Shown {
                title: playlist.title,
                subtitle: items::line([
                    Some("Playlist".to_owned()),
                    playlist.owner,
                    Some(items::song_count(count)),
                ]),
                art: items::art_url(&playlist.artwork, HEADER_ART_PX),
                rows: track_rows(tracks),
            }
        }
    })
}

impl qobject::PageModel {
    /// Opens a page. See the bridge declaration.
    pub fn open(mut self: Pin<&mut Self>, kind: &QString, id: &QString) {
        let Some(page) = page_named(&kind.to_string(), &id.to_string()) else {
            tracing::warn!(kind = %kind, id = %id, "not a page that can be opened");
            return;
        };
        if self.current.as_ref() == Some(&page) {
            return;
        }
        if let Some(previous) = self.as_mut().rust_mut().current.take() {
            self.as_mut().rust_mut().history.push(previous);
        }
        self.show(page);
    }

    /// Goes back a page. See the bridge declaration.
    pub fn back(mut self: Pin<&mut Self>) {
        if let Some(previous) = self.as_mut().rust_mut().history.pop() {
            self.show(previous);
        }
    }

    /// Asks for the page again. See the bridge declaration.
    pub fn reload(mut self: Pin<&mut Self>) {
        if let Some(page) = self.as_mut().rust_mut().current.take() {
            self.show(page);
        }
    }

    /// Forgets every page. See the bridge declaration.
    pub fn close(mut self: Pin<&mut Self>) {
        let generation = self.generation + 1;
        {
            let mut state = self.as_mut().rust_mut();
            state.generation = generation;
            state.current = None;
            state.history.clear();
        }
        self.as_mut().set_kind(QString::default());
        self.as_mut().set_can_go_back(false);
        self.as_mut().set_busy(false);
        self.as_mut().set_error(QString::default());
        self.as_mut().put(Shown::default());
    }

    /// Makes `page` the open one and fetches it.
    fn show(mut self: Pin<&mut Self>, page: PageRef) {
        let generation = self.generation + 1;
        let can_go_back = !self.history.is_empty();
        self.as_mut().rust_mut().generation = generation;
        self.as_mut().rust_mut().current = Some(page.clone());
        self.as_mut().set_kind(QString::from(kind_name(&page)));
        self.as_mut().set_can_go_back(can_go_back);
        self.as_mut().set_error(QString::default());
        // Nothing of the page before stays up under the new page's name.
        self.as_mut().put(Shown::default());

        let Some(context) = context::get() else {
            return;
        };
        self.as_mut().set_busy(true);
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            let result = load(context, &page).await;
            // The closure runs on the Qt thread. Queuing fails only if the
            // model is gone, in which case there is nobody to tell.
            let _ = qt_thread.queue(move |mut model| {
                if model.generation != generation {
                    return;
                }
                match result {
                    Ok(shown) => model.as_mut().put(shown),
                    Err(error) => {
                        tracing::warn!(%error, "could not open the page");
                        model.as_mut().set_error(QString::from(error.to_string()));
                    }
                }
                model.as_mut().set_busy(false);
            });
        });
    }

    /// Puts a page's contents up, telling attached views to rebuild.
    fn put(mut self: Pin<&mut Self>, shown: Shown) {
        self.as_mut().set_title(QString::from(shown.title));
        self.as_mut().set_subtitle(QString::from(shown.subtitle));
        self.as_mut().set_art(QString::from(shown.art));
        let playable = shown
            .rows
            .iter()
            .any(|row| matches!(row.item, Item::Track(_)));
        self.as_mut().set_playable(playable);
        // SAFETY: begin and end are called as a pair around the change, on
        // the Qt thread, as QAbstractItemModel requires.
        unsafe { self.as_mut().begin_reset_model() };
        self.as_mut().rust_mut().rows = shown.rows;
        unsafe { self.as_mut().end_reset_model() };
    }

    /// The tracks "play all" means: every track of an album or a playlist,
    /// and an artist's first shelf of songs rather than everything on the
    /// page.
    fn tracks_to_play(&self) -> Vec<Track> {
        let first = self
            .rows
            .iter()
            .position(|row| matches!(row.item, Item::Track(_)))
            .and_then(|at| i32::try_from(at).ok());
        first
            .and_then(|row| items::tracks_around(&self.rows, row))
            .map(|(tracks, _)| tracks)
            .unwrap_or_default()
    }

    /// Plays a row. See the bridge declaration.
    pub fn play(self: Pin<&mut Self>, row: i32) {
        if let Some((tracks, start)) = items::tracks_around(&self.rows, row) {
            items::send(vec![Command::PlayTracks { tracks, start }]);
        }
    }

    /// Plays the page. See the bridge declaration.
    pub fn play_all(self: Pin<&mut Self>, shuffled: bool) {
        let tracks = self.tracks_to_play();
        if tracks.is_empty() {
            return;
        }
        let start = Command::PlayTracks { tracks, start: 0 };
        if shuffled {
            // With shuffle on, a queue that starts is shuffled behind its
            // first track.
            items::send(vec![Command::SetShuffle(true), start]);
        } else {
            items::send(vec![start]);
        }
    }

    /// Queues the page. See the bridge declaration.
    pub fn enqueue_all(self: Pin<&mut Self>) {
        let tracks = self.tracks_to_play();
        if !tracks.is_empty() {
            items::send(vec![Command::Enqueue(tracks)]);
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

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        usize::try_from(index.row())
            .ok()
            .and_then(|row| self.rows.get(row))
            .map(|row| items::data(row, role))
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
    fn pages_are_named_by_kind_and_id() {
        let album = page_named("album", "fake:al1").expect("an album");
        assert_eq!(kind_name(&album), "album");
        assert!(matches!(album, PageRef::Album(id) if id.raw() == "al1"));
        assert!(matches!(
            page_named("artist", "fake:ar1"),
            Some(PageRef::Artist(_))
        ));
        assert!(matches!(
            page_named("playlist", "fake:pl1"),
            Some(PageRef::Playlist(_))
        ));
        // A track is not a page, and an id needs its provider.
        assert_eq!(page_named("track", "fake:t1"), None);
        assert_eq!(page_named("album", "al1"), None);
        assert_eq!(page_named("album", ""), None);
    }
}
