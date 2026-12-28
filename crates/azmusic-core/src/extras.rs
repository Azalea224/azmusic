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
        /// Where in the track each line begins, in milliseconds: one for
        /// each line, or none at all when the lines have no times. With
        /// them, a press on a line can take the player there.
        starts_ms: Vec<u64>,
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
    /// runs: `player`, `player_control`, `service_lyrics` and
    /// `network:<host>`. The interface puts them into words.
    pub permissions: Vec<String>,
    /// Whether it ships with azmusic.
    pub first_party: bool,
    /// What its manifest says it stands in for: [`LYRICS_ROLE`] or
    /// [`SLEEP_TIMER_ROLE`]. It decides where the interface shows what
    /// the plugin draws, and what
    /// [`App::plugin_offer`](crate::App::plugin_offer) offers.
    pub provides: Vec<String>,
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

/// One music source, as the window lists them: a registered provider
/// and how it stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// The provider's id.
    pub id: azmusic_model::ProviderId,
    /// Its name, for showing.
    pub name: String,
    /// What sort of source it is
    /// ([`Provider::kind`](azmusic_provider::Provider::kind)).
    pub kind: azmusic_provider::SourceKind,
    /// Whether it is switched on.
    pub on: bool,
    /// Whether it is the one the window is showing.
    pub current: bool,
    /// The ways it can be signed in to, the one to offer first at the
    /// front. Empty for a source without accounts.
    pub sign_in: Vec<azmusic_provider::SignInMethod>,
    /// Who is signed in to it, as last heard.
    pub account: azmusic_provider::AuthState,
    /// The folders it plays from, as the settings name them; `None` for
    /// a source that does not play from folders.
    pub folders: Option<Vec<String>>,
    /// The application it asks its service in the name of; `None` for a
    /// source that wants none registered.
    pub application: Option<SourceApplication>,
    /// What the user is to agree to before it is switched on, and whether
    /// they have; `None` for a source with nothing to agree to.
    pub notice: Option<SourceNotice>,
    /// A sentence about how it stands, from whoever looks after it: how
    /// far a look through folders has got, for one. Empty as a rule.
    pub note: String,
    /// What it means to have its audio asked for as the user's account
    /// ([`Provider::account_streams`](azmusic_provider::Provider::account_streams)),
    /// which `playback.signed_in_streams` decides. `None` for a source
    /// that asks the same way whatever that says.
    pub account_streams: Option<String>,
    /// What signing in to a server of it takes beside the address, and
    /// whether the password itself is kept
    /// ([`Provider::server_sign_in`](azmusic_provider::Provider::server_sign_in)).
    /// It matters only where `sign_in` lists
    /// [`SignInMethod::Server`](azmusic_provider::SignInMethod::Server).
    pub server: azmusic_provider::ServerSignIn,
    /// The parts its library has, in the order to show them in
    /// ([`Provider::library_sections`](azmusic_provider::Provider::library_sections)).
    /// A part is shown only where the source can also do what the part
    /// needs.
    pub library: Vec<azmusic_provider::LibrarySection>,
    /// What its categories are, in a word or two, where they are not
    /// the moods and genres of a music service
    /// ([`Provider::categories_name`](azmusic_provider::Provider::categories_name)).
    pub categories: Option<String>,
}

/// What a source wants the user to agree to before it is switched on at
/// all ([`Provider::notice`](azmusic_provider::Provider::notice)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceNotice {
    /// Its words, to be shown as they are and given back unchanged in
    /// [`Command::AgreeToSource`](crate::Command::AgreeToSource).
    pub words: String,
    /// Whether the user has agreed to these very words. Until then the
    /// source is off and is asked nothing.
    pub agreed: bool,
}

/// The application a source asks its service in the name of, and how that
/// stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceApplication {
    /// The id the user named. Empty when they named none.
    pub id: String,
    /// What the provider says about it: whether one came with azmusic,
    /// and how to register one.
    pub about: azmusic_provider::Application,
}

