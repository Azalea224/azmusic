// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The music sources: which there are, which are switched on, and which
//! one the window is showing.
//!
//! [`qobject::Sources`] keeps nothing of its own. It reads the core
//! ([`azmusic_core::App::sources`]) and sends what the user changes as
//! commands; what it shows follows the core's events.

// The CXX bridge declares foreign C++ types, which needs `unsafe` blocks.
#![allow(unsafe_code)]
// The signal types the bridge generates have no `Debug`.
#![allow(missing_debug_implementations)]

use std::pin::Pin;

use azmusic_core::{AddOn, App, AuthState, Capability, Command, Event, Source, SourceKind};
use azmusic_integrations::file_chooser;
use azmusic_model::ProviderId;
use cxx_qt::Threading;
use cxx_qt_lib::{QList, QString, QStringList};
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;

use crate::account::method_name;
use crate::context;
use crate::pages::{section_name, shown_sections};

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
        /// The music sources. QML reaches it as the singleton `Sources`.
        ///
        /// `rows` is JSON text: an array with, for each source there is,
        /// its `id`, its `name`, what sort of source it is (`kind`, a
        /// name `Icons.ofSource` has a picture for), whether it is
        /// switched `on`, whether it
        /// is the one on show (`current`), the ways it is signed in to
        /// (`signIn`: `browser`, `cookies`, `server`, `link`,
        /// `pasted-link`; none for a source without accounts), how its account stands (`state`:
        /// `out`, `in` or `expired`), the `account`'s name when `in`, a
        /// `note` about it, which is empty as a rule, and the `folders`
        /// it plays from, which is `null` for a source that does not
        /// play from folders. `application` is `null` for a source that
        /// answers any program, and otherwise says which application it
        /// is asked in the name of: the `id` the user named, whether one
        /// came with azmusic (`builtIn`), and the `page` to register one
        /// on with `advice` on how. `notice` is `null` for a source with
        /// nothing to agree to, and otherwise the `words` the user is to
        /// agree to before it is switched on and whether they have
        /// (`agreed`). `accountStreams` is what it means to have audio
        /// asked for as the user's account, in the source's own words,
        /// or `null` for a source that has no such switch.
        ///
        /// `addOns` is JSON text too: an array with, for each music
        /// source that can be installed beside azmusic and is not, its
        /// `id`, its `name`, what it is (`about`), what the user risks
        /// with it (`risk`) and the `page` to get it from.
        ///
        /// `current` and `currentName` are the id and the name of the
        /// source on show, and `count` is how many are switched on.
        /// `hasHome`, `hasExplore`, `hasSearch` and `hasLibrary` say
        /// which pages the source on show has, `hasPodcasts` whether it
        /// has podcasts to search for, and `landing` is the page to
        /// open when it comes on show (`home`, `library` or `search`).
        /// `librarySections` are the parts its library has, by the
        /// names `PageModel.open` takes and in the order to show them
        /// in; with none there is no library to show. `categoriesName`
        /// is what its categories are where they are not moods and
        /// genres (a server's folders, say), and empty otherwise.
        ///
        /// `ratable` holds the ids of the sources whose songs can be
        /// liked and disliked right now: switched on, able to, and
        /// signed in to if it has accounts.
        ///
        /// `savable` holds the ids of the sources whose songs can be
        /// saved to play offline right now: this azmusic can save at
        /// all, the source is switched on and able to, and it is signed
        /// in to if it has accounts. It is worked out again whenever a
        /// source is switched, signed in to or out of, or what the
        /// sources need from the computer was looked at again; a menu
        /// asks `canSave` as it opens, which is the answer of that
        /// moment.
        ///
        /// `choosing` is set while the desktop's folder chooser is open.
        ///
        /// `searchHint` is what the source on show has the search field
        /// say while it is empty, where it takes something other than
        /// words to look for; empty for most. They are the source's own
        /// words: draw them as plain text.
        ///
        /// `importers` holds the ids of the sources that are switched on
        /// and follow the podcasts in a list another program wrote:
        /// `chooseList` asks for the file and `importList` hands it
        /// over.
        #[qobject]
        #[qml_element = "Sources"]
        #[qml_singleton]
        #[qproperty(QString, rows)]
        #[qproperty(QString, add_ons, cxx_name = "addOns")]
        #[qproperty(QString, current)]
        #[qproperty(QString, current_name, cxx_name = "currentName")]
        #[qproperty(f64, count)]
        #[qproperty(bool, has_home, cxx_name = "hasHome")]
        #[qproperty(bool, has_explore, cxx_name = "hasExplore")]
        #[qproperty(bool, has_search, cxx_name = "hasSearch")]
        #[qproperty(bool, has_library, cxx_name = "hasLibrary")]
        #[qproperty(bool, has_podcasts, cxx_name = "hasPodcasts")]
        #[qproperty(QString, landing)]
        #[qproperty(QStringList, library_sections, cxx_name = "librarySections")]
        #[qproperty(QString, categories_name, cxx_name = "categoriesName")]
        #[qproperty(QStringList, ratable)]
        #[qproperty(QStringList, savable)]
        #[qproperty(bool, choosing)]
        #[qproperty(QString, search_hint, cxx_name = "searchHint")]
        #[qproperty(QStringList, importers)]
        type Sources = super::SourcesRust;

        /// Switches the source with this id on or off.
        #[qinvokable]
        #[cxx_name = "setEnabled"]
        fn set_enabled(self: Pin<&mut Sources>, id: &QString, enabled: bool);

        /// The user has read what the source with this id is to be agreed
        /// to for, and agrees: switches it on. `notice` is what they were
        /// shown, unchanged from `rows`.
        #[qinvokable]
        fn agree(self: Pin<&mut Sources>, id: &QString, notice: &QString);

        /// Puts the source with this id on show. It has to be on.
        #[qinvokable]
        fn show(self: Pin<&mut Sources>, id: &QString);

        /// Signs out of the source with this id and forgets its sign-in.
        #[qinvokable]
        #[cxx_name = "signOut"]
        fn sign_out(self: Pin<&mut Sources>, id: &QString);

        /// Adds a folder for the source with this id to play from. A
        /// path that is already there, or blank, changes nothing.
        #[qinvokable]
        #[cxx_name = "addFolder"]
        fn add_folder(self: Pin<&mut Sources>, id: &QString, path: &QString);

        /// Takes a folder off a source's list. Nothing on disk is
        /// touched.
        #[qinvokable]
        #[cxx_name = "removeFolder"]
        fn remove_folder(self: Pin<&mut Sources>, id: &QString, path: &QString);

        /// Names the application the source with this id asks its
        /// service in the name of. Blank goes back to the one that came
        /// with azmusic, or to none.
        #[qinvokable]
        #[cxx_name = "setApplication"]
        fn set_application(self: Pin<&mut Sources>, id: &QString, application: &QString);

        /// Asks the desktop for a folder, with its own chooser, and adds
        /// the one picked to the source with this id.
        /// `chooserUnavailable` follows with the id if this desktop has
        /// no chooser to ask, in which case QML shows Qt's.
        #[qinvokable]
        #[cxx_name = "chooseFolder"]
        fn choose_folder(self: Pin<&mut Sources>, id: &QString, title: &QString);

        /// The address of a song's own page at its service, for handing
        /// to somebody else: made from the song's id alone, so it says
        /// nothing about who shared it. Empty for a song with no such
        /// page, as one from a folder or from a server of the user's own.
        #[qinvokable]
        #[cxx_name = "trackLink"]
        fn track_link(self: &Sources, track_id: &QString) -> QString;

        /// Whether the song with this id can be saved to play offline
        /// right now: `savable`, asked of the core afresh. A source may
        /// become able to save while azmusic runs, as when the program
        /// it saves with is installed, and nothing says so when it does.
        #[qinvokable]
        #[cxx_name = "canSave"]
        fn can_save(self: &Sources, track_id: &QString) -> bool;

        /// The desktop has no folder chooser to ask, for this source.
        #[qsignal]
        #[cxx_name = "chooserUnavailable"]
        fn chooser_unavailable(self: Pin<&mut Sources>, id: QString);

        /// Asks the desktop for a list of podcasts (an OPML file), with
        /// its own chooser, and has the source with this id follow the
        /// shows in the one picked. The arguments after the id are what
        /// the chooser shows: its title, and what it calls such lists
        /// and all files. `listChooserUnavailable` follows with the id
        /// if this desktop has no chooser to ask, in which case QML
        /// shows Qt's.
        #[qinvokable]
        #[cxx_name = "chooseList"]
        fn choose_list(
            self: Pin<&mut Sources>,
            id: &QString,
            title: &QString,
            lists: &QString,
            all_files: &QString,
        );

        /// Has the source with this id follow the shows in the list of
        /// podcasts at `path`. How it went is told by `App.listImported`,
        /// and a file that is no such list as any other failure is.
        #[qinvokable]
        #[cxx_name = "importList"]
        fn import_list(self: Pin<&mut Sources>, id: &QString, path: &QString);

        /// The desktop has no file chooser to ask for a list of
        /// podcasts, for this source.
        #[qsignal]
        #[cxx_name = "listChooserUnavailable"]
        fn list_chooser_unavailable(self: Pin<&mut Sources>, id: QString);
    }

    impl cxx_qt::Initialize for Sources {}
    impl cxx_qt::Threading for Sources {}
}

