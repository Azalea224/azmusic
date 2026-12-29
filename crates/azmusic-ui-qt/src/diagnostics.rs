// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What playback needs and whether it is there, and the diagnostics page:
//! how azmusic is running, and its recent log.
//!
//! [`qobject::Diagnostics`] is three things QML reads. What the providers
//! need from the computer (yt-dlp, say), which the core looked at and the
//! notice in the main window shows when something is missing. The facts of
//! this run, a list of names and values. And the log, as a list model over
//! the lines the binary keeps in the [`LogBuffer`] it handed over.
//!
//! The log can be busy, and must not make the window stutter. A task
//! waits for new lines, lets a burst gather for a moment, and then asks
//! the Qt thread once to take in whatever has arrived, however many lines
//! that is. While the page is not on show it asks nothing at all; the page
//! reads the buffer when it is opened.
//!
//! Nothing here is secret, and it must stay that way: the page offers the
//! whole of it for a bug report. The account is "signed in" or not, never
//! a name; the log is only what was already logged.

// The CXX bridge declares foreign C++ types, which needs `unsafe` blocks.
#![allow(unsafe_code)]
// `QAbstractListModel` is an opaque C++ type and cannot derive `Debug`.
#![allow(missing_debug_implementations)]

use std::collections::VecDeque;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use azmusic_core::{
    AuthState, Command, Event, LOG_LINES, LogBuffer, LogLevel, LogLine, PluginInfo, Requirement,
    RequirementState, UpdateState,
};
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant};
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;

use crate::context::{self, Context};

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

    #[namespace = "azmusic"]
    unsafe extern "C++" {
        include!("azmusic-ui-qt/cpp/qtmessages.h");

        /// The version of Qt azmusic is running on.
        #[cxx_name = "qtVersion"]
        fn qt_version() -> QString;

        /// Has Qt hand each of its messages to `sink`, as well as to
        /// wherever they went before: the kind of message as Qt numbers
        /// them, its logging category, and what it says.
        #[cxx_name = "catchQtMessages"]
        fn catch_qt_messages(sink: fn(i32, &QString, &QString));
    }

    extern "RustQt" {
        /// What playback needs, how azmusic is running, and its log. QML
        /// reaches it as the singleton `Diagnostics` and uses it as the
        /// `ListView` model of the log.
        ///
        /// `requirements` is JSON text: an array with, for each thing a
        /// provider needs from the computer, `name`, `purpose`, `state`
        /// (`ok`, `missing`, `too_old` or `broken`), `met`, `version`,
        /// `location`, `note` and `advice`. `requirementsChecked` says
        /// whether anyone has looked yet, `unmet` how many are not met,
        /// and `checking` that a look asked for from here is under way.
        ///
        /// `facts` is JSON text too: an array of `name` and `value`, in
        /// the order to show them.
        ///
        /// Each row is a line of the log with the roles `level` (`error`,
        /// `warn`, `info`, `debug` or `trace`), `stamp` (when, in
        /// milliseconds since 1970), `source` and `line`. `count` is how
        /// many rows there are, and `errorsOnly` whether only errors and
        /// warnings are among them.
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element = "Diagnostics"]
        #[qml_singleton]
        #[qproperty(QString, requirements)]
        #[qproperty(bool, requirements_checked, cxx_name = "requirementsChecked")]
        #[qproperty(f64, unmet)]
        #[qproperty(bool, checking)]
        #[qproperty(QString, facts)]
        #[qproperty(f64, count)]
        #[qproperty(bool, errors_only, cxx_name = "errorsOnly")]
        type Diagnostics = super::DiagnosticsRust;

        /// Looks again for what playback needs.
        #[qinvokable]
        #[cxx_name = "checkRequirements"]
        fn check_requirements(self: Pin<&mut Diagnostics>);

        /// Tells which Qt platform the window is on (`wayland`, `xcb`),
        /// which only QML knows.
        #[qinvokable]
        #[cxx_name = "describeWindow"]
        fn describe_window(self: Pin<&mut Diagnostics>, platform: &QString);

        /// Says whether the page is on show. While it is, the facts are
        /// gathered afresh and the log follows what is written.
        #[qinvokable]
        fn watch(self: Pin<&mut Diagnostics>, on: bool);

        /// Shows only errors and warnings, or everything.
        #[qinvokable]
        #[cxx_name = "showErrorsOnly"]
        fn show_errors_only(self: Pin<&mut Diagnostics>, on: bool);

        /// Forgets the kept lines of the log.
        #[qinvokable]
        #[cxx_name = "clearLog"]
        fn clear_log(self: Pin<&mut Diagnostics>);

        /// Everything on the page as text, with the whole kept log
        /// whatever the filter, for pasting into a bug report.
        #[qinvokable]
        fn report(self: &Diagnostics) -> QString;

        #[qinvokable]
        #[cxx_override]
        fn data(self: &Diagnostics, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &Diagnostics) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &Diagnostics, parent: &QModelIndex) -> i32;

        #[inherit]
        #[cxx_name = "beginResetModel"]
        unsafe fn begin_reset_model(self: Pin<&mut Diagnostics>);

        #[inherit]
        #[cxx_name = "endResetModel"]
        unsafe fn end_reset_model(self: Pin<&mut Diagnostics>);

        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut Diagnostics>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );

        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut Diagnostics>);

        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut Diagnostics>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );

        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut Diagnostics>);
    }

    impl cxx_qt::Threading for Diagnostics {}
    impl cxx_qt::Initialize for Diagnostics {}
}

