// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Plugins and updates, as the window shows them.
//!
//! The plugin host and the updater tell the core what is so; this copies it
//! into Qt properties and sends the user's answers back as commands. What
//! plugins want drawn goes to QML as JSON text, a list of plugins each with
//! its widgets, which `PluginWidgets.qml` draws.

// The CXX bridge declares foreign C++ types, which needs `unsafe` blocks.
#![allow(unsafe_code)]
// The signal types the bridge generates have no `Debug`.
#![allow(missing_debug_implementations)]

use std::pin::Pin;

use azmusic_core::settings::FloatingLyrics;
use azmusic_core::{
    App, Command, Event, LYRICS_ROLE, PluginInfo, PluginSlot, PluginWidget, SLEEP_TIMER_ROLE,
    UpdateState,
};
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::watch;
use tokio::time::{Duration, Instant};

use crate::context::{self, Context};

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
    }

    extern "RustQt" {
        /// The plugins and what they show. QML reaches it as the singleton
        /// `Plugins`.
        ///
        /// Most properties are JSON text. `list` is an array of plugins,
        /// each with `id`, `name`, `version`, `description`, `asks` (what
        /// it wants to be allowed, in words), `firstParty`, `enabled`,
        /// `running`, `needsApproval` and `error`. `playerBar`, `sidebar`,
        /// `overlay` and `settings` are arrays, one entry for each plugin
        /// showing something in that place, with `plugin`, `name`,
        /// `provides` and `widgets`. Two sorts of plugin have a place of
        /// their own instead, written the same way: `lyricsPage` is what a
        /// plugin the lyrics come from would show in the overlay, and
        /// `sleepTimer` what a sleep timer would show in the sidebar.
        ///
        /// `lyrics` says what the Lyrics page has: `running` when a plugin
        /// the lyrics come from runs, `offered` when there is one to
        /// offer, and nothing otherwise. `lyricsOffer` is that offer, as
        /// one entry of `list` with a `role` to decline it by, or empty
        /// text when there is nothing to offer: the lyrics plugin that
        /// ships with azmusic while it is not running, unless the user
        /// turned the offer down for good. `lyricsOver` is whether the
        /// line being sung is to be shown over the other pages.
        #[qobject]
        #[qml_element = "Plugins"]
        #[qml_singleton]
        #[qproperty(QString, list)]
        #[qproperty(QString, player_bar, cxx_name = "playerBar")]
        #[qproperty(QString, sidebar)]
        #[qproperty(QString, overlay)]
        #[qproperty(QString, settings)]
        #[qproperty(QString, sleep_timer, cxx_name = "sleepTimer")]
        #[qproperty(QString, lyrics)]
        #[qproperty(QString, lyrics_page, cxx_name = "lyricsPage")]
        #[qproperty(QString, lyrics_offer, cxx_name = "lyricsOffer")]
        #[qproperty(bool, lyrics_over, cxx_name = "lyricsOver")]
        type Plugins = super::PluginsRust;

        /// Switches a plugin on or off. Switching it on agrees to what it
        /// asks for.
        #[qinvokable]
        #[cxx_name = "setEnabled"]
        fn set_enabled(self: Pin<&mut Plugins>, id: &QString, on: bool);

        /// The user used a widget: `value` is empty for a button.
        #[qinvokable]
        fn act(self: Pin<&mut Plugins>, plugin: &QString, widget: &QString, value: &QString);

        /// Says whether the Lyrics page is open and can be seen. The
        /// plugin that ships with azmusic looks for lyrics only then, or
        /// for the line over the other pages.
        #[qinvokable]
        #[cxx_name = "readLyrics"]
        fn read_lyrics(self: Pin<&mut Plugins>, open: bool);

        /// Whether to show the line being sung over the other pages, in
        /// the way `Theme.floatingLyrics` says.
        #[qinvokable]
        #[cxx_name = "floatLyrics"]
        fn float_lyrics(self: Pin<&mut Plugins>, on: bool);

        /// Keeps the offer for `role` away for good. The plugin stays in
        /// the settings.
        #[qinvokable]
        #[cxx_name = "declineOffer"]
        fn decline_offer(self: Pin<&mut Plugins>, role: &QString);
    }

    impl cxx_qt::Threading for Plugins {}
    impl cxx_qt::Initialize for Plugins {}

    extern "RustQt" {
        /// Updates of azmusic itself. QML reaches it as the singleton
        /// `Updates`.
        ///
        /// `state` is `unsupported` (this azmusic is updated by the
        /// system), `idle`, `checking`, `available`, `downloading`,
        /// `ready` (in place; runs from the next start) or `failed`.
        /// `version` and `notes` describe the newer version, `progress` is
        /// 0 to 1 while downloading, `problem` says what went wrong, and
        /// `checked` whether a look has finished since start-up.
        /// `automatic` is the setting: look at start-up.
        #[qobject]
        #[qml_element = "Updates"]
        #[qml_singleton]
        #[qproperty(QString, state)]
        #[qproperty(QString, version)]
        #[qproperty(QString, notes)]
        #[qproperty(f64, progress)]
        #[qproperty(QString, problem)]
        #[qproperty(bool, checked)]
        #[qproperty(bool, automatic)]
        type Updates = super::UpdatesRust;

        /// Looks for a newer version now.
        #[qinvokable]
        fn check(self: Pin<&mut Updates>);

        /// Fetches the newer version and puts it in place.
        #[qinvokable]
        fn install(self: Pin<&mut Updates>);

        /// Closes azmusic and starts the version just put in place.
        #[qinvokable]
        fn restart(self: Pin<&mut Updates>);

        /// Whether to look for a newer version at start-up.
        #[qinvokable]
        #[cxx_name = "chooseAutomatic"]
        fn choose_automatic(self: Pin<&mut Updates>, on: bool);
    }

    impl cxx_qt::Threading for Updates {}
    impl cxx_qt::Initialize for Updates {}
}