/// Backing data for [`qobject::Sources`].
#[derive(Debug)]
pub struct SourcesRust {
    rows: QString,
    add_ons: QString,
    current: QString,
    current_name: QString,
    count: f64,
    has_home: bool,
    has_explore: bool,
    has_search: bool,
    has_library: bool,
    has_podcasts: bool,
    landing: QString,
    library_sections: QStringList,
    categories_name: QString,
    ratable: QStringList,
    savable: QStringList,
    choosing: bool,
    search_hint: QString,
    importers: QStringList,
}

impl Default for SourcesRust {
    fn default() -> Self {
        Self {
            rows: QString::from("[]"),
            add_ons: QString::from("[]"),
            current: QString::default(),
            current_name: QString::default(),
            count: 0.0,
            has_home: true,
            has_explore: true,
            has_search: true,
            has_library: true,
            has_podcasts: true,
            landing: QString::from("home"),
            library_sections: QStringList::default(),
            categories_name: QString::default(),
            ratable: QStringList::default(),
            savable: QStringList::default(),
            choosing: false,
            search_hint: QString::default(),
            importers: QStringList::default(),
        }
    }
}

/// What QML is shown, read from the core in one go.
#[derive(Debug, Clone, PartialEq)]
struct Shown {
    rows: String,
    current: String,
    current_name: String,
    count: usize,
    pages: Pages,
    /// The parts of the library of the source on show, as QML names
    /// them.
    library: Vec<String>,
    /// What the source on show says its categories are, if it says.
    categories: String,
    ratable: Vec<String>,
    savable: Vec<String>,
    search_hint: String,
    importers: Vec<String>,
}

