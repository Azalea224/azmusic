// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The account the user is signed in to, and what only an account can do:
//! rating a track and editing a playlist.

// The CXX bridge declares foreign C++ types, which needs `unsafe` blocks.
#![allow(unsafe_code)]
// The signal types the bridge generates have no `Debug`.
#![allow(missing_debug_implementations)]

use std::pin::Pin;

use azmusic_core::{AuthState, Capability, Command, Credentials, Event, LibrarySection};
use azmusic_integrations::file_chooser::{self, Filter};
use azmusic_model::{Item, LikeStatus, PlaylistId, TrackId};
use cxx_qt::Threading;
use cxx_qt_lib::{QList, QString, QStringList};
use tokio::sync::broadcast::error::RecvError;

use crate::context::{self, Context};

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
        /// Who is signed in. QML reaches it as the singleton `Account`.
        ///
        /// `available` says whether the service has accounts at all, and
        /// `service` is its name. `state` is `out`, `in` or `expired` (a
        /// saved sign-in the service no longer takes); `name` is the
        /// account's name when `in`. `busy` is set while a sign-in is
        /// being tried and `error` says why the last one failed.
        /// `choosing` is set while the desktop's file chooser is open.
        ///
        /// `playlistNames` and `playlistIds` are the playlists in the
        /// library that a track could be added to, in the same order.
        ///
        /// `browserNames` and `browserIds` are the web browsers on this
        /// computer that a sign-in could be read out of, in the same
        /// order, as last looked for with `lookForBrowsers`.
        #[qobject]
        #[qml_element = "Account"]
        #[qml_singleton]
        #[qproperty(bool, available)]
        #[qproperty(QString, service)]
        #[qproperty(QString, state)]
        #[qproperty(QString, name)]
        #[qproperty(bool, busy)]
        #[qproperty(QString, error)]
        #[qproperty(bool, choosing)]
        #[qproperty(QStringList, playlist_names, cxx_name = "playlistNames")]
        #[qproperty(QStringList, playlist_ids, cxx_name = "playlistIds")]
        #[qproperty(QStringList, browser_names, cxx_name = "browserNames")]
        #[qproperty(QStringList, browser_ids, cxx_name = "browserIds")]
        type Account = super::AccountRust;

        /// Signs in with what the user gave: the path of a cookies file,
        /// or the cookies themselves, pasted. `signedIn` follows when it
        /// worked; `error` is set when it did not.
        #[qinvokable]
        #[cxx_name = "signIn"]
        fn sign_in(self: Pin<&mut Account>, given: &QString);

        /// Looks for the browsers a sign-in could be read out of, and
        /// puts them in `browserNames` and `browserIds`. No browser's
        /// store is opened for it.
        #[qinvokable]
        #[cxx_name = "lookForBrowsers"]
        fn look_for_browsers(self: Pin<&mut Account>);

        /// Signs in with the cookies the browser with this id, one of
        /// `browserIds`, holds for the service. The service's provider
        /// does the reading. `signedIn` follows when it worked; `error`
        /// is set when it did not.
        #[qinvokable]
        #[cxx_name = "signInFromBrowser"]
        fn sign_in_from_browser(self: Pin<&mut Account>, browser_id: &QString);

        /// Asks the desktop for a cookies file, with its own file
        /// chooser. `fileChosen` follows with the path if the user picks
        /// one, and `chooserUnavailable` if this desktop has no chooser to
        /// ask, in which case QML shows Qt's. The three arguments are what
        /// the chooser shows: its title, and what it calls cookies files
        /// and all files.
        #[qinvokable]
        #[cxx_name = "chooseFile"]
        fn choose_file(
            self: Pin<&mut Account>,
            title: &QString,
            cookies_files: &QString,
            all_files: &QString,
        );

        /// Signs out and forgets the saved sign-in.
        #[qinvokable]
        #[cxx_name = "signOut"]
        fn sign_out(self: Pin<&mut Account>);

        /// Clears `error`, as when the sign-in window is opened afresh.
        #[qinvokable]
        #[cxx_name = "dismissError"]
        fn dismiss_error(self: Pin<&mut Account>);

        /// Likes the track with this id, or clears its rating.
        #[qinvokable]
        fn rate(self: Pin<&mut Account>, track_id: &QString, liked: bool);

        /// Adds a track to the end of a playlist.
        #[qinvokable]
        #[cxx_name = "addToPlaylist"]
        fn add_to_playlist(self: Pin<&mut Account>, playlist_id: &QString, track_id: &QString);

        /// Takes a track out of a playlist.
        #[qinvokable]
        #[cxx_name = "removeFromPlaylist"]
        fn remove_from_playlist(self: Pin<&mut Account>, playlist_id: &QString, track_id: &QString);

        /// A sign-in the user asked for worked.
        #[qsignal]
        #[cxx_name = "signedIn"]
        fn signed_in(self: Pin<&mut Account>);

        /// The user picked a file in the desktop's file chooser.
        #[qsignal]
        #[cxx_name = "fileChosen"]
        fn file_chosen(self: Pin<&mut Account>, path: QString);

        /// The desktop has no file chooser to ask.
        #[qsignal]
        #[cxx_name = "chooserUnavailable"]
        fn chooser_unavailable(self: Pin<&mut Account>);
    }

    impl cxx_qt::Threading for Account {}
    impl cxx_qt::Initialize for Account {}
}