/// Role numbers. Qt reserves everything below `Qt::UserRole` (256).
mod role {
    pub(super) const LEVEL: i32 = 256;
    pub(super) const STAMP: i32 = 257;
    pub(super) const SOURCE: i32 = 258;
    pub(super) const LINE: i32 = 259;
}

/// How long new lines are left to gather before the page is told. Short
/// enough to look live, long enough that a burst of a thousand lines is a
/// few changes to the list and not a thousand.
const GATHER: Duration = Duration::from_millis(250);

/// More new lines than this at once and the list starts again instead of
/// being told about each change: cheaper for the view, and nobody was
/// reading along at that rate.
const MANY: usize = 500;

/// Where Qt's own messages are kept. Set once, by [`catch_qt_messages`].
static QT_MESSAGES: OnceLock<LogBuffer> = OnceLock::new();

/// Has Qt's own messages, QML warnings among them, kept in `log` beside
/// azmusic's. They still go wherever Qt sent them before (standard error,
/// or the journal). Call before the Qt application is made, so that the
/// first messages are caught too; only the first call does anything.
pub(crate) fn catch_qt_messages(log: &LogBuffer) {
    if QT_MESSAGES.set(log.clone()).is_ok() {
        qobject::catch_qt_messages(keep_qt_message);
    }
}

/// Called by Qt, on whichever thread has something to say.
fn keep_qt_message(kind: i32, category: &QString, message: &QString) {
    let Some(log) = QT_MESSAGES.get() else {
        return;
    };
    let category = category.to_string();
    let source = if category.is_empty() || category == "default" {
        "Qt".to_owned()
    } else {
        format!("Qt ({category})")
    };
    log.push(qt_level(kind), &source, &message.to_string());
}

/// The level of a `QtMsgType`, whose numbers are part of Qt's interface:
/// debug 0, warning 1, critical 2, fatal 3, info 4.
fn qt_level(kind: i32) -> LogLevel {
    match kind {
        0 => LogLevel::Debug,
        1 => LogLevel::Warn,
        4 => LogLevel::Info,
        _ => LogLevel::Error,
    }
}

