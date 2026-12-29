// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The page that is open: an album, an artist, a playlist or a podcast,
//! the home or explore page, a part of the library, or the moods and
//! genres and the page of playlists each of them opens.
//!
//! [`qobject::PageModel`] holds one page at a time and remembers the ones
//! opened before it, so the interface can go back, each with where on it
//! the user was. What a page holds is laid out as lines in
//! [`crate::cards`]: a song has one to itself, and albums and the like
//! are cards that share one.

// The CXX bridge declares foreign C++ types, which needs `unsafe` blocks.
#![allow(unsafe_code)]
// `QAbstractListModel` is an opaque C++ type and cannot derive `Debug`.
#![allow(missing_debug_implementations)]

use std::collections::HashMap;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use azmusic_core::{
    Capability, Command, CoreError, Event, Heard, LibrarySection, PageRef, ProviderError, SaveState,
};
use azmusic_model::{
    CategoryId, Item, LikeStatus, Playlist, PlaylistId, PodcastId, ProviderId, Track, TrackId,
};
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{
    QHash, QHashPair_i32_QByteArray, QList, QModelIndex, QString, QStringList, QVariant,
};

use crate::cards::{self, Layout, Line, Place, Shows, Spot, Step};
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
        include!("cxx-qt-lib/qlist.h");
        /// A list of role numbers.
        type QList_i32 = cxx_qt_lib::QList<i32>;
        include!("cxx-qt-lib/qstringlist.h");
        /// Qt's list of strings.
        type QStringList = cxx_qt_lib::QStringList;
    }

    unsafe extern "RustQt" {
        /// Qt's signal that rows hold new values for some roles.
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut PageModel>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QList_i32,
        );

        /// The index of a row, for telling views which one changed.
        #[inherit]
        fn index(self: &PageModel, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
    }

    extern "RustQt" {
        /// The open page. QML reaches it as the singleton `PageModel` and
        /// uses it as a `ListView` model for what the page lists.
        ///
        /// `kind` is `album`, `artist`, `playlist`, `podcast`, `home`,
        /// `explore` or `library`, or empty before a page is opened.
        /// `title`, `subtitle` and `art` (a picture's address) describe
        /// the page, and `description` is what a podcast says about
        /// itself, empty for every other page;
        /// `playable` says whether it has tracks to play. `section` is the
        /// part of the library on show (`playlists`, `songs`, `albums`,
        /// `artists`, `liked`, `history`, `podcasts` or `uploads`).
        /// `pageId` is the id of the album, artist, playlist or podcast,
        /// and `editable` whether it is a playlist of the user's own: one
        /// to take tracks out of, rename or delete. `needsSignIn` is set
        /// when the page could not be opened for want of an account. The
        /// rows have the roles listed at `items::role_names`. QML reads
        /// the properties and changes them only through the functions
        /// below.
        ///
        /// Two more kinds are `moods`, the list of moods and genres, and
        /// `category`, the page of playlists one of them opens, whose id
        /// is its `pageId`. `hasMoods` says whether the service has them
        /// at all. The rows of `moods` are drawn as a grid of buttons
        /// under the headings in `groups`, which are the rows' `section`s
        /// in order; `groups` is empty on every other kind of page.
        ///
        /// On a `podcast` page `canSubscribe` says whether its source
        /// keeps a list of the shows the user follows, and `subscribed`
        /// whether this one is on it; `follow` changes that. Both are
        /// false on every other page. `hasSubscriptions` says whether the
        /// source on show keeps such a list, whichever page is open.
        ///
        /// A row of the model is a line of the page. One of the kind
        /// `cards` holds several things side by side, as many as
        /// `layOut` was told there is room for; every other holds one.
        /// The functions below that take a row mean the number in the
        /// role `place`, which no change of the lines alters. `folded`
        /// are the headings with more cards under them than are shown,
        /// and `unfolded` those the user had shown in full with
        /// `showAll`.
        ///
        /// A long part of the library comes in parts. `hasMore` says
        /// whether something follows what is there, which `more` asks
        /// for, `loadingMore` whether it is on its way, and `moreError`
        /// why it could not be had.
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
        #[qproperty(QString, section)]
        #[qproperty(QString, page_id, cxx_name = "pageId")]
        #[qproperty(bool, editable)]
        #[qproperty(bool, needs_sign_in, cxx_name = "needsSignIn")]
        #[qproperty(bool, has_moods, cxx_name = "hasMoods")]
        #[qproperty(QStringList, groups)]
        #[qproperty(QString, description)]
        #[qproperty(bool, subscribed)]
        #[qproperty(bool, can_subscribe, cxx_name = "canSubscribe")]
        #[qproperty(bool, has_subscriptions, cxx_name = "hasSubscriptions")]
        #[qproperty(QStringList, folded)]
        #[qproperty(QStringList, unfolded)]
        #[qproperty(bool, has_more, cxx_name = "hasMore")]
        #[qproperty(bool, loading_more, cxx_name = "loadingMore")]
        #[qproperty(QString, more_error, cxx_name = "moreError")]
        type PageModel = super::PageModelRust;

        /// Opens a page. For `album`, `artist`, `playlist` and `podcast`,
        /// `id` is the id a row gave as `pageId`, `artistId` or `albumId`;
        /// for `library` it is the part to show; `home`, `explore` and
        /// `moods` take none; for `category` it is a row's `pageId` on the
        /// `moods` page. The page that was open can be returned to with `back`,
        /// except that one part of the library replaces another.
        #[qinvokable]
        fn open(self: Pin<&mut PageModel>, kind: &QString, id: &QString);

        /// Opens a page as `open` does, but as the first one, with none to
        /// go back to: every page before it is forgotten. For the pages
        /// the sidebar leads to and the one a source starts with. Where
        /// that page is on its way already it is left to come, and not
        /// asked for a second time.
        #[qinvokable]
        #[cxx_name = "openFirst"]
        fn open_first(self: Pin<&mut PageModel>, kind: &QString);

        /// Takes up the pages of the source that has come on show where
        /// the user left them, with the ones to go back to. Says whether
        /// a page is open now: none is where this source was left with
        /// none, or is shown for the first time.
        #[qinvokable]
        fn resume(self: Pin<&mut PageModel>) -> bool;

        /// Returns to the page that was open before this one, to where
        /// on it the user was.
        #[qinvokable]
        fn back(self: Pin<&mut PageModel>);

        /// Says how many cards the window has room for side by side.
        /// Nothing is asked for again: the lines are broken anew where
        /// they are, and what was at the top of the view is there again.
        #[qinvokable]
        #[cxx_name = "layOut"]
        fn lay_out(self: Pin<&mut PageModel>, columns: i32);

        /// Shows every card under a heading, or the first lines of them
        /// again.
        #[qinvokable]
        #[cxx_name = "showAll"]
        fn show_all(self: Pin<&mut PageModel>, section: &QString, all: bool);

        /// The page is about to be left, or its lines to change: the view
        /// says where the user is with `notePlace`, before this returns.
        #[qsignal]
        #[cxx_name = "placeAsked"]
        fn place_asked(self: Pin<&mut PageModel>);

        /// Where the user is, for `placeAsked`: the line at the top of
        /// the view, or -1 for the top of the page, how many pixels past
        /// the top of that the view is, the line the keyboard is on, or
        /// -1, and which card of that line from the left.
        #[qinvokable]
        #[cxx_name = "notePlace"]
        fn note_place(self: Pin<&mut PageModel>, line: i32, past: f64, keyboard: i32, column: i32);

        /// The page is one the user was on before, and what it holds is
        /// there: the view goes to where they were. The numbers are those
        /// of `notePlace`, for the lines as they are now.
        #[qsignal]
        #[cxx_name = "placeFound"]
        fn place_found(self: Pin<&mut PageModel>, line: i32, past: f64, keyboard: i32, column: i32);

        /// Asks for what follows the last row, which comes after it with
        /// the rows before left as they are. Does nothing while that is
        /// on its way, or where nothing follows.
        #[qinvokable]
        fn more(self: Pin<&mut PageModel>);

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

        /// The open page no longer exists, as a playlist that was
        /// deleted, and there is no page before it to go back to. The
        /// model is closed; the window shows what it showed before.
        #[qsignal]
        #[cxx_name = "pageGone"]
        fn page_gone(self: Pin<&mut PageModel>);

        /// Follows the podcast whose page is open, or stops following
        /// it. `subscribed` changes once its source has taken that; a
        /// failure is told as any other is.
        #[qinvokable]
        fn follow(self: Pin<&mut PageModel>, on: bool);

        /// Saves the track on `row` to play offline.
        #[qinvokable]
        #[cxx_name = "saveRow"]
        fn save_row(self: Pin<&mut PageModel>, row: i32);

        /// Adds the track with this id to the offline playlist with
        /// this id. The track was on `row` when its menu was opened and
        /// is looked for by its id if the rows have changed since: the
        /// list of playlists is a window of its own, open after the menu.
        #[qinvokable]
        #[cxx_name = "addRowToOffline"]
        fn add_row_to_offline(
            self: Pin<&mut PageModel>,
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
            self: Pin<&mut PageModel>,
            row: i32,
            track_id: &QString,
            title: &QString,
        );

        /// Saves every track of the page that can be saved and is not
        /// saved or waiting yet, and says how many that was: the tracks
        /// "play all" means, of a source that can save right now.
        #[qinvokable]
        #[cxx_name = "saveAll"]
        fn save_all(self: Pin<&mut PageModel>) -> i32;

        /// Makes an offline playlist with this title of the tracks
        /// "play all" means, whatever their sources.
        #[qinvokable]
        #[cxx_name = "copyToOffline"]
        fn copy_to_offline(self: Pin<&mut PageModel>, title: &QString);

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
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut PageModel>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );

        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut PageModel>);

        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut PageModel>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );

        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut PageModel>);

        #[inherit]
        #[cxx_name = "endResetModel"]
        unsafe fn end_reset_model(self: Pin<&mut PageModel>);
    }

    impl cxx_qt::Threading for PageModel {}
    impl cxx_qt::Initialize for PageModel {}
}

/// A page the interface can show.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Open {
    /// An album, an artist, a playlist or a podcast.
    Catalogue(PageRef),
    /// What the service suggests.
    Home,
    /// New releases and what is popular.
    Explore,
    /// One part of the signed-in user's library.
    Library(LibrarySection),
    /// The moods and genres the service sorts playlists under.
    Moods,
    /// One mood or genre: its playlists.
    Category(CategoryId),
}

/// A page the user has left for another, and where on it they were.
#[derive(Debug, Clone, PartialEq)]
struct Visited {
    page: Open,
    place: Place,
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
    section: QString,
    page_id: QString,
    editable: bool,
    needs_sign_in: bool,
    has_moods: bool,
    groups: QStringList,
    description: QString,
    subscribed: bool,
    can_subscribe: bool,
    has_subscriptions: bool,
    folded: QStringList,
    unfolded: QStringList,
    has_more: bool,
    loading_more: bool,
    more_error: QString,
    /// What the source takes to go on after the last row, if anything
    /// follows it.
    goes_on: Option<String>,
    /// What the page holds, one after another: the kept page's own list
    /// until a row of it changes, since a library may be 20,000 songs.
    rows: Arc<Vec<Row>>,
    /// How that is laid out as lines, and how many cards the window has
    /// room for on one.
    layout: Layout,
    columns: usize,
    /// The headings of the open page the user asked to see all under.
    all_of: Vec<String>,
    /// What the view last said of where the user is, for
    /// [`qobject::PageModel::leaving`].
    noted: Option<Place>,
    /// Where the user was on the page that is being opened, until it is
    /// there.
    returning: Option<Place>,
    /// Where the view was put when the lines were last broken anew, and
    /// the place that stood for. While the user has not moved from there
    /// it still does: a line's first card is another one at every width,
    /// and going by that the page would creep up as the window is drawn
    /// wider and narrower.
    held: Option<(Spot, Place)>,
    /// The page that is open or being opened.
    current: Option<Open>,
    /// The pages opened before it, oldest first.
    history: Vec<Visited>,
    /// The source that was on show when a page was last opened, whose
    /// pages all of these are.
    source: Option<ProviderId>,
    /// Where the user was in each source they have left for another.
    left: HashMap<ProviderId, Left>,
    /// Whether the page being taken up is a podcast's that the user
    /// follows. [`qobject::PageModel::show`] takes it: a show whose page
    /// cannot be read is still let go of from there.
    taken_up_followed: bool,
    /// Counts requests, so a slow answer for a page the user has left
    /// cannot replace the one they went to.
    generation: u64,
    /// Pages fetched a short while ago, shown again without asking.
    cache: PageCache,
}

/// Where the user was in a source that is not on show. It is kept until
/// azmusic is closed, but for the pages themselves, which are asked for
/// again after as long as any other.
#[derive(Debug, Default)]
struct Left {
    /// The page that was open, if one was.
    page: Option<Visited>,
    /// Whether that is the page of a podcast the user follows.
    followed: bool,
    /// The pages before it, oldest first.
    history: Vec<Visited>,
    /// What the source gave a short while ago.
    cache: PageCache,
}

impl PageModelRust {
    /// Notes which source is on show. Where it is another than before,
    /// the pages of the one before are put aside with the way back
    /// through them, what the new one gave lately is at hand again, and
    /// no page is open: [`Self::take_up`] has the one it was left at.
    /// `place` is where the user is on the open page. Says whether it was
    /// another.
    fn turn_to(&mut self, source: &ProviderId, place: Place, now: Instant) -> bool {
        if self.source.as_ref() == Some(source) {
            return false;
        }
        let left = Left {
            page: self.current.take().map(|page| Visited { page, place }),
            followed: self.subscribed,
            history: std::mem::take(&mut self.history),
            cache: std::mem::take(&mut self.cache),
        };
        if let Some(before) = self.source.replace(source.clone()) {
            self.left.insert(before, left);
        }
        for left in self.left.values_mut() {
            left.cache.drop_old(now);
        }
        if let Some(left) = self.left.get_mut(source) {
            self.cache = std::mem::take(&mut left.cache);
        }
        true
    }

