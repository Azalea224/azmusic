// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the core keeps on behalf of clients that have no window: the
//! plugins the plugin host found and what they want shown, how far an
//! update of the application has got, and how showing the song on Discord
//! stands.
//!
//! The core runs no plugin, downloads nothing and talks to no Discord. The
//! plugin host, the updater and the Discord presence are clients of the
//! [`App`](crate::App) like any other; they tell the core what is so, and
//! the interface reads it from there.

/// A place in the window where a plugin may have widgets drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PluginSlot {
    /// Beside the controls of the player bar.
    PlayerBar,
    /// A panel in the sidebar.
    Sidebar,
    /// A layer over the page on show, such as lyrics.
    Overlay,
    /// The plugin's part of the settings.
    Settings,
}

impl PluginSlot {
    /// Every slot.
    pub const ALL: [Self; 4] = [
        Self::PlayerBar,
        Self::Sidebar,
        Self::Overlay,
        Self::Settings,
    ];
}

/// One thing a plugin asked to have drawn. The interface draws it in the
/// user's theme; a plugin never draws. An `id` comes back in
/// [`Command::PluginAction`](crate::Command::PluginAction) when the user
/// uses the widget.
#[derive(Debug, Clone, PartialEq)]
pub enum PluginWidget {
    /// A line of text.
    Text(String),
    /// A button.
    Button {
        /// Echoed back when pressed.
        id: String,
        /// The words on it.
        label: String,
        /// The name of an icon, when the plugin gave one.
        icon: Option<String>,
    },
    /// A switch. Its action carries `"true"` or `"false"`.
    Toggle {
        /// Echoed back when switched.
        id: String,
        /// The words beside it.
        label: String,
        /// Whether it is on.
        on: bool,
    },
    /// A slider. Its action carries the new value as a number.
    Slider {
        /// Echoed back when moved.
        id: String,
        /// The words beside it.
        label: String,
        /// The least it can be set to.
        min: f32,
        /// The most.
        max: f32,
        /// Where it stands.
        value: f32,
    },
    /// Lines of text one under another, one of which may stand out.
    Lines {
        /// The lines, first at the top.
        items: Vec<String>,
        /// Which line stands out, counted from 0.
        highlighted: Option<u32>,
    },
}

/// A plugin the host found, and how it is doing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PluginInfo {
    /// The id from its manifest.
    pub id: String,
    /// The name to show.
    pub name: String,
    /// Its own version.
    pub version: String,
    /// One line about it.
    pub description: String,
    /// What it asks to be allowed, as keys that stay the same between
    /// runs: `player`, `player_control` and `network:<host>`. The interface
    /// puts them into words.
    pub permissions: Vec<String>,
    /// Whether it ships with azmusic.
    pub first_party: bool,
    /// Whether the user switched it on.
    pub enabled: bool,
    /// Whether it is running now.
    pub running: bool,
    /// Switched on, but it asks for more than the user agreed to when
    /// they did so; it stays stopped until they switch it on again.
    pub needs_approval: bool,
    /// Why it cannot be loaded or stopped running, in words for the user.
    pub error: Option<String>,
}

/// How far an update of the application has got. Only the AppImage updates
/// itself; a packaged azmusic is updated by the system.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum UpdateState {
    /// This azmusic does not update itself.
    #[default]
    Unsupported,
    /// Nothing is known to be newer. `checked` says whether anyone has
    /// looked since azmusic started.
    Idle {
        /// Whether a check has finished.
        checked: bool,
    },
    /// Looking for a newer version.
    Checking,
    /// A newer version is out and has not been fetched.
    Available {
        /// Its version, without a leading `v`.
        version: String,
        /// A page describing it.
        notes_url: String,
    },
    /// The newer version is being fetched.
    Downloading {
        /// Its version.
        version: String,
        /// How much has arrived, 0.0 to 1.0.
        progress: f32,
    },
    /// The newer version is in place and runs from the next start.
    Ready {
        /// Its version.
        version: String,
    },
    /// Looking or fetching failed. The words are for the user.
    Failed(String),
}

/// How showing the song on Discord stands. The presence task says; the
/// core only keeps it for the settings to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiscordState {
    /// This azmusic cannot show anything on Discord, whatever the
    /// settings say. The words say why, for the user; they are empty
    /// until the presence task has said anything.
    Unavailable(String),
    /// Switched off.
    Off,
    /// Switched on, with nothing playing yet. Discord is looked for once
    /// something plays.
    Waiting,
    /// Looking for a running Discord.
    Searching,
    /// Talking to Discord.
    Connected,
    /// Discord was found and would not have it. The words are for the
    /// user.
    Failed(String),
}

impl Default for DiscordState {
    fn default() -> Self {
        Self::Unavailable(String::new())
    }
}
