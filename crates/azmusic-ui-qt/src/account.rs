// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The account the user is signed in to, and what only an account can do:
//! rating a track, and making, changing and deleting a playlist.

// The CXX bridge declares foreign C++ types, which needs `unsafe` blocks.
#![allow(unsafe_code)]
// The signal types the bridge generates have no `Debug`.
#![allow(missing_debug_implementations)]

use std::pin::Pin;

use azmusic_core::{
    AuthState, Capability, Command, CoreError, Credentials, Event, Heard, LibrarySection,
    LinkSignIn, Listener, Needed, PlaylistPrivacy, ProviderError, ServerSignIn, SignInChoice,
    SignInMethod,
};
use azmusic_integrations::file_chooser::{self, Filter};
use azmusic_model::{Item, LikeStatus, PlaylistId, ProviderId, TrackId};
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QList, QString, QStringList};
use tokio::sync::oneshot;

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
        /// All of that is about the music source on show. A sign-in can
        /// be to another one: `aim` says which, and `signInService` and
        /// `signInMethods` are its name and the ways it is signed in to
        /// (`browser`, `cookies`, `server`, `link`, `pasted-link`,
        /// `pick`), the one to offer first at the front. For `server`,
        /// `serverUser` and `serverPassword` say whether a user name and
        /// a password are asked for (`required`, `optional` or
        /// `unused`), and `passwordKept` whether the source keeps the
        /// password itself where another keeps a key in its place. For
        /// `pick`, `choiceIds`, `choiceNames` and `choiceDetails` are
        /// what the source's last look found, in the same order;
        /// `looking` is set while it looks, `looked` once a look has
        /// come back, and `lookError` says why the last one failed.
        /// While a sign-in by link waits
        /// for the user, `linkUrl` is the page they finish it on and
        /// `linkCode` what they type there, if anything. `signInPage` is
        /// the page a sign-in by an address copied back was begun on,
        /// until it is used or another sign-in is begun.
        ///
        /// `playlistNames` and `playlistIds` are the playlists in the
        /// library that a track could be added to, in the same order.
        /// `editsPlaylists` says whether the source takes such changes at
        /// all, a new playlist included.
        ///
        /// `browserNames` and `browserIds` are the web browsers on this
        /// computer that a sign-in could be read out of, in the same
        /// order, as last looked for with `lookForBrowsers`, and
        /// `browsersLooked` is set once that has been answered for the
        /// source aimed at: until then nobody knows that there are none.
        /// `playlistBusy` is set while a playlist is being made, renamed
        /// or deleted, and `playlistError` says why the last of those
        /// failed. `playlistTitleLimit` is how long a playlist's title
        /// may be, in characters.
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
        #[qproperty(bool, edits_playlists, cxx_name = "editsPlaylists")]
        #[qproperty(QStringList, playlist_names, cxx_name = "playlistNames")]
        #[qproperty(QStringList, playlist_ids, cxx_name = "playlistIds")]
        #[qproperty(QStringList, browser_names, cxx_name = "browserNames")]
        #[qproperty(QStringList, browser_ids, cxx_name = "browserIds")]
        #[qproperty(bool, browsers_looked, cxx_name = "browsersLooked")]
        #[qproperty(bool, playlist_busy, cxx_name = "playlistBusy")]
        #[qproperty(QString, playlist_error, cxx_name = "playlistError")]
        #[qproperty(f64, playlist_title_limit, cxx_name = "playlistTitleLimit")]
        #[qproperty(QString, sign_in_service, cxx_name = "signInService")]
        #[qproperty(QStringList, sign_in_methods, cxx_name = "signInMethods")]
        #[qproperty(QString, link_url, cxx_name = "linkUrl")]
        #[qproperty(QString, link_code, cxx_name = "linkCode")]
        #[qproperty(QString, sign_in_page, cxx_name = "signInPage")]
        #[qproperty(QString, server_user, cxx_name = "serverUser")]
        #[qproperty(QString, server_password, cxx_name = "serverPassword")]
        #[qproperty(bool, password_kept, cxx_name = "passwordKept")]
        #[qproperty(QStringList, choice_ids, cxx_name = "choiceIds")]
        #[qproperty(QStringList, choice_names, cxx_name = "choiceNames")]
        #[qproperty(QStringList, choice_details, cxx_name = "choiceDetails")]
        #[qproperty(bool, looking)]
        #[qproperty(bool, looked)]
        #[qproperty(QString, look_error, cxx_name = "lookError")]
        type Account = super::AccountRust;

        /// Says which source the next sign-in is to: the one with this
        /// id, or the one on show for an empty id. Sets `signInService`,
        /// `signInMethods` and what a server of it takes, and forgets
        /// what a look found for another source.
        #[qinvokable]
        fn aim(self: Pin<&mut Account>, source_id: &QString);

        /// Has the source look for what there is to sign in to and puts
        /// it in `choiceIds`, `choiceNames` and `choiceDetails`. A look
        /// may search the user's network: call it as the sign-in window
        /// opens for a source that takes `pick`, and when the user asks
        /// to look again, and at no other time.
        #[qinvokable]
        #[cxx_name = "lookForChoices"]
        fn look_for_choices(self: Pin<&mut Account>);

        /// Forgets what the last look found and gives up one that is
        /// under way, as when the sign-in window closes.
        #[qinvokable]
        #[cxx_name = "forgetChoices"]
        fn forget_choices(self: Pin<&mut Account>);

        /// Signs in to what the user picked: one of `choiceIds`.
        /// `signedIn` follows when it worked; `error` is set when it did
        /// not.
        #[qinvokable]
        #[cxx_name = "signInWithChoice"]
        fn sign_in_with_choice(self: Pin<&mut Account>, choice_id: &QString);

        /// Signs in to a server the user names, with a user name and a
        /// password there where the source takes them (`serverUser`,
        /// `serverPassword`): one it does not ask for is dropped here.
        /// The password is handed to the source's provider and kept
        /// nowhere here. `signedIn` follows when it worked; `error` is
        /// set when it did not.
        #[qinvokable]
        #[cxx_name = "signInToServer"]
        fn sign_in_to_server(
            self: Pin<&mut Account>,
            address: &QString,
            username: &QString,
            password: &QString,
        );

        /// Begins a sign-in the user finishes on a web page. `linkReady`
        /// follows with the page, which is also `linkUrl`; then
        /// `signedIn` once they are done there, or `error`.
        #[qinvokable]
        #[cxx_name = "signInWithLink"]
        fn sign_in_with_link(self: Pin<&mut Account>);

        /// Asks for the page a sign-in by an address copied back begins
        /// on. `linkReady` follows with it, and it is then `signInPage`;
        /// or `error` is set.
        #[qinvokable]
        #[cxx_name = "askForSignInPage"]
        fn ask_for_sign_in_page(self: Pin<&mut Account>);

        /// Signs in with the address the user's browser ended at after
        /// that page. It is as secret as a password: it is handed to the
        /// source's provider and kept nowhere here. `signedIn` follows
        /// when it worked; `error` is set when it did not, and the next
        /// try begins with a page of its own.
        #[qinvokable]
        #[cxx_name = "signInWithAddress"]
        fn sign_in_with_address(self: Pin<&mut Account>, address: &QString);

        /// Gives up a sign-in by link that is waiting for the user, or
        /// the wait for a page to sign in on.
        #[qinvokable]
        #[cxx_name = "cancelLink"]
        fn cancel_link(self: Pin<&mut Account>);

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

        /// Dislikes the track with this id, or clears its rating. A
        /// dislike takes the place of a like, and a like of a dislike.
        #[qinvokable]
        fn dislike(self: Pin<&mut Account>, track_id: &QString, disliked: bool);

        /// Makes a playlist. `privacy` is `private`, `unlisted` or
        /// `public`, and anything else is private; `track_id` is a track
        /// to put in it, or empty. `playlistDone` follows when it worked;
        /// `playlistError` is set when it did not.
        #[qinvokable]
        #[cxx_name = "createPlaylist"]
        fn create_playlist(
            self: Pin<&mut Account>,
            title: &QString,
            description: &QString,
            privacy: &QString,
            track_id: &QString,
        );

        /// Gives a playlist of the user's own another title.
        /// `playlistDone` or `playlistError` follows, as above.
        #[qinvokable]
        #[cxx_name = "renamePlaylist"]
        fn rename_playlist(self: Pin<&mut Account>, playlist_id: &QString, title: &QString);

        /// Deletes a playlist of the user's own, for good. `playlistDone`
        /// or `playlistError` follows, as above.
        #[qinvokable]
        #[cxx_name = "deletePlaylist"]
        fn delete_playlist(self: Pin<&mut Account>, playlist_id: &QString);

        /// Reads the playlists again if the last reading of them failed,
        /// and does nothing otherwise. For when the user is about to want
        /// them: as a song's menu opens, and once the library's own page
        /// of them could be read.
        #[qinvokable]
        #[cxx_name = "retryPlaylists"]
        fn retry_playlists(self: Pin<&mut Account>);

        /// Clears `playlistError`, as when one of the playlist windows is
        /// opened afresh.
        #[qinvokable]
        #[cxx_name = "dismissPlaylistError"]
        fn dismiss_playlist_error(self: Pin<&mut Account>);

        /// Adds a track to the end of a playlist, one of `playlistIds`.
        /// `added` follows when it worked, with the track called `title`,
        /// which may be empty; the core tells a failure as any other.
        #[qinvokable]
        #[cxx_name = "addToPlaylist"]
        fn add_to_playlist(
            self: Pin<&mut Account>,
            playlist_id: &QString,
            track_id: &QString,
            title: &QString,
        );

        /// Takes a track out of a playlist.
        #[qinvokable]
        #[cxx_name = "removeFromPlaylist"]
        fn remove_from_playlist(self: Pin<&mut Account>, playlist_id: &QString, track_id: &QString);

        /// A sign-in the user asked for worked.
        #[qsignal]
        #[cxx_name = "signedIn"]
        fn signed_in(self: Pin<&mut Account>);

        /// The page a sign-in is finished on, by link or by an address
        /// copied back, for QML to open in the user's web browser.
        #[qsignal]
        #[cxx_name = "linkReady"]
        fn link_ready(self: Pin<&mut Account>, url: QString);

        /// A playlist was made, renamed or deleted, as the user asked.
        #[qsignal]
        #[cxx_name = "playlistDone"]
        fn playlist_done(self: Pin<&mut Account>);

        /// A track the user added to a playlist is in it. `words` say
        /// what went where, for showing in passing.
        #[qsignal]
        fn added(self: Pin<&mut Account>, words: QString);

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