    /// The page the source on show was left at, for opening again, with
    /// the pages before it put back. It is given out once.
    fn take_up(&mut self) -> Option<Visited> {
        let left = self.left.get_mut(self.source.as_ref()?)?;
        let page = left.page.take()?;
        self.taken_up_followed = left.followed;
        self.history = std::mem::take(&mut left.history);
        Some(page)
    }

    /// What is kept of each source, the one on show and the ones that
    /// were left, since what the user changes shows in all of them.
    fn caches(&mut self) -> impl Iterator<Item = (&ProviderId, &mut PageCache)> {
        let shown = self.source.iter().zip(std::iter::once(&mut self.cache));
        let left = self.left.iter_mut();
        shown.chain(left.map(|(source, left)| (source, &mut left.cache)))
    }

    /// What is kept of one source.
    fn cache_of(&mut self, source: &ProviderId) -> Option<&mut PageCache> {
        if self.source.as_ref() == Some(source) {
            return Some(&mut self.cache);
        }
        self.left.get_mut(source).map(|left| &mut left.cache)
    }

    /// Follows a podcast being followed or let go of in the sources that
    /// were left, one of which may have been left at its page.
    fn followed_elsewhere(&mut self, page: &Open, on: bool) {
        for left in self.left.values_mut() {
            if left.page.as_ref().is_some_and(|left| &left.page == page) {
                left.followed = on;
            }
        }
    }

    /// Follows a playlist being deleted in the sources that were left:
    /// there is no going back to its page.
    fn gone_elsewhere(&mut self, page: &Open) {
        for left in self.left.values_mut() {
            left.history.retain(|before| &before.page != page);
            if left.page.as_ref().is_some_and(|left| &left.page == page) {
                left.page = left.history.pop();
            }
        }
    }

    /// Whether `page` of the source on show has been asked for as the
    /// first page and is still to come.
    fn awaits_first(&self, page: &Open, on_show: &ProviderId) -> bool {
        self.busy
            && self.history.is_empty()
            && self.current.as_ref() == Some(page)
            && self.source.as_ref() == Some(on_show)
    }

    /// How much of the cards under a heading the open page shows. Where
    /// a page is a choice of several things the first lines of each are
    /// enough to go by; the library is there to be looked through.
    fn shows(&self) -> Shows<'_> {
        match &self.current {
            Some(
                Open::Home
                | Open::Explore
                | Open::Category(_)
                | Open::Catalogue(PageRef::Artist(_)),
            ) => Shows::FirstLines {
                but_all_of: &self.all_of,
            },
            _ => Shows::Everything,
        }
    }

    /// The lines of what the page holds now.
    fn laid(&self) -> Layout {
        Layout::of(&self.rows, self.columns, self.shows())
    }
}

/// A page as the interface shows it.
#[derive(Debug, Clone, Default, PartialEq)]
struct Shown {
    title: String,
    subtitle: String,
    art: String,
    rows: Arc<Vec<Row>>,
    /// Whether it is a playlist the user may edit.
    editable: bool,
    /// What a podcast says about itself.
    description: String,
    /// Whether it is a podcast the user follows.
    subscribed: bool,
    /// What the source takes to go on after the last row, if anything
    /// follows it.
    goes_on: Option<String>,
}

/// What follows the last row of a page.
#[derive(Debug, Clone, Default, PartialEq)]
struct More {
    rows: Vec<Row>,
    /// As [`Shown::goes_on`], after these.
    goes_on: Option<String>,
}

/// How long a page is shown again without the service being asked.
const KEPT_FOR: Duration = Duration::from_secs(5 * 60);

/// How many pages are kept.
const KEPT_PAGES: usize = 24;

/// A page and when the service gave it.
#[derive(Debug)]
struct KeptPage {
    page: Open,
    shown: Shown,
    fetched: Instant,
}

/// The pages fetched a short while ago.
///
/// Going back, and going from one part of the library to another and
/// back, would otherwise ask the service for a page it gave seconds ago;
/// a long playlist is some thirty requests each time. A service takes
/// requests made that freely for a program at work, not a listener.
///
/// What the user changes is kept in step here, since the service's own
/// lists lag behind a change: a rating is marked on the kept rows, and a
/// page that can only be right if fetched again is dropped.
#[derive(Debug, Default)]
struct PageCache {
    /// Least recently fetched first.
    pages: Vec<KeptPage>,
    /// Counts the times something kept was dropped because it no longer
    /// held. An answer asked for before the count moved is not kept.
    epoch: u64,
    /// The same for what was dropped of one source alone.
    of_source: HashMap<ProviderId, u64>,
}

impl PageCache {
    fn epoch(&self) -> u64 {
        self.epoch
    }

    /// The count as it matters to a page of `source`.
    fn epoch_of(&self, source: &ProviderId) -> u64 {
        self.epoch() + self.of_source.get(source).copied().unwrap_or_default()
    }

    /// Keeps a page the service has just given.
    fn keep(&mut self, page: Open, shown: Shown, now: Instant) {
        self.pages.retain(|kept| kept.page != page);
        self.pages.push(KeptPage {
            page,
            shown,
            fetched: now,
        });
        if self.pages.len() > KEPT_PAGES {
            self.pages.remove(0);
        }
    }

    /// Hands out a page that ends where `after` goes on, to be kept again
    /// with what follows it.
    fn ending(&mut self, page: &Open, after: &str) -> Option<Shown> {
        let ends_there =
            |kept: &KeptPage| &kept.page == page && kept.shown.goes_on.as_deref() == Some(after);
        let at = self.pages.iter().position(ends_there)?;
        Some(self.pages.remove(at).shown)
    }

    /// Drops the pages that were fetched too long ago to show again.
    fn drop_old(&mut self, now: Instant) {
        self.pages
            .retain(|kept| now.saturating_duration_since(kept.fetched) < KEPT_FOR);
    }

    /// A page, if it was fetched recently enough to show again.
    fn get(&mut self, page: &Open, now: Instant) -> Option<Shown> {
        self.drop_old(now);
        self.pages
            .iter()
            .find(|kept| &kept.page == page)
            .map(|kept| kept.shown.clone())
    }

    /// Drops a page, so it is asked for the next time it is opened.
    fn forget(&mut self, page: &Open) {
        self.epoch += 1;
        self.pages.retain(|kept| &kept.page != page);
    }

    /// Drops everything, as when the source has looked at what it has
    /// again.
    fn clear(&mut self) {
        self.epoch += 1;
        self.pages.clear();
    }

    /// Drops what a source gave, as when another account signs in to it.
    /// The pages of the others, on their way included, are none of its
    /// business.
    fn forget_source(&mut self, source: &ProviderId, on_show: &ProviderId) {
        *self.of_source.entry(source.clone()).or_default() += 1;
        self.pages
            .retain(|kept| source_of(&kept.page, on_show) != source);
    }

    /// Follows a rating on every page kept. `listed_here` says whether
    /// the track is of the source whose lists are the ones kept.
    fn rated(&mut self, track: &TrackId, status: LikeStatus, listed_here: bool) {
        // A page being fetched was asked for before this, and would come
        // with the rating from then: it is shown, and not kept.
        self.epoch += 1;
        let liked = Open::Library(LibrarySection::Liked);
        if listed_here && status == LikeStatus::Liked {
            // The song belongs on these lists now, and only the service
            // can say where.
            self.forget(&liked);
            self.forget(&Open::Library(LibrarySection::Tracks));
        }
        // A home may list what is liked, as the radio's stations and
        // Jellyfin's favourites are, and nothing here says which one does.
        if listed_here && (status == LikeStatus::Liked || self.home_likes(track)) {
            self.forget(&Open::Home);
        }
        for kept in &mut self.pages {
            if kept.page == liked {
                for at in items::rows_showing(&kept.shown.rows, track) {
                    Arc::make_mut(&mut kept.shown.rows).remove(at);
                }
            } else {
                mark_rated(&mut kept.shown.rows, track, status);
            }
        }
    }

    /// Whether the home that is kept shows a track as liked.
    fn home_likes(&self, track: &TrackId) -> bool {
        self.pages
            .iter()
            .filter(|kept| kept.page == Open::Home)
            .flat_map(|kept| items::tracks_of(&kept.shown.rows))
            .flatten()
            .any(|shown| &shown.id == track && shown.like == LikeStatus::Liked)
    }

    /// Follows a playlist the user made. The library's list of playlists
    /// is asked for afresh the next time it is opened; a kept copy has no
    /// way to know where the new one belongs.
    fn playlist_made(&mut self) {
        self.forget(&PLAYLISTS);
    }

    /// Follows a playlist's new title: on its own page, and on every row
    /// that shows the playlist. Nothing is dropped, since the service's
    /// own lists may go on giving the old title for a while.
    fn playlist_renamed(&mut self, playlist: &PlaylistId, title: &str) {
        let own = Open::Catalogue(PageRef::Playlist(playlist.clone()));
        for kept in &mut self.pages {
            if kept.page == own {
                title.clone_into(&mut kept.shown.title);
            }
            rename_playlist(&mut kept.shown.rows, playlist, title);
        }
    }

    /// Follows a playlist being deleted: its page and the library's list
    /// are dropped, and its rows leave every other page kept.
    fn playlist_deleted(&mut self, playlist: &PlaylistId) {
        self.forget(&Open::Catalogue(PageRef::Playlist(playlist.clone())));
        self.forget(&PLAYLISTS);
        for kept in &mut self.pages {
            for at in items::rows_showing_playlist(&kept.shown.rows, playlist) {
                Arc::make_mut(&mut kept.shown.rows).remove(at);
            }
        }
    }
}

impl PageCache {
    /// Follows a podcast being followed or let go of: its own page says
    /// so where it is kept, and the lists of what is followed, which are
    /// the source's home and the podcasts of its library, are asked for
    /// afresh the next time they are opened. `listed_here` says whether
    /// the podcast is of the source whose lists are the ones kept.
    fn followed(&mut self, podcast: &PodcastId, on: bool, listed_here: bool) {
        // A page being fetched was asked for before this: it is shown,
        // and not kept.
        self.epoch += 1;
        if listed_here {
            self.forget(&Open::Home);
            self.forget(&PODCASTS);
        }
        let own = Open::Catalogue(PageRef::Podcast(podcast.clone()));
        for kept in &mut self.pages {
            if kept.page == own {
                kept.shown.subscribed = on;
            }
        }
    }
}

/// The library's list of playlists.
const PLAYLISTS: Open = Open::Library(LibrarySection::Playlists);

/// The library's list of the podcasts that are followed.
const PODCASTS: Open = Open::Library(LibrarySection::Podcasts);

/// The parts of the library and the names QML uses for them.
const SECTIONS: [(&str, LibrarySection); 8] = [
    ("playlists", LibrarySection::Playlists),
    ("songs", LibrarySection::Tracks),
    ("albums", LibrarySection::Albums),
    ("artists", LibrarySection::Artists),
    ("liked", LibrarySection::Liked),
    ("history", LibrarySection::History),
    ("podcasts", LibrarySection::Podcasts),
    ("uploads", LibrarySection::Uploads),
];

/// What a provider has to be able to do for a part of the library to be
/// there. Most parts come with the library; some are advertised apart.
fn needed_for(section: LibrarySection) -> &'static [Capability] {
    match section {
        LibrarySection::History => &[Capability::History],
        LibrarySection::Podcasts => &[Capability::Library, Capability::Podcasts],
        LibrarySection::Uploads => &[Capability::Uploads],
        // The songs someone liked, where songs can be liked.
        LibrarySection::Liked => &[Capability::Library, Capability::Rating],
        _ => &[Capability::Library],
    }
}

/// The name QML uses for a part of the library.
pub(crate) fn section_name(section: LibrarySection) -> &'static str {
    SECTIONS
        .iter()
        .find(|(_, known)| *known == section)
        .map_or("", |(name, _)| name)
}

/// The parts of a library that are shown, of the ones its source lists
/// and in that order: each once, and only where the source can do what
/// the part needs.
fn shown_of(listed: Vec<LibrarySection>, can: impl Fn(Capability) -> bool) -> Vec<LibrarySection> {
    let mut shown: Vec<LibrarySection> = Vec::new();
    for section in listed {
        let able = needed_for(section).iter().all(|needed| can(*needed));
        if able && !shown.contains(&section) {
            shown.push(section);
        }
    }
    shown
}

/// The parts of a source's library that are shown, in order. None for a
/// source with no library.
pub(crate) fn shown_sections(app: &azmusic_core::App, source: &ProviderId) -> Vec<LibrarySection> {
    shown_of(app.library_sections(source), |capability| {
        app.can(source, capability)
    })
}

/// The page a kind and an id from QML stand for, of a source whose
/// library has these parts: the library with no part named, or one this
/// source does not show, opens on the first it has.
fn page_asked(kind: &str, id: &str, sections: &[LibrarySection]) -> Option<Open> {
    let page = page_named(kind, id)?;
    let (Open::Library(section), Some(first)) = (&page, sections.first()) else {
        return Some(page);
    };
    // Where no part was named `page_named` says the playlists, which is
    // then nobody's wish.
    let named = SECTIONS.iter().any(|(name, _)| *name == id);
    Some(if named && sections.contains(section) {
        page
    } else {
        Open::Library(*first)
    })
}

/// [`page_asked`] of the source on show.
fn page_here(kind: &str, id: &str) -> Option<Open> {
    let sections = match (kind, context::get()) {
        ("library", Some(context)) => shown_sections(&context.app, &context.source()),
        _ => Vec::new(),
    };
    page_asked(kind, id, &sections)
}

/// The name QML uses for a kind of page.
fn kind_name(page: &Open) -> &'static str {
    match page {
        Open::Catalogue(PageRef::Album(_)) => "album",
        Open::Catalogue(PageRef::Artist(_)) => "artist",
        Open::Catalogue(PageRef::Playlist(_)) => "playlist",
        Open::Catalogue(PageRef::Podcast(_)) => "podcast",
        Open::Home => "home",
        Open::Explore => "explore",
        Open::Library(_) => "library",
        Open::Moods => "moods",
        Open::Category(_) => "category",
    }
}