/// The pages a source has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pages {
    pub(crate) home: bool,
    pub(crate) explore: bool,
    pub(crate) search: bool,
    pub(crate) library: bool,
    pub(crate) podcasts: bool,
}

impl Pages {
    /// The pages of a provider, by what it says it can do. A library
    /// none of whose parts would be shown is no page.
    pub(crate) fn of(app: &App, source: &ProviderId) -> Self {
        Self {
            home: app.can(source, Capability::Home),
            explore: app.can(source, Capability::Explore),
            search: app.can(source, Capability::Search),
            library: !shown_sections(app, source).is_empty(),
            podcasts: app.can(source, Capability::Podcasts),
        }
    }

    /// The page to open when the source comes on show: what it
    /// suggests, or failing that what it holds, or the search.
    pub(crate) fn landing(self) -> &'static str {
        if self.home {
            "home"
        } else if self.library {
            "library"
        } else {
            "search"
        }
    }
}

/// The name QML uses for a sort of source.
fn kind_name(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Service => "service",
        SourceKind::Folder => "folder",
        SourceKind::Server => "server",
        SourceKind::Network => "network",
        SourceKind::Radio => "radio",
        SourceKind::Podcasts => "podcasts",
        SourceKind::Archive => "archive",
        SourceKind::Saved => "saved",
        SourceKind::AddOn => "add-on",
    }
}