/// Backing data for [`qobject::Diagnostics`].
#[derive(Debug)]
pub struct DiagnosticsRust {
    requirements: QString,
    requirements_checked: bool,
    unmet: f64,
    checking: bool,
    facts: QString,
    count: f64,
    errors_only: bool,
    /// The lines on show: the kept ones the filter lets through.
    lines: VecDeque<LogLine>,
    /// The number of the first line of the log not yet looked at.
    next: u64,
    /// Whether the page is on show. Shared with the task that follows the
    /// log, which asks nothing of the Qt thread while it is not.
    watching: Arc<AtomicBool>,
    /// The Qt platform, as QML told it.
    platform: String,
    /// The facts as last gathered, for the report.
    gathered: Vec<(String, String)>,
}

impl Default for DiagnosticsRust {
    fn default() -> Self {
        Self {
            requirements: QString::from("[]"),
            requirements_checked: false,
            unmet: 0.0,
            checking: false,
            facts: QString::from("[]"),
            count: 0.0,
            errors_only: false,
            lines: VecDeque::new(),
            next: 0,
            watching: Arc::default(),
            platform: String::new(),
            gathered: Vec::new(),
        }
    }
}

/// A row number as Qt counts them.
fn qt_row(row: usize) -> i32 {
    i32::try_from(row).unwrap_or(i32::MAX)
}

/// A count as QML counts.
#[allow(clippy::cast_precision_loss)]
fn qml_number(count: usize) -> f64 {
    count as f64
}

fn state_word(state: RequirementState) -> &'static str {
    match state {
        RequirementState::Ok => "ok",
        RequirementState::Missing => "missing",
        RequirementState::TooOld => "too_old",
        RequirementState::Broken => "broken",
    }
}

/// A path as the user would write it: under their home folder, `~`. It
/// reads better, and keeps their login name out of a pasted report.
pub(crate) fn tidy(path: &Path, home: Option<&Path>) -> String {
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

pub(crate) fn home() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(std::path::PathBuf::from)
}

fn requirements_json(requirements: &[Requirement], home: Option<&Path>) -> String {
    let list: Vec<Value> = requirements
        .iter()
        .map(|requirement| {
            json!({
                "name": requirement.name,
                "purpose": requirement.purpose,
                "state": state_word(requirement.state),
                "met": requirement.is_met(),
                "version": requirement.version.clone().unwrap_or_default(),
                "location": requirement
                    .location
                    .as_deref()
                    .map(|place| tidy(place, home))
                    .unwrap_or_default(),
                "note": requirement.note.clone().unwrap_or_default(),
                "advice": requirement.advice,
            })
        })
        .collect();
    Value::Array(list).to_string()
}

/// One requirement on one line, for the report.
fn requirement_line(requirement: &Requirement, home: Option<&Path>) -> String {
    let mut line = format!("{}: ", requirement.name);
    line.push_str(match requirement.state {
        RequirementState::Ok => "found",
        RequirementState::Missing => "MISSING",
        RequirementState::TooOld => "TOO OLD",
        RequirementState::Broken => "DOES NOT RUN",
    });
    if let Some(version) = &requirement.version {
        line.push_str(&format!(", version {version}"));
    }
    if let Some(place) = &requirement.location {
        line.push_str(&format!(", at {}", tidy(place, home)));
    }
    for more in [
        requirement.note.as_deref(),
        Some(requirement.advice.as_str()),
    ] {
        if let Some(more) = more.filter(|more| !more.is_empty()) {
            line.push_str(&format!(". {more}"));
        }
    }
    line
}

/// How a plugin is doing, in a few words.
fn plugin_words(plugin: &PluginInfo) -> String {
    if let Some(error) = &plugin.error {
        format!("stopped: {error}")
    } else if plugin.running {
        "running".to_owned()
    } else if plugin.needs_approval {
        "switched on, and waiting for you to agree to what it asks".to_owned()
    } else if plugin.enabled {
        "switched on, not running".to_owned()
    } else {
        "switched off".to_owned()
    }
}