fn send(context: &'static Context, command: Command) {
    context.runtime.spawn(async move {
        if let Err(error) = context.app.dispatch(command).await {
            tracing::warn!(%error, "the request could not be passed on");
        }
    });
}

/// Backing data for [`qobject::Plugins`].
#[derive(Debug)]
pub struct PluginsRust {
    list: QString,
    player_bar: QString,
    sidebar: QString,
    overlay: QString,
    settings: QString,
    sleep_timer: QString,
    lyrics: QString,
    lyrics_page: QString,
    lyrics_offer: QString,
    lyrics_over: bool,
    /// Whether the Lyrics page is open, for the task that works the
    /// plugin's switches.
    reading: watch::Sender<bool>,
}

impl Default for PluginsRust {
    fn default() -> Self {
        let empty = || QString::from("[]");
        Self {
            list: empty(),
            player_bar: empty(),
            sidebar: empty(),
            overlay: empty(),
            settings: empty(),
            sleep_timer: empty(),
            lyrics: QString::default(),
            lyrics_page: empty(),
            lyrics_offer: QString::default(),
            lyrics_over: false,
            reading: watch::Sender::new(false),
        }
    }
}

/// What a plugin asks to be allowed, in words.
fn in_words(permission: &str) -> String {
    match permission {
        "player" => "See what is playing".to_owned(),
        "player_control" => "Play, pause, skip, seek and change the volume and speed".to_owned(),
        "service_lyrics" => "Read the lyrics the music service has for the song".to_owned(),
        other => match other.strip_prefix("network:") {
            Some(host) => format!("Send requests to {host}"),
            None => other.to_owned(),
        },
    }
}

fn plugin_json(plugin: &PluginInfo) -> Value {
    json!({
        "id": plugin.id,
        "name": plugin.name,
        "version": plugin.version,
        "description": plugin.description,
        "asks": plugin.permissions.iter().map(|p| in_words(p)).collect::<Vec<_>>(),
        "firstParty": plugin.first_party,
        "enabled": plugin.enabled,
        "running": plugin.running,
        "needsApproval": plugin.needs_approval,
        "error": plugin.error.clone().unwrap_or_default(),
    })
}

fn plugins_json(plugins: &[PluginInfo]) -> String {
    Value::Array(plugins.iter().map(plugin_json).collect()).to_string()
}

/// The plugin to offer for `role`, as QML reads it: what the settings
/// show of it, so that an offer lists what it asks in the same words, and
/// the role to decline it by. Empty when there is nothing to offer.
fn offer_json(offer: Option<&PluginInfo>, role: &str) -> String {
    offer.map_or_else(String::new, |plugin| {
        let mut entry = plugin_json(plugin);
        entry["role"] = json!(role);
        entry.to_string()
    })
}

/// The two switches the lyrics plugin that ships with azmusic draws in the
/// player bar, by the names it gives them (its `lib.rs` has the other
/// side). They are azmusic's to work and are drawn nowhere.
///
/// The first is what the user chose, which the plugin keeps from one run to
/// the next: the line being sung, over the other pages.
const OVER_PAGES: &str = "visible";
/// The second is whether to look for lyrics now. It is off whenever the
/// plugin starts, and while it is off the plugin asks nobody anything.
const LOOK: &str = "look";

/// Those two switches, and how they stand.
#[derive(Debug, PartialEq, Eq)]
struct LyricsSwitches {
    plugin: String,
    over_pages: bool,
    look: bool,
}

/// Whether a plugin says it is for `role`.
fn provides(plugin: &PluginInfo, role: &str) -> bool {
    plugin.provides.iter().any(|other| other == role)
}

/// How the switch called `name` stands, if it is among `widgets`.
fn switch(widgets: &[PluginWidget], name: &str) -> Option<bool> {
    widgets.iter().find_map(|widget| match widget {
        PluginWidget::Toggle { id, on, .. } if id == name => Some(*on),
        _ => None,
    })
}

/// The switches azmusic works, once the plugin runs and has drawn them.
/// Only of the plugin that ships with azmusic: one the user installed has
/// switches of its own, for the user to press.
fn lyrics_switches(app: &App) -> Option<LyricsSwitches> {
    let plugins = app.plugins();
    let drawn = app.plugin_widgets(PluginSlot::PlayerBar);
    drawn.into_iter().find_map(|(id, widgets)| {
        let plugin = plugins.iter().find(|plugin| plugin.id == id)?;
        if !(plugin.first_party && plugin.running && provides(plugin, LYRICS_ROLE)) {
            return None;
        }
        Some(LyricsSwitches {
            over_pages: switch(&widgets, OVER_PAGES)?,
            look: switch(&widgets, LOOK)?,
            plugin: id,
        })
    })
}

/// Whether the user wants the line being sung over the other pages: the
/// choice they made, and a setting that says how. For lyrics from a plugin
/// azmusic does not work, the setting is all there is.
fn line_over_pages(switches: Option<&LyricsSwitches>, how: FloatingLyrics) -> bool {
    how != FloatingLyrics::Off && switches.is_none_or(|switches| switches.over_pages)
}

/// How long the lyrics plugin is given to do as it was told. A word to a
/// plugin can be lost, when it is far behind, and one that never heard
/// that the page was closed would go on asking about every song. Asking
/// takes it a few seconds, in which it hears nothing; hearing the same
/// twice changes nothing.
const ANSWER: Duration = Duration::from_secs(10);