/// The part of the library a page shows, by the name QML uses, and the id
/// of an album, artist or playlist.
fn names_of(page: &Open) -> (&'static str, String) {
    match page {
        Open::Library(section) => (
            SECTIONS
                .iter()
                .find(|(_, known)| known == section)
                .map_or("", |(name, _)| name),
            String::new(),
        ),
        Open::Catalogue(PageRef::Album(id)) => ("", id.to_string()),
        Open::Catalogue(PageRef::Artist(id)) => ("", id.to_string()),
        Open::Catalogue(PageRef::Playlist(id)) => ("", id.to_string()),
        Open::Catalogue(PageRef::Podcast(id)) => ("", id.to_string()),
        Open::Home | Open::Explore | Open::Moods => ("", String::new()),
        Open::Category(id) => ("", id.to_string()),
    }
}

/// The page a kind and an id from QML stand for. A part of the library
/// that is not named, or not known, is the playlists.
fn page_named(kind: &str, id: &str) -> Option<Open> {
    match kind {
        "album" => id.parse().ok().map(PageRef::Album).map(Open::Catalogue),
        "artist" => id.parse().ok().map(PageRef::Artist).map(Open::Catalogue),
        "playlist" => id.parse().ok().map(PageRef::Playlist).map(Open::Catalogue),
        "podcast" => id.parse().ok().map(PageRef::Podcast).map(Open::Catalogue),
        "home" => Some(Open::Home),
        "explore" => Some(Open::Explore),
        "library" => Some(Open::Library(
            SECTIONS
                .iter()
                .find(|(name, _)| *name == id)
                .map_or(LibrarySection::Playlists, |(_, section)| *section),
        )),
        "moods" => Some(Open::Moods),
        "category" => id.parse().ok().map(Open::Category),
        _ => None,
    }
}

/// The source a page is of: the one its id names, and for a page without
/// one the source on show.
fn source_of<'a>(page: &'a Open, on_show: &'a ProviderId) -> &'a ProviderId {
    match page {
        Open::Catalogue(PageRef::Album(id)) => id.provider(),
        Open::Catalogue(PageRef::Artist(id)) => id.provider(),
        Open::Catalogue(PageRef::Playlist(id)) => id.provider(),
        Open::Catalogue(PageRef::Podcast(id)) => id.provider(),
        Open::Category(id) => id.provider(),
        Open::Home | Open::Explore | Open::Library(_) | Open::Moods => on_show,
    }
}

/// Whether the open page is to be read again now that someone else is, or
/// nobody is, signed in to `changed`: it is a page of that source, and
/// what it holds depends on who is asking, or it could not be read for
/// want of a sign-in.
fn depends_on_account(
    page: &Open,
    needs_sign_in: bool,
    changed: &ProviderId,
    on_show: &ProviderId,
) -> bool {
    let personal = matches!(
        page,
        Open::Home | Open::Library(_) | Open::Catalogue(PageRef::Playlist(_))
    );
    source_of(page, on_show) == changed && (personal || needs_sign_in)
}

/// Whether a provider is the music source on show.
fn on_show(provider: &ProviderId) -> bool {
    context::get().is_some_and(|context| &context.source() == provider)
}

/// Whether the source on show is the one that lists what was saved and
/// the offline playlists. Its pages are read from this computer.
fn on_show_is_offline() -> bool {
    context::get().is_some_and(|context| context.app.offline_source() == Some(context.source()))
}

/// The tracks of a page to save when the whole page is asked for: those
/// of a source that can save, without the ones that are saved, wait or
/// are being saved already. One that failed before is tried again.
fn to_save(
    tracks: Vec<Track>,
    able: &[ProviderId],
    state: impl Fn(&TrackId) -> SaveState,
) -> Vec<Track> {
    tracks
        .into_iter()
        .filter(|track| able.contains(track.id.provider()))
        .filter(|track| matches!(state(&track.id), SaveState::No | SaveState::Failed(_)))
        .collect()
}

/// [`items::mark_rated`] for rows that may be shared, which are copied
/// only if one of them shows the track.
fn mark_rated(rows: &mut Arc<Vec<Row>>, track: &TrackId, status: LikeStatus) -> Vec<usize> {
    if items::rows_showing(rows, track).is_empty() {
        return Vec::new();
    }
    let rows: &mut Vec<Row> = Arc::make_mut(rows);
    items::mark_rated(rows, track, status)
}

/// The same for [`items::rename_playlist`].
fn rename_playlist(rows: &mut Arc<Vec<Row>>, playlist: &PlaylistId, title: &str) -> Vec<usize> {
    if items::rows_showing_playlist(rows, playlist).is_empty() {
        return Vec::new();
    }
    let rows: &mut Vec<Row> = Arc::make_mut(rows);
    items::rename_playlist(rows, playlist, title)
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

/// The headings some rows are under, each once, in the order they come.
fn groups_of(rows: &[Row]) -> Vec<String> {
    let mut groups: Vec<String> = Vec::new();
    for row in rows {
        if !groups.contains(&row.section) {
            groups.push(row.section.clone());
        }
    }
    groups
}

/// Strings as Qt holds a list of them.
fn string_list(strings: &[String]) -> QStringList {
    let mut list = QList::<QString>::default();
    for string in strings {
        list.append(QString::from(string.as_str()));
    }
    QStringList::from(&list)
}

/// How many episodes, in words.
fn episode_count(count: usize) -> String {
    if count == 1 {
        "1 episode".to_owned()
    } else {
        format!("{count} episodes")
    }
}

/// A podcast's page: the show at the top, its episodes under no heading.
fn podcast_page(podcast: azmusic_model::Podcast, episodes: Vec<azmusic_model::Episode>) -> Shown {
    Shown {
        title: podcast.title,
        // How many are listed, which for a show that has run for years is
        // not how many there are.
        subtitle: items::line([
            Some("Podcast".to_owned()),
            podcast.author,
            (!episodes.is_empty()).then(|| episode_count(episodes.len())),
        ]),
        art: items::art_url(&podcast.artwork, HEADER_ART_PX),
        description: podcast.description.unwrap_or_default(),
        subscribed: podcast.subscribed,
        rows: episodes
            .into_iter()
            .map(|episode| Row {
                item: Item::Episode(episode),
                section: String::new(),
            })
            .collect::<Vec<_>>()
            .into(),
        editable: false,
        goes_on: None,
    }
}

/// Items as rows under no heading, as a part of the library has them.
fn unnamed(items: Vec<Item>) -> Vec<Row> {
    let row = |item| Row {
        item,
        section: String::new(),
    };
    items.into_iter().map(row).collect()
}

/// Fetches a page through the App and lays it out. `on_show` is the source
/// it was opened in, which may have been left since.
async fn load(context: &Context, page: &Open, on_show: &ProviderId) -> Result<Shown, CoreError> {
    let page = match page {
        Open::Catalogue(page) => page,
        Open::Moods => {
            let page = context.app.moods(on_show).await?;
            return Ok(Shown {
                title: page.title,
                // Only what a press can open is drawn as a button.
                rows: items::rows_of(page.shelves)
                    .into_iter()
                    .filter(|row| matches!(row.item, Item::Category(_)))
                    .collect::<Vec<_>>()
                    .into(),
                ..Shown::default()
            });
        }
        Open::Category(id) => {
            let page = context.app.category(id).await?;
            return Ok(Shown {
                title: page.title,
                rows: items::rows_of(page.shelves).into(),
                ..Shown::default()
            });
        }
        Open::Home => {
            let page = context.app.home(on_show).await?;
            return Ok(Shown {
                title: "Home".to_owned(),
                rows: items::rows_of(page.shelves).into(),
                ..Shown::default()
            });
        }
        Open::Explore => {
            let page = context.app.explore(on_show).await?;
            return Ok(Shown {
                title: "Explore".to_owned(),
                rows: items::rows_of(page.shelves).into(),
                ..Shown::default()
            });
        }
        Open::Library(section) => {
            let part = context.app.library_part(on_show, *section, None).await?;
            return Ok(Shown {
                title: "Library".to_owned(),
                rows: unnamed(part.items).into(),
                goes_on: part.more,
                ..Shown::default()
            });
        }
    };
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
                rows: track_rows(tracks).into(),
                editable: false,
                description: String::new(),
                ..Shown::default()
            }
        }
        PageRef::Artist(id) => {
            let (artist, page) = context.app.artist(id).await?;
            Shown {
                title: artist.name,
                subtitle: "Artist".to_owned(),
                art: items::art_url(&artist.artwork, HEADER_ART_PX),
                rows: items::rows_of(page.shelves).into(),
                editable: false,
                description: String::new(),
                ..Shown::default()
            }
        }
        PageRef::Playlist(id) => {
            let (playlist, tracks) = context.app.playlist(id).await?;
            // The count the service gives is of the whole playlist, which
            // can be longer than azmusic reads.
            let count = playlist
                .track_count
                .map_or(tracks.len(), |count| (count as usize).max(tracks.len()));
            Shown {
                title: playlist.title,
                subtitle: items::line([
                    Some("Playlist".to_owned()),
                    playlist.owner,
                    Some(items::song_count(count)),
                ]),
                art: items::art_url(&playlist.artwork, HEADER_ART_PX),
                rows: track_rows(tracks).into(),
                editable: playlist.editable,
                description: String::new(),
                ..Shown::default()
            }
        }
        PageRef::Podcast(id) => {
            let (podcast, episodes) = context.app.podcast(id).await?;
            podcast_page(podcast, episodes)
        }
    })
}

impl qobject::PageModel {
    /// Opens a page. See the bridge declaration.
    pub fn open(mut self: Pin<&mut Self>, kind: &QString, id: &QString) {
        let Some(page) = page_here(&kind.to_string(), &id.to_string()) else {
            tracing::warn!(kind = %kind, id = %id, "not a page that can be opened");
            return;
        };
        self.as_mut().turn();
        if self.current.as_ref() == Some(&page) {
            return;
        }
        let place = self.as_mut().leaving();
        if let Some(previous) = self.as_mut().rust_mut().current.take() {
            // The parts of the library are tabs of one page, not pages to
            // go back through.
            let tab = matches!((&previous, &page), (Open::Library(_), Open::Library(_)));
            if !tab {
                self.as_mut().rust_mut().history.push(Visited {
                    page: previous,
                    place,
                });
            }
        }
        // From its top, whether or not the user has been there before.
        self.show(page, Place::default());
    }

    /// Opens a page as the first one. See the bridge declaration.
    pub fn open_first(mut self: Pin<&mut Self>, kind: &QString) {
        self.as_mut().turn();
        let coming = match (page_here(&kind.to_string(), ""), context::get()) {
            (Some(page), Some(context)) => self.awaits_first(&page, &context.source()),
            _ => false,
        };
        if !coming {
            self.as_mut().close();
            self.open(kind, &QString::default());
        }
    }

    /// Takes up a source's pages. See the bridge declaration.
    pub fn resume(mut self: Pin<&mut Self>) -> bool {
        self.as_mut().turn();
        if self.current.is_none()
            && let Some(left) = self.as_mut().rust_mut().take_up()
        {
            self.as_mut().show(left.page, left.place);
        }
        self.current.is_some()
    }

    /// Follows a change of the source on show, by whichever way it is
    /// heard of first: the window is told of it apart from this. With a
    /// page open, the page the new source was left at takes its place,
    /// or its first page where it was not shown before.
    fn turn(mut self: Pin<&mut Self>) {
        let Some(context) = context::get() else {
            return;
        };
        let source = context.source();
        if self.source.as_ref() == Some(&source) {
            return;
        }
        let was_open = self.current.is_some();
        let place = self.as_mut().leaving();
        let now = Instant::now();
        self.as_mut().rust_mut().turn_to(&source, place, now);
        self.as_mut().able(context);
        if !was_open {
            return;
        }
        let left = if self.left.contains_key(&source) {
            self.as_mut().rust_mut().take_up()
        } else {
            page_here(
                crate::sources::Pages::of(&context.app, &source).landing(),
                "",
            )
            .map(|page| Visited {
                page,
                place: Place::default(),
            })
        };
        match left {
            Some(left) => self.show(left.page, left.place),
            None => self.close(),
        }
    }

    /// Notes what the source on show can do that its pages offer.
    fn able(mut self: Pin<&mut Self>, context: &Context) {
        let source = context.source();
        let can = |capability| context.app.can(&source, capability);
        self.as_mut().set_has_moods(can(Capability::Moods));
        self.set_has_subscriptions(can(Capability::Subscriptions));
    }

    /// Goes back a page. See the bridge declaration.
    pub fn back(mut self: Pin<&mut Self>) {
        self.as_mut().turn();
        if let Some(previous) = self.as_mut().rust_mut().history.pop() {
            self.show(previous.page, previous.place);
        }
    }