/// The sources as the JSON text QML draws from.
fn rows_json(sources: &[Source]) -> String {
    let rows = sources.iter().map(|source| {
        let (state, account) = match &source.account {
            AuthState::SignedIn(account) => ("in", account.name.as_str()),
            AuthState::Expired => ("expired", ""),
            AuthState::SignedOut => ("out", ""),
        };
        let sign_in: Vec<&str> = source.sign_in.iter().copied().map(method_name).collect();
        let application = source.application.as_ref().map(|application| {
            json!({
                "id": application.id,
                "builtIn": application.about.built_in,
                "page": application.about.page,
                "advice": application.about.advice,
            })
        });
        let notice = source
            .notice
            .as_ref()
            .map(|notice| json!({ "words": notice.words, "agreed": notice.agreed }));
        json!({
            "id": source.id.as_str(),
            "name": source.name,
            "kind": kind_name(source.kind),
            "on": source.on,
            "current": source.current,
            "signIn": sign_in,
            "state": state,
            "account": account,
            "note": source.note,
            "accountStreams": source.account_streams,
            "folders": source.folders,
            "application": application,
            "notice": notice,
        })
    });
    Value::Array(rows.collect()).to_string()
}

/// The add-ons that are not installed as the JSON text QML draws from.
fn add_ons_json(add_ons: &[AddOn]) -> String {
    let rows = add_ons.iter().map(|add_on| {
        json!({
            "id": add_on.id,
            "name": add_on.name,
            "about": add_on.about,
            "risk": add_on.risk,
            "page": add_on.page,
        })
    });
    Value::Array(rows.collect()).to_string()
}

/// Whether a source's songs can be saved to play offline, going by how
/// the source stands and whether it is able to (`saves`): it has to be
/// switched on, and signed in to if it is a source with accounts. One
/// with no way to sign in needs nobody signed in.
fn may_save(source: &Source, saves: bool) -> bool {
    saves
        && source.on
        && (source.sign_in.is_empty() || matches!(source.account, AuthState::SignedIn(_)))
}

/// Whether a source's songs can be liked, going by how the source stands
/// and whether it is able to (`rates`): as for saving, it has to be
/// switched on, and signed in to if it is a source with accounts. One
/// with no way to sign in keeps what is liked by itself, as the internet
/// radio keeps the stations.
fn may_rate(source: &Source, rates: bool) -> bool {
    rates
        && source.on
        && (source.sign_in.is_empty() || matches!(source.account, AuthState::SignedIn(_)))
}

/// The sources whose songs can be saved to play offline right now. None
/// in a run that has nowhere to keep them.
pub(crate) fn savable(app: &App, sources: &[Source]) -> Vec<ProviderId> {
    if app.offline_source().is_none() {
        return Vec::new();
    }
    sources
        .iter()
        .filter(|source| may_save(source, app.can(&source.id, Capability::Saving)))
        .map(|source| source.id.clone())
        .collect()
}

fn read(app: &App) -> Shown {
    let sources = app.sources();
    let current = sources.iter().find(|source| source.current);
    let pages = match current {
        Some(source) => Pages::of(app, &source.id),
        None => Pages {
            home: false,
            explore: false,
            search: false,
            library: false,
            podcasts: false,
        },
    };
    Shown {
        rows: rows_json(&sources),
        current: current
            .map(|s| s.id.as_str().to_owned())
            .unwrap_or_default(),
        current_name: current.map(|s| s.name.clone()).unwrap_or_default(),
        count: sources.iter().filter(|source| source.on).count(),
        pages,
        library: current
            .map(|source| shown_sections(app, &source.id))
            .unwrap_or_default()
            .into_iter()
            .map(|section| section_name(section).to_owned())
            .collect(),
        categories: current
            .and_then(|source| source.categories.clone())
            .unwrap_or_default(),
        ratable: sources
            .iter()
            .filter(|source| may_rate(source, app.can(&source.id, Capability::Rating)))
            .map(|source| source.id.as_str().to_owned())
            .collect(),
        savable: savable(app, &sources)
            .iter()
            .map(|id| id.as_str().to_owned())
            .collect(),
        search_hint: current
            .and_then(|source| app.search_hint(&source.id))
            .unwrap_or_default(),
        importers: sources
            .iter()
            .filter(|source| source.on && app.can(&source.id, Capability::SubscriptionImport))
            .map(|source| source.id.as_str().to_owned())
            .collect(),
    }
}