/// Backing data for [`qobject::Account`].
#[derive(Debug, Default)]
pub struct AccountRust {
    available: bool,
    service: QString,
    state: QString,
    name: QString,
    busy: bool,
    error: QString,
    choosing: bool,
    playlist_names: QStringList,
    playlist_ids: QStringList,
    browser_names: QStringList,
    browser_ids: QStringList,
}

/// The name QML uses for a sign-in state, and the account's name.
fn describe(state: &AuthState) -> (&'static str, String) {
    match state {
        AuthState::SignedOut => ("out", String::new()),
        AuthState::SignedIn(account) => ("in", account.name.clone()),
        AuthState::Expired => ("expired", String::new()),
    }
}

/// What the user typed or pasted into the sign-in window.
#[derive(Debug, PartialEq, Eq)]
enum Given {
    /// The path of a cookies file.
    File(std::path::PathBuf),
    /// The cookies themselves.
    Text(String),
    /// Nothing.
    Nothing,
}

/// Sorts what the user gave into a file to read or cookies to use. A path
/// is one line that starts at the root, at the home directory or with
/// `file://`; `home` is the home directory, for `~`.
fn sort_given(given: &str, home: Option<&str>) -> Given {
    let text = given.trim();
    if text.is_empty() {
        return Given::Nothing;
    }
    if text.contains('\n') {
        return Given::Text(text.to_owned());
    }
    // A file dropped or pasted from a file manager arrives as an address.
    let text = text.strip_prefix("file://").unwrap_or(text);
    if text.starts_with('/') {
        return Given::File(text.into());
    }
    if let (Some(rest), Some(home)) = (text.strip_prefix("~/"), home) {
        return Given::File(std::path::Path::new(home).join(rest));
    }
    Given::Text(text.to_owned())
}

/// The playlists a track could be added to: the library's, without the
/// ones the service fills in itself.
fn addable(items: Vec<Item>) -> (Vec<String>, Vec<String>) {
    items
        .into_iter()
        .filter_map(|item| match item {
            Item::Playlist(playlist) => Some(playlist),
            _ => None,
        })
        // Liked songs, saved episodes and mixes are not lists to add to.
        .filter(|playlist| {
            let raw = playlist.id.raw();
            raw != "LM" && raw != "SE" && !raw.starts_with("RD")
        })
        .map(|playlist| (playlist.title, playlist.id.to_string()))
        .unzip()
}

fn string_list(strings: &[String]) -> QStringList {
    let mut list = QList::<QString>::default();
    for string in strings {
        list.append(QString::from(string.as_str()));
    }
    QStringList::from(&list)
}

/// Reads the playlists of the signed-in account, or none.
async fn playlists(context: &Context) -> (Vec<String>, Vec<String>) {
    if !matches!(
        context.app.account(&context.provider),
        AuthState::SignedIn(_)
    ) {
        return Default::default();
    }
    match context
        .app
        .library(&context.provider, LibrarySection::Playlists)
        .await
    {
        Ok(items) => addable(items),
        Err(error) => {
            tracing::warn!(%error, "could not read the account's playlists");
            Default::default()
        }
    }
}

impl cxx_qt::Initialize for qobject::Account {
    /// Shows who is signed in, then follows the core for as long as the
    /// object lives.
    fn initialize(mut self: Pin<&mut Self>) {
        let Some(context) = context::get() else {
            return;
        };
        let service = context
            .app
            .providers()
            .into_iter()
            .find(|(id, _)| id == &context.provider)
            .map(|(_, name)| name)
            .unwrap_or_default();
        self.as_mut().set_service(QString::from(service));
        self.as_mut()
            .set_available(context.app.can(&context.provider, Capability::Auth));
        self.as_mut().set_state(QString::from("out"));

        let qt_thread = self.qt_thread();
        let mut events = context.app.subscribe();
        context.runtime.spawn(async move {
            loop {
                // Read at the top, so the state when the object was made
                // is shown too.
                let (state, name) = describe(&context.app.account(&context.provider));
                let (names, ids) = playlists(context).await;
                let queued = qt_thread.queue(move |mut account| {
                    account.as_mut().set_state(QString::from(state));
                    account.as_mut().set_name(QString::from(name));
                    account.as_mut().set_playlist_names(string_list(&names));
                    account.as_mut().set_playlist_ids(string_list(&ids));
                });
                // Queuing fails once the object is destroyed.
                if queued.is_err() {
                    break;
                }
                loop {
                    match events.recv().await {
                        Ok(Event::AccountChanged(_)) | Err(RecvError::Lagged(_)) => break,
                        Ok(_) => {}
                        Err(RecvError::Closed) => return,
                    }
                }
            }
        });
    }
}