    /// Where the user is on the open page, asked of the view before
    /// anything of the page changes. While a page they are going back to
    /// has yet to come, or could not be had, it is where they were on it
    /// before.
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
        let place = match &self.held {
            Some((spot, place)) if spot.is_about(&view) => place.clone(),
            _ => Place::noted(&self.rows, &self.layout, view, self.all_of.clone()),
        };
        self.as_mut().rust_mut().noted = Some(place);
    }

    /// Has the view go to where the user was on the page, once what it
    /// holds is there. What of that has gone since is not looked for
    /// again.
    fn come_back(mut self: Pin<&mut Self>) {
        let Some(place) = self.as_mut().rust_mut().returning.take() else {
            return;
        };
        if let Some(spot) = place.find(&self.rows, &self.layout) {
            self.place_found(spot.line, spot.past, spot.keyboard, spot.column);
        }
    }

    /// Breaks the lines for so many cards. See the bridge declaration.
    pub fn lay_out(mut self: Pin<&mut Self>, columns: i32) {
        let columns = usize::try_from(columns).unwrap_or(1).max(1);
        if self.columns == columns {
            return;
        }
        if self.rows.is_empty() {
            self.as_mut().rust_mut().columns = columns;
            return;
        }
        let place = self.as_mut().leaving();
        self.as_mut().rust_mut().columns = columns;
        self.as_mut().relaid();
        if let Some(spot) = place.find(&self.rows, &self.layout) {
            self.as_mut().rust_mut().held = Some((spot, place));
            self.place_found(spot.line, spot.past, spot.keyboard, spot.column);
        }
    }

    /// Shows all under a heading, or not. See the bridge declaration.
    pub fn show_all(mut self: Pin<&mut Self>, section: &QString, all: bool) {
        let section = section.to_string();
        let mut state = self.as_mut().rust_mut();
        state.all_of.retain(|shown| *shown != section);
        if all {
            state.all_of.push(section);
        }
        self.relaid();
    }

    /// Lays the lines out anew for the same rows, and tells views which
    /// came, which went and which hold other cards. No view is reset, so
    /// a picture that stays in sight is not fetched or drawn afresh.
    fn relaid(mut self: Pin<&mut Self>) {
        let to = self.laid();
        for exchange in self.layout.exchanges(&to) {
            self.as_mut().stepped(exchange.step, |model| {
                model.rust_mut().layout.put(&exchange);
            });
            self.as_mut().redrawn(exchange.redrawn);
        }
        self.settled(to);
    }

    /// Makes a change to the page that adds or takes away the lines
    /// `step` says, with views told before and after.
    fn stepped(mut self: Pin<&mut Self>, step: Step, change: impl FnOnce(Pin<&mut Self>)) {
        let root = QModelIndex::default();
        let line = |line: usize| i32::try_from(line).unwrap_or(i32::MAX);
        // SAFETY: begin and end are called as a pair around the change, on
        // the Qt thread, as QAbstractItemModel requires.
        unsafe {
            match step {
                Step::Fewer(first, last) => {
                    self.as_mut()
                        .begin_remove_rows(&root, line(first), line(last));
                    change(self.as_mut());
                    self.as_mut().end_remove_rows();
                }
                Step::More(first, last) => {
                    self.as_mut()
                        .begin_insert_rows(&root, line(first), line(last));
                    change(self.as_mut());
                    self.as_mut().end_insert_rows();
                }
                Step::Same => change(self.as_mut()),
                Step::Anew => {
                    self.as_mut().begin_reset_model();
                    change(self.as_mut());
                    self.as_mut().end_reset_model();
                }
            }
        }
    }

    /// Takes a layout whose lines views know of already, and says which
    /// headings have more under them.
    fn settled(mut self: Pin<&mut Self>, layout: Layout) {
        let (folded, unfolded) = layout.sections();
        let (folded, unfolded) = (string_list(folded), string_list(unfolded));
        // Whatever the lines are now, a place in the ones before is no
        // longer one in these.
        self.as_mut().rust_mut().held = None;
        self.as_mut().rust_mut().layout = layout;
        self.as_mut().set_folded(folded);
        self.set_unfolded(unfolded);
    }

    /// Tells views that these lines, the first to the last, hold other
    /// cards.
    fn redrawn(self: Pin<&mut Self>, lines: Option<(usize, usize)>) {
        if let Some((first, last)) = lines {
            self.told(first, last, &[items::CARDS_ROLE, items::PLACE_ROLE]);
        }
    }

    /// Tells views that lines hold new values for some roles.
    fn told(self: Pin<&mut Self>, first: usize, last: usize, roles: &[i32]) {
        let (Ok(first), Ok(last)) = (i32::try_from(first), i32::try_from(last)) else {
            return;
        };
        let mut list = QList::<i32>::default();
        for role in roles {
            list.append(*role);
        }
        let first = self.index(first, 0, &QModelIndex::default());
        let last = self.index(last, 0, &QModelIndex::default());
        self.data_changed(&first, &last, &list);
    }

    /// Tells views that some rows hold new values: for these roles where
    /// a row has a line to itself, and with the whole line where it is a
    /// card. A card that is not shown is nobody's business.
    fn changed(mut self: Pin<&mut Self>, rows: Vec<usize>, roles: &[i32]) {
        for row in rows {
            let Some((line, _)) = self.layout.place_of(row) else {
                continue;
            };
            let card = matches!(self.layout.line(line), Some(Line::Cards(..)));
            let roles = if card { &[items::CARDS_ROLE] } else { roles };
            self.as_mut().told(line, line, roles);
        }
    }

    /// Takes a row out of the page, where it is.
    fn take_out(mut self: Pin<&mut Self>, at: usize) {
        if at >= self.rows.len() {
            return;
        }
        // How the page is laid out without it, before views hear of it.
        let row = Arc::make_mut(&mut self.as_mut().rust_mut().rows).remove(at);
        let to = self.laid();
        Arc::make_mut(&mut self.as_mut().rust_mut().rows).insert(at, row);
        let (step, redrawn) = self.layout.without(at, &to);
        let place = (step == Step::Anew).then(|| self.as_mut().leaving());
        self.as_mut().stepped(step, |model| {
            let mut state = model.rust_mut();
            Arc::make_mut(&mut state.rows).remove(at);
            state.layout.clone_from(&to);
        });
        self.as_mut().settled(to);
        self.as_mut().redrawn(redrawn);
        self.as_mut().renumbered(at);
        self.back_at(place);
    }

    /// Puts a row in the page, before the one that is at `at`.
    fn put_in(mut self: Pin<&mut Self>, at: usize, row: Row) {
        // As above, the other way about.
        Arc::make_mut(&mut self.as_mut().rust_mut().rows).insert(at, row);
        let to = self.laid();
        let row = Arc::make_mut(&mut self.as_mut().rust_mut().rows).remove(at);
        let (step, redrawn) = self.layout.with(at, &to);
        let place = (step == Step::Anew).then(|| self.as_mut().leaving());
        self.as_mut().stepped(step, |model| {
            let mut state = model.rust_mut();
            Arc::make_mut(&mut state.rows).insert(at, row);
            state.layout.clone_from(&to);
        });
        self.as_mut().settled(to);
        self.as_mut().redrawn(redrawn);
        self.as_mut().renumbered(at);
        self.back_at(place);
    }

    /// Has a view that was told everything is new go to where it was.
    fn back_at(self: Pin<&mut Self>, place: Option<Place>) {
        let spot = place.and_then(|place| place.find(&self.rows, &self.layout));
        if let Some(spot) = spot {
            self.place_found(spot.line, spot.past, spot.keyboard, spot.column);
        }
    }

    /// Tells views that what the page holds from `at` on goes by other
    /// numbers than before. A view is told of its lines' numbers by Qt;
    /// these are azmusic's own.
    fn renumbered(self: Pin<&mut Self>, at: usize) {
        let lines = self.layout.len();
        // What is there now may be a card that is not shown.
        let first = (at..self.rows.len()).find_map(|row| self.layout.place_of(row));
        if let Some((first, _)) = first {
            self.told(first, lines - 1, &[items::PLACE_ROLE]);
        }
    }

    /// Asks for what follows the last row. See the bridge declaration.
    pub fn more(mut self: Pin<&mut Self>) {
        self.as_mut().turn();
        let (Some(context), Some(on_show)) = (context::get(), self.source.clone()) else {
            return;
        };
        let (Some(page @ Open::Library(section)), Some(after)) =
            (self.current.clone(), self.goes_on.clone())
        else {
            return;
        };
        if self.loading_more || self.busy {
            return;
        }
        self.as_mut().set_more_error(QString::default());
        self.as_mut().set_loading_more(true);
        tracing::debug!(?page, "asking the service for more of the page");
        let generation = self.generation;
        let epoch = self.cache.epoch_of(&on_show);
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            let part = context
                .app
                .library_part(&on_show, section, Some(&after))
                .await
                .map(|part| More {
                    rows: cards::gathered(unnamed(part.items)),
                    goes_on: part.more,
                });
            // The closure runs on the Qt thread, as in `show`.
            let _ = qt_thread.queue(move |mut model| {
                let still_open = model.generation == generation;
                if let Ok(more) = &part {
                    model
                        .as_mut()
                        .read_on(&page, &on_show, &after, more, (still_open, epoch));
                }
                if !still_open {
                    return;
                }
                if let Err(error) = &part {
                    tracing::warn!(%error, "could not read on in the page");
                    model
                        .as_mut()
                        .set_more_error(QString::from(error.to_string()));
                }
                // Last: it is what the view asks for the next part by.
                model.set_loading_more(false);
            });
        });
    }

    /// Adds what follows a page to it: to the page on show, if it is
    /// `still_open`, and to the one that is kept, unless something was
    /// dropped since `epoch`, since the answer is from before that.
    ///
    /// The two are one list as a rule, and one of 20,000 songs is not to be
    /// copied for each hundred that come.
    fn read_on(
        mut self: Pin<&mut Self>,
        page: &Open,
        on_show: &ProviderId,
        after: &str,
        more: &More,
        (still_open, epoch): (bool, u64),
    ) {
        let kept = self
            .as_mut()
            .rust_mut()
            .cache_of(on_show)
            .filter(|cache| cache.epoch_of(on_show) == epoch)
            .and_then(|cache| cache.ending(page, after));
        let one_list = still_open
            && kept
                .as_ref()
                .is_some_and(|kept| Arc::ptr_eq(&kept.rows, &self.rows));
        let mut kept = kept.map(|mut kept| {
            if one_list {
                kept.rows = Arc::default();
            }
            kept
        });
        if still_open {
            self.as_mut().lengthened(more);
        }
        if let Some(kept) = &mut kept {
            if one_list {
                kept.rows = self.rows.clone();
            } else {
                Arc::make_mut(&mut kept.rows).extend_from_slice(&more.rows);
            }
            kept.goes_on.clone_from(&more.goes_on);
        }
        if let Some(kept) = kept
            && let Some(cache) = self.as_mut().rust_mut().cache_of(on_show)
        {
            // For as long again: it may take the user longer than that to
            // get to the end, and it is where they come back to.
            cache.keep(page.clone(), kept, Instant::now());
        }
    }

    /// Puts what follows the last row after it.
    fn lengthened(mut self: Pin<&mut Self>, more: &More) {
        // How the page is laid out with it, before views hear of it.
        let before = self.rows.len();
        Arc::make_mut(&mut self.as_mut().rust_mut().rows).extend_from_slice(&more.rows);
        let to = self.laid();
        let mut rows = Arc::make_mut(&mut self.as_mut().rust_mut().rows).split_off(before);
        let (step, redrawn) = self.layout.longer(&to);
        self.as_mut().stepped(step, |model| {
            let mut state = model.rust_mut();
            Arc::make_mut(&mut state.rows).append(&mut rows);
            state.layout.clone_from(&to);
        });
        self.as_mut().settled(to);
        self.as_mut().redrawn(redrawn);
        let playable = *self.playable() || more.rows.iter().any(|row| row.item.track().is_some());
        self.as_mut().set_playable(playable);
        self.go_on(more.goes_on.clone());
    }

    /// Notes what follows the last row.
    fn go_on(mut self: Pin<&mut Self>, goes_on: Option<String>) {
        let has_more = goes_on.is_some();
        self.as_mut().rust_mut().goes_on = goes_on;
        self.set_has_more(has_more);
    }

    /// Asks for the page again. See the bridge declaration.
    pub fn reload(mut self: Pin<&mut Self>) {
        self.as_mut().turn();
        let place = self.as_mut().leaving();
        if let Some(page) = self.as_mut().rust_mut().current.take() {
            self.as_mut().rust_mut().cache.forget(&page);
            self.show(page, place);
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
            state.returning = None;
            state.all_of.clear();
        }
        self.as_mut().set_kind(QString::default());
        self.as_mut().set_section(QString::default());
        self.as_mut().set_page_id(QString::default());
        self.as_mut().set_can_go_back(false);
        self.as_mut().set_busy(false);
        self.as_mut().set_error(QString::default());
        self.as_mut().set_needs_sign_in(false);
        self.as_mut().set_can_subscribe(false);
        self.as_mut().put(Shown::default());
    }

    /// Makes `page` the open one: shows it as it was fetched a short while
    /// ago, or fetches it. `place` is where on it the user was, if they
    /// are going back to it.
    fn show(mut self: Pin<&mut Self>, page: Open, place: Place) {
        let generation = self.generation + 1;
        let can_go_back = !self.history.is_empty();
        let (section, id) = names_of(&page);
        // The page that is up asked for again, as by *Try again*: the
        // rows that led here are gone by now, and what it said of itself
        // still holds.
        let taken_up = std::mem::take(&mut self.as_mut().rust_mut().taken_up_followed);
        let said_before = taken_up
            || *self.subscribed()
                && self.kind().to_string() == kind_name(&page)
                && self.page_id().to_string() == id;
        self.as_mut().rust_mut().generation = generation;
        self.as_mut().rust_mut().current = Some(page.clone());
        self.as_mut().rust_mut().all_of.clone_from(&place.all_of);
        self.as_mut().rust_mut().returning = (place != Place::default()).then_some(place);
        self.as_mut().set_kind(QString::from(kind_name(&page)));
        self.as_mut().set_section(QString::from(section));
        self.as_mut().set_page_id(QString::from(id));
        self.as_mut().set_can_go_back(can_go_back);
        self.as_mut().set_error(QString::default());
        self.as_mut().set_needs_sign_in(false);
        // What the row that led here said of a podcast, which is all
        // there is to go by where its page cannot be read: a show whose
        // feed has gone is let go of from that page.
        let (can_follow, followed) = match &page {
            Open::Catalogue(PageRef::Podcast(id)) => {
                let can = Capability::Subscriptions;
                let led_here = |row: &Row| matches!(&row.item, Item::Podcast(show) if &show.id == id && show.subscribed);
                (
                    context::get().is_some_and(|context| context.app.can(id.provider(), can)),
                    said_before || self.rows.iter().any(led_here),
                )
            }
            _ => (false, false),
        };
        self.as_mut().set_can_subscribe(can_follow);
        let kept = self.as_mut().rust_mut().cache.get(&page, Instant::now());
        if let Some(shown) = kept {
            // An answer still on its way for the page before is dropped by
            // the generation; nothing is asked for this one.
            tracing::debug!(
                ?page,
                "showing the page as it was fetched a short while ago"
            );
            self.as_mut().set_busy(false);
            self.as_mut().put(shown);
            self.come_back();
            return;
        }
        tracing::debug!(?page, "asking the service for the page");
        // Nothing of the page before stays up under the new page's name.
        self.as_mut().put(Shown::default());
        self.as_mut().set_subscribed(followed);

        let (Some(context), Some(on_show)) = (context::get(), self.source.clone()) else {
            return;
        };
        self.as_mut().set_busy(true);
        let source = source_of(&page, &on_show).clone();
        let epoch = self.cache.epoch_of(&source);
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            let result = load(context, &page, &on_show).await.map(|shown| Shown {
                rows: cards::gathered(Arc::unwrap_or_clone(shown.rows)).into(),
                ..shown
            });
            // The closure runs on the Qt thread. Queuing fails only if the
            // model is gone, in which case there is nobody to tell.
            let _ = qt_thread.queue(move |mut model| {
                // Kept even if the user has gone elsewhere meanwhile, to
                // another source for one: the service was asked, and they
                // may come back. Not if something was dropped since, such
                // as on a sign-out: the answer is from before that.
                if let Ok(shown) = &result {
                    let mut state = model.as_mut().rust_mut();
                    if let Some(cache) = state.cache_of(&on_show)
                        && cache.epoch_of(&source) == epoch
                    {
                        cache.keep(page.clone(), shown.clone(), Instant::now());
                    }
                }
                if model.generation != generation {
                    return;
                }
                let come = result.is_ok();
                match result {
                    Ok(shown) => model.as_mut().put(shown),
                    Err(error) => {
                        tracing::warn!(%error, "could not open the page");
                        let unsigned = matches!(
                            error,
                            CoreError::Provider(
                                ProviderError::AuthRequired | ProviderError::AuthExpired
                            )
                        );
                        model.as_mut().set_needs_sign_in(unsigned);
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

    /// Puts a page's contents up, telling attached views to rebuild.
    fn put(mut self: Pin<&mut Self>, shown: Shown) {
        self.as_mut().set_title(QString::from(shown.title));
        self.as_mut().set_subtitle(QString::from(shown.subtitle));
        self.as_mut().set_art(QString::from(shown.art));
        self.as_mut()
            .set_description(QString::from(shown.description));
        self.as_mut().set_subscribed(shown.subscribed);
        let playable = shown.rows.iter().any(|row| row.item.track().is_some());
        self.as_mut().set_playable(playable);
        self.as_mut().set_editable(shown.editable);
        // An answer on its way for the page before is dropped.
        self.as_mut().set_loading_more(false);
        self.as_mut().set_more_error(QString::default());
        self.as_mut().go_on(None);
        // The grid of moods and genres is laid out by these; a page drawn
        // as a list has no use for them.
        let groups = if self.current == Some(Open::Moods) {
            groups_of(&shown.rows)
        } else {
            Vec::new()
        };
        // Emptied before the rows change and filled after, so that the
        // grid never has headings for rows that are not there yet.
        self.as_mut().set_groups(QStringList::default());
        // SAFETY: begin and end are called as a pair around the change, on
        // the Qt thread, as QAbstractItemModel requires.
        unsafe { self.as_mut().begin_reset_model() };
        self.as_mut().rust_mut().rows = shown.rows;
        let layout = self.laid();
        self.as_mut().rust_mut().layout.clone_from(&layout);
        unsafe { self.as_mut().end_reset_model() };
        self.as_mut().settled(layout);
        self.as_mut().set_groups(string_list(&groups));
        // Last, since the view asks for more by it.
        self.go_on(shown.goes_on);
    }

    /// Follows what the core says changed. A rating is shown on the rows
    /// where they are; anything bigger fetches the page again.
    /// The pages kept of the sources that were left follow it too.
    fn heard(mut self: Pin<&mut Self>, event: Event) {
        self.as_mut().turn();
        match event {
            Event::Rated { track, status } => {
                for (source, cache) in self.as_mut().rust_mut().caches() {
                    cache.rated(&track, status, track.provider() == source);
                }
                let unliked_here = status != LikeStatus::Liked
                    && self.current == Some(Open::Library(LibrarySection::Liked));
                if unliked_here {
                    // Not fetched again: asked straight after the change,
                    // the service still lists the song, and it would come
                    // back looking liked.
                    let before = self.rows.len();
                    self.as_mut().dropped(&track);
                    let taken_out = before - self.rows.len();
                    tracing::info!(taken_out, "a like was taken back on the liked songs");
                } else {
                    self.rated(&track, status);
                }
            }
            Event::SaveChanged { tracks, .. } => self.saved_changed(Some(&tracks)),
            Event::PlaylistChanged(changed) => {
                let listed_here = on_show(changed.provider());
                if !listed_here {
                    self.as_mut().relisted_elsewhere(changed.provider());
                }
                let page = Open::Catalogue(PageRef::Playlist(changed));
                for (_, cache) in self.as_mut().rust_mut().caches() {
                    cache.forget(&page);
                }
                if self.current == Some(page) {
                    self.reload();
                } else if listed_here && on_show_is_offline() {
                    self.as_mut().recounted();
                }
            }
            Event::PlaylistCreated(playlist) => {
                // A playlist of another source than the one on show, as
                // an offline one made from a song's menu, is no part of
                // the lists here.
                if !on_show(playlist.id.provider()) {
                    if let Some(cache) = self.as_mut().rust_mut().cache_of(playlist.id.provider()) {
                        cache.playlist_made();
                    }
                    self.relisted_elsewhere(playlist.id.provider());
                    return;
                }
                self.as_mut().rust_mut().cache.playlist_made();
                // Shown where the user is looking, without asking: the
                // service may not list it yet.
                if self.current == Some(PLAYLISTS) && !self.busy {
                    self.added(playlist);
                } else if on_show_is_offline() {
                    self.as_mut().relisted();
                }
            }
            Event::PlaylistEdited {
                playlist,
                title: Some(title),
                ..
            } => {
                for (_, cache) in self.as_mut().rust_mut().caches() {
                    cache.playlist_renamed(&playlist, &title);
                }
                self.as_mut().renamed(&playlist, &title);
            }
            Event::PlaylistDeleted(playlist) => {
                for (_, cache) in self.as_mut().rust_mut().caches() {
                    cache.playlist_deleted(&playlist);
                }
                let page = Open::Catalogue(PageRef::Playlist(playlist.clone()));
                self.as_mut().rust_mut().gone_elsewhere(&page);
                self.gone(&playlist);
            }
            Event::SourceChanged => {
                let Some(context) = context::get() else {
                    return;
                };
                // The switch itself was followed above.
                self.able(context);
            }
            Event::SourceRefreshed(source) => {
                let Some(context) = context::get() else {
                    return;
                };
                if let Some(cache) = self.as_mut().rust_mut().cache_of(&source) {
                    cache.clear();
                }
                if source != context.source() {
                    return;
                }
                // What it suggests and what it holds are what changed.
                // An album or a playlist is left as it is on show: the
                // list would jump under the user for a look through
                // folders they did not ask for.
                let lists = matches!(self.current, Some(Open::Home | Open::Library(_)));
                if lists && !self.busy {
                    self.reload();
                }
            }
            Event::SubscriptionChanged { podcast, on } => {
                let listed_here = on_show(podcast.provider());
                for (source, cache) in self.as_mut().rust_mut().caches() {
                    cache.followed(&podcast, on, podcast.provider() == source);
                }
                let own = Open::Catalogue(PageRef::Podcast(podcast));
                self.as_mut().rust_mut().followed_elsewhere(&own, on);
                if self.current == Some(own) {
                    self.set_subscribed(on);
                } else if listed_here
                    && matches!(self.current, Some(Open::Home | PODCASTS))
                    && !self.busy
                {
                    // Followed or let go of from somewhere else than
                    // its page, with a list of what is followed open.
                    self.reload();
                }
            }
            Event::SubscriptionsImported { provider, .. } => {
                let Some(context) = context::get() else {
                    return;
                };
                let on_show = context.source();
                for (source, cache) in self.as_mut().rust_mut().caches() {
                    cache.forget_source(&provider, source);
                }
                let lists = matches!(self.current, Some(Open::Home | Open::Library(_)));
                if provider == on_show && lists && !self.busy {
                    self.reload();
                }
            }
            Event::AccountChanged(changed) => {
                let Some(context) = context::get() else {
                    return;
                };
                // Each source is signed in to by itself, at start-up one
                // after another: the others' pages stay as they are.
                let on_show = context.source();
                for (source, cache) in self.as_mut().rust_mut().caches() {
                    cache.forget_source(&changed, source);
                }
                let again = self.current.as_ref().is_some_and(|page| {
                    depends_on_account(page, self.needs_sign_in, &changed, &on_show)
                });
                if again {
                    self.reload();
                }
            }
            _ => {}
        }
    }

    /// Follows an offline playlist that was made or changed while another
    /// source is on show: the Offline source's lists of playlists are
    /// read again when it is gone back to. `source` is the playlist's.
    fn relisted_elsewhere(mut self: Pin<&mut Self>, source: &ProviderId) {
        let offline = context::get().and_then(|context| context.app.offline_source());
        if offline.as_ref() != Some(source) {
            return;
        }
        if let Some(cache) = self.as_mut().rust_mut().cache_of(source) {
            cache.forget(&Open::Home);
            cache.forget(&PLAYLISTS);
        }
    }

    /// Follows an offline playlist that was made while the Offline
    /// source is on show and its list of playlists is not: the kept
    /// copies of its lists are dropped, and its home, which lists the
    /// playlists too, is read again if it is the page on show. Reading
    /// it asks no service anything.
    fn relisted(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().cache.forget(&Open::Home);
        self.as_mut().rust_mut().cache.forget(&PLAYLISTS);
        if self.current == Some(Open::Home) && !self.busy {
            self.reload();
        }
    }

    /// Follows songs going into or out of an offline playlist while the
    /// Offline source is on show: the rows that show the playlist say
    /// how many songs it holds, and are told the new number where they
    /// are, so the list stays where the user has it.
    fn recounted(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().cache.forget(&Open::Home);
        self.as_mut().rust_mut().cache.forget(&PLAYLISTS);
        let Some(context) = context::get() else {
            return;
        };
        let generation = self.generation;
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            let playlists = context.app.offline_playlists();
            let _ = qt_thread.queue(move |mut model| {
                if model.generation != generation {
                    return;
                }
                let mut state = model.as_mut().rust_mut();
                let rows: &mut Vec<Row> = Arc::make_mut(&mut state.rows);
                let changed = items::refresh_playlists(rows, &playlists);
                model.changed(changed, &[items::SUBTITLE_ROLE, items::ART_ROLE]);
            });
        });
    }

    /// Tells views that the saved state of these tracks changed, or, with
    /// none named, that any track's may have: on the rows that show them.
    /// The rows hold nothing of it: it is read from the core when a view
    /// asks.
    fn saved_changed(mut self: Pin<&mut Self>, tracks: Option<&[TrackId]>) {
        let line = |row: i32| Some(self.layout.place_of(usize::try_from(row).ok()?)?.0);
        // Tracks that follow one another have lines that do.
        let lines: Vec<_> = items::runs_showing(items::tracks_of(&self.rows), tracks)
            .into_iter()
            .filter_map(|(first, last)| Some((line(first)?, line(last)?)))
            .collect();
        for (first, last) in lines {
            self.as_mut().told(first, last, &[items::SAVED_ROLE]);
        }
    }

    /// Takes a track's rows out of the list, where it is.
    fn dropped(mut self: Pin<&mut Self>, track: &TrackId) {
        for row in items::rows_showing(&self.rows, track) {
            self.as_mut().take_out(row);
        }
        let playable = self.rows.iter().any(|row| row.item.track().is_some());
        self.as_mut().set_playable(playable);
    }

    /// Puts a playlist the user has just made at the top of the list of
    /// their playlists, unless it is there.
    fn added(self: Pin<&mut Self>, playlist: Playlist) {
        if !items::rows_showing_playlist(&self.rows, &playlist.id).is_empty() {
            return;
        }
        let row = Row {
            item: Item::Playlist(playlist),
            section: String::new(),
        };
        self.put_in(0, row);
    }

    /// Shows a playlist's new title: at the top of its own page, and on
    /// the rows that show the playlist.
    fn renamed(mut self: Pin<&mut Self>, playlist: &PlaylistId, title: &str) {
        if self.current == Some(Open::Catalogue(PageRef::Playlist(playlist.clone()))) {
            self.as_mut().set_title(QString::from(title));
        }
        let changed = rename_playlist(&mut self.as_mut().rust_mut().rows, playlist, title);
        self.changed(changed, &[items::TITLE_ROLE]);
    }

    /// Follows a playlist being deleted: there is no going back to its
    /// page, and whoever is on it is taken to where they came from.
    fn gone(mut self: Pin<&mut Self>, playlist: &PlaylistId) {
        let page = Open::Catalogue(PageRef::Playlist(playlist.clone()));
        self.as_mut()
            .rust_mut()
            .history
            .retain(|before| before.page != page);
        if self.current == Some(page) {
            match self.as_mut().rust_mut().history.pop() {
                Some(before) => self.show(before.page, before.place),
                // Opened from a search or a link: the window knows where
                // it was before, the model does not.
                None => {
                    self.as_mut().close();
                    self.page_gone();
                }
            }
            return;
        }
        let can_go_back = !self.history.is_empty();
        self.as_mut().set_can_go_back(can_go_back);
        for row in items::rows_showing_playlist(&self.rows, playlist) {
            self.as_mut().take_out(row);
        }
    }

    /// Shows a track's new rating on its rows without rebuilding the list.
    fn rated(mut self: Pin<&mut Self>, track: &TrackId, status: LikeStatus) {
        let changed = mark_rated(&mut self.as_mut().rust_mut().rows, track, status);
        self.changed(changed, &[items::LIKED_ROLE, items::DISLIKED_ROLE]);
    }

    /// The tracks "play all" means: every track of an album or a playlist,
    /// and an artist's first shelf of songs rather than everything on the
    /// page.
    fn tracks_to_play(&self) -> Vec<Track> {
        let first = self
            .rows
            .iter()
            .position(|row| row.item.track().is_some())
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

    /// Saves the page. See the bridge declaration.
    pub fn save_all(self: Pin<&mut Self>) -> i32 {
        let Some(context) = context::get() else {
            return 0;
        };
        let able = crate::sources::savable(&context.app, &context.app.sources());
        let tracks = to_save(self.tracks_to_play(), &able, |track| {
            context.app.save_state(track)
        });
        let count = i32::try_from(tracks.len()).unwrap_or(i32::MAX);
        items::send_if(items::save_command(tracks));
        count
    }

    /// Copies the page into an offline playlist. See the bridge
    /// declaration.
    pub fn copy_to_offline(self: Pin<&mut Self>, title: &QString) {
        let tracks = self.tracks_to_play();
        if !tracks.is_empty() {
            items::send_if(items::offline_new_command(&title.to_string(), tracks));
        }
    }

    /// Follows the open podcast or lets go of it. See the bridge
    /// declaration.
    pub fn follow(self: Pin<&mut Self>, on: bool) {
        if !self.can_subscribe {
            return;
        }
        if let Some(Open::Catalogue(PageRef::Podcast(podcast))) = &self.current {
            let podcast = podcast.clone();
            items::send(vec![Command::SetSubscribed { podcast, on }]);
        }
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let line = usize::try_from(index.row())
            .ok()
            .and_then(|line| self.layout.line(line));
        match line {
            Some(Line::Row(row)) => items::data_at(&self.rows, row, role),
            Some(Line::Cards(rows, alike)) => items::cards_data(&self.rows, rows, alike, role),
            None => QVariant::default(),
        }
    }

    fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        items::role_names()
    }

    fn row_count(&self, _parent: &QModelIndex) -> i32 {
        i32::try_from(self.layout.len()).unwrap_or(i32::MAX)
    }
}

impl cxx_qt::Initialize for qobject::PageModel {
    /// Follows the core's events for as long as the model lives.
    fn initialize(mut self: Pin<&mut Self>) {
        let Some(context) = context::get() else {
            return;
        };
        // Before anything is read, or a change between the two is missed.
        let mut events = context.app.listen();
        // What a provider can do does not change while azmusic runs,
        // but which provider is on show does: see `heard`.
        self.as_mut().able(context);
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            loop {
                let queued = match events.recv().await {
                    Some(Heard::Event(
                        event @ (Event::Rated { .. }
                        | Event::SaveChanged { .. }
                        | Event::PlaylistChanged(_)
                        | Event::PlaylistCreated(_)
                        | Event::PlaylistEdited { .. }
                        | Event::PlaylistDeleted(_)
                        | Event::AccountChanged(_)
                        | Event::SourceChanged
                        | Event::SourceRefreshed(_)
                        | Event::SubscriptionChanged { .. }
                        | Event::SubscriptionsImported { .. }),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn song(raw: &str, like: LikeStatus) -> Row {
        let provider = azmusic_model::ProviderId::new("fake").expect("a provider id");
        Row {
            item: Item::Track(Track {
                id: TrackId::new(provider, raw).expect("a track id"),
                title: raw.to_owned(),
                artists: Vec::new(),
                album: None,
                duration: None,
                artwork: azmusic_model::Artwork::default(),
                explicit: false,
                like,
            }),
            section: String::new(),
        }
    }

    fn page(title: &str, rows: Vec<Row>) -> Shown {
        Shown {
            title: title.to_owned(),
            rows: rows.into(),
            ..Shown::default()
        }
    }

    fn likes(shown: &Shown) -> Vec<(String, LikeStatus)> {
        shown
            .rows
            .iter()
            .filter_map(|row| match &row.item {
                Item::Track(track) => Some((track.id.raw().to_owned(), track.like)),
                _ => None,
            })
            .collect()
    }

    const LIKED: Open = Open::Library(LibrarySection::Liked);
    const SONGS: Open = Open::Library(LibrarySection::Tracks);

    #[test]
    fn a_page_fetched_a_short_while_ago_is_shown_again_without_asking() {
        let start = Instant::now();
        let mut cache = PageCache::default();
        assert_eq!(cache.get(&Open::Home, start), None);

        cache.keep(Open::Home, page("Home", Vec::new()), start);
        cache.keep(Open::Explore, page("Explore", Vec::new()), start);
        let soon = start + KEPT_FOR - Duration::from_secs(1);
        assert_eq!(
            cache.get(&Open::Home, soon).map(|shown| shown.title),
            Some("Home".into())
        );
        assert_eq!(cache.get(&LIKED, soon), None, "never fetched");

        // Fetched again, it is the newer one that is kept, for as long
        // again.
        cache.keep(Open::Home, page("Home, later", Vec::new()), soon);
        let later = start + KEPT_FOR + Duration::from_secs(1);
        assert_eq!(cache.get(&Open::Explore, later), None, "too long ago");
        assert_eq!(
            cache.get(&Open::Home, later).map(|shown| shown.title),
            Some("Home, later".into())
        );
    }

    /// A library of 20,000 songs is 21 MB: the page on show and the one
    /// kept for going back to are one list, until a row of it changes.
    #[test]
    fn a_page_on_show_is_not_held_twice() {
        let start = Instant::now();
        let mut cache = PageCache::default();
        let songs = ["a", "b"].map(|raw| song(raw, LikeStatus::Indifferent));
        cache.keep(SONGS, page("Songs", songs.to_vec()), start);
        let mut on_show = cache.get(&SONGS, start).expect("just kept");
        let again = cache.get(&SONGS, start).expect("just kept");
        assert!(Arc::ptr_eq(&on_show.rows, &again.rows));
        drop(again);

        // A song of another page being rated is no reason to copy it.
        let track = |raw: &str| TrackId::new(ProviderId::new("fake").expect("valid"), raw);
        let (elsewhere, here) = (track("z").expect("valid"), track("a").expect("valid"));
        cache.rated(&elsewhere, LikeStatus::Disliked, true);
        assert!(mark_rated(&mut on_show.rows, &elsewhere, LikeStatus::Disliked).is_empty());
        let kept = cache.get(&SONGS, start).expect("still kept");
        assert!(Arc::ptr_eq(&on_show.rows, &kept.rows));
        drop(kept);

        // One of its own is marked on the kept page, and the page on
        // show still finds which rows it has to tell its view of.
        cache.rated(&here, LikeStatus::Disliked, true);
        let changed = mark_rated(&mut on_show.rows, &here, LikeStatus::Disliked);
        assert_eq!(changed, [0]);
        let kept = cache.get(&SONGS, start).expect("still kept");
        assert_eq!(likes(&kept), likes(&on_show));
        assert_eq!(likes(&kept)[0], ("a".to_owned(), LikeStatus::Disliked));
    }

    #[test]
    fn a_page_that_goes_on_is_kept_from_where_it_was_read_to() {
        let start = Instant::now();
        let mut cache = PageCache::default();
        let begins = Shown {
            goes_on: Some("2".to_owned()),
            ..page("Songs", vec![song("a", LikeStatus::Liked)])
        };
        cache.keep(SONGS, begins.clone(), start);
        assert_eq!(cache.ending(&SONGS, "3"), None, "it does not end there");
        assert_eq!(cache.ending(&LIKED, "2"), None, "another page");
        assert_eq!(cache.get(&SONGS, start), Some(begins.clone()), "still kept");
        assert_eq!(cache.ending(&SONGS, "2"), Some(begins));
        assert_eq!(cache.get(&SONGS, start), None, "to be kept again");
    }

    /// A page that was left at its top.
    fn visited(page: Open) -> Visited {
        Visited {
            page,
            place: Place::default(),
        }
    }

    #[test]
    fn a_source_is_gone_back_to_at_the_place_it_was_left_at() {
        let named = |id: &str| ProviderId::new(id).expect("a provider id");
        let (one, two) = (named("one"), named("two"));
        let start = Instant::now();
        let mut pages = PageModelRust {
            columns: 2,
            ..PageModelRust::default()
        };
        pages.turn_to(&one, Place::default(), start);
        pages.current = Some(LIKED);
        pages.rows = (0..20)
            .map(|n| song(&format!("s{n}"), LikeStatus::Liked))
            .collect::<Vec<_>>()
            .into();
        pages.layout = pages.laid();
        let view = Spot {
            line: 11,
            past: 7.0,
            keyboard: 12,
            column: 0,
        };
        let place = Place::noted(&pages.rows, &pages.layout, view, vec!["Albums".to_owned()]);
        let before = Visited {
            page: Open::Home,
            place: place.clone(),
        };
        pages.history.push(before.clone());
        pages.turn_to(&two, place.clone(), start);
        pages.turn_to(&one, Place::default(), start);
        let back = pages.take_up().expect("the page it was left at");
        assert_eq!((back.page, &back.place), (LIKED, &place));
        assert_eq!(back.place.find(&pages.rows, &pages.layout), Some(view));
        assert_eq!(back.place.all_of, ["Albums"]);
        assert_eq!(pages.history, [before]);
    }

    #[test]
    fn a_page_of_several_things_shows_the_first_of_each() {
        let whole = |page: &str, id: &str| {
            let pages = PageModelRust {
                current: page_named(page, id),
                ..PageModelRust::default()
            };
            assert!(pages.current.is_some(), "{page} is a page");
            pages.shows() == Shows::Everything
        };
        for (page, id) in [
            ("home", ""),
            ("explore", ""),
            ("category", "fake:chill"),
            ("artist", "fake:a1"),
        ] {
            assert!(!whole(page, id), "{page}");
        }
        for (page, id) in [
            ("library", "albums"),
            ("library", "playlists"),
            ("album", "fake:b1"),
            ("playlist", "fake:p1"),
            ("podcast", "fake:s1"),
            ("moods", ""),
        ] {
            assert!(whole(page, id), "{page}");
        }
    }

    #[test]
    fn a_switch_of_source_is_followed_once_and_the_way_back_is_kept() {
        let named = |id: &str| ProviderId::new(id).expect("a provider id");
        let (one, two) = (named("one"), named("two"));
        let start = Instant::now();
        let mut pages = PageModelRust::default();
        assert!(pages.turn_to(&one, Place::default(), start));
        assert_eq!(pages.take_up(), None, "it was not shown before");
        pages
            .cache
            .keep(Open::Explore, page("Explore", Vec::new()), start);
        pages.history.push(visited(Open::Explore));
        pages.current = Some(Open::Home);
        assert!(
            !pages.turn_to(&one, Place::default(), start),
            "it was on show already"
        );
        assert!(pages.cache.get(&Open::Explore, start).is_some());
        assert_eq!(pages.history, [visited(Open::Explore)]);

        // The other source starts with nothing of this one's, and what
        // it has given since stays when the switch is heard of again.
        assert!(pages.turn_to(&two, Place::default(), start));
        assert_eq!(pages.current, None);
        assert_eq!(pages.take_up(), None);
        assert_eq!(pages.cache.get(&Open::Explore, start), None);
        assert!(pages.history.is_empty());
        pages
            .cache
            .keep(Open::Home, page("Home of two", Vec::new()), start);
        assert!(!pages.turn_to(&two, Place::default(), start));
        assert!(pages.cache.get(&Open::Home, start).is_some());

        // Back at the first, it is where it was left: the page, the ones
        // before it, and what it gave, without being asked again.
        assert!(pages.turn_to(&one, Place::default(), start));
        assert_eq!(pages.take_up(), Some(visited(Open::Home)));
        assert_eq!(pages.history, [visited(Open::Explore)]);
        assert_eq!(pages.cache.get(&Open::Home, start), None);
        assert!(pages.cache.get(&Open::Explore, start).is_some());
        assert_eq!(pages.take_up(), None, "it is given out once");
    }

    #[test]
    fn a_source_that_was_left_with_no_page_open_is_not_taken_up_at_an_older_one() {
        let named = |id: &str| ProviderId::new(id).expect("a provider id");
        let (one, two) = (named("one"), named("two"));
        let start = Instant::now();
        let mut pages = PageModelRust::default();
        pages.turn_to(&one, Place::default(), start);
        pages.current = Some(Open::Explore);
        pages.turn_to(&two, Place::default(), start);
        // Gone back to, but not taken up: the user is in the settings.
        pages.turn_to(&one, Place::default(), start);
        pages.turn_to(&two, Place::default(), start);
        pages.turn_to(&one, Place::default(), start);
        assert_eq!(pages.take_up(), None);
    }

    #[test]
    fn a_podcast_page_is_taken_up_knowing_whether_it_is_followed() {
        let named = |id: &str| ProviderId::new(id).expect("a provider id");
        let (one, two) = (named("fake"), named("two"));
        let start = Instant::now();
        let show = page_named("podcast", "fake:s1").expect("a podcast");
        let mut pages = PageModelRust::default();
        pages.turn_to(&one, Place::default(), start);
        pages.current = Some(show.clone());
        pages.subscribed = true;
        pages.turn_to(&two, Place::default(), start);
        pages.turn_to(&one, Place::default(), start);
        assert_eq!(pages.take_up(), Some(visited(show.clone())));
        assert!(pages.taken_up_followed);

        // Let go of while the other source was on show.
        pages.current = Some(show.clone());
        pages.turn_to(&two, Place::default(), start);
        pages.followed_elsewhere(&show, false);
        pages.turn_to(&one, Place::default(), start);
        assert_eq!(pages.take_up(), Some(visited(show)));
        assert!(!pages.taken_up_followed);
    }

    #[test]
    fn what_changes_is_followed_in_the_sources_that_were_left() {
        let (one, two) = (
            ProviderId::new("fake").expect("a provider id"),
            ProviderId::new("other").expect("a provider id"),
        );
        let start = Instant::now();
        let own = page_named("playlist", "fake:p1").expect("a playlist");
        let mut pages = PageModelRust::default();
        pages.turn_to(&one, Place::default(), start);
        let liked = vec![song("a", LikeStatus::Liked), song("b", LikeStatus::Liked)];
        pages.cache.keep(LIKED, page("Liked", liked), start);
        pages
            .cache
            .keep(own.clone(), page("Evening", Vec::new()), start);
        pages.history = vec![visited(Open::Home), visited(own.clone())];
        pages.current = Some(own.clone());
        pages.turn_to(&two, Place::default(), start);
        assert_eq!(pages.caches().count(), 2);

        // A like taken back from the queue, say, which mixes sources.
        let track = TrackId::new(one.clone(), "a").expect("a track id");
        for (source, cache) in pages.caches() {
            cache.rated(&track, LikeStatus::Indifferent, track.provider() == source);
        }
        let left = pages.cache_of(&one).expect("it is kept");
        let shown = left.get(&LIKED, start).expect("kept");
        assert_eq!(likes(&shown), [("b".to_owned(), LikeStatus::Liked)]);

        // A page that was deleted is not what it is taken up at.
        pages.gone_elsewhere(&own);
        pages.turn_to(&one, Place::default(), start);
        assert_eq!(pages.take_up(), Some(visited(Open::Home)));
        assert!(pages.history.is_empty());

        // What is too old to show again is let go of at the next switch.
        let later = start + KEPT_FOR + Duration::from_secs(1);
        pages.turn_to(&two, Place::default(), later);
        assert!(pages.cache_of(&one).expect("kept").pages.is_empty());
    }

    #[test]
    fn a_first_page_on_its_way_is_not_asked_for_a_second_time() {
        let named = |id: &str| ProviderId::new(id).expect("a provider id");
        let (one, two) = (named("one"), named("two"));
        let mut pages = PageModelRust::default();
        assert!(!pages.awaits_first(&Open::Home, &one), "none is open");
        pages.turn_to(&one, Place::default(), Instant::now());
        pages.current = Some(Open::Home);
        pages.busy = true;
        assert!(pages.awaits_first(&Open::Home, &one));
        assert!(!pages.awaits_first(&Open::Explore, &one), "another page");
        assert!(
            !pages.awaits_first(&Open::Home, &two),
            "the Home on its way is the other source's"
        );
        pages.history.push(visited(Open::Explore));
        assert!(!pages.awaits_first(&Open::Home, &one), "not the first");
        pages.history.clear();
        pages.busy = false;
        assert!(!pages.awaits_first(&Open::Home, &one), "it has come");
    }

    #[test]
    fn the_moods_and_each_of_them_are_kept_like_any_other_page() {
        let start = Instant::now();
        let mut cache = PageCache::default();
        let chill = page_named("category", "fake:chill").expect("a mood");
        let jazz = page_named("category", "fake:jazz").expect("a genre");
        cache.keep(Open::Moods, page("Moods & genres", Vec::new()), start);
        cache.keep(chill.clone(), page("Chill", Vec::new()), start);

        let soon = start + KEPT_FOR - Duration::from_secs(1);
        let title =
            |cache: &mut PageCache, page: &Open, at| cache.get(page, at).map(|shown| shown.title);
        assert_eq!(
            title(&mut cache, &Open::Moods, soon),
            Some("Moods & genres".into())
        );
        assert_eq!(title(&mut cache, &chill, soon), Some("Chill".into()));
        assert_eq!(title(&mut cache, &jazz, soon), None, "another one");

        // Asked for again (F5), or after long enough, they are fetched.
        cache.forget(&chill);
        assert_eq!(title(&mut cache, &chill, soon), None);
        let later = start + KEPT_FOR + Duration::from_secs(1);
        assert_eq!(title(&mut cache, &Open::Moods, later), None);
    }

    #[test]
    fn the_grid_of_moods_is_laid_out_by_the_headings_of_its_rows() {
        let under = |section: &str, raw: &str| Row {
            section: section.to_owned(),
            ..song(raw, LikeStatus::Indifferent)
        };
        let rows = [
            under("Moods & moments", "a"),
            under("Moods & moments", "b"),
            under("Genres", "c"),
            under("Moods & moments", "d"),
        ];
        assert_eq!(groups_of(&rows), ["Moods & moments", "Genres"]);
        assert!(groups_of(&[]).is_empty());
        // Rows under no heading are one group with no name.
        assert_eq!(groups_of(&[under("", "a")]), [""]);
    }

    #[test]
    fn only_so_many_pages_are_kept() {
        let start = Instant::now();
        let mut cache = PageCache::default();
        let album = |n: usize| page_named("album", &format!("fake:al{n}")).expect("an album");
        for n in 0..=KEPT_PAGES {
            cache.keep(album(n), page("An album", Vec::new()), start);
        }
        assert_eq!(cache.get(&album(0), start), None, "the oldest made room");
        assert!(cache.get(&album(1), start).is_some());
        assert!(cache.get(&album(KEPT_PAGES), start).is_some());
    }

    #[test]
    fn a_dropped_page_is_asked_for_again_and_an_answer_from_before_is_not_kept() {
        let start = Instant::now();
        let mut cache = PageCache::default();
        cache.keep(Open::Home, page("Home", Vec::new()), start);
        cache.keep(Open::Explore, page("Explore", Vec::new()), start);

        let asked_at = cache.epoch();
        cache.forget(&Open::Home);
        assert_eq!(cache.get(&Open::Home, start), None);
        assert!(cache.get(&Open::Explore, start).is_some());
        assert_ne!(cache.epoch(), asked_at);

        let asked_at = cache.epoch();
        cache.clear();
        assert_eq!(cache.get(&Open::Explore, start), None);
        assert_ne!(cache.epoch(), asked_at);
    }

    #[test]
    fn a_sign_in_to_one_source_leaves_the_pages_of_the_others() {
        let provider = |id: &str| ProviderId::new(id).expect("a provider id");
        let (shown, other) = (provider("fake"), provider("other"));
        let named = |kind: &str, id: &str| page_named(kind, id).expect("a page");
        let ours = named("playlist", "fake:p1");
        let theirs = named("playlist", "other:p1");
        let start = Instant::now();
        let mut cache = PageCache::default();
        for kept in [&Open::Home, &LIKED, &ours, &theirs] {
            cache.keep(kept.clone(), page("A page", Vec::new()), start);
        }

        // Someone signs in to the source that is not on show: a page of
        // that source opened by a link is dropped, and one of the source
        // on show that is on its way is still kept when it comes.
        let (on_its_way, of_other) = (cache.epoch_of(&shown), cache.epoch_of(&other));
        cache.forget_source(&other, &shown);
        assert_eq!(cache.epoch_of(&shown), on_its_way);
        assert_ne!(cache.epoch_of(&other), of_other);
        for kept in [&Open::Home, &LIKED, &ours] {
            assert!(cache.get(kept, start).is_some(), "{kept:?}");
        }
        assert_eq!(cache.get(&theirs, start), None);

        // To the one on show: its own go, pages without an id included.
        cache.keep(theirs.clone(), page("A page", Vec::new()), start);
        cache.forget_source(&shown, &shown);
        assert_ne!(cache.epoch_of(&shown), on_its_way);
        for gone in [&Open::Home, &LIKED, &ours] {
            assert_eq!(cache.get(gone, start), None, "{gone:?}");
        }
        assert!(cache.get(&theirs, start).is_some());

        // Dropping everything is a change to every source.
        let before = (cache.epoch_of(&shown), cache.epoch_of(&other));
        cache.clear();
        assert_ne!(cache.epoch_of(&shown), before.0);
        assert_ne!(cache.epoch_of(&other), before.1);
    }

    #[test]
    fn only_a_sign_in_to_the_source_of_the_open_page_reads_it_again() {
        let provider = |id: &str| ProviderId::new(id).expect("a provider id");
        let (shown, other) = (provider("fake"), provider("other"));
        let named = |kind: &str, id: &str| page_named(kind, id).expect("a page");
        let again = |page: &Open, needs_sign_in: bool, changed: &ProviderId| {
            depends_on_account(page, needs_sign_in, changed, &shown)
        };
        for personal in [Open::Home, LIKED, named("playlist", "fake:p1")] {
            assert!(again(&personal, false, &shown), "{personal:?}");
            assert!(!again(&personal, false, &other), "{personal:?}");
            assert!(!again(&personal, true, &other), "{personal:?}");
        }
        // The same for everyone, unless it wanted a sign-in.
        let album = named("album", "fake:al1");
        assert!(!again(&album, false, &shown));
        assert!(again(&album, true, &shown));
        assert!(!again(&album, true, &other));
        // Another source's playlist, opened by a link, goes by its own.
        let linked = named("playlist", "other:p1");
        assert!(again(&linked, false, &other));
        assert!(!again(&linked, false, &shown));
    }

    #[test]
    fn a_rating_is_followed_on_the_pages_kept() {
        let start = Instant::now();
        let album = page_named("album", "fake:al1").expect("an album");
        let fill = |cache: &mut PageCache| {
            let liked = || vec![song("a", LikeStatus::Liked), song("b", LikeStatus::Liked)];
            cache.keep(LIKED, page("Liked", liked()), start);
            cache.keep(SONGS, page("Songs", liked()), start);
            cache.keep(album.clone(), page("An album", liked()), start);
        };
        let track = |raw: &str| {
            TrackId::new(
                azmusic_model::ProviderId::new("fake").expect("a provider id"),
                raw,
            )
            .expect("a track id")
        };

        // A like taken back: the song leaves the liked songs, and its
        // heart empties everywhere else. Nothing kept is dropped; a page
        // on its way was asked for before, and is not kept when it comes.
        let mut cache = PageCache::default();
        fill(&mut cache);
        let asked_at = cache.epoch();
        cache.rated(&track("a"), LikeStatus::Indifferent, true);
        assert_ne!(cache.epoch(), asked_at);
        let liked = cache.get(&LIKED, start).expect("kept");
        assert_eq!(likes(&liked), [("b".to_owned(), LikeStatus::Liked)]);
        for other in [&SONGS, &album] {
            let shown = cache.get(other, start).expect("kept");
            assert_eq!(
                likes(&shown),
                [
                    ("a".to_owned(), LikeStatus::Indifferent),
                    ("b".to_owned(), LikeStatus::Liked)
                ]
            );
        }

        // A like: the lists it puts the song on are asked for afresh, and
        // the heart fills where the song is already shown.
        let mut cache = PageCache::default();
        cache.keep(LIKED, page("Liked", Vec::new()), start);
        cache.keep(SONGS, page("Songs", Vec::new()), start);
        cache.keep(
            album.clone(),
            page("An album", vec![song("c", LikeStatus::Indifferent)]),
            start,
        );
        let asked_at = cache.epoch();
        cache.rated(&track("c"), LikeStatus::Liked, true);
        assert_ne!(cache.epoch(), asked_at);
        assert_eq!(cache.get(&LIKED, start), None);
        assert_eq!(cache.get(&SONGS, start), None);
        let shown = cache.get(&album, start).expect("kept");
        assert_eq!(likes(&shown), [("c".to_owned(), LikeStatus::Liked)]);
    }

    #[test]
    fn a_home_that_may_list_what_is_liked_follows_a_rating() {
        let start = Instant::now();
        let track = |raw: &str| {
            let fake = azmusic_model::ProviderId::new("fake").expect("a provider id");
            TrackId::new(fake, raw).expect("a track id")
        };
        // As the radio's "Your stations" and Jellyfin's "Favourites" are.
        let kept = || {
            let mut cache = PageCache::default();
            let mut mine = song("a", LikeStatus::Liked);
            mine.section = "Your stations".to_owned();
            let rows = vec![mine, song("b", LikeStatus::Indifferent)];
            cache.keep(Open::Home, page("Home", rows), start);
            cache
        };
        let after = |raw: &str, status, listed_here| {
            let mut cache = kept();
            cache.rated(&track(raw), status, listed_here);
            cache.get(&Open::Home, start)
        };
        assert_eq!(
            after("c", LikeStatus::Liked, true),
            None,
            "home is shown again without the new like"
        );
        for taken_back in [LikeStatus::Indifferent, LikeStatus::Disliked] {
            assert_eq!(
                after("a", taken_back, true),
                None,
                "home is shown again with what is liked no more"
            );
        }

        // What changes none of its lists leaves it be: no like was there
        // to lose, or the track is of a source that is not on show.
        let shown = after("b", LikeStatus::Disliked, true).expect("kept");
        assert_eq!(
            likes(&shown),
            [
                ("a".to_owned(), LikeStatus::Liked),
                ("b".to_owned(), LikeStatus::Disliked)
            ]
        );
        assert!(after("c", LikeStatus::Liked, false).is_some());
    }

    fn list(raw: &str, title: &str) -> Row {
        let provider = azmusic_model::ProviderId::new("fake").expect("a provider id");
        Row {
            item: Item::Playlist(Playlist {
                id: PlaylistId::new(provider, raw).expect("a playlist id"),
                title: title.to_owned(),
                owner: None,
                track_count: None,
                artwork: azmusic_model::Artwork::default(),
                editable: true,
            }),
            section: String::new(),
        }
    }

    fn titles(shown: &Shown) -> Vec<String> {
        shown
            .rows
            .iter()
            .filter_map(|row| match &row.item {
                Item::Playlist(playlist) => Some(playlist.title.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_pages_kept_follow_a_playlist_made_renamed_or_deleted() {
        let start = Instant::now();
        let own = |raw: &str| page_named("playlist", &format!("fake:{raw}")).expect("a playlist");
        let id = |raw: &str| {
            let provider = azmusic_model::ProviderId::new("fake").expect("a provider id");
            PlaylistId::new(provider, raw).expect("a playlist id")
        };
        let mut cache = PageCache::default();
        let both = || vec![list("p1", "Evening"), list("p2", "Morning")];
        cache.keep(PLAYLISTS, page("Library", both()), start);
        cache.keep(Open::Home, page("Home", both()), start);
        cache.keep(own("p1"), page("Evening", Vec::new()), start);
        cache.keep(own("p2"), page("Morning", Vec::new()), start);

        // A new title shows on the playlist's own page and wherever the
        // playlist is listed, and nothing is asked for again: the service
        // would still give the old one.
        let asked_at = cache.epoch();
        cache.playlist_renamed(&id("p1"), "Late evening");
        assert_eq!(cache.epoch(), asked_at);
        let shown = |cache: &mut PageCache, page: &Open| cache.get(page, start).expect("kept");
        assert_eq!(shown(&mut cache, &own("p1")).title, "Late evening");
        assert_eq!(shown(&mut cache, &own("p2")).title, "Morning");
        for listing in [PLAYLISTS, Open::Home] {
            assert_eq!(
                titles(&shown(&mut cache, &listing)),
                ["Late evening", "Morning"]
            );
        }

        // A deleted playlist has no page, the library's list is asked for
        // again, and its row leaves the other pages.
        let asked_at = cache.epoch();
        cache.playlist_deleted(&id("p1"));
        assert_ne!(cache.epoch(), asked_at);
        assert_eq!(cache.get(&own("p1"), start), None);
        assert_eq!(cache.get(&PLAYLISTS, start), None);
        assert_eq!(titles(&shown(&mut cache, &Open::Home)), ["Morning"]);
        assert!(cache.get(&own("p2"), start).is_some());

        // A new playlist: only the library's list is dropped.
        cache.keep(PLAYLISTS, page("Library", both()), start);
        let asked_at = cache.epoch();
        cache.playlist_made();
        assert_ne!(cache.epoch(), asked_at);
        assert_eq!(cache.get(&PLAYLISTS, start), None);
        assert!(cache.get(&Open::Home, start).is_some());
        assert!(cache.get(&own("p2"), start).is_some());
    }

    #[test]
    fn a_dislike_is_followed_on_the_pages_kept() {
        let start = Instant::now();
        let album = page_named("album", "fake:al1").expect("an album");
        let track = TrackId::new(
            azmusic_model::ProviderId::new("fake").expect("a provider id"),
            "a",
        )
        .expect("a track id");
        let mut cache = PageCache::default();
        let liked = || vec![song("a", LikeStatus::Liked), song("b", LikeStatus::Liked)];
        cache.keep(LIKED, page("Liked", liked()), start);
        cache.keep(album.clone(), page("An album", liked()), start);
        // A dislike of a liked song: it leaves the liked songs as a like
        // taken back does, and shows as disliked everywhere else.
        let asked_at = cache.epoch();
        cache.rated(&track, LikeStatus::Disliked, true);
        assert_ne!(
            cache.epoch(),
            asked_at,
            "a page on its way has the rating from before"
        );
        let kept = cache.get(&LIKED, start).expect("kept");
        assert_eq!(likes(&kept), [("b".to_owned(), LikeStatus::Liked)]);
        let kept = cache.get(&album, start).expect("kept");
        assert_eq!(
            likes(&kept),
            [
                ("a".to_owned(), LikeStatus::Disliked),
                ("b".to_owned(), LikeStatus::Liked)
            ]
        );
    }

    #[test]
    fn saving_a_page_asks_for_the_songs_that_can_be_saved_and_are_not_yet() {
        let track = |id: &str| -> Track {
            let Item::Track(mut track) = song("x", LikeStatus::Indifferent).item else {
                unreachable!()
            };
            track.id = id.parse().expect("a track id");
            track
        };
        let page = || {
            vec![
                track("fake:a"),
                track("fake:b"),
                track("local:c"),
                track("fake:d"),
                track("fake:e"),
                track("fake:f"),
            ]
        };
        let able = [ProviderId::new("fake").expect("a provider id")];
        let state = |id: &TrackId| match id.raw() {
            "b" => SaveState::Saved,
            "d" => SaveState::Waiting,
            "e" => SaveState::Saving,
            "f" => SaveState::Failed("no".into()),
            _ => SaveState::No,
        };
        let asked = |tracks: Vec<Track>| -> Vec<String> {
            tracks.iter().map(|track| track.id.to_string()).collect()
        };
        // Not the saved one, the two under way or the one of a source
        // that cannot save; the one that failed is tried again.
        assert_eq!(asked(to_save(page(), &able, state)), ["fake:a", "fake:f"]);
        // With no source able to save, nothing is asked for.
        assert!(to_save(page(), &[], state).is_empty());
        assert!(to_save(Vec::new(), &able, state).is_empty());
    }

    #[test]
    fn a_podcasts_page_lists_its_episodes_as_rows_that_play() {
        let provider = azmusic_model::ProviderId::new("fake").expect("a provider id");
        let episode = |raw: &str| {
            let Item::Track(track) = song(raw, LikeStatus::Indifferent).item else {
                unreachable!()
            };
            azmusic_model::Episode {
                track,
                published: Some("2d ago".into()),
                description: None,
            }
        };
        let show = |description: Option<&str>| azmusic_model::Podcast {
            id: azmusic_model::PodcastId::new(provider.clone(), "pc1").expect("an id"),
            title: "Signal and Noise".into(),
            author: Some("Vale & Finch".into()),
            description: description.map(str::to_owned),
            artwork: azmusic_model::Artwork::default(),
            subscribed: false,
        };

        let shown = podcast_page(
            show(Some("About sound.")),
            vec![episode("e2"), episode("e1")],
        );
        assert_eq!(shown.title, "Signal and Noise");
        assert_eq!(
            shown.subtitle,
            "Podcast \u{2022} Vale & Finch \u{2022} 2 episodes"
        );
        assert_eq!(shown.description, "About sound.");
        assert!(!shown.editable && !shown.subscribed);
        assert_eq!(shown.rows.len(), 2);
        // Play and "play all" both find them.
        let (tracks, start) = items::tracks_around(&shown.rows, 1).expect("plays");
        assert_eq!((tracks.len(), start), (2, 1));

        // A show nobody has put anything on yet.
        let empty = podcast_page(show(None), Vec::new());
        assert_eq!(empty.subtitle, "Podcast \u{2022} Vale & Finch");
        assert_eq!(empty.description, "");
        assert_eq!(episode_count(1), "1 episode");
    }

    #[test]
    fn a_library_shows_the_parts_its_source_lists_and_can_do_in_that_order() {
        use LibrarySection::{
            Albums, Artists, History, Liked, Playlists, Podcasts, Tracks, Uploads,
        };
        let everything = |_| true;
        // A source that says nothing lists every part, and has the ones
        // it can do: as before sources said.
        let music = |capability| {
            matches!(
                capability,
                Capability::Library | Capability::Rating | Capability::History
            )
        };
        assert_eq!(
            shown_of(LibrarySection::ALL.to_vec(), music),
            [Playlists, Tracks, Albums, Artists, Liked, History]
        );
        assert_eq!(
            shown_of(LibrarySection::ALL.to_vec(), everything),
            LibrarySection::ALL
        );
        // The stations a listener keeps, and nothing beside them.
        let radio = |capability| matches!(capability, Capability::Library | Capability::Rating);
        assert_eq!(shown_of(vec![Liked], radio), [Liked]);
        // A media server's, in its own order.
        let server = |capability| capability == Capability::Library;
        assert_eq!(
            shown_of(vec![Albums, Artists, Playlists, Tracks], server),
            [Albums, Artists, Playlists, Tracks]
        );
        // A part it lists and cannot do is not shown, and none is shown
        // twice, whatever a source says.
        assert_eq!(
            shown_of(vec![Podcasts, Uploads, Liked, Albums, Albums], server),
            [Albums]
        );
        // Nothing listed, or no library at all: no parts.
        assert!(shown_of(Vec::new(), everything).is_empty());
        assert!(shown_of(LibrarySection::ALL.to_vec(), |_| false).is_empty());
    }

    #[test]
    fn the_library_opens_on_the_first_part_its_source_has() {
        use LibrarySection::{Albums, Artists, Liked, Playlists, Tracks};
        let library = |section| Some(Open::Library(section));
        // The stations: the one part, whatever was asked for.
        assert_eq!(page_asked("library", "", &[Liked]), library(Liked));
        assert_eq!(page_asked("library", "playlists", &[Liked]), library(Liked));
        assert_eq!(page_asked("library", "liked", &[Liked]), library(Liked));
        // A media server: its first, and any other it has by name.
        let server = [Albums, Artists, Playlists, Tracks];
        assert_eq!(page_asked("library", "", &server), library(Albums));
        assert_eq!(page_asked("library", "songs", &server), library(Tracks));
        assert_eq!(
            page_asked("library", "playlists", &server),
            library(Playlists)
        );
        assert_eq!(page_asked("library", "history", &server), library(Albums));
        assert_eq!(
            page_asked("library", "no such part", &server),
            library(Albums)
        );
        // With no part known to be shown it is as it was: the playlists.
        assert_eq!(page_asked("library", "", &[]), library(Playlists));
        assert_eq!(page_asked("library", "albums", &[]), library(Albums));
        // Every other page is what its name says.
        assert_eq!(page_asked("home", "", &server), Some(Open::Home));
        assert_eq!(page_asked("moods", "", &[Liked]), Some(Open::Moods));
        assert_eq!(
            page_asked("album", "fake:al1", &[Liked]),
            page_named("album", "fake:al1")
        );
        assert_eq!(page_asked("nothing", "", &server), None);
    }

    #[test]
    fn the_pages_kept_follow_a_podcast_being_followed() {
        let provider = azmusic_model::ProviderId::new("fake").expect("a provider id");
        let show = azmusic_model::PodcastId::new(provider.clone(), "pc1").expect("an id");
        let other = azmusic_model::PodcastId::new(provider, "pc2").expect("an id");
        let own = |id: &azmusic_model::PodcastId| Open::Catalogue(PageRef::Podcast(id.clone()));
        let now = Instant::now();
        let mut cache = PageCache::default();
        let fill = |cache: &mut PageCache| {
            cache.keep(Open::Home, page("Home", Vec::new()), now);
            cache.keep(PODCASTS, page("Library", Vec::new()), now);
            cache.keep(PLAYLISTS, page("Library", Vec::new()), now);
            cache.keep(own(&show), page("Signal and Noise", Vec::new()), now);
            cache.keep(own(&other), page("Another", Vec::new()), now);
        };
        fill(&mut cache);
        let before = cache.epoch();

        // Its page says so without being asked for again, and the lists
        // of what is followed are dropped.
        cache.followed(&show, true, true);
        assert!(cache.get(&own(&show), now).expect("kept").subscribed);
        assert!(!cache.get(&own(&other), now).expect("kept").subscribed);
        assert_eq!(cache.get(&Open::Home, now), None);
        assert_eq!(cache.get(&PODCASTS, now), None);
        assert!(cache.get(&PLAYLISTS, now).is_some());
        assert!(cache.epoch() > before, "an answer on its way is not kept");
        cache.followed(&show, false, true);
        assert!(!cache.get(&own(&show), now).expect("kept").subscribed);

        // The lists kept are another source's: they stay.
        fill(&mut cache);
        cache.followed(&show, true, false);
        assert!(cache.get(&own(&show), now).expect("kept").subscribed);
        assert!(cache.get(&Open::Home, now).is_some());
        assert!(cache.get(&PODCASTS, now).is_some());
    }

    #[test]
    fn the_library_and_the_landing_pages_are_named_too() {
        assert_eq!(page_named("home", ""), Some(Open::Home));
        assert_eq!(page_named("explore", "anything"), Some(Open::Explore));
        for (name, section) in SECTIONS {
            let page = page_named("library", name).expect("a part of the library");
            assert_eq!(page, Open::Library(section));
            assert_eq!(kind_name(&page), "library");
            assert_eq!(names_of(&page), (name, String::new()));
        }
        // The parts a service may not have are advertised apart from the
        // library itself.
        assert_eq!(
            needed_for(LibrarySection::Uploads),
            [Capability::Uploads].as_slice()
        );
        assert!(needed_for(LibrarySection::Podcasts).contains(&Capability::Podcasts));
        // A source where nothing can be liked has no liked songs.
        assert!(needed_for(LibrarySection::Liked).contains(&Capability::Rating));
        assert_eq!(
            needed_for(LibrarySection::Albums),
            [Capability::Library].as_slice()
        );
        // With no part named, the playlists.
        assert_eq!(
            page_named("library", ""),
            Some(Open::Library(LibrarySection::Playlists))
        );
        for (name, section) in SECTIONS {
            assert_eq!(section_name(section), name);
        }
        assert_eq!(page_named("moods", ""), Some(Open::Moods));
        assert_eq!(kind_name(&Open::Moods), "moods");
        assert_eq!(names_of(&Open::Moods), ("", String::new()));
        let album = page_named("album", "fake:al1").expect("an album");
        assert_eq!(names_of(&album), ("", "fake:al1".to_owned()));
    }

    #[test]
    fn pages_are_named_by_kind_and_id() {
        let album = page_named("album", "fake:al1").expect("an album");
        assert_eq!(kind_name(&album), "album");
        assert!(matches!(album, Open::Catalogue(PageRef::Album(id)) if id.raw() == "al1"));
        assert!(matches!(
            page_named("artist", "fake:ar1"),
            Some(Open::Catalogue(PageRef::Artist(_)))
        ));
        assert!(matches!(
            page_named("playlist", "fake:pl1"),
            Some(Open::Catalogue(PageRef::Playlist(_)))
        ));
        let category = page_named("category", "fake:chill").expect("a mood");
        assert_eq!(kind_name(&category), "category");
        assert_eq!(names_of(&category), ("", "fake:chill".to_owned()));
        assert!(matches!(&category, Open::Category(id) if id.raw() == "chill"));
        assert_eq!(page_named("category", "chill"), None);
        assert_eq!(page_named("category", ""), None);
        let podcast = page_named("podcast", "fake:pc1").expect("a podcast");
        assert_eq!(kind_name(&podcast), "podcast");
        assert_eq!(names_of(&podcast), ("", "fake:pc1".to_owned()));
        assert_eq!(page_named("podcast", "pc1"), None);
        // A track is not a page, and an id needs its provider.
        assert_eq!(page_named("track", "fake:t1"), None);
        assert_eq!(page_named("album", "al1"), None);
        assert_eq!(page_named("album", ""), None);
    }
}