/// The source with this id and the folders it plays from, if it is one
/// that plays from folders.
fn folders_of(id: &QString) -> Option<(ProviderId, Vec<String>)> {
    let context = context::get()?;
    let provider = ProviderId::new(id.to_string()).ok()?;
    let folders = context
        .app
        .sources()
        .into_iter()
        .find(|source| source.id == provider)?
        .folders?;
    Some((provider, folders))
}

fn string_list(strings: &[String]) -> QStringList {
    let mut list = QList::<QString>::default();
    for string in strings {
        list.append(QString::from(string.as_str()));
    }
    QStringList::from(&list)
}

impl qobject::Sources {
    fn put(mut self: Pin<&mut Self>, shown: Shown) {
        // What the source has comes before its id: whoever follows
        // `current` then reads the pages of the new one.
        self.as_mut().set_has_home(shown.pages.home);
        self.as_mut().set_has_explore(shown.pages.explore);
        self.as_mut().set_has_search(shown.pages.search);
        self.as_mut().set_has_library(shown.pages.library);
        self.as_mut().set_has_podcasts(shown.pages.podcasts);
        self.as_mut()
            .set_landing(QString::from(shown.pages.landing()));
        self.as_mut()
            .set_library_sections(string_list(&shown.library));
        self.as_mut()
            .set_categories_name(QString::from(shown.categories));
        self.as_mut().set_rows(QString::from(shown.rows));
        // A count is small enough to be exact as a float.
        #[allow(clippy::cast_precision_loss)]
        self.as_mut().set_count(shown.count as f64);
        self.as_mut().set_ratable(string_list(&shown.ratable));
        self.as_mut().set_savable(string_list(&shown.savable));
        self.as_mut().set_importers(string_list(&shown.importers));
        self.as_mut()
            .set_search_hint(QString::from(shown.search_hint));
        self.as_mut()
            .set_current_name(QString::from(shown.current_name));
        self.as_mut().set_current(QString::from(shown.current));
    }

    /// Switches a source on or off. See the bridge declaration.
    pub fn set_enabled(self: Pin<&mut Self>, id: &QString, enabled: bool) {
        if let Ok(provider) = ProviderId::new(id.to_string()) {
            crate::items::send(vec![Command::SetSourceEnabled {
                provider,
                on: enabled,
            }]);
        }
    }

    /// Agrees to a source's notice. See the bridge declaration.
    pub fn agree(self: Pin<&mut Self>, id: &QString, notice: &QString) {
        if let Ok(provider) = ProviderId::new(id.to_string()) {
            crate::items::send(vec![Command::AgreeToSource {
                provider,
                notice: notice.to_string(),
            }]);
        }
    }

    /// Puts a source on show. See the bridge declaration.
    pub fn show(self: Pin<&mut Self>, id: &QString) {
        if let Ok(provider) = ProviderId::new(id.to_string()) {
            crate::items::send(vec![Command::SetCurrentSource(provider)]);
        }
    }

    /// Signs out of a source. See the bridge declaration.
    pub fn sign_out(self: Pin<&mut Self>, id: &QString) {
        if let Ok(provider) = ProviderId::new(id.to_string()) {
            crate::items::send(vec![Command::SignOut(provider)]);
        }
    }