/// How far an update has got, in a few words.
fn update_words(update: &UpdateState) -> String {
    match update {
        UpdateState::Unsupported => {
            "left to the system: only an AppImage updates itself".to_owned()
        }
        UpdateState::Idle { checked: true } => "this is the newest version".to_owned(),
        UpdateState::Idle { checked: false } => "nothing has looked for a newer version".to_owned(),
        UpdateState::Checking => "looking for a newer version".to_owned(),
        UpdateState::Available { version, .. } => format!("{version} is out"),
        UpdateState::Downloading { version, progress } => {
            format!(
                "fetching {version}, {:.0}%",
                progress.clamp(0.0, 1.0) * 100.0
            )
        }
        UpdateState::Ready { version } => {
            format!("{version} is in place and runs from the next start")
        }
        UpdateState::Failed(problem) => format!("failed: {problem}"),
    }
}

/// What does not come from the core: facts about the process and the
/// window.
#[derive(Debug, Clone, Default)]
struct Surroundings {
    /// The version of Qt.
    qt: String,
    /// The Qt platform plugin, empty until QML has said.
    platform: String,
    /// The AppImage azmusic runs from, when it does.
    appimage: Option<String>,
    /// The log filter that was asked for, when one was.
    log_filter: Option<String>,
    /// The user's home folder.
    home: Option<std::path::PathBuf>,
}

impl Surroundings {
    fn of_this_process(qt: String, platform: String) -> Self {
        let set = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
        Self {
            qt,
            platform,
            // Set by the AppImage's own start-up code.
            appimage: set("APPIMAGE"),
            log_filter: set("AZMUSIC_LOG"),
            home: home(),
        }
    }
}

/// The facts of this run, in the order to show them. The account is never
/// more than whether someone is signed in.
fn gather(context: &Context, around: &Surroundings) -> Vec<(String, String)> {
    let app = &context.app;
    let home = around.home.as_deref();
    let mut facts: Vec<(String, String)> = Vec::new();
    let mut fact = |name: &str, value: String| facts.push((name.to_owned(), value));

    fact("azmusic", env!("CARGO_PKG_VERSION").to_owned());
    fact(
        "Runs from",
        match &around.appimage {
            Some(file) => format!("an AppImage, {}", tidy(Path::new(file), home)),
            None => "a package or a build, not an AppImage".to_owned(),
        },
    );
    fact(
        "Qt",
        if around.platform.is_empty() {
            around.qt.clone()
        } else {
            format!("{}, on {}", around.qt, around.platform)
        },
    );
    for (id, name) in app.providers() {
        let account = match app.account(&id) {
            AuthState::SignedIn(_) => "signed in: yes",
            AuthState::SignedOut => "signed in: no",
            AuthState::Expired => "signed in: no, the saved sign-in is no longer accepted",
        };
        fact("Service", format!("{name} ({id}), {account}"));
    }
    fact("Audio", app.audio_engine());
    for (name, place) in &context.places {
        fact(name, tidy(place, home));
    }
    let plugins = app.plugins();
    if plugins.is_empty() {
        fact("Plugins", "none found".to_owned());
    }
    for plugin in &plugins {
        fact(
            &format!("Plugin {} {}", plugin.name, plugin.version),
            plugin_words(plugin),
        );
    }
    fact("Updates", update_words(&app.update()));
    fact(
        "Log filter",
        match &around.log_filter {
            Some(filter) => format!("{filter} (AZMUSIC_LOG)"),
            None => "info, the default (set AZMUSIC_LOG for more)".to_owned(),
        },
    );
    facts
}

fn facts_json(facts: &[(String, String)]) -> String {
    let list: Vec<Value> = facts
        .iter()
        .map(|(name, value)| json!({ "name": name, "value": value }))
        .collect();
    Value::Array(list).to_string()
}

