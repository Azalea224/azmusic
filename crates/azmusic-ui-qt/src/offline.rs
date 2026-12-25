// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Songs saved to play offline, and the playlists kept on this computer
//! alone: how the saving goes, what a source wants agreed to first, and
//! the few things about it that are settings.
//!
//! [`qobject::Offline`] keeps nothing of its own. It reads the core and
//! follows its events; what the user asks for goes back as commands. A
//! command that needs a whole track comes from the list that holds the
//! track (`PageModel`, `SearchModel`, `QueueModel`), not from here.

// The CXX bridge declares foreign C++ types, which needs `unsafe` blocks.
#![allow(unsafe_code)]
// The signal types the bridge generates have no `Debug`.
#![allow(missing_debug_implementations)]

use std::pin::Pin;

use azmusic_core::{
    App, AudioQuality, Command, Event, OFFLINE_SOURCE, OfflineUsage, SaveNotice, SaveState, Saves,
};
use azmusic_model::{ProviderId, TrackId};
use cxx_qt::Threading;
use cxx_qt_lib::{QList, QString, QStringList};
use tokio::sync::broadcast::error::RecvError;

use crate::context::{self, Context};
use crate::{diagnostics, items};

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qstringlist.h");
        /// Qt's list of strings.
        type QStringList = cxx_qt_lib::QStringList;
    }

    extern "RustQt" {
        /// Saving songs to play offline. QML reaches it as the singleton
        /// `Offline`.
        ///
        /// `available` says whether this azmusic can save at all; with
        /// it unset nothing about saving is offered. `sourceId` is the
        /// id of the source that lists what was saved and the offline
        /// playlists, or empty.
        ///
        /// `playlistNames` and `playlistIds` are the offline playlists,
        /// the one made last first, in the same order.
        ///
        /// `busy` is set while songs are being saved or wait to be, and
        /// `progress` then says how far it is ("Saving 2 of 5: a
        /// title"); it is empty otherwise. `batchEnded` follows when
        /// the last of them is done.
        ///
        /// While a source wants something agreed to before its songs
        /// are saved, `noticeSource` is its id, `noticeName` what it is
        /// called, `noticeWords` what it says and `noticeWaiting` how
        /// many of its songs wait for the answer. `noticeSource` is
        /// empty when nothing waits for an answer, and is the last of
        /// the four to change.
        ///
        /// `songs` is how many songs are saved, `size` how much room
        /// they take, in words, and `folder` where they are kept, with
        /// the home folder written as `~`; `quality` is what a song is
        /// saved at (`low`, `normal` or `high`).
        ///
        /// `revision` is a number that changes whenever any song's
        /// saved state does: a binding that calls `stateOf` reads it to
        /// be worked out again.
        #[qobject]
        #[qml_element = "Offline"]
        #[qml_singleton]
        #[qproperty(bool, available)]
        #[qproperty(QString, source_id, cxx_name = "sourceId")]
        #[qproperty(QStringList, playlist_names, cxx_name = "playlistNames")]
        #[qproperty(QStringList, playlist_ids, cxx_name = "playlistIds")]
        #[qproperty(bool, busy)]
        #[qproperty(QString, progress)]
        #[qproperty(QString, notice_source, cxx_name = "noticeSource")]
        #[qproperty(QString, notice_name, cxx_name = "noticeName")]
        #[qproperty(QString, notice_words, cxx_name = "noticeWords")]
        #[qproperty(f64, notice_waiting, cxx_name = "noticeWaiting")]
        #[qproperty(f64, songs)]
        #[qproperty(QString, size)]
        #[qproperty(QString, folder)]
        #[qproperty(QString, quality)]
        #[qproperty(f64, revision)]
        type Offline = super::OfflineRust;

        /// How the track with this id stands with being saved: `no`,
        /// `waiting`, `saving`, `saved` or `failed`.
        #[qinvokable]
        #[cxx_name = "stateOf"]
        fn state_of(self: &Offline, track_id: &QString) -> QString;

        /// Why the track with this id could not be saved, in words, or
        /// nothing for one that did not fail.
        #[qinvokable]
        #[cxx_name = "failureOf"]
        fn failure_of(self: &Offline, track_id: &QString) -> QString;

        /// Removes the saved copy of the track with this id. One that
        /// waits to be saved no longer does, and one being saved is
        /// given up.
        #[qinvokable]
        #[cxx_name = "removeSaved"]
        fn remove_saved(self: Pin<&mut Offline>, track_id: &QString);

        /// Gives up the song being saved and every one that waits. What
        /// is saved stays.
        #[qinvokable]
        fn cancel(self: Pin<&mut Offline>);

        /// Answers what the source in `noticeSource` says before it
        /// saves: agreed, and its songs are saved from now on; not, and
        /// the ones that wait are dropped.
        #[qinvokable]
        #[cxx_name = "answerNotice"]
        fn answer_notice(self: Pin<&mut Offline>, agreed: bool);

        /// Saves at another quality from the next song on: `low`,
        /// `normal` or `high`.
        #[qinvokable]
        #[cxx_name = "chooseQuality"]
        fn choose_quality(self: Pin<&mut Offline>, name: &QString);

        /// Makes an offline playlist with nothing in it.
        #[qinvokable]
        #[cxx_name = "createPlaylist"]
        fn create_playlist(self: Pin<&mut Offline>, title: &QString);

        /// The last of the songs asked for was dealt with. `summary`
        /// says how many were saved and how many could not be, for
        /// showing in passing.
        #[qsignal]
        #[cxx_name = "batchEnded"]
        fn batch_ended(self: Pin<&mut Offline>, summary: QString);
    }

    impl cxx_qt::Threading for Offline {}
    impl cxx_qt::Initialize for Offline {}
}

