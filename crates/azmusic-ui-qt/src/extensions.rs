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
use std::time::Duration;

use azmusic_core::{
    App, Command, Event, LYRICS_ROLE, PluginInfo, PluginSlot, PluginWidget, UpdateState,
};
use cxx_qt::Threading;
use cxx_qt_lib::QString;
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;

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
        /// Every property is JSON text. `list` is an array of plugins, each
        /// with `id`, `name`, `version`, `description`, `asks` (what it
        /// wants to be allowed, in words), `firstParty`, `enabled`,
        /// `running`, `needsApproval` and `error`. `playerBar`, `sidebar`,
        /// `overlay` and `settings` are arrays, one entry for each plugin
        /// showing something in that place, with `plugin`, `name` and
        /// `widgets`.
        ///
        /// `lyricsOffer` is the plugin to offer where the lyrics would
        /// be, as one entry of `list` with a `role` to decline it by, or
        /// empty text when there is nothing to offer: the lyrics plugin
        /// that ships with azmusic while it is not running, unless the
        /// user turned the offer down for good.
        #[qobject]
        #[qml_element = "Plugins"]
        #[qml_singleton]
        #[qproperty(QString, list)]
        #[qproperty(QString, player_bar, cxx_name = "playerBar")]
        #[qproperty(QString, sidebar)]
        #[qproperty(QString, overlay)]
        #[qproperty(QString, settings)]
        #[qproperty(QString, lyrics_offer, cxx_name = "lyricsOffer")]
        type Plugins = super::PluginsRust;

        /// Switches a plugin on or off. Switching it on agrees to what it
        /// asks for.
        #[qinvokable]
        #[cxx_name = "setEnabled"]
        fn set_enabled(self: Pin<&mut Plugins>, id: &QString, on: bool);

        /// The user used a widget: `value` is empty for a button.
        #[qinvokable]
        fn act(self: Pin<&mut Plugins>, plugin: &QString, widget: &QString, value: &QString);

        /// Switches on a plugin that was offered where what it shows
        /// would be, which agrees to what it asks for as `setEnabled`
        /// does, and has it show that once it runs: the user asked for it
        /// there, and the plugin's own switch starts off.
        #[qinvokable]
        #[cxx_name = "acceptOffer"]
        fn accept_offer(self: Pin<&mut Plugins>, id: &QString);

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
    lyrics_offer: QString,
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
            lyrics_offer: QString::default(),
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

/// How long a plugin switched on from an offer is waited for to draw its
/// switch. Starting one takes a second or two; after this long the user
/// has moved on, and a layer of lyrics would come out of nowhere.
const SWITCH_WAIT: Duration = Duration::from_secs(30);

/// The first switch among `widgets`: its id, and whether it is on. For the
/// lyrics plugin that is the "Lyrics" switch in the player bar, which
/// decides whether its layer shows.
fn first_switch(widgets: &[PluginWidget]) -> Option<(&str, bool)> {
    widgets.iter().find_map(|widget| match widget {
        PluginWidget::Toggle { id, on, .. } => Some((id.as_str(), *on)),
        _ => None,
    })
}