/// How long a playlist's title may be, in characters: what the service
/// takes, so the field stops where the service would refuse.
const PLAYLIST_TITLE_LIMIT: u32 = 150;

/// Backing data for [`qobject::Account`].
#[derive(Debug)]
pub struct AccountRust {
    available: bool,
    service: QString,
    state: QString,
    name: QString,
    busy: bool,
    error: QString,
    choosing: bool,
    /// Whether the source on show takes changes to its playlists, new
    /// ones included.
    edits_playlists: bool,
    playlist_names: QStringList,
    playlist_ids: QStringList,
    browser_names: QStringList,
    browser_ids: QStringList,
    browsers_looked: bool,
    playlist_busy: bool,
    playlist_error: QString,
    playlist_title_limit: f64,
    sign_in_service: QString,
    sign_in_methods: QStringList,
    link_url: QString,
    link_code: QString,
    sign_in_page: QString,
    server_user: QString,
    server_password: QString,
    password_kept: bool,
    choice_ids: QStringList,
    choice_names: QStringList,
    choice_details: QStringList,
    looking: bool,
    looked: bool,
    look_error: QString,
    /// The source whose account is shown. The core may have gone on to
    /// another one a moment ago, so what the user does to the account
    /// they see goes by this and never by [`Context::source`].
    showing: Option<ProviderId>,
    /// Has the playlists read again. There only after a reading failed,
    /// and good for one.
    retry: Option<oneshot::Sender<()>>,
    /// What a server of the source aimed at takes to sign in.
    server: ServerSignIn,
    /// The look for what to sign in to that is under way, to end it by.
    look_task: Option<tokio::task::AbortHandle>,
    /// Counts the looks begun and given up, so a late one says nothing.
    look_round: u64,
    /// The source a sign-in is to, as last said with `aim`.
    aimed: Option<ProviderId>,
    /// The sign-in by link that is waiting for the user, or the wait for
    /// a page to sign in on, to end it by.
    link_task: Option<tokio::task::AbortHandle>,
    /// Counts the sign-ins by link begun, so one given up says nothing.
    link_round: u64,
}

impl Default for AccountRust {
    fn default() -> Self {
        Self {
            available: false,
            service: QString::default(),
            state: QString::default(),
            name: QString::default(),
            busy: false,
            error: QString::default(),
            choosing: false,
            edits_playlists: false,
            playlist_names: QStringList::default(),
            playlist_ids: QStringList::default(),
            browser_names: QStringList::default(),
            browser_ids: QStringList::default(),
            browsers_looked: false,
            playlist_busy: false,
            playlist_error: QString::default(),
            playlist_title_limit: f64::from(PLAYLIST_TITLE_LIMIT),
            sign_in_service: QString::default(),
            sign_in_methods: QStringList::default(),
            link_url: QString::default(),
            link_code: QString::default(),
            sign_in_page: QString::default(),
            server_user: QString::from(needed_name(ServerSignIn::default().user)),
            server_password: QString::from(needed_name(ServerSignIn::default().password)),
            password_kept: ServerSignIn::default().password_kept,
            choice_ids: QStringList::default(),
            choice_names: QStringList::default(),
            choice_details: QStringList::default(),
            looking: false,
            looked: false,
            look_error: QString::default(),
            showing: None,
            retry: None,
            server: ServerSignIn::default(),
            look_task: None,
            look_round: 0,
            aimed: None,
            link_task: None,
            link_round: 0,
        }
    }
}

/// The page a sign-in is finished on, if it is one to hand to the
/// desktop to open: an ordinary web page and nothing else.
fn page_to_open(answer: Result<LinkSignIn, CoreError>) -> Result<LinkSignIn, String> {
    let link = answer.map_err(|error| error.to_string())?;
    address_to_open(link.url.clone()).map(|_| link)
}

/// The page's address, if it is one a browser may be sent to.
fn address_to_open(address: String) -> Result<String, String> {
    if address.starts_with("https://") {
        Ok(address)
    } else {
        Err("The sign-in page is not one that can be opened.".to_owned())
    }
}

/// What a source is called, or nothing for one that is not there.
fn name_of(context: &Context, source: &ProviderId) -> String {
    context
        .app
        .providers()
        .into_iter()
        .find(|(id, _)| id == source)
        .map(|(_, name)| name)
        .unwrap_or_default()
}

/// The name QML uses for a way of signing in.
pub(crate) fn method_name(method: SignInMethod) -> &'static str {
    match method {
        SignInMethod::Browser => "browser",
        SignInMethod::Cookies => "cookies",
        SignInMethod::Server => "server",
        SignInMethod::Link => "link",
        SignInMethod::PastedLink => "pasted-link",
        SignInMethod::Pick => "pick",
    }
}

/// The name QML uses for whether a field of a sign-in is asked for.
fn needed_name(needed: Needed) -> &'static str {
    match needed {
        Needed::Required => "required",
        Needed::Optional => "optional",
        Needed::Unused => "unused",
    }
}