/// A time as `2026-12-23T10:11:12.123Z`, the way the log on standard
/// error writes it.
fn utc(time: SystemTime) -> String {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let (seconds, millis) = (since.as_secs(), since.subsec_millis());
    let days = i64::try_from(seconds / 86_400).unwrap_or(0);
    let (hour, minute, second) = (seconds / 3600 % 24, seconds / 60 % 60, seconds % 60);
    // The usual civil calendar arithmetic, with the year counted from
    // March so that the leap day comes last.
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_from_march + 2) / 5 + 1;
    let month = if month_from_march < 10 {
        month_from_march + 3
    } else {
        month_from_march - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

/// Milliseconds since 1970, as a number QML makes a date of.
#[allow(clippy::cast_precision_loss)]
fn stamp(time: SystemTime) -> f64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0.0, |since| since.as_millis() as f64)
}

fn log_line(line: &LogLine) -> String {
    format!(
        "{} {:>5} {}: {}",
        utc(line.time),
        line.level.name(),
        line.source,
        line.text
    )
}

/// Everything the page shows, as text for a bug report.
fn report_text(
    facts: &[(String, String)],
    requirements: Option<&[Requirement]>,
    log: &[LogLine],
    home: Option<&Path>,
) -> String {
    let mut text = String::from("azmusic diagnostics\n\n");
    for (name, value) in facts {
        text.push_str(&format!("{name}: {value}\n"));
    }
    text.push_str("\nWhat playback needs\n");
    match requirements {
        None => text.push_str("not looked at yet\n"),
        Some([]) => text.push_str("nothing that azmusic does not bring along\n"),
        Some(requirements) => {
            for requirement in requirements {
                text.push_str(&requirement_line(requirement, home));
                text.push('\n');
            }
        }
    }
    text.push_str(&format!(
        "\nLog: the last {} lines, times in UTC\n",
        log.len()
    ));
    for line in log {
        text.push_str(&log_line(line));
        text.push('\n');
    }
    text
}

impl qobject::Diagnostics {
    fn shows(&self, line: &LogLine) -> bool {
        !self.errors_only || line.level <= LogLevel::Warn
    }

    fn show_requirements(mut self: Pin<&mut Self>, requirements: Option<Vec<Requirement>>) {
        let checked = requirements.is_some();
        let requirements = requirements.unwrap_or_default();
        let unmet = requirements.iter().filter(|need| !need.is_met()).count();
        let json = requirements_json(&requirements, home().as_deref());
        self.as_mut().set_requirements(QString::from(json));
        self.as_mut().set_unmet(qml_number(unmet));
        self.set_requirements_checked(checked);
    }