impl qobject::Account {
    /// Signs in. See the bridge declaration.
    pub fn sign_in(mut self: Pin<&mut Self>, given: &QString) {
        let Some(context) = context::get() else {
            return;
        };
        if self.busy {
            return;
        }
        let home = std::env::var("HOME").ok();
        let given = sort_given(&given.to_string(), home.as_deref());
        if given == Given::Nothing {
            self.as_mut().set_error(QString::from(
                "Give a cookies file, or paste the cookies themselves.",
            ));
            return;
        }
        self.as_mut().set_busy(true);
        self.as_mut().set_error(QString::default());
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            let cookies = match given {
                Given::Text(text) => Ok(text),
                Given::File(path) => tokio::task::spawn_blocking(move || {
                    std::fs::read_to_string(&path)
                        .map_err(|error| format!("{} could not be read: {error}", path.display()))
                })
                .await
                .unwrap_or_else(|_| Err("the file could not be read".to_owned())),
                Given::Nothing => Err(String::new()),
            };
            let outcome = match cookies {
                Ok(cookies) => context
                    .app
                    .dispatch(Command::SignIn {
                        provider: context.provider.clone(),
                        credentials: Credentials::CookieHeader(cookies),
                    })
                    .await
                    .map_err(|error| error.to_string()),
                Err(error) => Err(error),
            };
            let _ = qt_thread.queue(move |mut account| {
                account.as_mut().set_busy(false);
                match outcome {
                    Ok(()) => account.as_mut().signed_in(),
                    Err(error) => account.as_mut().set_error(QString::from(error)),
                }
            });
        });
    }

    /// Looks for browsers to sign in from. See the bridge declaration.
    pub fn look_for_browsers(self: Pin<&mut Self>) {
        let Some(context) = context::get() else {
            return;
        };
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            let browsers = context.app.sign_in_browsers(&context.provider).await;
            let (names, ids): (Vec<String>, Vec<String>) = browsers
                .into_iter()
                .map(|browser| (browser.name, browser.id))
                .unzip();
            let _ = qt_thread.queue(move |mut account| {
                account.as_mut().set_browser_names(string_list(&names));
                account.as_mut().set_browser_ids(string_list(&ids));
            });
        });
    }

    /// Signs in from a browser. See the bridge declaration.
    pub fn sign_in_from_browser(mut self: Pin<&mut Self>, browser_id: &QString) {
        let Some(context) = context::get() else {
            return;
        };
        if self.busy {
            return;
        }
        let browser = browser_id.to_string();
        self.as_mut().set_busy(true);
        self.as_mut().set_error(QString::default());
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            // Which browsers there are, and what is taken from one, is
            // the provider's to know: it is only told which was picked.
            let outcome = context
                .app
                .dispatch(Command::SignIn {
                    provider: context.provider.clone(),
                    credentials: Credentials::Browser(browser),
                })
                .await
                .map_err(|error| error.to_string());
            let _ = qt_thread.queue(move |mut account| {
                account.as_mut().set_busy(false);
                match outcome {
                    Ok(()) => account.as_mut().signed_in(),
                    Err(error) => account.as_mut().set_error(QString::from(error)),
                }
            });
        });
    }

    /// Asks for a cookies file. See the bridge declaration.
    pub fn choose_file(
        mut self: Pin<&mut Self>,
        title: &QString,
        cookies_files: &QString,
        all_files: &QString,
    ) {
        let Some(context) = context::get() else {
            self.chooser_unavailable();
            return;
        };
        if self.choosing {
            return;
        }
        self.as_mut().set_choosing(true);
        let title = title.to_string();
        let filters = [
            Filter::new(&cookies_files.to_string(), &["*.txt"]),
            Filter::new(&all_files.to_string(), &["*"]),
        ];
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            let chosen = file_chooser::choose_file(&title, &filters).await;
            let _ = qt_thread.queue(move |mut account| {
                account.as_mut().set_choosing(false);
                match chosen {
                    Ok(Some(file)) => {
                        let path = file.to_string_lossy().into_owned();
                        account.as_mut().file_chosen(QString::from(path));
                    }
                    // Closed without a choice.
                    Ok(None) => {}
                    Err(error) => {
                        tracing::info!(%error, "falling back to Qt's file chooser");
                        account.as_mut().chooser_unavailable();
                    }
                }
            });
        });
    }

    /// Signs out. See the bridge declaration.
    pub fn sign_out(self: Pin<&mut Self>) {
        if let Some(context) = context::get() {
            crate::items::send(vec![Command::SignOut(context.provider.clone())]);
        }
    }

    /// Clears the error. See the bridge declaration.
    pub fn dismiss_error(self: Pin<&mut Self>) {
        self.set_error(QString::default());
    }

    /// Rates a track. See the bridge declaration.
    pub fn rate(self: Pin<&mut Self>, track_id: &QString, liked: bool) {
        let Ok(track) = track_id.to_string().parse::<TrackId>() else {
            return;
        };
        let status = if liked {
            LikeStatus::Liked
        } else {
            LikeStatus::Indifferent
        };
        crate::items::send(vec![Command::Rate { track, status }]);
    }

    /// Adds to a playlist. See the bridge declaration.
    pub fn add_to_playlist(self: Pin<&mut Self>, playlist_id: &QString, track_id: &QString) {
        if let Some((playlist, track)) = ids(playlist_id, track_id) {
            crate::items::send(vec![Command::AddToPlaylist {
                playlist,
                tracks: vec![track],
            }]);
        }
    }

    /// Removes from a playlist. See the bridge declaration.
    pub fn remove_from_playlist(self: Pin<&mut Self>, playlist_id: &QString, track_id: &QString) {
        if let Some((playlist, track)) = ids(playlist_id, track_id) {
            crate::items::send(vec![Command::RemoveFromPlaylist {
                playlist,
                tracks: vec![track],
            }]);
        }
    }
}