/// Has the lyrics plugin look for lyrics while the Lyrics page is open
/// (`reading`) or the user wants the line over the other pages, and at no
/// other time. This is the one place that decides it.
///
/// It goes by what the plugin draws and not by what it was told, so a
/// plugin that was started again, or missed something, is put right:
/// until it draws what it was told, it is told again every [`ANSWER`].
async fn work_the_lyrics(app: &App, mut reading: watch::Receiver<bool>) {
    let mut events = app.subscribe();
    // What the plugin was told last: it may be busy with that, and has
    // then not drawn it yet.
    let mut told: Option<bool> = None;
    // Whether it may have drawn something, or been started, since.
    let mut drew = true;
    loop {
        let open = *reading.borrow_and_update();
        // Nothing is timed but while the plugin owes an answer.
        let mut owed = false;
        if let Some(switches) = lyrics_switches(app) {
            let how = app.settings().appearance.floating_lyrics;
            let wanted = open || line_over_pages(Some(&switches), how);
            if told.unwrap_or(switches.look) != wanted || (drew && switches.look != wanted) {
                told = Some(wanted);
                press(app, &switches.plugin, LOOK, wanted).await;
            }
            owed = switches.look != wanted;
        } else {
            told = None;
        }
        let again = Instant::now() + ANSWER;
        drew = false;
        let mut stirred = false;
        while !stirred {
            let mut heard = tokio::select! {
                changed = reading.changed() => match changed {
                    Ok(()) => break,
                    Err(_) => return,
                },
                heard = events.recv() => heard,
                () = tokio::time::sleep_until(again), if owed => {
                    drew = true;
                    break;
                }
            };
            // Whatever else has happened is taken in with it: how things
            // stand is looked at once, after the last of them.
            loop {
                match heard {
                    Ok(
                        Event::PluginWidgetsChanged(PluginSlot::PlayerBar) | Event::PluginsChanged,
                    )
                    | Err(RecvError::Lagged(_)) => {
                        drew = true;
                        stirred = true;
                    }
                    Ok(Event::SettingsChanged) => stirred = true,
                    Ok(_) => {}
                    Err(RecvError::Closed) => return,
                }
                if events.is_empty() {
                    break;
                }
                heard = events.recv().await;
            }
        }
    }
}

/// Sets one of those switches.
async fn press(app: &App, plugin: &str, switch: &str, on: bool) {
    let command = Command::PluginAction {
        plugin: plugin.to_owned(),
        widget: switch.to_owned(),
        value: Some(on.to_string()),
    };
    if let Err(error) = app.dispatch(command).await {
        tracing::warn!(%error, "the request could not be passed on");
    }
}

/// Keeps the user's choice about the line over the other pages: with the
/// plugin, or in the setting where the plugin is none azmusic works. How
/// the line is shown is left alone.
async fn choose_line_over_pages(app: &App, on: bool) {
    if let Some(switches) = lyrics_switches(app) {
        press(app, &switches.plugin, OVER_PAGES, on).await;
    } else if !on {
        let mut appearance = app.settings().appearance;
        appearance.floating_lyrics = FloatingLyrics::Off;
        if let Err(error) = app.dispatch(Command::SetAppearance(appearance)).await {
            tracing::warn!(%error, "the request could not be passed on");
        }
    }
}

fn widget_json(widget: &PluginWidget) -> Value {
    match widget {
        PluginWidget::Text(text) => json!({ "kind": "text", "text": text }),
        PluginWidget::Button { id, label, icon } => json!({
            "kind": "button", "id": id, "label": label,
            "icon": icon.clone().unwrap_or_default(),
        }),
        PluginWidget::Toggle { id, label, on } => {
            json!({ "kind": "toggle", "id": id, "label": label, "on": on })
        }
        PluginWidget::Slider {
            id,
            label,
            min,
            max,
            value,
        } => json!({
            "kind": "slider", "id": id, "label": label,
            "min": min, "max": max, "value": value,
        }),
        PluginWidget::Lines {
            items,
            highlighted,
            starts_ms,
        } => json!({
            "kind": "lines", "items": items,
            "highlighted": highlighted.map_or(-1, i64::from),
            "starts": starts_ms,
        }),
    }
}

/// A part of the window that shows what plugins draw. Most are a slot, and
/// two take what one sort of plugin draws in a slot out of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    PlayerBar,
    Sidebar,
    /// Opened from the player bar's menu, not in the sidebar.
    SleepTimer,
    Overlay,
    /// The Lyrics page, opened from the player bar.
    Lyrics,
    Settings,
}

impl Place {
    /// The places that show what is drawn in `slot`.
    fn of(slot: PluginSlot) -> &'static [Self] {
        match slot {
            PluginSlot::PlayerBar => &[Self::PlayerBar],
            PluginSlot::Sidebar => &[Self::Sidebar, Self::SleepTimer],
            PluginSlot::Overlay => &[Self::Overlay, Self::Lyrics],
            PluginSlot::Settings => &[Self::Settings],
        }
    }

    fn slot(self) -> PluginSlot {
        match self {
            Self::PlayerBar => PluginSlot::PlayerBar,
            Self::Sidebar | Self::SleepTimer => PluginSlot::Sidebar,
            Self::Overlay | Self::Lyrics => PluginSlot::Overlay,
            Self::Settings => PluginSlot::Settings,
        }
    }

    /// Whether what `plugin` draws in the slot is shown here.
    fn takes(self, plugin: Option<&PluginInfo>) -> bool {
        let is_for = |role| plugin.is_some_and(|plugin| provides(plugin, role));
        match self {
            Self::PlayerBar | Self::Settings => true,
            Self::Sidebar => !is_for(SLEEP_TIMER_ROLE),
            Self::SleepTimer => is_for(SLEEP_TIMER_ROLE),
            Self::Overlay => !is_for(LYRICS_ROLE),
            Self::Lyrics => is_for(LYRICS_ROLE),
        }
    }
}