    /// Gathers the facts afresh, off the Qt thread: one of them is asked
    /// of the audio engine.
    fn refresh(self: Pin<&mut Self>) {
        let Some(context) = context::get() else {
            return;
        };
        let around =
            Surroundings::of_this_process(qobject::qt_version().to_string(), self.platform.clone());
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            let facts = gather(context, &around);
            let json = facts_json(&facts);
            let _ = qt_thread.queue(move |mut diagnostics| {
                diagnostics.as_mut().rust_mut().gathered = facts;
                diagnostics.set_facts(QString::from(json));
            });
        });
    }

    /// Makes the list the kept lines the filter lets through.
    fn reload(mut self: Pin<&mut Self>) {
        let Some(context) = context::get() else {
            return;
        };
        let (lines, next) = context.log.since(0);
        let lines: VecDeque<LogLine> = lines.into_iter().filter(|line| self.shows(line)).collect();
        let count = qml_number(lines.len());
        // SAFETY: the begin is paired with its end around the change it
        // announces, on the Qt thread, as QAbstractItemModel requires.
        unsafe { self.as_mut().begin_reset_model() };
        self.as_mut().rust_mut().lines = lines;
        self.as_mut().rust_mut().next = next;
        unsafe { self.as_mut().end_reset_model() };
        self.set_count(count);
    }

    /// Takes in the lines written since the last look.
    fn catch_up(mut self: Pin<&mut Self>) {
        let Some(context) = context::get() else {
            return;
        };
        let (new, next) = context.log.since(self.next);
        let new: Vec<LogLine> = new.into_iter().filter(|line| self.shows(line)).collect();
        if new.len() > MANY {
            // Everything kept is read again, which is the same lines and
            // one change for the view.
            return self.reload();
        }
        self.as_mut().rust_mut().next = next;
        if new.is_empty() {
            return;
        }
        let root = QModelIndex::default();
        let old = self.lines.len();
        // SAFETY (both pairs): each begin is paired with its end around
        // the change it announces, on the Qt thread, with the rows that
        // change, as QAbstractItemModel requires.
        unsafe {
            self.as_mut()
                .begin_insert_rows(&root, qt_row(old), qt_row(old + new.len() - 1));
        }
        self.as_mut().rust_mut().lines.extend(new);
        unsafe { self.as_mut().end_insert_rows() };
        // The list holds no more than the buffer does.
        let over = self.lines.len().saturating_sub(LOG_LINES);
        if over > 0 {
            unsafe { self.as_mut().begin_remove_rows(&root, 0, qt_row(over - 1)) };
            self.as_mut().rust_mut().lines.drain(..over);
            unsafe { self.as_mut().end_remove_rows() };
        }
        let count = qml_number(self.lines.len());
        self.set_count(count);
    }

    /// See the bridge declaration.
    pub fn check_requirements(mut self: Pin<&mut Self>) {
        let Some(context) = context::get() else {
            return;
        };
        if self.checking {
            return;
        }
        self.as_mut().set_checking(true);
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            // The command is done when the look is.
            if let Err(error) = context.app.dispatch(Command::CheckRequirements).await {
                tracing::warn!(%error, "could not look for what playback needs");
            }
            let requirements = context.app.requirements();
            let _ = qt_thread.queue(move |mut diagnostics| {
                diagnostics.as_mut().show_requirements(requirements);
                diagnostics.set_checking(false);
            });
        });
    }

    /// See the bridge declaration.
    pub fn describe_window(mut self: Pin<&mut Self>, platform: &QString) {
        self.as_mut().rust_mut().platform = platform.to_string();
        self.refresh();
    }

    /// See the bridge declaration.
    pub fn watch(mut self: Pin<&mut Self>, on: bool) {
        self.watching.store(on, Ordering::Relaxed);
        if on {
            self.as_mut().catch_up();
            self.refresh();
        }
    }

    /// See the bridge declaration.
    pub fn show_errors_only(mut self: Pin<&mut Self>, on: bool) {
        if self.errors_only != on {
            self.as_mut().set_errors_only(on);
            self.reload();
        }
    }

    /// See the bridge declaration.
    pub fn clear_log(self: Pin<&mut Self>) {
        if let Some(context) = context::get() {
            context.log.clear();
            self.reload();
        }
    }

    /// See the bridge declaration.
    pub fn report(&self) -> QString {
        let Some(context) = context::get() else {
            return QString::default();
        };
        let requirements = context.app.requirements();
        QString::from(report_text(
            &self.gathered,
            requirements.as_deref(),
            &context.log.lines(),
            home().as_deref(),
        ))
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let line = usize::try_from(index.row())
            .ok()
            .and_then(|row| self.lines.get(row));
        let Some(line) = line else {
            return QVariant::default();
        };
        match role {
            role::LEVEL => {
                QVariant::from(&QString::from(line.level.name().to_lowercase().as_str()))
            }
            role::STAMP => QVariant::from(&stamp(line.time)),
            role::SOURCE => QVariant::from(&QString::from(line.source.as_str())),
            role::LINE => QVariant::from(&QString::from(line.text.as_str())),
            _ => QVariant::default(),
        }
    }

    fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        let mut roles = QHash::<QHashPair_i32_QByteArray>::default();
        for (role, name) in [
            (role::LEVEL, "level"),
            (role::STAMP, "stamp"),
            (role::SOURCE, "source"),
            // Not `text`, which a QML delegate has a property of already.
            (role::LINE, "line"),
        ] {
            roles.insert_clone(&role, &QByteArray::from(name));
        }
        roles
    }

    fn row_count(&self, _parent: &QModelIndex) -> i32 {
        qt_row(self.lines.len())
    }
}

