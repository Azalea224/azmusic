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

use azmusic_core::{App, Command, Event, PluginInfo, PluginSlot, PluginWidget, UpdateState};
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
        #[qobject]
        #[qml_element = "Plugins"]
        #[qml_singleton]
        #[qproperty(QString, list)]
        #[qproperty(QString, player_bar, cxx_name = "playerBar")]
        #[qproperty(QString, sidebar)]
        #[qproperty(QString, overlay)]
        #[qproperty(QString, settings)]
        type Plugins = super::PluginsRust;

        /// Switches a plugin on or off. Switching it on agrees to what it
        /// asks for.
        #[qinvokable]
        #[cxx_name = "setEnabled"]
        fn set_enabled(self: Pin<&mut Plugins>, id: &QString, on: bool);

        /// The user used a widget: `value` is empty for a button.
        #[qinvokable]
        fn act(self: Pin<&mut Plugins>, plugin: &QString, widget: &QString, value: &QString);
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
        }
    }
}

/// What a plugin asks to be allowed, in words.
fn in_words(permission: &str) -> String {
    match permission {
        "player" => "See what is playing".to_owned(),
        "player_control" => "Play, pause, skip, seek and change the volume and speed".to_owned(),
        other => match other.strip_prefix("network:") {
            Some(host) => format!("Send requests to {host}"),
            None => other.to_owned(),
        },
    }
}

fn plugins_json(plugins: &[PluginInfo]) -> String {
    let list: Vec<Value> = plugins
        .iter()
        .map(|plugin| {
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
        })
        .collect();
    Value::Array(list).to_string()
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
        PluginWidget::Lines { items, highlighted } => json!({
            "kind": "lines", "items": items,
            "highlighted": highlighted.map_or(-1, i64::from),
        }),
    }
}

fn slot_json(app: &App, slot: PluginSlot) -> String {
    let plugins = app.plugins();
    let entries: Vec<Value> = app
        .plugin_widgets(slot)
        .into_iter()
        .map(|(id, widgets)| {
            let name = plugins
                .iter()
                .find(|plugin| plugin.id == id)
                .map_or_else(|| id.clone(), |plugin| plugin.name.clone());
            json!({
                "plugin": id,
                "name": name,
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

    fn show_everything(mut self: Pin<&mut Self>, app: &App) {
        self.as_mut()
            .set_list(QString::from(plugins_json(&app.plugins())));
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
        assert_eq!(in_words("something-new"), "something-new");
    }

    #[test]
    fn widgets_become_json_qml_can_read() {
        let lines = PluginWidget::Lines {
            items: vec!["one".into(), "two".into()],
            highlighted: Some(1),
        };
        assert_eq!(
            widget_json(&lines),
            json!({ "kind": "lines", "items": ["one", "two"], "highlighted": 1 })
        );
        let plain = PluginWidget::Lines {
            items: Vec::new(),
            highlighted: None,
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