fn place_json(app: &App, place: Place) -> String {
    let plugins = app.plugins();
    // The switches azmusic works itself are shown to nobody.
    let worked = (place == Place::PlayerBar)
        .then(|| lyrics_switches(app))
        .flatten();
    let entries: Vec<Value> = app
        .plugin_widgets(place.slot())
        .into_iter()
        .filter_map(|(id, mut widgets)| {
            let plugin = plugins.iter().find(|plugin| plugin.id == id);
            if !place.takes(plugin) {
                return None;
            }
            if worked.as_ref().is_some_and(|worked| worked.plugin == id) {
                widgets.retain(|widget| {
                    !matches!(widget, PluginWidget::Toggle { id, .. } if id == OVER_PAGES || id == LOOK)
                });
            }
            if widgets.is_empty() {
                return None;
            }
            let name = plugin.map_or_else(|| id.clone(), |plugin| plugin.name.clone());
            // What the plugin says it is for, so that what it shows can
            // be called by that and not by the plugin's name.
            let provides = plugin.map(|plugin| plugin.provides.clone());
            Some(json!({
                "plugin": id,
                "name": name,
                "provides": provides.unwrap_or_default(),
                "widgets": widgets.iter().map(widget_json).collect::<Vec<_>>(),
            }))
        })
        .collect();
    Value::Array(entries).to_string()
}

/// Everything that shows what is drawn in `slot`, with what it shows now.
fn drawn_in(app: &App, slot: PluginSlot) -> Vec<(Place, String)> {
    let places = Place::of(slot).iter();
    places
        .map(|place| (*place, place_json(app, *place)))
        .collect()
}

/// What the Lyrics page has to show: see `lyrics` in the bridge.
fn lyrics_stand(app: &App) -> &'static str {
    let running = |plugin: &PluginInfo| plugin.running && provides(plugin, LYRICS_ROLE);
    if app.plugins().iter().any(running) {
        "running"
    } else if app.plugin_offer(LYRICS_ROLE).is_some() {
        "offered"
    } else {
        ""
    }
}

impl qobject::Plugins {
    fn show_drawn(mut self: Pin<&mut Self>, drawn: Vec<(Place, String)>) {
        for (place, json) in drawn {
            let json = QString::from(json);
            let plugins = self.as_mut();
            match place {
                Place::PlayerBar => plugins.set_player_bar(json),
                Place::Sidebar => plugins.set_sidebar(json),
                Place::SleepTimer => plugins.set_sleep_timer(json),
                Place::Overlay => plugins.set_overlay(json),
                Place::Lyrics => plugins.set_lyrics_page(json),
                Place::Settings => plugins.set_settings(json),
            }
        }
    }

    /// The user's choice is with the plugin, how it is shown a setting.
    fn show_line(self: Pin<&mut Self>, app: &App) {
        let how = app.settings().appearance.floating_lyrics;
        let switches = lyrics_switches(app);
        self.set_lyrics_over(line_over_pages(switches.as_ref(), how));
    }

    fn show_offer(mut self: Pin<&mut Self>, app: &App) {
        let offer = app.plugin_offer(LYRICS_ROLE);
        self.as_mut()
            .set_lyrics_offer(QString::from(offer_json(offer.as_ref(), LYRICS_ROLE)));
        // After the offer it may speak of.
        self.set_lyrics(QString::from(lyrics_stand(app)));
    }

    fn show_everything(mut self: Pin<&mut Self>, app: &App) {
        self.as_mut()
            .set_list(QString::from(plugins_json(&app.plugins())));
        for slot in PluginSlot::ALL {
            self.as_mut().show_drawn(drawn_in(app, slot));
        }
        self.as_mut().show_line(app);
        self.show_offer(app);
    }

    /// See the bridge declaration.
    pub fn set_enabled(self: Pin<&mut Self>, id: &QString, on: bool) {
        if let Some(context) = context::get() {
            let command = Command::SetPluginEnabled {
                id: id.to_string(),
                enabled: on,
            };
            send(context, command);
        }
    }

    /// See the bridge declaration.
    pub fn read_lyrics(self: Pin<&mut Self>, open: bool) {
        self.reading.send_replace(open);
    }

    /// See the bridge declaration.
    pub fn float_lyrics(self: Pin<&mut Self>, on: bool) {
        if let Some(context) = context::get() {
            context
                .runtime
                .spawn(choose_line_over_pages(&context.app, on));
        }
    }

    /// See the bridge declaration.
    pub fn decline_offer(self: Pin<&mut Self>, role: &QString) {
        if let Some(context) = context::get() {
            let command = Command::SetOfferDeclined {
                role: role.to_string(),
                declined: true,
            };
            send(context, command);
        }
    }

    /// See the bridge declaration.
    pub fn act(self: Pin<&mut Self>, plugin: &QString, widget: &QString, value: &QString) {
        if let Some(context) = context::get() {
            let value = value.to_string();
            let command = Command::PluginAction {
                plugin: plugin.to_string(),
                widget: widget.to_string(),
                value: (!value.is_empty()).then_some(value),
            };
            send(context, command);
        }
    }
}