impl cxx_qt::Initialize for qobject::Diagnostics {
    /// Shows what is known, then follows the core and the log for as long
    /// as the object lives.
    fn initialize(mut self: Pin<&mut Self>) {
        let Some(context) = context::get() else {
            return;
        };
        // Before anything is read, or a change between the two is missed.
        let mut events = context.app.subscribe();
        self.as_mut().show_requirements(context.app.requirements());
        self.as_mut().refresh();

        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            loop {
                let queued = match events.recv().await {
                    Ok(Event::RequirementsChanged) | Err(RecvError::Lagged(_)) => {
                        let requirements = context.app.requirements();
                        qt_thread.queue(move |mut diagnostics| {
                            diagnostics.as_mut().show_requirements(requirements);
                            diagnostics.refresh();
                        })
                    }
                    // What the facts are made of.
                    Ok(Event::PluginsChanged | Event::UpdateChanged | Event::AccountChanged(_)) => {
                        qt_thread.queue(|diagnostics| diagnostics.refresh())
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

        // The log: see the top of the file.
        let qt_thread = self.qt_thread();
        let watching = Arc::clone(&self.watching);
        let log = context.log.clone();
        context.runtime.spawn(async move {
            let mut told = log.next_number();
            loop {
                log.grown_past(told).await;
                tokio::time::sleep(GATHER).await;
                told = log.next_number();
                if watching.load(Ordering::Relaxed)
                    && qt_thread
                        .queue(|diagnostics| diagnostics.catch_up())
                        .is_err()
                {
                    break;
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn missing() -> Requirement {
        Requirement {
            name: "yt-dlp".into(),
            purpose: "Finds the audio of each song".into(),
            state: RequirementState::Missing,
            version: None,
            location: None,
            note: None,
            advice: "Install yt-dlp.".into(),
        }
    }

    fn found() -> Requirement {
        Requirement {
            name: "deno".into(),
            purpose: "Runs YouTube's player code for yt-dlp".into(),
            state: RequirementState::Ok,
            version: Some("2.9.10".into()),
            location: Some(PathBuf::from("/home/someone/.deno/bin/deno")),
            note: Some("It is getting old".into()),
            advice: String::new(),
        }
    }

    #[test]
    fn paths_under_the_home_folder_are_written_with_a_tilde() {
        let home = Path::new("/home/someone");
        assert_eq!(
            tidy(Path::new("/home/someone/.config/azmusic"), Some(home)),
            "~/.config/azmusic"
        );
        assert_eq!(tidy(home, Some(home)), "~");
        assert_eq!(
            tidy(Path::new("/usr/bin/yt-dlp"), Some(home)),
            "/usr/bin/yt-dlp"
        );
        // Another user whose name starts the same is not this one.
        assert_eq!(
            tidy(Path::new("/home/someone-else/x"), Some(home)),
            "/home/someone-else/x"
        );
        assert_eq!(tidy(Path::new("/home/someone/x"), None), "/home/someone/x");
    }

    #[test]
    fn requirements_become_json_qml_can_read() {
        let json = requirements_json(&[missing(), found()], Some(Path::new("/home/someone")));
        let list: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(
            list[0],
            json!({
                "name": "yt-dlp", "purpose": "Finds the audio of each song",
                "state": "missing", "met": false, "version": "", "location": "",
                "note": "", "advice": "Install yt-dlp.",
            })
        );
        assert_eq!(list[1]["state"], json!("ok"));
        assert_eq!(list[1]["met"], json!(true));
        assert_eq!(list[1]["location"], json!("~/.deno/bin/deno"));
        assert_eq!(state_word(RequirementState::TooOld), "too_old");
        assert_eq!(state_word(RequirementState::Broken), "broken");
    }

    #[test]
    fn times_are_written_as_the_log_writes_them() {
        let at = |seconds: u64, millis: u64| {
            utc(UNIX_EPOCH + Duration::from_secs(seconds) + Duration::from_millis(millis))
        };
        assert_eq!(at(0, 0), "1970-01-01T00:00:00.000Z");
        assert_eq!(at(951_782_400, 0), "2000-02-29T00:00:00.000Z");
        assert_eq!(at(951_868_799, 999), "2000-02-29T23:59:59.999Z");
        assert_eq!(at(1_798_020_672, 5), "2026-12-23T10:11:12.005Z");
        assert_eq!(at(1_798_761_599, 0), "2026-12-31T23:59:59.000Z");
        assert_eq!(at(1_798_761_600, 0), "2027-01-01T00:00:00.000Z");
    }

    #[test]
    fn qt_messages_get_a_level() {
        assert_eq!(qt_level(0), LogLevel::Debug);
        assert_eq!(qt_level(1), LogLevel::Warn);
        assert_eq!(qt_level(2), LogLevel::Error);
        assert_eq!(qt_level(3), LogLevel::Error);
        assert_eq!(qt_level(4), LogLevel::Info);
    }

    #[test]
    fn plugins_and_updates_are_put_into_words() {
        let mut plugin = PluginInfo {
            enabled: true,
            running: true,
            ..PluginInfo::default()
        };
        assert_eq!(plugin_words(&plugin), "running");
        plugin.running = false;
        plugin.needs_approval = true;
        assert!(plugin_words(&plugin).contains("waiting for you"));
        plugin.error = Some("it ran out of memory".into());
        assert_eq!(plugin_words(&plugin), "stopped: it ran out of memory");
        assert_eq!(plugin_words(&PluginInfo::default()), "switched off");

        assert!(update_words(&UpdateState::Unsupported).contains("left to the system"));
        assert_eq!(
            update_words(&UpdateState::Downloading {
                version: "0.3.0".into(),
                progress: 0.5,
            }),
            "fetching 0.3.0, 50%"
        );
    }

    #[test]
    fn the_report_has_the_facts_the_requirements_and_the_whole_log() {
        let facts = vec![("azmusic".to_owned(), "0.1.0".to_owned())];
        let log = vec![LogLine {
            number: 7,
            time: UNIX_EPOCH + Duration::from_secs(1_798_020_672),
            level: LogLevel::Warn,
            source: "azmusic_core::app".into(),
            text: "could not play track=fake:t1".into(),
        }];
        let home = Path::new("/home/someone");
        let text = report_text(&facts, Some(&[missing(), found()]), &log, Some(home));
        assert_eq!(
            text,
            "azmusic diagnostics\n\
             \n\
             azmusic: 0.1.0\n\
             \n\
             What playback needs\n\
             yt-dlp: MISSING. Install yt-dlp.\n\
             deno: found, version 2.9.10, at ~/.deno/bin/deno. It is getting old\n\
             \n\
             Log: the last 1 lines, times in UTC\n\
             2026-12-23T10:11:12.000Z  WARN azmusic_core::app: could not play track=fake:t1\n"
        );
        // The user's login name is not in it.
        assert!(!text.contains("someone"));

        let nothing = report_text(&[], Some(&[]), &[], None);
        assert!(nothing.contains("nothing that azmusic does not bring along"));
        assert!(report_text(&[], None, &[], None).contains("not looked at yet"));
    }
}