    /// Adds a folder to a source's. See the bridge declaration.
    pub fn add_folder(self: Pin<&mut Self>, id: &QString, path: &QString) {
        let Some((provider, mut folders)) = folders_of(id) else {
            return;
        };
        let path = path.to_string().trim().to_owned();
        if path.is_empty() || folders.contains(&path) {
            return;
        }
        folders.push(path);
        crate::items::send(vec![Command::SetSourceFolders { provider, folders }]);
    }

    /// Takes a folder off a source's list. See the bridge declaration.
    pub fn remove_folder(self: Pin<&mut Self>, id: &QString, path: &QString) {
        let Some((provider, mut folders)) = folders_of(id) else {
            return;
        };
        let path = path.to_string();
        let before = folders.len();
        folders.retain(|folder| folder != &path);
        if folders.len() != before {
            crate::items::send(vec![Command::SetSourceFolders { provider, folders }]);
        }
    }

    /// Names a source's application. See the bridge declaration.
    pub fn set_application(self: Pin<&mut Self>, id: &QString, application: &QString) {
        if let Ok(provider) = ProviderId::new(id.to_string()) {
            crate::items::send(vec![Command::SetSourceApplication {
                provider,
                id: application.to_string(),
            }]);
        }
    }

    /// A song's own page. See the bridge declaration.
    pub fn track_link(&self, track_id: &QString) -> QString {
        let link = context::get().and_then(|context| {
            let track = track_id.to_string().parse().ok()?;
            context.app.track_url(&track)
        });
        QString::from(link.unwrap_or_default().as_str())
    }

    /// Whether a song can be saved now. See the bridge declaration.
    pub fn can_save(&self, track_id: &QString) -> bool {
        let Some(context) = context::get() else {
            return false;
        };
        let Ok(track) = track_id.to_string().parse::<azmusic_model::TrackId>() else {
            return false;
        };
        savable(&context.app, &context.app.sources()).contains(track.provider())
    }

    /// Asks the desktop for a folder. See the bridge declaration.
    pub fn choose_folder(mut self: Pin<&mut Self>, id: &QString, title: &QString) {
        let id = id.clone();
        let Some(context) = context::get() else {
            self.chooser_unavailable(id);
            return;
        };
        if self.choosing {
            return;
        }
        self.as_mut().set_choosing(true);
        let title = title.to_string();
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            let chosen = file_chooser::choose_folder(&title).await;
            let _ = qt_thread.queue(move |mut sources| {
                sources.as_mut().set_choosing(false);
                match chosen {
                    Ok(Some(folder)) => {
                        let path = folder.to_string_lossy().into_owned();
                        sources.as_mut().add_folder(&id, &QString::from(path));
                    }
                    // Closed without a choice.
                    Ok(None) => {}
                    Err(error) => {
                        tracing::info!(%error, "falling back to Qt's folder chooser");
                        sources.as_mut().chooser_unavailable(id);
                    }
                }
            });
        });
    }
}

impl qobject::Sources {
    /// Asks the desktop for a list of podcasts. See the bridge
    /// declaration.
    pub fn choose_list(
        mut self: Pin<&mut Self>,
        id: &QString,
        title: &QString,
        lists: &QString,
        all_files: &QString,
    ) {
        let id = id.clone();
        let Some(context) = context::get() else {
            self.list_chooser_unavailable(id);
            return;
        };
        if self.choosing {
            return;
        }
        self.as_mut().set_choosing(true);
        let title = title.to_string();
        let filters = [
            file_chooser::Filter::new(&lists.to_string(), &["*.opml", "*.xml"]),
            file_chooser::Filter::new(&all_files.to_string(), &["*"]),
        ];
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            let chosen = file_chooser::choose_file(&title, &filters).await;
            let _ = qt_thread.queue(move |mut sources| {
                sources.as_mut().set_choosing(false);
                match chosen {
                    Ok(Some(file)) => {
                        let path = file.to_string_lossy().into_owned();
                        sources.as_mut().import_list(&id, &QString::from(path));
                    }
                    // Closed without a choice.
                    Ok(None) => {}
                    Err(error) => {
                        tracing::info!(%error, "falling back to Qt's file chooser");
                        sources.as_mut().list_chooser_unavailable(id);
                    }
                }
            });
        });
    }

    /// Hands a source a list of podcasts. See the bridge declaration.
    pub fn import_list(self: Pin<&mut Self>, id: &QString, path: &QString) {
        let path = path.to_string();
        if path.is_empty() {
            return;
        }
        if let Ok(provider) = ProviderId::new(id.to_string()) {
            crate::items::send(vec![Command::ImportSubscriptions {
                provider,
                file: path.into(),
            }]);
        }
    }
}