/// The role of the plugin the lyrics come from, in a manifest's `provides`.
pub const LYRICS_ROLE: &str = "lyrics";

/// The role of a plugin that pauses the music after a while, in a
/// manifest's `provides`: what it shows in [`PluginSlot::Sidebar`] is
/// opened from the player bar's menu, and is not in the sidebar.
pub const SLEEP_TIMER_ROLE: &str = "sleep-timer";

/// The plugin to offer the user for `role`, where what it would show is
/// missing: the first one that ships with azmusic, says it provides the
/// role and is not running.
///
/// Only a plugin that ships with azmusic is ever offered. One the user
/// installed may name a role too, and gets nothing for it before it is
/// switched on: an offer in the window is azmusic's own word. There is no
/// offer either for a role the user said not to offer again
/// (`declined`), or of a plugin that is off and cannot be run at all. One
/// that is on and not running is still returned, since the user is owed
/// the reason where they looked for what it shows.
pub(crate) fn offered<'a>(
    plugins: &'a [PluginInfo],
    declined: &[String],
    role: &str,
) -> Option<&'a PluginInfo> {
    if declined.iter().any(|other| other == role) {
        return None;
    }
    plugins.iter().find(|plugin| {
        plugin.first_party
            && plugin.provides.iter().any(|other| other == role)
            && !plugin.running
            && (plugin.enabled || plugin.error.is_none())
    })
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

#[cfg(test)]
mod tests {
    use super::*;

    fn lyrics() -> PluginInfo {
        PluginInfo {
            id: "lyrics-overlay".into(),
            first_party: true,
            provides: vec![LYRICS_ROLE.into()],
            ..PluginInfo::default()
        }
    }

    #[test]
    fn a_shipped_plugin_that_is_off_is_offered_for_its_role() {
        let timer = PluginInfo {
            id: "sleep-timer".into(),
            first_party: true,
            ..PluginInfo::default()
        };
        let plugins = [timer, lyrics()];
        let offer = offered(&plugins, &[], LYRICS_ROLE).expect("there is an offer");
        assert_eq!(offer.id, "lyrics-overlay");
        assert_eq!(offered(&plugins, &[], "scrobbling"), None);
    }

    #[test]
    fn a_plugin_the_user_installed_is_never_offered() {
        let theirs = PluginInfo {
            first_party: false,
            ..lyrics()
        };
        assert_eq!(offered(&[theirs], &[], LYRICS_ROLE), None);
    }

    #[test]
    fn nothing_is_offered_once_it_runs_or_was_declined() {
        let running = PluginInfo {
            enabled: true,
            running: true,
            ..lyrics()
        };
        assert_eq!(offered(&[running], &[], LYRICS_ROLE), None);
        assert_eq!(
            offered(&[lyrics()], &[LYRICS_ROLE.to_owned()], LYRICS_ROLE),
            None
        );
        // Declining one role says nothing about another.
        assert!(offered(&[lyrics()], &["scrobbling".to_owned()], LYRICS_ROLE).is_some());
    }

    #[test]
    fn a_plugin_that_is_on_and_not_running_still_has_its_say() {
        let broken = PluginInfo {
            error: Some("Its file plugin.wasm is missing.".into()),
            ..lyrics()
        };
        // Off and unable to run: there is nothing to switch on.
        assert_eq!(
            offered(std::slice::from_ref(&broken), &[], LYRICS_ROLE),
            None
        );
        let stopped = PluginInfo {
            enabled: true,
            ..broken
        };
        assert!(offered(std::slice::from_ref(&stopped), &[], LYRICS_ROLE).is_some());
        let waiting = PluginInfo {
            enabled: true,
            needs_approval: true,
            ..lyrics()
        };
        assert!(offered(&[waiting], &[], LYRICS_ROLE).is_some());
    }
}