/// Backing data for [`qobject::Offline`].
#[derive(Debug)]
pub struct OfflineRust {
    available: bool,
    source_id: QString,
    playlist_names: QStringList,
    playlist_ids: QStringList,
    busy: bool,
    progress: QString,
    notice_source: QString,
    notice_name: QString,
    notice_words: QString,
    notice_waiting: f64,
    songs: f64,
    size: QString,
    folder: QString,
    quality: QString,
    revision: f64,
}

impl Default for OfflineRust {
    fn default() -> Self {
        Self {
            available: false,
            source_id: QString::default(),
            playlist_names: QStringList::default(),
            playlist_ids: QStringList::default(),
            busy: false,
            progress: QString::default(),
            notice_source: QString::default(),
            notice_name: QString::default(),
            notice_words: QString::default(),
            notice_waiting: 0.0,
            songs: 0.0,
            size: QString::from(size_words(0)),
            folder: QString::default(),
            quality: QString::from(quality_name(AudioQuality::High)),
            revision: 0.0,
        }
    }
}

/// What the binary calls the folder of saved songs among the places it
/// hands the interface ([`Context::places`]).
pub const FOLDER_PLACE: &str = "Saved songs folder";

/// The qualities and the names QML uses for them.
const QUALITIES: [(AudioQuality, &str); 3] = [
    (AudioQuality::Low, "low"),
    (AudioQuality::Normal, "normal"),
    (AudioQuality::High, "high"),
];

/// The name QML uses for a quality.
fn quality_name(quality: AudioQuality) -> &'static str {
    QUALITIES
        .iter()
        .find(|(known, _)| *known == quality)
        .map_or("high", |(_, name)| name)
}

/// The quality QML means by a name.
fn quality_named(name: &str) -> Option<AudioQuality> {
    QUALITIES
        .iter()
        .find(|(_, known)| *known == name)
        .map(|(quality, _)| *quality)
}

/// How many songs, in words.
fn songs_words(count: usize) -> String {
    items::song_count(count)
}

/// A number of bytes in words, in the units a file manager uses: `0 MB`,
/// `512 kB`, `12.3 MB`, `1.50 GB`.
fn size_words(bytes: u64) -> String {
    const KB: u64 = 1000;
    const MB: u64 = KB * 1000;
    const GB: u64 = MB * 1000;
    // Hundredths of a unit, counted in whole numbers.
    let hundredths =
        |unit: u64| (u128::from(bytes) * 100 + u128::from(unit) / 2) / u128::from(unit);
    if bytes == 0 {
        "0 MB".to_owned()
    } else if bytes < KB {
        "less than 1 kB".to_owned()
    } else if bytes < MB {
        format!("{} kB", hundredths(KB) / 100)
    } else if bytes < GB {
        let tenths = (hundredths(MB) + 5) / 10;
        format!("{}.{} MB", tenths / 10, tenths % 10)
    } else {
        let parts = hundredths(GB);
        format!("{}.{:02} GB", parts / 100, parts % 100)
    }
}