/// A playlist's and a track's id from QML, if both are ids.
fn ids(playlist: &QString, track: &QString) -> Option<(PlaylistId, TrackId)> {
    Some((
        playlist.to_string().parse().ok()?,
        track.to_string().parse().ok()?,
    ))
}

#[cfg(test)]
mod tests {
    use azmusic_core::Account;
    use azmusic_model::{Artwork, Playlist, ProviderId};

    use super::*;

    #[test]
    fn a_path_is_told_from_pasted_cookies() {
        let home = Some("/home/nadia");
        assert_eq!(sort_given("  ", home), Given::Nothing);
        assert_eq!(
            sort_given(" /tmp/cookies.txt\n", home),
            Given::File("/tmp/cookies.txt".into())
        );
        assert_eq!(
            sort_given("file:///tmp/cookies.txt", home),
            Given::File("/tmp/cookies.txt".into())
        );
        assert_eq!(
            sort_given("~/Downloads/cookies.txt", home),
            Given::File("/home/nadia/Downloads/cookies.txt".into())
        );
        assert_eq!(
            sort_given("SID=a; SAPISID=b", home),
            Given::Text("SID=a; SAPISID=b".into())
        );
        // A pasted file is several lines, whatever the first one starts
        // with.
        let pasted = "# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t0\tSID\ta";
        assert_eq!(sort_given(pasted, home), Given::Text(pasted.into()));
        // Without a home directory `~` cannot be a path.
        assert_eq!(sort_given("~/c.txt", None), Given::Text("~/c.txt".into()));
    }

    #[test]
    fn states_have_the_names_qml_uses() {
        assert_eq!(describe(&AuthState::SignedOut), ("out", String::new()));
        assert_eq!(describe(&AuthState::Expired), ("expired", String::new()));
        let account = Account {
            name: "Nadia".into(),
            avatar_url: None,
            premium: None,
        };
        assert_eq!(
            describe(&AuthState::SignedIn(account)),
            ("in", "Nadia".into())
        );
    }

    #[test]
    fn only_lists_of_the_users_own_making_are_offered() {
        let provider = ProviderId::new("ytmusic").expect("valid");
        let playlist = |raw: &str, title: &str| {
            Item::Playlist(Playlist {
                id: PlaylistId::new(provider.clone(), raw).expect("valid"),
                title: title.into(),
                owner: None,
                track_count: None,
                artwork: Artwork::default(),
                editable: false,
            })
        };
        let (names, ids) = addable(vec![
            playlist("LM", "Liked Music"),
            playlist("PLmine", "Evening"),
            playlist("SE", "Episodes for Later"),
            playlist("RDCLAK5uy_x", "A mix"),
        ]);
        assert_eq!(names, ["Evening"]);
        assert_eq!(ids, ["ytmusic:PLmine"]);
    }
}