impl cxx_qt::Initialize for qobject::Plugins {
    /// Shows the plugins, then follows them for as long as the object
    /// lives.
    fn initialize(mut self: Pin<&mut Self>) {
        let Some(context) = context::get() else {
            return;
        };
        let qt_thread = self.qt_thread();
        let mut events = context.app.subscribe();
        self.as_mut().show_everything(&context.app);
        let reading = self.rust().reading.subscribe();
        context
            .runtime
            .spawn(work_the_lyrics(&context.app, reading));
        context.runtime.spawn(async move {
            loop {
                let queued = match events.recv().await {
                    Ok(Event::PluginWidgetsChanged(slot)) => {
                        let drawn = drawn_in(&context.app, slot);
                        qt_thread.queue(move |mut plugins| {
                            plugins.as_mut().show_drawn(drawn);
                            // One of the switches there says it.
                            if slot == PluginSlot::PlayerBar {
                                plugins.show_line(&context.app);
                            }
                        })
                    }
                    // The settings hold which plugins are switched on; the
                    // host's own word on it follows a moment later.
                    Ok(Event::PluginsChanged) | Err(RecvError::Lagged(_)) => {
                        qt_thread.queue(|plugins| plugins.show_everything(&context.app))
                    }
                    // An offer turned down is kept in the settings, and
                    // so is how the line over the pages is shown.
                    Ok(Event::SettingsChanged) => qt_thread.queue(|mut plugins| {
                        plugins.as_mut().show_offer(&context.app);
                        plugins.show_line(&context.app);
                    }),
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

/// Backing data for [`qobject::Updates`].
#[derive(Debug)]
pub struct UpdatesRust {
    state: QString,
    version: QString,
    notes: QString,
    progress: f64,
    problem: QString,
    checked: bool,
    automatic: bool,
}

impl Default for UpdatesRust {
    fn default() -> Self {
        Self {
            state: QString::from("unsupported"),
            version: QString::default(),
            notes: QString::default(),
            progress: 0.0,
            problem: QString::default(),
            checked: false,
            automatic: true,
        }
    }
}

impl qobject::Updates {
    fn show(mut self: Pin<&mut Self>, update: &UpdateState) {
        let (state, version, notes, progress, problem) = match update {
            UpdateState::Unsupported => ("unsupported", "", "", 0.0, ""),
            UpdateState::Idle { checked } => {
                self.as_mut().set_checked(*checked);
                ("idle", "", "", 0.0, "")
            }
            UpdateState::Checking => ("checking", "", "", 0.0, ""),
            UpdateState::Available { version, notes_url } => {
                ("available", version.as_str(), notes_url.as_str(), 0.0, "")
            }
            UpdateState::Downloading { version, progress } => (
                "downloading",
                version.as_str(),
                "",
                f64::from(progress.clamp(0.0, 1.0)),
                "",
            ),
            UpdateState::Ready { version } => ("ready", version.as_str(), "", 1.0, ""),
            UpdateState::Failed(problem) => ("failed", "", "", 0.0, problem.as_str()),
        };
        if !matches!(update, UpdateState::Idle { .. }) {
            // Anything else is the outcome, or part, of a look.
            let looked = !matches!(update, UpdateState::Unsupported | UpdateState::Checking);
            if looked {
                self.as_mut().set_checked(true);
            }
        }
        self.as_mut().set_state(QString::from(state));
        self.as_mut().set_version(QString::from(version));
        // A download carries no address; keep the one found before it.
        if !notes.is_empty() || !matches!(update, UpdateState::Downloading { .. }) {
            self.as_mut().set_notes(QString::from(notes));
        }
        self.as_mut().set_progress(progress);
        self.as_mut().set_problem(QString::from(problem));
    }

    /// See the bridge declaration.
    pub fn check(self: Pin<&mut Self>) {
        if let Some(context) = context::get() {
            send(context, Command::CheckForUpdate);
        }
    }

    /// See the bridge declaration.
    pub fn install(self: Pin<&mut Self>) {
        if let Some(context) = context::get() {
            send(context, Command::InstallUpdate);
        }
    }

    /// See the bridge declaration.
    pub fn restart(self: Pin<&mut Self>) {
        if let Some(context) = context::get() {
            send(context, Command::Restart);
        }
    }

    /// See the bridge declaration.
    pub fn choose_automatic(self: Pin<&mut Self>, on: bool) {
        if let Some(context) = context::get() {
            let mut general = context.app.settings().general;
            general.check_for_updates = on;
            send(context, Command::SetGeneral(general));
        }
    }
}

impl cxx_qt::Initialize for qobject::Updates {
    /// Shows how far an update has got, then follows it for as long as
    /// the object lives.
    fn initialize(mut self: Pin<&mut Self>) {
        let Some(context) = context::get() else {
            return;
        };
        let qt_thread = self.qt_thread();
        let mut events = context.app.subscribe();
        self.as_mut().show(&context.app.update());
        self.as_mut()
            .set_automatic(context.app.settings().general.check_for_updates);
        context.runtime.spawn(async move {
            loop {
                let queued = match events.recv().await {
                    Ok(Event::UpdateChanged) => {
                        let update = context.app.update();
                        qt_thread.queue(move |updates| updates.show(&update))
                    }
                    Ok(Event::SettingsChanged) => {
                        let on = context.app.settings().general.check_for_updates;
                        qt_thread.queue(move |updates| updates.set_automatic(on))
                    }
                    Err(RecvError::Lagged(_)) => {
                        let update = context.app.update();
                        let on = context.app.settings().general.check_for_updates;
                        qt_thread.queue(move |mut updates| {
                            updates.as_mut().show(&update);
                            updates.set_automatic(on);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permissions_are_put_into_words() {
        assert_eq!(in_words("player"), "See what is playing");
        assert_eq!(
            in_words("network:lrclib.net"),
            "Send requests to lrclib.net"
        );
        assert_eq!(
            in_words("service_lyrics"),
            "Read the lyrics the music service has for the song"
        );
        assert_eq!(in_words("something-new"), "something-new");
    }

    #[test]
    fn an_offer_lists_what_the_plugin_asks_as_the_settings_do() {
        let lyrics = PluginInfo {
            id: "lyrics-overlay".into(),
            name: "Lyrics Overlay".into(),
            permissions: vec!["player".into(), "network:lrclib.net".into()],
            first_party: true,
            ..PluginInfo::default()
        };
        assert_eq!(offer_json(None, "lyrics"), "");
        let offer: Value =
            serde_json::from_str(&offer_json(Some(&lyrics), "lyrics")).expect("it is JSON");
        let listed: Value =
            serde_json::from_str(&plugins_json(std::slice::from_ref(&lyrics))).expect("JSON");
        assert_eq!(offer["asks"], listed[0]["asks"]);
        assert_eq!(
            offer["asks"],
            json!(["See what is playing", "Send requests to lrclib.net"])
        );
        assert_eq!(offer["role"], json!("lyrics"));
        assert_eq!(offer["id"], json!("lyrics-overlay"));
    }

    fn app() -> App {
        use azmusic_provider::Provider;
        let provider = azmusic_provider::testkit::FakeProvider::new();
        App::new(
            [std::sync::Arc::new(provider) as std::sync::Arc<dyn Provider>],
            std::sync::Arc::new(azmusic_audio::NullEngine::new()),
        )
    }

    async fn send(app: &App, command: Command) {
        app.dispatch(command).await.expect("it is taken");
    }

    /// A plugin that runs, as the host tells the core of it.
    fn running(id: &str, role: &str, first_party: bool) -> PluginInfo {
        PluginInfo {
            id: id.into(),
            name: id.to_uppercase(),
            provides: vec![role.into()],
            enabled: true,
            running: true,
            first_party,
            ..PluginInfo::default()
        }
    }

    async fn draws(app: &App, plugin: &str, slot: PluginSlot, widgets: Vec<PluginWidget>) {
        let command = Command::SetPluginWidgets {
            plugin: plugin.into(),
            slot,
            widgets,
        };
        send(app, command).await;
    }

    fn toggle(id: &str, on: bool) -> PluginWidget {
        PluginWidget::Toggle {
            id: id.into(),
            label: id.into(),
            on,
        }
    }

    /// What is shown in a place, as QML reads it.
    fn shown(app: &App, place: Place) -> Value {
        serde_json::from_str(&place_json(app, place)).expect("it is JSON")
    }

    #[tokio::test]
    async fn lyrics_and_a_sleep_timer_have_places_of_their_own() {
        let app = app();
        let text = |words: &str| vec![PluginWidget::Text(words.into())];
        let plugins = [
            running("words", LYRICS_ROLE, false),
            running("sleepy", SLEEP_TIMER_ROLE, false),
            running("other", "something", false),
        ];
        send(&app, Command::SetPlugins(plugins.to_vec())).await;
        for plugin in ["words", "sleepy", "other"] {
            for slot in PluginSlot::ALL {
                draws(&app, plugin, slot, text(plugin)).await;
            }
        }

        let who = |place| {
            let entries = shown(&app, place);
            let entries = entries.as_array().expect("a list").iter();
            entries
                .map(|entry| entry["plugin"].as_str().expect("an id").to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(who(Place::Lyrics), ["words"]);
        assert_eq!(who(Place::Overlay), ["other", "sleepy"]);
        assert_eq!(who(Place::SleepTimer), ["sleepy"]);
        assert_eq!(who(Place::Sidebar), ["other", "words"]);
        assert_eq!(who(Place::PlayerBar), ["other", "sleepy", "words"]);
        assert_eq!(who(Place::Settings), ["other", "sleepy", "words"]);
        assert_eq!(shown(&app, Place::Lyrics)[0]["provides"], json!(["lyrics"]));
        assert_eq!(shown(&app, Place::Lyrics)[0]["name"], json!("WORDS"));
        // Every place is of the slot that lists it, and all are listed.
        for slot in PluginSlot::ALL {
            assert!(Place::of(slot).iter().all(|place| place.slot() == slot));
        }
    }

    #[tokio::test]
    async fn the_switches_azmusic_works_are_not_drawn() {
        let app = app();
        let theirs = running("theirs", LYRICS_ROLE, false);
        let shipped = running("shipped", LYRICS_ROLE, true);
        send(&app, Command::SetPlugins(vec![theirs, shipped])).await;
        let bar = PluginSlot::PlayerBar;
        let switches = || vec![toggle(OVER_PAGES, true), toggle(LOOK, false)];
        draws(&app, "theirs", bar, switches()).await;
        // One the user installed has switches of its own to press.
        assert_eq!(lyrics_switches(&app), None);
        assert_eq!(shown(&app, Place::PlayerBar)[0]["plugin"], json!("theirs"));

        draws(&app, "shipped", bar, switches()).await;
        let found = lyrics_switches(&app).expect("they are drawn");
        assert_eq!(found.plugin, "shipped");
        assert!(found.over_pages && !found.look);
        let left = shown(&app, Place::PlayerBar);
        assert_eq!(left.as_array().map(Vec::len), Some(1), "{left}");

        // Anything else that plugin draws there stays.
        let mut more = switches();
        more.push(toggle("other", true));
        draws(&app, "shipped", bar, more).await;
        let left = shown(&app, Place::PlayerBar);
        let of_it = left
            .as_array()
            .and_then(|entries| entries.iter().find(|entry| entry["plugin"] == "shipped"))
            .expect("it has something left");
        assert_eq!(of_it["widgets"].as_array().map(Vec::len), Some(1));
        assert_eq!(of_it["widgets"][0]["id"], json!("other"));
    }

    #[tokio::test]
    async fn the_lyrics_page_has_a_plugin_an_offer_or_nothing() {
        let app = app();
        assert_eq!(lyrics_stand(&app), "");
        let mut shipped = running("shipped", LYRICS_ROLE, true);
        shipped.running = false;
        shipped.enabled = false;
        send(&app, Command::SetPlugins(vec![shipped.clone()])).await;
        assert_eq!(lyrics_stand(&app), "offered");
        // One of the user's own that runs is what the page is for.
        let theirs = running("theirs", LYRICS_ROLE, false);
        send(&app, Command::SetPlugins(vec![shipped.clone(), theirs])).await;
        assert_eq!(lyrics_stand(&app), "running");
        send(&app, Command::SetPlugins(vec![shipped])).await;
        let declined = Command::SetOfferDeclined {
            role: LYRICS_ROLE.into(),
            declined: true,
        };
        send(&app, declined).await;
        assert_eq!(lyrics_stand(&app), "");
    }

    /// The lyrics plugin that ships with azmusic, as far as its switches
    /// go: it does what it is told and draws how they stand. Every time it
    /// is told to look, or not to, is noted in `looks`.
    async fn stand_in(app: &App, over_pages: bool, looks: &std::sync::Mutex<Vec<bool>>) {
        let mut events = app.subscribe();
        let (mut over_pages, mut look) = (over_pages, false);
        loop {
            let switches = vec![toggle(OVER_PAGES, over_pages), toggle(LOOK, look)];
            draws(app, "lyrics-overlay", PluginSlot::PlayerBar, switches).await;
            loop {
                if let Ok(Event::PluginAction { widget, value, .. }) = events.recv().await {
                    let on = value.as_deref() == Some("true");
                    if widget == LOOK {
                        look = on;
                        looks.lock().expect("not poisoned").push(on);
                    } else {
                        assert_eq!(widget, OVER_PAGES);
                        over_pages = on;
                    }
                    break;
                }
            }
        }
    }

    async fn set_how(app: &App, how: FloatingLyrics) {
        let mut appearance = app.settings().appearance;
        appearance.floating_lyrics = how;
        send(app, Command::SetAppearance(appearance)).await;
    }

    /// Runs `check` beside the plugin and the task that works it, both of
    /// which go on for as long as the application does.
    async fn beside_the_plugin<F>(
        app: &App,
        over_pages: bool,
        reading: &watch::Sender<bool>,
        check: F,
    ) where
        F: AsyncFnOnce(&std::sync::Mutex<Vec<bool>>),
    {
        let plugin = running("lyrics-overlay", LYRICS_ROLE, true);
        send(app, Command::SetPlugins(vec![plugin])).await;
        let looks = std::sync::Mutex::new(Vec::new());
        tokio::select! {
            () = work_the_lyrics(app, reading.subscribe()) => panic!("nobody works the plugin"),
            () = stand_in(app, over_pages, &looks) => {}
            () = check(&looks) => {}
        }
    }

    /// Lets everything that is under way come to rest.
    async fn settle() {
        for _ in 0..50 {
            tokio::task::yield_now().await;
        }
    }

    #[tokio::test]
    async fn with_the_line_off_lyrics_are_looked_for_while_the_page_is_open() {
        let app = app();
        // As it is for everybody who never asked for the line: the
        // setting says how it would look, and has always been there.
        assert_eq!(
            app.settings().appearance.floating_lyrics,
            FloatingLyrics::Line
        );
        let reading = watch::Sender::new(false);
        beside_the_plugin(&app, false, &reading, async |looks| {
            settle().await;
            let told = || looks.lock().expect("not poisoned").clone();
            assert!(told().is_empty(), "nobody is looking");
            // Nothing about the setting is a wish for lyrics.
            set_how(&app, FloatingLyrics::Scroll).await;
            settle().await;
            assert!(told().is_empty());

            reading.send_replace(true);
            settle().await;
            assert_eq!(told(), [true]);
            assert!(lyrics_switches(&app).expect("drawn").look);
            reading.send_replace(false);
            settle().await;
            assert_eq!(told(), [true, false]);
        })
        .await;
    }

    #[tokio::test]
    async fn who_had_the_line_over_the_pages_keeps_it() {
        let app = app();
        let reading = watch::Sender::new(false);
        beside_the_plugin(&app, true, &reading, async |looks| {
            settle().await;
            let told = || looks.lock().expect("not poisoned").clone();
            assert_eq!(told(), [true]);
            let line = || {
                let how = app.settings().appearance.floating_lyrics;
                line_over_pages(lyrics_switches(&app).as_ref(), how)
            };
            assert!(line());

            // Opening and closing the page changes nothing about it.
            reading.send_replace(true);
            settle().await;
            reading.send_replace(false);
            settle().await;
            assert_eq!(told(), [true]);

            // Giving the line up ends it, with the page closed.
            choose_line_over_pages(&app, false).await;
            settle().await;
            assert!(!line());
            assert_eq!(told(), [true, false]);
            choose_line_over_pages(&app, true).await;
            settle().await;
            assert!(line());
            assert_eq!(told(), [true, false, true]);
        })
        .await;
    }

    #[tokio::test]
    async fn a_line_switched_off_in_the_settings_is_no_reason_to_look() {
        let app = app();
        // The plugin's switch on and the setting off: an earlier azmusic
        // looked for every song then, and showed it on the page only.
        set_how(&app, FloatingLyrics::Off).await;
        let reading = watch::Sender::new(false);
        beside_the_plugin(&app, true, &reading, async |looks| {
            settle().await;
            let told = || looks.lock().expect("not poisoned").clone();
            assert!(told().is_empty());
            set_how(&app, FloatingLyrics::Line).await;
            settle().await;
            assert_eq!(told(), [true]);
            set_how(&app, FloatingLyrics::Off).await;
            settle().await;
            assert_eq!(told(), [true, false]);
        })
        .await;
    }

    #[tokio::test]
    async fn a_page_closed_before_the_plugin_answers_is_not_forgotten() {
        let app = app();
        let plugin = running("lyrics-overlay", LYRICS_ROLE, true);
        send(&app, Command::SetPlugins(vec![plugin])).await;
        let drawn = |look| vec![toggle(OVER_PAGES, false), toggle(LOOK, look)];
        let bar = PluginSlot::PlayerBar;
        draws(&app, "lyrics-overlay", bar, drawn(false)).await;
        let mut events = app.subscribe();
        let reading = watch::Sender::new(false);
        let check = async {
            let mut told = async || {
                settle().await;
                let mut heard = Vec::new();
                while let Ok(event) = events.try_recv() {
                    if let Event::PluginAction { value, .. } = event {
                        heard.push(value.expect("a switch has a value"));
                    }
                }
                heard
            };
            reading.send_replace(true);
            assert_eq!(told().await, ["true"]);
            // The plugin is busy and still draws what it was before.
            reading.send_replace(false);
            assert_eq!(told().await, ["false"]);
            // It comes round to the first of the two.
            draws(&app, "lyrics-overlay", bar, drawn(true)).await;
            assert_eq!(told().await, ["false"]);
            draws(&app, "lyrics-overlay", bar, drawn(false)).await;
            assert_eq!(told().await, Vec::<String>::new());

            // One that was started again is told afresh.
            reading.send_replace(true);
            draws(&app, "lyrics-overlay", bar, drawn(true)).await;
            let _ = told().await;
            send(&app, Command::SetPlugins(Vec::new())).await;
            let again = running("lyrics-overlay", LYRICS_ROLE, true);
            send(&app, Command::SetPlugins(vec![again])).await;
            draws(&app, "lyrics-overlay", bar, drawn(false)).await;
            assert_eq!(told().await, ["true"]);
        };
        tokio::select! {
            () = work_the_lyrics(&app, reading.subscribe()) => panic!("nobody works the plugin"),
            () = check => {}
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_plugin_that_missed_the_word_is_told_again() {
        let app = app();
        let plugin = running("lyrics-overlay", LYRICS_ROLE, true);
        send(&app, Command::SetPlugins(vec![plugin])).await;
        let drawn = |look| vec![toggle(OVER_PAGES, false), toggle(LOOK, look)];
        let bar = PluginSlot::PlayerBar;
        // It looks, and nobody is reading: the word to stop is lost.
        draws(&app, "lyrics-overlay", bar, drawn(true)).await;
        let mut events = app.subscribe();
        let reading = watch::Sender::new(false);
        let check = async {
            let mut told = async |wait| {
                tokio::time::sleep(wait).await;
                let mut heard = Vec::new();
                while let Ok(event) = events.try_recv() {
                    if let Event::PluginAction { value, .. } = event {
                        heard.push(value.expect("a switch has a value"));
                    }
                }
                heard
            };
            let moment = Duration::from_millis(1);
            assert_eq!(told(moment).await, ["false"]);
            assert_eq!(told(ANSWER / 2).await, Vec::<String>::new());
            assert_eq!(told(ANSWER).await, ["false"]);
            assert_eq!(told(ANSWER).await, ["false"]);
            // Once it has done as it was told, it is left alone.
            draws(&app, "lyrics-overlay", bar, drawn(false)).await;
            assert_eq!(told(ANSWER * 5).await, Vec::<String>::new());
        };
        tokio::select! {
            () = work_the_lyrics(&app, reading.subscribe()) => panic!("nobody works the plugin"),
            () = check => {}
        }
    }

    #[tokio::test]
    async fn without_a_plugin_azmusic_works_the_setting_is_the_choice() {
        let app = app();
        let how = || app.settings().appearance.floating_lyrics;
        assert!(line_over_pages(None, how()));
        choose_line_over_pages(&app, true).await;
        assert_eq!(how(), FloatingLyrics::Line);
        choose_line_over_pages(&app, false).await;
        assert_eq!(how(), FloatingLyrics::Off);
        assert!(!line_over_pages(None, how()));
    }

    #[test]
    fn widgets_become_json_qml_can_read() {
        let lines = PluginWidget::Lines {
            items: vec!["one".into(), "two".into()],
            highlighted: Some(1),
            starts_ms: vec![0, 1500],
        };
        assert_eq!(
            widget_json(&lines),
            json!({
                "kind": "lines", "items": ["one", "two"], "highlighted": 1,
                "starts": [0, 1500],
            })
        );
        let plain = PluginWidget::Lines {
            items: Vec::new(),
            highlighted: None,
            starts_ms: Vec::new(),
        };
        assert_eq!(widget_json(&plain)["highlighted"], json!(-1));
        let button = PluginWidget::Button {
            id: "go".into(),
            label: "Go".into(),
            icon: None,
        };
        assert_eq!(widget_json(&button)["icon"], json!(""));
    }
}