/// What a source is handed to sign in to a server with, from what was
/// typed and what the source takes; or what to tell the user is
/// missing.
///
/// An address and a user name are taken without the spaces around them,
/// a password as it was typed, since one may begin or end with a space.
/// What the source does not ask for is dropped here, whatever a field
/// still held: it is sent as empty.
fn server_credentials(
    takes: ServerSignIn,
    address: &str,
    username: &str,
    password: &str,
) -> Result<Credentials, &'static str> {
    let address = address.trim();
    let username = match takes.user {
        Needed::Unused => "",
        Needed::Required | Needed::Optional => username.trim(),
    };
    let password = match takes.password {
        Needed::Unused => "",
        Needed::Required | Needed::Optional => password,
    };
    let user_missing = takes.user == Needed::Required && username.is_empty();
    if address.is_empty() || user_missing {
        return Err(if takes.user == Needed::Required {
            "Give the server's address and your user name there."
        } else {
            "Give the server's address."
        });
    }
    if takes.password == Needed::Required && password.is_empty() {
        return Err("Give your password on that server.");
    }
    Ok(Credentials::Server {
        address: address.to_owned(),
        username: username.to_owned(),
        password: password.to_owned(),
    })
}

/// What a look found, as the three lists QML draws from: ids, names and
/// what tells one from another. A source hands them out plain and
/// short; they are held to that here once more, since a row of the
/// window is drawn from each, and one with no id is left out.
fn choices_shown(found: Vec<SignInChoice>) -> (Vec<String>, Vec<String>, Vec<String>) {
    let shown = |words: String| -> String {
        words
            .chars()
            .take(SignInChoice::LONGEST)
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect()
    };
    let mut lists = (Vec::new(), Vec::new(), Vec::new());
    for choice in found.into_iter().take(SignInChoice::MOST) {
        if choice.id.is_empty() {
            continue;
        }
        lists.0.push(choice.id);
        lists.1.push(shown(choice.name));
        lists.2.push(shown(choice.detail));
    }
    lists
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

/// Follows a playlist being made, renamed or deleted on the list of
/// playlists a track can be added to, and says whether the list changed.
///
/// The list is not read again for this: asked straight after a change,
/// the service may still give it as it was.
///
/// Only a playlist of `source`, the one on show, belongs on the list: an
/// offline playlist is made from a song's menu whichever source is on
/// show, and is no playlist of that source's account.
fn follow(
    names: &mut Vec<String>,
    ids: &mut Vec<String>,
    event: &Event,
    source: &ProviderId,
) -> bool {
    let of = match event {
        Event::PlaylistCreated(playlist) => playlist.id.provider(),
        Event::PlaylistEdited { playlist, .. } | Event::PlaylistDeleted(playlist) => {
            playlist.provider()
        }
        _ => return false,
    };
    if of != source {
        return false;
    }
    match event {
        Event::PlaylistCreated(playlist) => {
            let id = playlist.id.to_string();
            if ids.contains(&id) {
                return false;
            }
            // Newest first, as the library lists them.
            names.insert(0, playlist.title.clone());
            ids.insert(0, id);
            true
        }
        Event::PlaylistEdited {
            playlist,
            title: Some(title),
            ..
        } => {
            let id = playlist.to_string();
            match ids.iter().position(|known| known == &id) {
                Some(at) if &names[at] != title => {
                    names[at].clone_from(title);
                    true
                }
                _ => false,
            }
        }
        Event::PlaylistDeleted(playlist) => {
            let id = playlist.to_string();
            match ids.iter().position(|known| known == &id) {
                Some(at) => {
                    names.remove(at);
                    ids.remove(at);
                    true
                }
                None => false,
            }
        }
        _ => false,
    }
}

/// Whether an event is one [`follow`] may go by.
fn of_playlists(event: &Event) -> bool {
    matches!(
        event,
        Event::PlaylistCreated(_) | Event::PlaylistEdited { .. } | Event::PlaylistDeleted(_)
    )
}

/// Who may see a playlist, by the name QML uses. Anything unknown is the
/// most private.
fn privacy_named(name: &str) -> PlaylistPrivacy {
    match name {
        "unlisted" => PlaylistPrivacy::Unlisted,
        "public" => PlaylistPrivacy::Public,
        _ => PlaylistPrivacy::Private,
    }
}

fn string_list(strings: &[String]) -> QStringList {
    let mut list = QList::<QString>::default();
    for string in strings {
        list.append(QString::from(string.as_str()));
    }
    QStringList::from(&list)
}

/// What the object is to show, from the task that follows the core.
#[derive(Debug)]
enum News {
    /// The source on show and how its account stands. The playlists shown
    /// until now go with it: they may be another account's.
    Standing {
        source: ProviderId,
        service: String,
        available: bool,
        state: &'static str,
        name: String,
        /// Whether playlists can be made there, and songs put in them.
        edits_playlists: bool,
    },
    /// The playlists a track can be added to.
    Playlists {
        names: Vec<String>,
        ids: Vec<String>,
    },
    /// They could not be read. Whoever sends has them read again.
    Unread(oneshot::Sender<()>),
}

/// How the account of a source stands.
fn standing(context: &Context, source: &ProviderId) -> News {
    let (state, name) = describe(&context.app.account(source));
    News::Standing {
        source: source.clone(),
        service: name_of(context, source),
        available: context.app.can(source, Capability::Auth),
        state,
        name,
        edits_playlists: context.app.can(source, Capability::PlaylistEditing),
    }
}

/// Follows the source on show, its account and its playlists, and hands
/// what is to be shown to `show`, which answers whether anybody is still
/// there to show it.
///
/// Whose account it is comes first and waits for nobody: reading the
/// playlists may take a slow server half a minute, and the window must
/// not go on naming the account before, with a button to sign out of it,
/// for as long. A reading is given up when the source or its account
/// changes, so its answer never turns up under another.
///
/// One that failed is tried again when the user is about to want the
/// playlists ([`News::Unread`]), and never by itself: a server that is
/// away would be asked for as long as it is.
async fn follow_the_account(context: &Context, mut events: Listener, show: impl Fn(News) -> bool) {
    loop {
        // Read at the top, so the state when the object was made is
        // shown too.
        let source = context.source();
        let account = context.app.account(&source);
        if !show(standing(context, &source)) {
            return;
        }
        let signed_in = matches!(account, AuthState::SignedIn(_));
        let read = || Box::pin(context.app.library(&source, LibrarySection::Playlists));
        let mut reading = signed_in.then(read);
        let (mut names, mut ids) = (Vec::new(), Vec::new());
        // What changed while they are read, which the answer may be from
        // before.
        let mut meanwhile = Vec::new();
        let mut retry: Option<oneshot::Receiver<()>> = None;
        loop {
            let changed = tokio::select! {
                // A change of source that is to be heard already comes
                // before an answer about the one before.
                biased;
                heard = events.recv() => {
                    let event = match heard {
                        // After a lapse, everything this follows is said
                        // once and still comes: the service, whose own
                        // lists lag behind a change, need not be asked.
                        // Only so much of it is kept, though, so whether
                        // the source is another is looked at, and whether
                        // its account is.
                        Some(Heard::Event(Event::SourceChanged) | Heard::Missed) => {
                            if context.source() != source || context.app.account(&source) != account
                            {
                                break;
                            }
                            continue;
                        }
                        // Another source's account is not shown here, and
                        // the playlists of the one on show are the same.
                        Some(Heard::Event(Event::AccountChanged(changed))) => {
                            if changed == source {
                                break;
                            }
                            continue;
                        }
                        Some(Heard::Event(event)) => event,
                        None => return,
                    };
                    // The offline playlists are `Offline`'s to list, also
                    // while their source is the one on show.
                    if context.app.offline_source().as_ref() == Some(&source) {
                        continue;
                    }
                    let changed = follow(&mut names, &mut ids, &event, &source);
                    if reading.is_some() && of_playlists(&event) {
                        meanwhile.push(event);
                    }
                    changed
                }
                answer = async {
                    match reading.as_mut() {
                        Some(reading) => reading.await,
                        None => std::future::pending().await,
                    }
                } => {
                    reading = None;
                    let meanwhile = std::mem::take(&mut meanwhile);
                    match answer {
                        Ok(items) => {
                            (names, ids) = addable(items);
                            for event in &meanwhile {
                                follow(&mut names, &mut ids, event, &source);
                            }
                            true
                        }
                        Err(error) => {
                            tracing::warn!(%error, "could not read the account's playlists");
                            // One that has none to give never will.
                            let never = matches!(
                                error,
                                CoreError::Provider(ProviderError::Unsupported(_))
                            );
                            if !never {
                                let (sender, receiver) = oneshot::channel();
                                if !show(News::Unread(sender)) {
                                    return;
                                }
                                retry = Some(receiver);
                            }
                            false
                        }
                    }
                }
                wanted = async {
                    match retry.as_mut() {
                        Some(retry) => retry.await,
                        None => std::future::pending().await,
                    }
                } => {
                    retry = None;
                    if wanted.is_ok() {
                        reading = Some(read());
                    }
                    false
                }
            };
            if changed
                && !show(News::Playlists {
                    names: names.clone(),
                    ids: ids.clone(),
                })
            {
                return;
            }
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
        let events = context.app.listen();
        self.as_mut().take(standing(context, &context.source()));
        let qt_thread = self.qt_thread();
        context
            .runtime
            .spawn(follow_the_account(context, events, move |news| {
                // Queuing fails once the object is destroyed.
                qt_thread.queue(move |account| account.take(news)).is_ok()
            }));
    }
}

impl qobject::Account {
    /// Shows what the task that follows the core has found out.
    fn take(mut self: Pin<&mut Self>, news: News) {
        match news {
            News::Standing {
                source,
                service,
                available,
                state,
                name,
                edits_playlists,
            } => {
                self.as_mut().rust_mut().showing = Some(source);
                self.as_mut().rust_mut().retry = None;
                self.as_mut().set_service(QString::from(service));
                self.as_mut().set_available(available);
                self.as_mut().set_state(QString::from(state));
                self.as_mut().set_name(QString::from(name));
                self.as_mut().set_edits_playlists(edits_playlists);
                self.as_mut().set_playlist_names(QStringList::default());
                self.as_mut().set_playlist_ids(QStringList::default());
            }
            News::Playlists { names, ids } => {
                self.as_mut().set_playlist_names(string_list(&names));
                self.as_mut().set_playlist_ids(string_list(&ids));
            }
            News::Unread(retry) => self.as_mut().rust_mut().retry = Some(retry),
        }
    }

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
        let provider = self.target(context);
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
                        provider,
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
        let provider = self.target(context);
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            let browsers = context.app.sign_in_browsers(&provider).await;
            let (names, ids): (Vec<String>, Vec<String>) = browsers
                .into_iter()
                .map(|browser| (browser.name, browser.id))
                .unzip();
            let _ = qt_thread.queue(move |mut account| {
                // The window may be for another source by now.
                if account.target(context) != provider {
                    return;
                }
                account.as_mut().set_browser_names(string_list(&names));
                account.as_mut().set_browser_ids(string_list(&ids));
                // Last: whoever hears of it reads the two as they now are.
                account.as_mut().set_browsers_looked(true);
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
        let provider = self.target(context);
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            // Which browsers there are, and what is taken from one, is
            // the provider's to know: it is only told which was picked.
            let outcome = context
                .app
                .dispatch(Command::SignIn {
                    provider,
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

    /// The source whose account the window shows.
    fn shown_source(&self, context: &Context) -> ProviderId {
        self.showing.clone().unwrap_or_else(|| context.source())
    }

    /// The source a sign-in is to: the one aimed at, or the one shown.
    fn target(&self, context: &Context) -> ProviderId {
        self.aimed
            .clone()
            .unwrap_or_else(|| self.shown_source(context))
    }

    /// Says which source to sign in to. See the bridge declaration.
    pub fn aim(mut self: Pin<&mut Self>, source_id: &QString) {
        let Some(context) = context::get() else {
            return;
        };
        // Settled now also for the source shown: the window that opens
        // names it, and what is typed there is for no other.
        let target =
            ProviderId::new(source_id.to_string()).unwrap_or_else(|_| self.shown_source(context));
        // The browsers found for one source are none of another's.
        if self.aimed.as_ref() != Some(&target) {
            self.as_mut().set_browsers_looked(false);
            self.as_mut().set_browser_names(QStringList::default());
            self.as_mut().set_browser_ids(QStringList::default());
        }
        self.as_mut().rust_mut().aimed = Some(target.clone());
        let source = context
            .app
            .sources()
            .into_iter()
            .find(|source| source.id == target);
        let server = source
            .as_ref()
            .map(|source| source.server)
            .unwrap_or_default();
        let methods: Vec<String> = source
            .map(|source| source.sign_in)
            .unwrap_or_default()
            .into_iter()
            .map(|method| method_name(method).to_owned())
            .collect();
        // What a look found is another source's now, or old.
        self.as_mut().forget_choices();
        self.as_mut().rust_mut().server = server;
        self.as_mut()
            .set_server_user(QString::from(needed_name(server.user)));
        self.as_mut()
            .set_server_password(QString::from(needed_name(server.password)));
        self.as_mut().set_password_kept(server.password_kept);
        self.as_mut()
            .set_sign_in_service(QString::from(name_of(context, &target)));
        self.as_mut().set_sign_in_methods(string_list(&methods));
        // A page asked for earlier may be another source's, or old.
        self.as_mut().set_sign_in_page(QString::default());
    }

    /// Looks for what to sign in to. See the bridge declaration.
    pub fn look_for_choices(mut self: Pin<&mut Self>) {
        let Some(context) = context::get() else {
            return;
        };
        if self.looking {
            return;
        }
        let round = self.look_round + 1;
        self.as_mut().rust_mut().look_round = round;
        self.as_mut().set_looking(true);
        self.as_mut().set_look_error(QString::default());
        let provider = self.target(context);
        let qt_thread = self.qt_thread();
        let task = context.runtime.spawn(async move {
            let found = context
                .app
                .sign_in_choices(&provider)
                .await
                .map(choices_shown)
                .map_err(|error| error.to_string());
            let _ = qt_thread.queue(move |mut account| {
                // Given up meanwhile, or for another source.
                if account.look_round != round {
                    return;
                }
                account.as_mut().rust_mut().look_task = None;
                account.as_mut().set_looking(false);
                account.as_mut().set_looked(true);
                let (ids, names, details) = match found {
                    Ok(lists) => lists,
                    Err(error) => {
                        account.as_mut().set_look_error(QString::from(error));
                        Default::default()
                    }
                };
                account.as_mut().set_choice_names(string_list(&names));
                account.as_mut().set_choice_details(string_list(&details));
                // Last: whoever draws from the ids finds the rest there.
                account.as_mut().set_choice_ids(string_list(&ids));
            });
        });
        self.as_mut().rust_mut().look_task = Some(task.abort_handle());
    }

    /// Forgets what a look found. See the bridge declaration.
    pub fn forget_choices(mut self: Pin<&mut Self>) {
        if let Some(task) = self.as_mut().rust_mut().look_task.take() {
            // Ending the task drops the source's look with it.
            task.abort();
        }
        let round = self.look_round + 1;
        self.as_mut().rust_mut().look_round = round;
        self.as_mut().set_looking(false);
        self.as_mut().set_looked(false);
        self.as_mut().set_look_error(QString::default());
        self.as_mut().set_choice_ids(QStringList::default());
        self.as_mut().set_choice_names(QStringList::default());
        self.as_mut().set_choice_details(QStringList::default());
    }

    /// Signs in to what was picked. See the bridge declaration.
    pub fn sign_in_with_choice(mut self: Pin<&mut Self>, choice_id: &QString) {
        let Some(context) = context::get() else {
            return;
        };
        let choice = choice_id.to_string();
        if self.busy || choice.is_empty() {
            return;
        }
        self.as_mut().set_busy(true);
        self.as_mut().set_error(QString::default());
        let provider = self.target(context);
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            // What was found, and what one of it is, is the source's to
            // know: it is only told which was picked.
            let outcome = context
                .app
                .dispatch(Command::SignIn {
                    provider,
                    credentials: Credentials::Choice(choice),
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

    /// Signs in to a server. See the bridge declaration.
    pub fn sign_in_to_server(
        mut self: Pin<&mut Self>,
        address: &QString,
        username: &QString,
        password: &QString,
    ) {
        let Some(context) = context::get() else {
            return;
        };
        if self.busy {
            return;
        }
        let credentials = match server_credentials(
            self.server,
            &address.to_string(),
            &username.to_string(),
            &password.to_string(),
        ) {
            Ok(credentials) => credentials,
            Err(missing) => {
                self.as_mut().set_error(QString::from(missing));
                return;
            }
        };
        self.as_mut().set_busy(true);
        self.as_mut().set_error(QString::default());
        let provider = self.target(context);
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            let outcome = context
                .app
                .dispatch(Command::SignIn {
                    provider,
                    credentials,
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

    /// Begins a sign-in by link. See the bridge declaration.
    pub fn sign_in_with_link(mut self: Pin<&mut Self>) {
        let Some(context) = context::get() else {
            return;
        };
        if self.busy {
            return;
        }
        let round = self.link_round + 1;
        self.as_mut().rust_mut().link_round = round;
        self.as_mut().set_busy(true);
        self.as_mut().set_error(QString::default());
        self.as_mut().set_sign_in_page(QString::default());
        let provider = self.target(context);
        let qt_thread = self.qt_thread();
        let task = context.runtime.spawn(async move {
            let outcome = async {
                let link = page_to_open(context.app.sign_in_link(&provider).await)?;
                let (url, code) = (link.url, link.code.unwrap_or_default());
                let _ = qt_thread.queue(move |mut account| {
                    if account.link_round != round {
                        return;
                    }
                    account.as_mut().set_link_code(QString::from(code));
                    account.as_mut().set_link_url(QString::from(url.as_str()));
                    account.as_mut().link_ready(QString::from(url));
                });
                context
                    .app
                    .dispatch(Command::SignIn {
                        provider,
                        credentials: Credentials::Link,
                    })
                    .await
                    .map_err(|error| error.to_string())
            }
            .await;
            let _ = qt_thread.queue(move |mut account| {
                if account.link_round != round {
                    return;
                }
                account.as_mut().rust_mut().link_task = None;
                account.as_mut().set_busy(false);
                account.as_mut().set_link_url(QString::default());
                account.as_mut().set_link_code(QString::default());
                match outcome {
                    Ok(()) => account.as_mut().signed_in(),
                    Err(error) => account.as_mut().set_error(QString::from(error)),
                }
            });
        });
        self.as_mut().rust_mut().link_task = Some(task.abort_handle());
    }

    /// Asks for a page to sign in on. See the bridge declaration.
    pub fn ask_for_sign_in_page(mut self: Pin<&mut Self>) {
        let Some(context) = context::get() else {
            return;
        };
        if self.busy {
            return;
        }
        let round = self.link_round + 1;
        self.as_mut().rust_mut().link_round = round;
        self.as_mut().set_busy(true);
        self.as_mut().set_error(QString::default());
        self.as_mut().set_sign_in_page(QString::default());
        let provider = self.target(context);
        let qt_thread = self.qt_thread();
        let task = context.runtime.spawn(async move {
            let page = context
                .app
                .sign_in_page(&provider)
                .await
                .map_err(|error| error.to_string())
                .and_then(address_to_open);
            let _ = qt_thread.queue(move |mut account| {
                if account.link_round != round {
                    return;
                }
                account.as_mut().rust_mut().link_task = None;
                account.as_mut().set_busy(false);
                match page {
                    Ok(page) => {
                        let url = QString::from(page);
                        account.as_mut().set_sign_in_page(url.clone());
                        account.as_mut().link_ready(url);
                    }
                    Err(error) => account.as_mut().set_error(QString::from(error)),
                }
            });
        });
        self.as_mut().rust_mut().link_task = Some(task.abort_handle());
    }

    /// Signs in with an address copied back. See the bridge declaration.
    pub fn sign_in_with_address(mut self: Pin<&mut Self>, address: &QString) {
        let Some(context) = context::get() else {
            return;
        };
        if self.busy {
            return;
        }
        let address = address.to_string().trim().to_owned();
        if address.is_empty() {
            self.as_mut().set_error(QString::from(
                "Paste the address your browser ended at after signing in.",
            ));
            return;
        }
        self.as_mut().set_busy(true);
        self.as_mut().set_error(QString::default());
        let provider = self.target(context);
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            let outcome = context
                .app
                .dispatch(Command::SignIn {
                    provider,
                    credentials: Credentials::Address(address),
                })
                .await
                .map_err(|error| error.to_string());
            let _ = qt_thread.queue(move |mut account| {
                account.as_mut().set_busy(false);
                // Good or not, what the page led to has been used.
                account.as_mut().set_sign_in_page(QString::default());
                match outcome {
                    Ok(()) => account.as_mut().signed_in(),
                    Err(error) => account.as_mut().set_error(QString::from(error)),
                }
            });
        });
    }

    /// Gives up a sign-in by link. See the bridge declaration.
    pub fn cancel_link(mut self: Pin<&mut Self>) {
        let Some(task) = self.as_mut().rust_mut().link_task.take() else {
            return;
        };
        // Ending the task drops the provider's wait with it.
        task.abort();
        let round = self.link_round + 1;
        self.as_mut().rust_mut().link_round = round;
        self.as_mut().set_busy(false);
        self.as_mut().set_link_url(QString::default());
        self.as_mut().set_link_code(QString::default());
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
            crate::items::send(vec![Command::SignOut(self.shown_source(context))]);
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

    /// Dislikes a track. See the bridge declaration.
    pub fn dislike(self: Pin<&mut Self>, track_id: &QString, disliked: bool) {
        let Ok(track) = track_id.to_string().parse::<TrackId>() else {
            return;
        };
        let status = if disliked {
            LikeStatus::Disliked
        } else {
            LikeStatus::Indifferent
        };
        crate::items::send(vec![Command::Rate { track, status }]);
    }

    /// Sends the core a change to the user's playlists, and tells QML how
    /// it went. One at a time: the windows that ask are closed by the
    /// answer.
    fn change_playlists(mut self: Pin<&mut Self>, command: Command) {
        let Some(context) = context::get() else {
            return;
        };
        if self.playlist_busy {
            return;
        }
        self.as_mut().set_playlist_busy(true);
        self.as_mut().set_playlist_error(QString::default());
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            let outcome = context.app.dispatch(command).await;
            let _ = qt_thread.queue(move |mut account| {
                account.as_mut().set_playlist_busy(false);
                match outcome {
                    Ok(()) => account.as_mut().playlist_done(),
                    Err(error) => {
                        tracing::warn!(%error, "the playlist could not be changed");
                        account
                            .as_mut()
                            .set_playlist_error(QString::from(error.to_string()));
                    }
                }
            });
        });
    }

    /// Makes a playlist. See the bridge declaration.
    pub fn create_playlist(
        self: Pin<&mut Self>,
        title: &QString,
        description: &QString,
        privacy: &QString,
        track_id: &QString,
    ) {
        let Some(context) = context::get() else {
            return;
        };
        // Not a track's id: the playlist starts empty.
        let track = track_id.to_string().parse::<TrackId>().ok();
        // A track goes into a playlist of its own source.
        let provider = match &track {
            Some(track) => track.provider().clone(),
            None => self.shown_source(context),
        };
        self.change_playlists(Command::CreatePlaylist {
            provider,
            title: title.to_string(),
            description: description.to_string(),
            privacy: privacy_named(&privacy.to_string()),
            tracks: track.into_iter().collect(),
        });
    }

    /// Renames a playlist. See the bridge declaration.
    pub fn rename_playlist(self: Pin<&mut Self>, playlist_id: &QString, title: &QString) {
        let Ok(playlist) = playlist_id.to_string().parse::<PlaylistId>() else {
            return;
        };
        self.change_playlists(Command::EditPlaylist {
            playlist,
            title: Some(title.to_string()),
            description: None,
        });
    }

    /// Deletes a playlist. See the bridge declaration.
    pub fn delete_playlist(self: Pin<&mut Self>, playlist_id: &QString) {
        let Ok(playlist) = playlist_id.to_string().parse::<PlaylistId>() else {
            return;
        };
        self.change_playlists(Command::DeletePlaylist(playlist));
    }

    /// Reads the playlists again. See the bridge declaration.
    pub fn retry_playlists(mut self: Pin<&mut Self>) {
        if let Some(retry) = self.as_mut().rust_mut().retry.take() {
            // Nobody listens where another source came on show meanwhile.
            let _ = retry.send(());
        }
    }

    /// Clears the playlist error. See the bridge declaration.
    pub fn dismiss_playlist_error(self: Pin<&mut Self>) {
        self.set_playlist_error(QString::default());
    }

    /// Adds to a playlist. See the bridge declaration.
    pub fn add_to_playlist(
        self: Pin<&mut Self>,
        playlist_id: &QString,
        track_id: &QString,
        title: &QString,
    ) {
        let Some(context) = context::get() else {
            return;
        };
        let Some((playlist, track)) = ids(playlist_id, track_id) else {
            return;
        };
        // What the playlist is called as it is picked: by the time the
        // service has answered, another source's may be listed here.
        let words = crate::offline::added_words(
            &title.to_string(),
            &named(&self.playlist_ids, &self.playlist_names, playlist_id),
        );
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            let command = Command::AddToPlaylist {
                playlist,
                tracks: vec![track],
            };
            // The core has told the user of a failure.
            match context.app.dispatch(command).await {
                Ok(()) => {
                    let _ = qt_thread.queue(move |account| account.added(QString::from(words)));
                }
                Err(error) => tracing::warn!(%error, "the song was not added to the playlist"),
            }
        });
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

/// What the playlist with this id is called, of two lists in the same
/// order; nothing for one that is not among them.
pub(crate) fn named(ids: &QStringList, names: &QStringList, id: &QString) -> String {
    let (ids, names) = (QList::<QString>::from(ids), QList::<QString>::from(names));
    ids.iter()
        .zip(names.iter())
        .find(|(known, _)| *known == id)
        .map(|(_, name)| name.to_string())
        .unwrap_or_default()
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
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use azmusic_core::{Account, App};
    use azmusic_model::{Artwork, Playlist, ProviderId};
    use azmusic_provider::{Capabilities, NewPlaylist, Playback, Provider, ResolveOptions};
    use tokio::sync::{Semaphore, mpsc};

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
    fn a_server_is_signed_in_to_with_what_its_source_takes_and_no_more() {
        let server = |address: &str, username: &str, password: &str| Credentials::Server {
            address: address.into(),
            username: username.into(),
            password: password.into(),
        };
        // A source that says nothing: a user name, and a password that
        // may be empty and is taken as typed.
        let accounts = ServerSignIn::default();
        assert_eq!(
            server_credentials(accounts, " https://music.example ", " nadia ", " pass "),
            Ok(server("https://music.example", "nadia", " pass "))
        );
        assert_eq!(
            server_credentials(accounts, "music.example", "nadia", ""),
            Ok(server("music.example", "nadia", ""))
        );
        for (address, username) in [("", "nadia"), ("music.example", "  "), ("  ", "")] {
            assert_eq!(
                server_credentials(accounts, address, username, "pass"),
                Err("Give the server's address and your user name there.")
            );
        }

        // One whose servers mostly ask nobody who they are: the address
        // alone will do, and what is typed beside it goes along.
        let open = ServerSignIn {
            user: Needed::Optional,
            password: Needed::Optional,
            password_kept: true,
        };
        assert_eq!(
            server_credentials(open, "192.168.1.5:9000", "", ""),
            Ok(server("192.168.1.5:9000", "", ""))
        );
        assert_eq!(
            server_credentials(open, "192.168.1.5:9000", "robin ", "wren"),
            Ok(server("192.168.1.5:9000", "robin", "wren"))
        );
        assert_eq!(
            server_credentials(open, " ", "robin", "wren"),
            Err("Give the server's address.")
        );

        // One with no accounts: whatever a field still held is dropped.
        let none = ServerSignIn {
            user: Needed::Unused,
            password: Needed::Unused,
            password_kept: false,
        };
        assert_eq!(
            server_credentials(none, "192.168.1.20", "left over", "hunter2"),
            Ok(server("192.168.1.20", "", ""))
        );
        assert_eq!(
            server_credentials(none, "", "left over", "hunter2"),
            Err("Give the server's address.")
        );

        // And one that wants all three.
        let strict = ServerSignIn {
            password: Needed::Required,
            ..accounts
        };
        assert_eq!(
            server_credentials(strict, "music.example", "nadia", ""),
            Err("Give your password on that server.")
        );
        assert!(server_credentials(strict, "music.example", "nadia", " ").is_ok());
    }

    #[test]
    fn what_a_look_found_is_listed_plain_short_and_with_an_id() {
        let choice = |id: &str, name: &str, detail: &str| SignInChoice {
            id: id.into(),
            name: name.into(),
            detail: detail.into(),
        };
        let long = "n".repeat(SignInChoice::LONGEST + 50);
        let (ids, names, details) = choices_shown(vec![
            choice("uuid:1", "Attic", "http://192.168.1.20:8200/rootDesc.xml"),
            choice("", "Nameless", "nowhere"),
            choice("uuid:2", "Cel\nlar\u{1b}[2J", &long),
        ]);
        assert_eq!(ids, ["uuid:1", "uuid:2"]);
        assert_eq!(names, ["Attic", "Cel lar [2J"]);
        assert_eq!(details[0], "http://192.168.1.20:8200/rootDesc.xml");
        assert_eq!(details[1].chars().count(), SignInChoice::LONGEST);
        // No more rows than a look may answer with.
        let many = (0..500)
            .map(|n| choice(&format!("uuid:{n}"), "A server", ""))
            .collect();
        assert_eq!(choices_shown(many).0.len(), SignInChoice::MOST);
        assert_eq!(choices_shown(Vec::new()), Default::default());
    }

    #[test]
    fn every_way_to_sign_in_and_every_need_has_the_name_qml_uses() {
        let methods = [
            (SignInMethod::Browser, "browser"),
            (SignInMethod::Cookies, "cookies"),
            (SignInMethod::Server, "server"),
            (SignInMethod::Link, "link"),
            (SignInMethod::PastedLink, "pasted-link"),
            (SignInMethod::Pick, "pick"),
        ];
        for (method, name) in methods {
            assert_eq!(method_name(method), name);
        }
        assert_eq!(needed_name(Needed::Required), "required");
        assert_eq!(needed_name(Needed::Optional), "optional");
        assert_eq!(needed_name(Needed::Unused), "unused");
    }

    #[test]
    fn only_a_web_page_is_opened_to_sign_in_on() {
        let page = |url: &str| {
            page_to_open(Ok(LinkSignIn {
                url: url.into(),
                code: None,
                expires_in: std::time::Duration::from_secs(60),
            }))
        };
        assert!(page("https://example.invalid/sign-in").is_ok());
        for other in [
            "http://example.invalid/",
            "file:///etc/passwd",
            "azmusic://open",
            "",
        ] {
            assert!(page(other).is_err(), "{other}");
        }
        let failed = page_to_open(Err(CoreError::NotAgreed("Fake Music".into())));
        assert!(failed.unwrap_err().starts_with("Fake Music stays off"));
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
    fn the_playlists_to_add_to_follow_what_is_made_renamed_and_deleted() {
        let provider = ProviderId::new("ytmusic").expect("valid");
        let id = |raw: &str| PlaylistId::new(provider.clone(), raw).expect("valid");
        let made = |raw: &str, title: &str| {
            Event::PlaylistCreated(Playlist {
                id: id(raw),
                title: title.into(),
                owner: None,
                track_count: Some(0),
                artwork: Artwork::default(),
                editable: true,
            })
        };
        let renamed = |raw: &str, title: Option<&str>| Event::PlaylistEdited {
            playlist: id(raw),
            title: title.map(str::to_owned),
            description: None,
        };
        let mut names = vec!["Evening".to_owned()];
        let mut ids = vec!["ytmusic:PLa".to_owned()];

        let heard = |names: &mut Vec<String>, ids: &mut Vec<String>, event: &Event| {
            follow(names, ids, event, &provider)
        };

        // The newest leads, and one already listed is not listed twice.
        assert!(heard(&mut names, &mut ids, &made("PLb", "Morning")));
        assert!(!heard(&mut names, &mut ids, &made("PLb", "Morning")));
        assert_eq!(names, ["Morning", "Evening"]);
        assert_eq!(ids, ["ytmusic:PLb", "ytmusic:PLa"]);

        assert!(heard(&mut names, &mut ids, &renamed("PLa", Some("Late"))));
        assert_eq!(names, ["Morning", "Late"]);
        // The same title again, a change of description only, and a
        // playlist that is not listed change nothing.
        assert!(!heard(&mut names, &mut ids, &renamed("PLa", Some("Late"))));
        assert!(!heard(&mut names, &mut ids, &renamed("PLa", None)));
        assert!(!heard(&mut names, &mut ids, &renamed("PLz", Some("x"))));

        // A playlist of another source, as an offline one made while
        // this source is on show, is none of this account's.
        let offline = ProviderId::new("offline").expect("valid");
        let elsewhere = Event::PlaylistCreated(Playlist {
            id: PlaylistId::new(offline, "0a1b").expect("valid"),
            title: "On this computer".into(),
            owner: None,
            track_count: Some(1),
            artwork: Artwork::default(),
            editable: true,
        });
        assert!(!heard(&mut names, &mut ids, &elsewhere));
        assert_eq!(names, ["Morning", "Late"]);

        assert!(heard(
            &mut names,
            &mut ids,
            &Event::PlaylistDeleted(id("PLb"))
        ));
        assert!(!heard(
            &mut names,
            &mut ids,
            &Event::PlaylistDeleted(id("PLb"))
        ));
        assert_eq!(names, ["Late"]);
        assert_eq!(ids, ["ytmusic:PLa"]);
        assert!(!heard(&mut names, &mut ids, &Event::QueueChanged));
    }

    #[test]
    fn a_playlist_is_named_by_its_id() {
        let list = |strings: &[&str]| {
            string_list(&strings.iter().map(|&s| s.to_owned()).collect::<Vec<_>>())
        };
        let ids = list(&["fake:1", "fake:2"]);
        let names = list(&["Road trip", "Rain"]);
        assert_eq!(named(&ids, &names, &QString::from("fake:2")), "Rain");
        assert_eq!(named(&ids, &names, &QString::from("fake:3")), "");
    }

    #[test]
    fn a_playlist_is_private_unless_something_else_is_named() {
        assert_eq!(privacy_named("private"), PlaylistPrivacy::Private);
        assert_eq!(privacy_named("unlisted"), PlaylistPrivacy::Unlisted);
        assert_eq!(privacy_named("public"), PlaylistPrivacy::Public);
        assert_eq!(privacy_named(""), PlaylistPrivacy::Private);
        assert_eq!(privacy_named("Public"), PlaylistPrivacy::Private);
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

    /// A source with somebody signed in to it. It gives its playlists
    /// once it is let, and `two` takes no changes to them.
    struct Slow {
        id: ProviderId,
        server: Arc<Server>,
    }

    /// The server of a [`Slow`] source.
    struct Server {
        gate: Semaphore,
        /// Whether it cannot be reached.
        away: AtomicBool,
        /// Whether nobody is signed in to it.
        nobody: AtomicBool,
        /// Whether it has no playlists to give.
        without: AtomicBool,
        /// How often it was asked for its playlists.
        asked: AtomicUsize,
    }

    impl Slow {
        fn playlist(&self) -> Playlist {
            Playlist {
                id: PlaylistId::new(self.id.clone(), "1").expect("valid"),
                title: format!("Of {}", self.id),
                owner: None,
                track_count: None,
                artwork: Artwork::default(),
                editable: true,
            }
        }
    }

    #[async_trait::async_trait]
    impl Provider for Slow {
        fn id(&self) -> &ProviderId {
            &self.id
        }

        fn display_name(&self) -> &str {
            self.id.as_str()
        }

        fn capabilities(&self) -> Capabilities {
            let reading = Capabilities::none()
                .with(Capability::Auth)
                .with(Capability::Library);
            if self.id.as_str() == "two" {
                reading
            } else {
                reading.with(Capability::PlaylistEditing)
            }
        }

        async fn auth_state(&self) -> AuthState {
            if self.server.nobody.load(Ordering::Relaxed) {
                return AuthState::SignedOut;
            }
            AuthState::SignedIn(Account {
                name: format!("listener at {}", self.id),
                avatar_url: None,
                premium: None,
            })
        }

        async fn sign_out(&self) -> azmusic_provider::Result<()> {
            self.server.nobody.store(true, Ordering::Relaxed);
            Ok(())
        }

        async fn library(&self, _: LibrarySection) -> azmusic_provider::Result<Vec<Item>> {
            self.server.asked.fetch_add(1, Ordering::Relaxed);
            let turn = self.server.gate.acquire().await;
            turn.expect("never closed").forget();
            if self.server.without.load(Ordering::Relaxed) {
                return Err(ProviderError::Unsupported(Capability::Library));
            }
            if self.server.away.load(Ordering::Relaxed) {
                return Err(ProviderError::Network("no route".into()));
            }
            Ok(vec![Item::Playlist(self.playlist())])
        }

        async fn playlist_create(&self, new: &NewPlaylist) -> azmusic_provider::Result<Playlist> {
            Ok(Playlist {
                id: PlaylistId::new(self.id.clone(), "2").expect("valid"),
                title: new.title.clone(),
                ..self.playlist()
            })
        }

        async fn playlist_delete(&self, _: &PlaylistId) -> azmusic_provider::Result<()> {
            Ok(())
        }

        async fn playback(
            &self,
            track: &TrackId,
            _: &ResolveOptions,
        ) -> azmusic_provider::Result<Playback> {
            Err(ProviderError::NotFound(track.to_string()))
        }
    }

    /// Two such sources, `one` on show, and what the window is told.
    struct Window {
        app: App,
        servers: [Arc<Server>; 2],
        news: mpsc::UnboundedReceiver<News>,
        /// What a song's menu asks with, as `AccountRust::retry`.
        retry: Option<oneshot::Sender<()>>,
    }

    impl Window {
        async fn open() -> Self {
            let ids = ["one", "two"].map(|id| ProviderId::new(id).expect("valid"));
            let servers = [(); 2].map(|()| {
                Arc::new(Server {
                    gate: Semaphore::new(0),
                    away: AtomicBool::new(false),
                    nobody: AtomicBool::new(false),
                    without: AtomicBool::new(false),
                    asked: AtomicUsize::new(0),
                })
            });
            let sources = [0, 1].map(|at| {
                Arc::new(Slow {
                    id: ids[at].clone(),
                    server: servers[at].clone(),
                }) as Arc<dyn Provider>
            });
            let app = App::new(sources, Arc::new(azmusic_audio::NullEngine::new()));
            let mut settings = azmusic_core::Settings::default();
            settings.sources.enabled = vec!["one".into(), "two".into()];
            settings.sources.current = "one".into();
            app.restore(settings);
            app.refresh_accounts().await;
            let context = Context {
                app: app.clone(),
                runtime: tokio::runtime::Handle::current(),
                provider: ids[0].clone(),
                plugins_folder: None,
                log: azmusic_core::LogBuffer::default(),
                places: Vec::new(),
            };
            let (told, news) = mpsc::unbounded_channel();
            let events = app.listen();
            tokio::spawn(async move {
                follow_the_account(&context, events, move |news| told.send(news).is_ok()).await;
            });
            Self {
                app,
                servers,
                news,
                retry: None,
            }
        }

        async fn show(&self, source: &str) {
            let source = ProviderId::new(source).expect("valid");
            self.app
                .dispatch(Command::SetCurrentSource(source))
                .await
                .expect("it is on");
        }

        /// A song's menu opens.
        fn open_a_menu(&mut self) {
            if let Some(retry) = self.retry.take() {
                let _ = retry.send(());
            }
        }

        fn asked(&self) -> usize {
            self.servers[0].asked.load(Ordering::Relaxed)
        }

        /// What the window is told until nothing more comes, each in a
        /// few words.
        async fn told(&mut self) -> Vec<String> {
            for _ in 0..50 {
                tokio::task::yield_now().await;
            }
            let retry = &mut self.retry;
            std::iter::from_fn(|| self.news.try_recv().ok())
                .map(|news| match news {
                    News::Standing {
                        source,
                        state,
                        name,
                        ..
                    } => format!("{source}: {state}, {name}"),
                    News::Playlists { names, .. } => names.join(", "),
                    News::Unread(again) => {
                        *retry = Some(again);
                        "unread".into()
                    }
                })
                .collect()
        }
    }

    #[tokio::test]
    async fn another_source_is_shown_before_its_playlists_are_read() {
        let mut window = Window::open().await;
        assert_eq!(window.told().await, ["one: in, listener at one"]);
        window.servers[0].gate.add_permits(1);
        assert_eq!(window.told().await, ["Of one"]);

        // The other server is slow. The window says whose it is anyway,
        // so that signing out is signing out of what is shown.
        window.show("two").await;
        assert_eq!(window.told().await, ["two: in, listener at two"]);

        // And a further switch does not wait for it, nor do its
        // playlists turn up under the source they are not of.
        window.show("one").await;
        assert_eq!(window.told().await, ["one: in, listener at one"]);
        window.servers[1].gate.add_permits(1);
        assert!(window.told().await.is_empty());
        window.servers[0].gate.add_permits(1);
        assert_eq!(window.told().await, ["Of one"]);
    }

    #[tokio::test]
    async fn a_playlist_made_while_they_are_read_is_kept_up_with() {
        let mut window = Window::open().await;
        window.told().await;
        let made = Command::CreatePlaylist {
            provider: ProviderId::new("one").expect("valid"),
            title: "New".into(),
            description: String::new(),
            privacy: PlaylistPrivacy::Private,
            tracks: Vec::new(),
        };
        window.app.dispatch(made).await.expect("made");
        window.told().await;
        window.servers[0].gate.add_permits(1);
        assert_eq!(
            window.told().await.last().map(String::as_str),
            Some("New, Of one")
        );
    }

    #[tokio::test]
    async fn playlists_that_could_not_be_read_are_read_again_when_wanted() {
        let mut window = Window::open().await;
        window.servers[0].away.store(true, Ordering::Relaxed);
        window.servers[0].gate.add_permits(2);
        assert_eq!(window.told().await, ["one: in, listener at one", "unread"]);
        // Nothing asks the server again by itself.
        assert!(window.told().await.is_empty());
        assert_eq!(window.asked(), 1);

        // Still away.
        window.open_a_menu();
        assert_eq!(window.told().await, ["unread"]);
        assert_eq!(window.asked(), 2);

        // Back, and slow: menus opened meanwhile ask nothing more.
        window.servers[0].away.store(false, Ordering::Relaxed);
        for _ in 0..3 {
            window.open_a_menu();
            assert!(window.told().await.is_empty());
        }
        assert_eq!(window.asked(), 3);
        window.servers[0].gate.add_permits(1);
        assert_eq!(window.told().await, ["Of one"]);

        // Nor does a menu once they are there.
        window.open_a_menu();
        assert!(window.told().await.is_empty());
        assert_eq!(window.asked(), 3);
    }

    #[tokio::test]
    async fn a_source_that_takes_no_changes_to_its_playlists_says_so() {
        let mut window = Window::open().await;
        let mut said = Vec::new();
        for next in ["two", "one"] {
            for _ in 0..50 {
                tokio::task::yield_now().await;
            }
            window.show(next).await;
        }
        for _ in 0..50 {
            tokio::task::yield_now().await;
        }
        while let Ok(news) = window.news.try_recv() {
            if let News::Standing {
                source,
                edits_playlists,
                ..
            } = news
            {
                said.push((source.to_string(), edits_playlists));
            }
        }
        let says = |source: &str, edits: bool| (source.to_owned(), edits);
        assert_eq!(
            said,
            [says("one", true), says("two", false), says("one", true)]
        );
    }

    #[tokio::test]
    async fn a_playlist_deleted_while_they_are_read_does_not_come_back() {
        let mut window = Window::open().await;
        window.told().await;
        let playlist = "one:1".parse().expect("valid");
        let deleted = Command::DeletePlaylist(playlist);
        window.app.dispatch(deleted).await.expect("deleted");
        window.told().await;
        window.servers[0].gate.add_permits(1);
        assert_eq!(window.told().await, [""]);
    }

    #[tokio::test]
    async fn signing_out_and_in_is_shown_and_gives_a_reading_up() {
        let mut window = Window::open().await;
        window.told().await;
        window.servers[0].nobody.store(true, Ordering::Relaxed);
        window.app.refresh_accounts().await;
        assert_eq!(window.told().await, ["one: out, "]);
        window.servers[0].gate.add_permits(1);
        assert!(window.told().await.is_empty());

        window.servers[0].nobody.store(false, Ordering::Relaxed);
        window.app.refresh_accounts().await;
        assert_eq!(window.told().await, ["one: in, listener at one", "Of one"]);
    }

    #[tokio::test]
    async fn a_switch_of_source_that_went_unheard_is_made_up_for() {
        // What is said once is kept for who falls behind, but only the
        // last of it: a switch comes late here, and not at all there.
        let failure = Command::ReportError("one of many".into());
        for said_after in [Command::SetVolume(0.5), failure] {
            let mut window = Window::open().await;
            window.told().await;
            window.show("two").await;
            for _ in 0..300 {
                let command = said_after.clone();
                window.app.dispatch(command).await.expect("done");
            }
            assert_eq!(
                window.told().await,
                ["two: in, listener at two"],
                "after 300 times {said_after:?}"
            );
            assert_eq!(window.servers[1].asked.load(Ordering::Relaxed), 1);
        }
    }

    #[tokio::test]
    async fn a_sign_out_that_went_unheard_is_made_up_for() {
        let mut window = Window::open().await;
        window.told().await;
        let one = ProviderId::new("one").expect("valid");
        window
            .app
            .dispatch(Command::SignOut(one))
            .await
            .expect("signed out");
        for _ in 0..300 {
            let failure = Command::ReportError("one of many".into());
            window.app.dispatch(failure).await.expect("done");
        }
        assert_eq!(window.told().await, ["one: out, "]);
    }

    #[tokio::test]
    async fn a_lapse_in_which_nothing_changed_asks_for_nothing() {
        let mut window = Window::open().await;
        window.servers[0].gate.add_permits(1);
        window.told().await;
        for _ in 0..300 {
            let volume = Command::SetVolume(0.5);
            window.app.dispatch(volume).await.expect("done");
        }
        assert!(window.told().await.is_empty());
        assert_eq!(window.asked(), 1);
    }

    #[tokio::test]
    async fn a_source_with_no_playlists_to_give_is_not_asked_again() {
        let mut window = Window::open().await;
        window.servers[0].without.store(true, Ordering::Relaxed);
        window.servers[0].gate.add_permits(1);
        assert_eq!(window.told().await, ["one: in, listener at one"]);
        assert!(window.retry.is_none());
    }
}