impl cxx_qt::Initialize for qobject::Sources {
    /// Shows the sources as they stand, then follows the core for as
    /// long as the object lives.
    fn initialize(mut self: Pin<&mut Self>) {
        let Some(context) = context::get() else {
            return;
        };
        // Before anything is read, or a change between the two is missed.
        let mut events = context.app.subscribe();
        // Which sources there are is settled as azmusic starts.
        self.as_mut()
            .set_add_ons(QString::from(add_ons_json(&context.app.add_ons())));
        let mut shown = read(&context.app);
        self.as_mut().put(shown.clone());

        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            loop {
                match events.recv().await {
                    Ok(
                        Event::SettingsChanged
                        | Event::SourceChanged
                        | Event::SourceNoteChanged
                        | Event::AccountChanged(_)
                        // What a source can do may hang on a program
                        // being there, which this is the look for.
                        | Event::RequirementsChanged,
                    )
                    | Err(RecvError::Lagged(_)) => {}
                    Ok(_) => continue,
                    Err(RecvError::Closed) => break,
                }
                let now = read(&context.app);
                if now == shown {
                    continue;
                }
                shown = now.clone();
                // Queuing fails once the object is destroyed.
                if qt_thread.queue(move |sources| sources.put(now)).is_err() {
                    break;
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use azmusic_core::SignInMethod;

    use super::*;

    fn source(id: &str, on: bool, current: bool, account: AuthState) -> Source {
        Source {
            id: ProviderId::new(id).expect("a provider id"),
            name: format!("{id} music"),
            kind: if id == "two" {
                SourceKind::Folder
            } else {
                SourceKind::Service
            },
            on,
            current,
            sign_in: vec![SignInMethod::Server, SignInMethod::Link],
            account,
            folders: (id == "two").then(|| vec!["/music".to_owned()]),
            application: (id == "two").then(|| azmusic_core::SourceApplication {
                id: "abc123".into(),
                about: azmusic_core::Application {
                    built_in: false,
                    page: "https://two.invalid/register".into(),
                    advice: "Register one there.".into(),
                },
            }),
            notice: (id == "two").then(|| azmusic_core::SourceNotice {
                words: "It is \"risky\".\nReally.\n".into(),
                agreed: false,
            }),
            note: String::new(),
            account_streams: (id == "one").then(|| "Asks as you.".to_owned()),
            server: azmusic_core::ServerSignIn::default(),
            library: azmusic_core::LibrarySection::ALL.to_vec(),
            categories: None,
        }
    }

    #[test]
    fn a_source_is_listed_with_how_it_stands() {
        let account = azmusic_core::Account {
            name: "Nadia".into(),
            avatar_url: None,
            premium: None,
        };
        let rows = rows_json(&[
            source("one", true, true, AuthState::SignedIn(account)),
            source("two", false, false, AuthState::Expired),
        ]);
        let rows: Value = serde_json::from_str(&rows).expect("JSON");
        assert_eq!(rows[0]["id"], "one");
        assert_eq!(rows[0]["name"], "one music");
        assert_eq!(rows[0]["kind"], "service");
        assert_eq!(rows[1]["kind"], "folder");
        assert_eq!(rows[0]["on"], true);
        assert_eq!(rows[0]["current"], true);
        assert_eq!(rows[0]["signIn"], json!(["server", "link"]));
        assert_eq!(rows[0]["state"], "in");
        assert_eq!(rows[0]["account"], "Nadia");
        assert_eq!(rows[1]["on"], false);
        assert_eq!(rows[1]["state"], "expired");
        assert_eq!(rows[1]["account"], "");
        // Only a source that plays from folders has a list of them.
        assert!(rows[0]["folders"].is_null());
        assert_eq!(rows[1]["folders"], json!(["/music"]));
        // And only one whose service wants an application has one.
        assert!(rows[0]["application"].is_null());
        assert_eq!(rows[1]["application"]["id"], "abc123");
        assert_eq!(rows[1]["application"]["builtIn"], false);
        assert_eq!(
            rows[1]["application"]["page"],
            "https://two.invalid/register"
        );
        // What there is to agree to arrives letter for letter: it is
        // given back to the core as it came.
        assert!(rows[0]["notice"].is_null());
        assert_eq!(rows[1]["notice"]["words"], "It is \"risky\".\nReally.\n");
        assert_eq!(rows[1]["notice"]["agreed"], false);
        // The switch for it is only shown where there are words.
        assert_eq!(rows[0]["accountStreams"], "Asks as you.");
        assert!(rows[1]["accountStreams"].is_null());
    }

    #[test]
    fn an_add_on_is_listed_with_its_risk_and_where_to_get_it() {
        let add_on = AddOn {
            id: "three",
            name: "Three",
            about: "A third source.",
            risk: "None to speak of.",
            page: "https://three.invalid/",
        };
        let rows: Value = serde_json::from_str(&add_ons_json(&[add_on])).expect("JSON");
        assert_eq!(rows[0]["id"], "three");
        assert_eq!(rows[0]["name"], "Three");
        assert_eq!(rows[0]["about"], "A third source.");
        assert_eq!(rows[0]["risk"], "None to speak of.");
        assert_eq!(rows[0]["page"], "https://three.invalid/");
        assert_eq!(add_ons_json(&[]), "[]");
    }

    #[test]
    fn a_source_saves_when_it_is_on_able_and_signed_in_to_where_it_has_accounts() {
        let account = || {
            AuthState::SignedIn(azmusic_core::Account {
                name: "Nadia".into(),
                avatar_url: None,
                premium: None,
            })
        };
        // Signed in, on and able.
        assert!(may_save(&source("one", true, true, account()), true));
        // Not able, off, or with nobody signed in: no.
        assert!(!may_save(&source("one", true, true, account()), false));
        assert!(!may_save(&source("one", false, false, account()), true));
        assert!(!may_save(
            &source("one", true, true, AuthState::SignedOut),
            true
        ));
        assert!(!may_save(
            &source("one", true, true, AuthState::Expired),
            true
        ));
        // A source with no accounts needs nobody signed in.
        let mut folders = source("two", true, false, AuthState::SignedOut);
        folders.sign_in.clear();
        assert!(may_save(&folders, true));
        assert!(!may_save(&folders, false));
        folders.on = false;
        assert!(!may_save(&folders, true));
    }

    #[test]
    fn a_source_is_rated_when_it_is_on_able_and_signed_in_to_where_it_has_accounts() {
        let account = AuthState::SignedIn(azmusic_core::Account {
            name: "Nadia".into(),
            avatar_url: None,
            premium: None,
        });
        assert!(may_rate(&source("one", true, true, account.clone()), true));
        assert!(!may_rate(
            &source("one", true, true, account.clone()),
            false
        ));
        assert!(!may_rate(&source("one", false, false, account), true));
        assert!(!may_rate(
            &source("one", true, true, AuthState::SignedOut),
            true
        ));
        // A source with no accounts keeps what is liked by itself.
        let mut stations = source("two", true, false, AuthState::SignedOut);
        stations.sign_in.clear();
        assert!(may_rate(&stations, true));
        assert!(!may_rate(&stations, false));
        stations.on = false;
        assert!(!may_rate(&stations, true));
    }

    #[test]
    fn a_source_opens_on_what_it_has() {
        let all = Pages {
            home: true,
            explore: true,
            search: true,
            library: true,
            podcasts: true,
        };
        assert_eq!(all.landing(), "home");
        assert_eq!(Pages { home: false, ..all }.landing(), "library");
        let bare = Pages {
            home: false,
            library: false,
            ..all
        };
        assert_eq!(bare.landing(), "search");
    }
}