/// Switches `id` on, then waits for it to draw a switch in the player bar
/// and flips that on if it is off. Gives up when the plugin is switched
/// off again, or draws no switch in time.
async fn switch_on_and_show(app: &App, id: String, wait: Duration) {
    // Listening starts before anything can change.
    let mut events = app.subscribe();
    let command = Command::SetPluginEnabled {
        id: id.clone(),
        enabled: true,
    };
    if let Err(error) = app.dispatch(command).await {
        tracing::warn!(%error, "the request could not be passed on");
        return;
    }
    let switch = tokio::time::timeout(wait, async {
        loop {
            if !app.settings().plugins.enabled.contains(&id) {
                return None;
            }
            let drawn = app.plugin_widgets(PluginSlot::PlayerBar);
            let widgets = drawn.iter().find(|(plugin, _)| *plugin == id);
            if let Some((switch, on)) = widgets.and_then(|(_, widgets)| first_switch(widgets)) {
                return (!on).then(|| switch.to_owned());
            }
            loop {
                match events.recv().await {
                    Ok(
                        Event::PluginWidgetsChanged(PluginSlot::PlayerBar) | Event::SettingsChanged,
                    )
                    | Err(RecvError::Lagged(_)) => break,
                    Ok(_) => {}
                    Err(RecvError::Closed) => return None,
                }
            }
        }
    })
    .await;
    if let Ok(Some(widget)) = switch {
        let command = Command::PluginAction {
            plugin: id,
            widget,
            value: Some("true".to_owned()),
        };
        if let Err(error) = app.dispatch(command).await {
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

fn slot_json(app: &App, slot: PluginSlot) -> String {
    let plugins = app.plugins();
    let entries: Vec<Value> = app
        .plugin_widgets(slot)
        .into_iter()
        .map(|(id, widgets)| {
            let plugin = plugins.iter().find(|plugin| plugin.id == id);
            let name = plugin.map_or_else(|| id.clone(), |plugin| plugin.name.clone());
            // What the plugin says it is for ("lyrics"), so that what it
            // shows can be called by that and not by the plugin's name.
            let provides = plugin.map(|plugin| plugin.provides.clone());
            json!({
                "plugin": id,
                "name": name,
                "provides": provides.unwrap_or_default(),
                "widgets": widgets.iter().map(widget_json).collect::<Vec<_>>(),
            })
        })
        .collect();
    Value::Array(entries).to_string()
}

impl qobject::Plugins {
    fn show_slot(self: Pin<&mut Self>, slot: PluginSlot, json: String) {
        let json = QString::from(json);
        match slot {
            PluginSlot::PlayerBar => self.set_player_bar(json),
            PluginSlot::Sidebar => self.set_sidebar(json),
            PluginSlot::Overlay => self.set_overlay(json),
            PluginSlot::Settings => self.set_settings(json),
        }
    }

    fn show_offer(self: Pin<&mut Self>, app: &App) {
        let offer = app.plugin_offer(LYRICS_ROLE);
        self.set_lyrics_offer(QString::from(offer_json(offer.as_ref(), LYRICS_ROLE)));
    }

    fn show_everything(mut self: Pin<&mut Self>, app: &App) {
        self.as_mut()
            .set_list(QString::from(plugins_json(&app.plugins())));
        self.as_mut().show_offer(app);
        for slot in PluginSlot::ALL {
            self.as_mut().show_slot(slot, slot_json(app, slot));
        }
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
    pub fn accept_offer(self: Pin<&mut Self>, id: &QString) {
        if let Some(context) = context::get() {
            let id = id.to_string();
            context
                .runtime
                .spawn(switch_on_and_show(&context.app, id, SWITCH_WAIT));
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
        context.runtime.spawn(async move {
            loop {
                let queued = match events.recv().await {
                    Ok(Event::PluginWidgetsChanged(slot)) => {
                        let json = slot_json(&context.app, slot);
                        qt_thread.queue(move |plugins| plugins.show_slot(slot, json))
                    }
                    // The settings hold which plugins are switched on; the
                    // host's own word on it follows a moment later.
                    Ok(Event::PluginsChanged) | Err(RecvError::Lagged(_)) => {
                        qt_thread.queue(|plugins| plugins.show_everything(&context.app))
                    }
                    // An offer turned down is kept in the settings.
                    Ok(Event::SettingsChanged) => {
                        qt_thread.queue(|plugins| plugins.show_offer(&context.app))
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

    #[test]
    fn the_first_switch_is_the_one_an_accepted_offer_flips() {
        let text = PluginWidget::Text("Lyrics".into());
        let switch = |id: &str, on| PluginWidget::Toggle {
            id: id.into(),
            label: "Lyrics".into(),
            on,
        };
        assert_eq!(first_switch(std::slice::from_ref(&text)), None);
        assert_eq!(
            first_switch(&[text, switch("visible", false), switch("other", true)]),
            Some(("visible", false))
        );
        assert_eq!(
            first_switch(&[switch("visible", true)]),
            Some(("visible", true))
        );
    }

    /// An application with one plugin the host has said is running, and
    /// what it would hear from the interface.
    async fn app_with_a_running_plugin() -> (App, tokio::sync::broadcast::Receiver<Event>) {
        use azmusic_provider::Provider;
        let provider = azmusic_provider::testkit::FakeProvider::new();
        let app = App::new(
            [std::sync::Arc::new(provider) as std::sync::Arc<dyn Provider>],
            std::sync::Arc::new(azmusic_audio::NullEngine::new()),
        );
        let running = PluginInfo {
            id: "lyrics-overlay".into(),
            enabled: true,
            running: true,
            ..PluginInfo::default()
        };
        app.dispatch(Command::SetPlugins(vec![running]))
            .await
            .expect("the list is taken");
        let events = app.subscribe();
        (app, events)
    }

    #[tokio::test]
    async fn a_page_is_told_what_its_plugin_is_for() {
        let (app, _events) = app_with_a_running_plugin().await;
        let lyrics = PluginInfo {
            id: "lyrics-overlay".into(),
            name: "Lyrics Overlay".into(),
            provides: vec!["lyrics".into()],
            enabled: true,
            running: true,
            ..PluginInfo::default()
        };
        app.dispatch(Command::SetPlugins(vec![lyrics]))
            .await
            .expect("the list is taken");
        app.dispatch(Command::SetPluginWidgets {
            plugin: "lyrics-overlay".into(),
            slot: PluginSlot::Overlay,
            widgets: vec![PluginWidget::Text("Looking for lyrics…".into())],
        })
        .await
        .expect("drawn");

        let shown: Value =
            serde_json::from_str(&slot_json(&app, PluginSlot::Overlay)).expect("it is JSON");
        // The window calls the page "Lyrics" by this, not by the name.
        assert_eq!(shown[0]["provides"], json!(["lyrics"]));
        assert_eq!(shown[0]["name"], json!("Lyrics Overlay"));
        assert_eq!(shown[0]["widgets"][0]["text"], json!("Looking for lyrics…"));
    }

    fn draws_switch(on: bool) -> Command {
        Command::SetPluginWidgets {
            plugin: "lyrics-overlay".into(),
            slot: PluginSlot::PlayerBar,
            widgets: vec![PluginWidget::Toggle {
                id: "visible".into(),
                label: "Lyrics".into(),
                on,
            }],
        }
    }

    /// What the plugin was told the user did, of all that was sent.
    fn actions(events: &mut tokio::sync::broadcast::Receiver<Event>) -> Vec<Event> {
        let mut heard = Vec::new();
        while let Ok(event) = events.try_recv() {
            if matches!(event, Event::PluginAction { .. }) {
                heard.push(event);
            }
        }
        heard
    }

    #[tokio::test]
    async fn an_accepted_offer_switches_the_plugin_on_and_then_its_switch() {
        let (app, mut events) = app_with_a_running_plugin().await;
        let accepted = switch_on_and_show(&app, "lyrics-overlay".into(), Duration::from_secs(20));
        // The plugin draws its switch a moment after it was switched on.
        let plugin = async {
            tokio::time::sleep(Duration::from_millis(30)).await;
            app.dispatch(draws_switch(false)).await.expect("drawn");
        };
        tokio::join!(accepted, plugin);

        assert_eq!(app.settings().plugins.enabled, ["lyrics-overlay"]);
        assert_eq!(
            actions(&mut events),
            [Event::PluginAction {
                plugin: "lyrics-overlay".into(),
                widget: "visible".into(),
                value: Some("true".into()),
            }]
        );
    }

    #[tokio::test]
    async fn an_accepted_offer_leaves_alone_a_switch_that_is_on_or_never_drawn() {
        let (app, mut events) = app_with_a_running_plugin().await;
        app.dispatch(draws_switch(true)).await.expect("drawn");
        switch_on_and_show(&app, "lyrics-overlay".into(), Duration::from_secs(20)).await;
        assert!(actions(&mut events).is_empty(), "it was on already");

        // No switch at all: the wait ends by itself and nothing is sent.
        app.dispatch(Command::SetPluginWidgets {
            plugin: "lyrics-overlay".into(),
            slot: PluginSlot::PlayerBar,
            widgets: Vec::new(),
        })
        .await
        .expect("taken away");
        switch_on_and_show(&app, "lyrics-overlay".into(), Duration::from_millis(40)).await;
        assert!(actions(&mut events).is_empty());

        // Switched off again while it was waited for: the wait is over.
        let accepted = switch_on_and_show(&app, "lyrics-overlay".into(), Duration::from_secs(20));
        let user = async {
            tokio::time::sleep(Duration::from_millis(30)).await;
            let off = Command::SetPluginEnabled {
                id: "lyrics-overlay".into(),
                enabled: false,
            };
            app.dispatch(off).await.expect("switched off");
        };
        tokio::join!(accepted, user);
        app.dispatch(draws_switch(false)).await.expect("drawn");
        assert!(actions(&mut events).is_empty());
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