/// The line that says how far the saving is, or nothing when no song is
/// being saved or waits to be.
///
/// `failed` is how many of this batch could not be saved, which the core
/// counts no more than it counts batches; `held` is how many of the
/// waiting ones are held back until the user answers their source.
fn progress_words(saves: &Saves, failed: usize, held: usize) -> String {
    if !saves.busy() {
        return String::new();
    }
    let dealt_with = saves.done + failed;
    match &saves.current {
        Some(track) => format!(
            "Saving {} of {}: {}",
            dealt_with + 1,
            dealt_with + 1 + saves.waiting,
            track.title
        ),
        // Nothing can be saved until the user has said yes or no.
        None if held >= saves.waiting => {
            format!("Waiting for your answer to save {}", songs_words(held))
        }
        // Between two songs: the pause the core keeps.
        None => format!(
            "Saving {} of {}",
            dealt_with + 1,
            dealt_with + saves.waiting
        ),
    }
}

/// What to tell the user when the last song of a batch was dealt with, or
/// nothing when nothing came of the batch either way, as after "Cancel".
fn summary_words(saved: usize, failed: usize) -> Option<String> {
    match (saved, failed) {
        (0, 0) => None,
        (saved, 0) => Some(format!("Saved {} to play offline.", songs_words(saved))),
        (0, 1) => Some("1 song could not be saved.".to_owned()),
        (0, failed) => Some(format!("{failed} songs could not be saved.")),
        (saved, failed) => Some(format!(
            "Saved {} to play offline; {failed} could not be saved.",
            songs_words(saved)
        )),
    }
}

/// How one batch of saves goes, kept by the task that follows the core.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Batch {
    /// Whether songs were being saved or waiting when last looked.
    busy: bool,
    /// How many were saved, as last heard while busy.
    done: usize,
    /// How many could not be saved since the batch began.
    failed: usize,
}

impl Batch {
    /// Takes note of a song that could not be saved.
    fn failure(&mut self) {
        if self.busy {
            self.failed += 1;
        }
    }

    /// Follows the queue of saves as it now stands, and gives the words
    /// to say when that was the end of a batch.
    fn follow(&mut self, saves: &Saves) -> Option<String> {
        let busy = saves.busy();
        let ended = self.busy && !busy;
        if busy && !self.busy {
            // Another batch: nothing of it has failed yet.
            self.failed = 0;
        }
        self.busy = busy;
        // The core counts from when the queue was last empty, and goes
        // on saying that number once it is empty again.
        self.done = saves.done;
        if ended {
            let summary = summary_words(self.done, self.failed);
            self.failed = 0;
            summary
        } else {
            None
        }
    }
}

/// Whether an event is about one of the offline playlists.
fn about_offline_playlist(event: &Event) -> bool {
    let provider = match event {
        Event::PlaylistCreated(playlist) => playlist.id.provider(),
        Event::PlaylistChanged(playlist)
        | Event::PlaylistDeleted(playlist)
        | Event::PlaylistEdited { playlist, .. } => playlist.provider(),
        _ => return false,
    };
    provider.as_str() == OFFLINE_SOURCE
}

/// Where the saved songs are kept, as the user would write it, or nothing
/// when the binary named no such place.
fn folder_words(context: &Context) -> String {
    context
        .places
        .iter()
        .find(|(name, _)| name == FOLDER_PLACE)
        .map(|(_, folder)| diagnostics::tidy(folder, diagnostics::home().as_deref()))
        .unwrap_or_default()
}

fn string_list(strings: &[String]) -> QStringList {
    let mut list = QList::<QString>::default();
    for string in strings {
        list.append(QString::from(string.as_str()));
    }
    QStringList::from(&list)
}

/// A count as QML counts: far below where a float stops being exact.
#[allow(clippy::cast_precision_loss)]
fn qml_number(count: usize) -> f64 {
    count as f64
}

/// The offline playlists' names and ids, the one made last first.
fn playlists(app: &App) -> (Vec<String>, Vec<String>) {
    app.offline_playlists()
        .into_iter()
        .map(|playlist| (playlist.title, playlist.id.to_string()))
        .unzip()
}

impl qobject::Offline {
    /// Shows how the saving stands.
    fn put_progress(mut self: Pin<&mut Self>, busy: bool, progress: String) {
        self.as_mut().set_progress(QString::from(progress));
        self.as_mut().set_busy(busy);
    }

    /// Shows what a source wants agreed to, or that nothing does.
    fn put_notice(mut self: Pin<&mut Self>, notice: Option<SaveNotice>) {
        let Some(notice) = notice else {
            self.as_mut().set_notice_source(QString::default());
            return;
        };
        self.as_mut().set_notice_name(QString::from(notice.name));
        self.as_mut().set_notice_words(QString::from(notice.words));
        self.as_mut().set_notice_waiting(qml_number(notice.waiting));
        // Last: whoever follows it reads the rest as they now are.
        self.as_mut()
            .set_notice_source(QString::from(notice.provider.as_str()));
    }

    /// Shows how much is saved.
    fn put_usage(mut self: Pin<&mut Self>, usage: OfflineUsage) {
        self.as_mut().set_songs(qml_number(usage.songs));
        self.as_mut()
            .set_size(QString::from(size_words(usage.bytes)));
    }

    fn put_playlists(mut self: Pin<&mut Self>, names: &[String], ids: &[String]) {
        self.as_mut().set_playlist_names(string_list(names));
        self.as_mut().set_playlist_ids(string_list(ids));
    }

    /// Notes that some song's saved state changed.
    fn bump(mut self: Pin<&mut Self>) {
        let next = self.revision + 1.0;
        self.as_mut().set_revision(next);
    }

    /// A track's saved state. See the bridge declaration.
    pub fn state_of(&self, track_id: &QString) -> QString {
        let word = track_id
            .to_string()
            .parse::<TrackId>()
            .map_or("no", |track| items::saved_now(&track));
        QString::from(word)
    }

    /// Why a track was not saved. See the bridge declaration.
    pub fn failure_of(&self, track_id: &QString) -> QString {
        let reason = context::get()
            .zip(track_id.to_string().parse::<TrackId>().ok())
            .and_then(|(context, track)| match context.app.save_state(&track) {
                SaveState::Failed(reason) => Some(reason),
                _ => None,
            });
        QString::from(reason.unwrap_or_default())
    }

    /// Removes a saved copy. See the bridge declaration.
    pub fn remove_saved(self: Pin<&mut Self>, track_id: &QString) {
        if let Ok(track) = track_id.to_string().parse::<TrackId>() {
            items::send(vec![Command::RemoveSaved(vec![track])]);
        }
    }

    /// Gives up the saves. See the bridge declaration.
    pub fn cancel(self: Pin<&mut Self>) {
        items::send(vec![Command::CancelSaves]);
    }

    /// Answers a source's notice. See the bridge declaration.
    pub fn answer_notice(mut self: Pin<&mut Self>, agreed: bool) {
        let Ok(provider) = ProviderId::new(self.notice_source.to_string()) else {
            return;
        };
        // Answered: it is not shown again unless the core says there
        // is, or still is, something to answer.
        self.as_mut().put_notice(None);
        items::send(vec![Command::AnswerSaveNotice { provider, agreed }]);
    }

    /// Picks the quality to save at. See the bridge declaration.
    pub fn choose_quality(self: Pin<&mut Self>, name: &QString) {
        if let Some(quality) = quality_named(&name.to_string()) {
            items::send(vec![Command::SetOfflineQuality(quality)]);
        }
    }

    /// Makes an empty offline playlist. See the bridge declaration.
    pub fn create_playlist(self: Pin<&mut Self>, title: &QString) {
        items::send_if(items::offline_new_command(&title.to_string(), Vec::new()));
    }
}

/// What the task that follows the core has last shown, to tell a change
/// from none.
#[derive(Debug, Default)]
struct Followed {
    batch: Batch,
    notice: Option<SaveNotice>,
    usage: OfflineUsage,
    quality: Option<AudioQuality>,
    playlists: (Vec<String>, Vec<String>),
    progress: String,
}

impl cxx_qt::Initialize for qobject::Offline {
    /// Shows how saving stands, then follows the core for as long as the
    /// object lives.
    fn initialize(mut self: Pin<&mut Self>) {
        let Some(context) = context::get() else {
            return;
        };
        let Some(source) = context.app.offline_source() else {
            // Nothing can be saved in this run, and nothing is offered.
            return;
        };
        self.as_mut().set_available(true);
        self.as_mut().set_source_id(QString::from(source.as_str()));
        self.as_mut()
            .set_folder(QString::from(folder_words(context)));
        let quality = context.app.settings().offline.quality;
        self.as_mut()
            .set_quality(QString::from(quality_name(quality)));

        let qt_thread = self.qt_thread();
        let mut events = context.app.subscribe();
        context.runtime.spawn(async move {
            let app = &context.app;
            let mut shown = Followed {
                quality: Some(quality),
                ..Followed::default()
            };
            // Everything is read once before the first event, and again
            // after events were missed.
            let mut all = true;
            loop {
                let event = if all {
                    None
                } else {
                    match events.recv().await {
                        Ok(event) => Some(event),
                        Err(RecvError::Lagged(_)) => None,
                        Err(RecvError::Closed) => break,
                    }
                };
                all = false;
                let everything = event.is_none();
                let mut bump = everything;
                match &event {
                    Some(Event::SaveChanged { state, .. }) => {
                        if matches!(state, SaveState::Failed(_)) {
                            shown.batch.failure();
                        }
                        bump = true;
                    }
                    Some(
                        Event::SavesChanged
                        | Event::SaveNoticeChanged
                        | Event::SettingsChanged
                        | Event::SourceRefreshed(_),
                    )
                    | None => {}
                    Some(event) if about_offline_playlist(event) => {}
                    Some(_) => continue,
                }

                // The queue of saves. The core says `SavesChanged` after
                // it has said how each song of a change stands, so a
                // batch is only taken to have ended then, with every
                // failure of it counted.
                let queue_changed = everything
                    || matches!(event, Some(Event::SavesChanged | Event::SaveNoticeChanged));
                let mut summary = None;
                let mut progress = None;
                let mut notice = None;
                if queue_changed {
                    let saves = app.saves();
                    summary = shown.batch.follow(&saves);
                    let now = app.save_notice();
                    let held = now.as_ref().map_or(0, |notice| notice.waiting);
                    let words = progress_words(&saves, shown.batch.failed, held);
                    if everything || words != shown.progress {
                        shown.progress.clone_from(&words);
                        progress = Some((saves.busy(), words));
                    }
                    // Told again whenever the core says it changed, even
                    // to what it was: the user may have answered since,
                    // which put it away here (`answer_notice`).
                    if everything
                        || matches!(event, Some(Event::SaveNoticeChanged))
                        || now != shown.notice
                    {
                        shown.notice.clone_from(&now);
                        notice = Some(now);
                    }
                }

                let usage_changed = everything
                    || matches!(
                        event,
                        Some(Event::SourceRefreshed(_) | Event::SaveChanged { .. })
                    );
                let usage = usage_changed
                    .then(|| app.offline_usage())
                    .filter(|usage| everything || *usage != shown.usage);
                if let Some(usage) = usage {
                    shown.usage = usage;
                }

                let quality = (everything || matches!(event, Some(Event::SettingsChanged)))
                    .then(|| app.settings().offline.quality)
                    .filter(|quality| Some(*quality) != shown.quality);
                if let Some(quality) = quality {
                    shown.quality = Some(quality);
                }

                let lists_changed =
                    everything || event.as_ref().is_some_and(about_offline_playlist);
                let lists = lists_changed
                    .then(|| playlists(app))
                    .filter(|lists| everything || *lists != shown.playlists);
                if let Some(lists) = &lists {
                    shown.playlists.clone_from(lists);
                }

                let nothing = progress.is_none()
                    && notice.is_none()
                    && usage.is_none()
                    && quality.is_none()
                    && lists.is_none()
                    && summary.is_none()
                    && !bump;
                if nothing {
                    continue;
                }
                let queued = qt_thread.queue(move |mut offline| {
                    if let Some((names, ids)) = &lists {
                        offline.as_mut().put_playlists(names, ids);
                    }
                    if let Some(usage) = usage {
                        offline.as_mut().put_usage(usage);
                    }
                    if let Some(quality) = quality {
                        offline
                            .as_mut()
                            .set_quality(QString::from(quality_name(quality)));
                    }
                    if let Some((busy, words)) = progress {
                        offline.as_mut().put_progress(busy, words);
                    }
                    if bump {
                        offline.as_mut().bump();
                    }
                    if let Some(notice) = notice {
                        offline.as_mut().put_notice(notice);
                    }
                    if let Some(summary) = summary {
                        offline.as_mut().batch_ended(QString::from(summary));
                    }
                });
                // Queuing fails once the object is destroyed.
                if queued.is_err() {
                    break;
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use azmusic_model::{Artwork, LikeStatus, Playlist, PlaylistId, Track};

    use super::*;

    fn track(raw: &str, title: &str) -> Track {
        Track {
            id: format!("fake:{raw}").parse().expect("a track id"),
            title: title.to_owned(),
            artists: Vec::new(),
            album: None,
            duration: None,
            artwork: Artwork::default(),
            explicit: false,
            like: LikeStatus::Indifferent,
        }
    }

    fn saves(done: usize, current: Option<&str>, waiting: usize) -> Saves {
        Saves {
            waiting,
            current: current.map(|title| track("t", title)),
            done,
            failed: Vec::new(),
        }
    }

    #[test]
    fn the_line_says_which_song_of_how_many_is_being_saved() {
        // Idle: nothing to say.
        assert_eq!(progress_words(&saves(0, None, 0), 0, 0), "");
        assert_eq!(progress_words(&saves(4, None, 0), 1, 0), "");
        // The first of five, then the second.
        assert_eq!(
            progress_words(&saves(0, Some("Low Tide"), 4), 0, 0),
            "Saving 1 of 5: Low Tide"
        );
        assert_eq!(
            progress_words(&saves(1, Some("High Tide"), 3), 0, 0),
            "Saving 2 of 5: High Tide"
        );
        // One that failed was dealt with too, and still counts.
        assert_eq!(
            progress_words(&saves(1, Some("Ebb"), 2), 1, 0),
            "Saving 3 of 5: Ebb"
        );
        // The only one.
        assert_eq!(
            progress_words(&saves(0, Some("Alone"), 0), 0, 0),
            "Saving 1 of 1: Alone"
        );
        // In the pause between two songs the count stays put.
        assert_eq!(progress_words(&saves(2, None, 3), 0, 0), "Saving 3 of 5");
        // Held back until the user answers: nothing is being saved.
        assert_eq!(
            progress_words(&saves(0, None, 3), 0, 3),
            "Waiting for your answer to save 3 songs"
        );
        assert_eq!(
            progress_words(&saves(0, None, 1), 0, 1),
            "Waiting for your answer to save 1 song"
        );
        // Some held back and some not: the others go on.
        assert_eq!(progress_words(&saves(1, None, 3), 0, 2), "Saving 2 of 4");
    }

    #[test]
    fn a_size_is_written_as_a_file_manager_writes_it() {
        assert_eq!(size_words(0), "0 MB");
        assert_eq!(size_words(1), "less than 1 kB");
        assert_eq!(size_words(999), "less than 1 kB");
        assert_eq!(size_words(1000), "1 kB");
        assert_eq!(size_words(512_400), "512 kB");
        assert_eq!(size_words(1_000_000), "1.0 MB");
        assert_eq!(size_words(12_340_000), "12.3 MB");
        assert_eq!(size_words(12_360_000), "12.4 MB");
        assert_eq!(size_words(999_940_000), "999.9 MB");
        assert_eq!(size_words(1_000_000_000), "1.00 GB");
        assert_eq!(size_words(1_504_000_000), "1.50 GB");
        assert_eq!(size_words(250_000_000_000), "250.00 GB");
        // The largest number there is does not overflow.
        assert!(size_words(u64::MAX).ends_with(" GB"));
    }

    #[test]
    fn the_end_of_a_batch_says_how_many_were_saved_and_how_many_were_not() {
        assert_eq!(summary_words(0, 0), None);
        assert_eq!(
            summary_words(1, 0).as_deref(),
            Some("Saved 1 song to play offline.")
        );
        assert_eq!(
            summary_words(12, 0).as_deref(),
            Some("Saved 12 songs to play offline.")
        );
        assert_eq!(
            summary_words(3, 2).as_deref(),
            Some("Saved 3 songs to play offline; 2 could not be saved.")
        );
        assert_eq!(
            summary_words(0, 1).as_deref(),
            Some("1 song could not be saved.")
        );
        assert_eq!(
            summary_words(0, 4).as_deref(),
            Some("4 songs could not be saved.")
        );
    }

    #[test]
    fn a_batch_is_followed_from_its_first_song_to_its_last() {
        let mut batch = Batch::default();
        // Nothing going on: nothing to say, and a failure heard out of
        // turn is no part of any batch.
        assert_eq!(batch.follow(&saves(0, None, 0)), None);
        batch.failure();
        assert_eq!(batch.failed, 0);

        // Three songs: one saved, one failed, one saved.
        assert_eq!(batch.follow(&saves(0, None, 3)), None);
        assert_eq!(batch.follow(&saves(0, Some("a"), 2)), None);
        assert_eq!(batch.follow(&saves(1, None, 2)), None);
        assert_eq!(batch.follow(&saves(1, Some("b"), 1)), None);
        batch.failure();
        assert_eq!(batch.follow(&saves(1, None, 1)), None);
        assert_eq!(batch.failed, 1);
        assert_eq!(batch.follow(&saves(1, Some("c"), 0)), None);
        assert_eq!(
            batch.follow(&saves(2, None, 0)).as_deref(),
            Some("Saved 2 songs to play offline; 1 could not be saved.")
        );
        // Said once.
        assert_eq!(batch.follow(&saves(2, None, 0)), None);

        // The next batch starts its own count of failures.
        assert_eq!(batch.follow(&saves(0, Some("d"), 0)), None);
        assert_eq!(batch.failed, 0);
        assert_eq!(
            batch.follow(&saves(1, None, 0)).as_deref(),
            Some("Saved 1 song to play offline.")
        );

        // Given up before anything came of it: nothing to say.
        assert_eq!(batch.follow(&saves(0, Some("e"), 4)), None);
        assert_eq!(batch.follow(&saves(0, None, 0)), None);
    }

    #[test]
    fn every_quality_has_a_name_qml_can_give_back() {
        for quality in [AudioQuality::Low, AudioQuality::Normal, AudioQuality::High] {
            assert_eq!(quality_named(quality_name(quality)), Some(quality));
        }
        assert_eq!(quality_named("lossless"), None);
        assert_eq!(quality_named(""), None);
    }

    #[test]
    fn only_an_offline_playlists_events_are_followed() {
        let id = |provider: &str| -> PlaylistId {
            format!("{provider}:0a1b").parse().expect("a playlist id")
        };
        let made = |provider: &str| {
            Event::PlaylistCreated(Playlist {
                id: id(provider),
                title: "Evening".into(),
                owner: None,
                track_count: Some(0),
                artwork: Artwork::default(),
                editable: true,
            })
        };
        assert!(about_offline_playlist(&made(OFFLINE_SOURCE)));
        assert!(!about_offline_playlist(&made("ytmusic")));
        assert!(about_offline_playlist(&Event::PlaylistChanged(id(
            OFFLINE_SOURCE
        ))));
        assert!(about_offline_playlist(&Event::PlaylistDeleted(id(
            OFFLINE_SOURCE
        ))));
        assert!(about_offline_playlist(&Event::PlaylistEdited {
            playlist: id(OFFLINE_SOURCE),
            title: Some("Late".into()),
            description: None,
        }));
        assert!(!about_offline_playlist(&Event::PlaylistDeleted(id("fake"))));
        assert!(!about_offline_playlist(&Event::SavesChanged));
    }
}
