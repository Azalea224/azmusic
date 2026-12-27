// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The tray icon.
//!
//! A [StatusNotifierItem], which is what KDE Plasma, most Wayland bars and
//! GNOME's AppIndicator extension show. Clicking it shows or hides the
//! window; its menu shows the window, plays and pauses, skips and quits.
//!
//! Like every integration this is a client of the App API. It also tells
//! the core whether an icon is on show ([`Command::SetTrayPresent`]),
//! because that is what makes it safe for the window to hide instead of
//! closing: with no tray there would be nothing to bring it back from.
//!
//! Known limit: "on show" means the desktop has a service that collects
//! tray icons and that this service says somebody shows them. KDE Plasma
//! and GNOME's extension always say so, whether a tray is on a panel or
//! not. Starting azmusic again, or the desktop's own media controls, still
//! bring the window back.
//!
//! [StatusNotifierItem]: https://www.freedesktop.org/wiki/Specifications/StatusNotifierItem/

use std::path::{Path, PathBuf};
use std::time::Duration;

use azmusic_core::{App, Command, Event, PlayerSnapshot, PlayerStatus};
use ksni::menu::StandardItem;
use ksni::{MenuItem, ToolTip, TrayMethods};
use tokio::runtime::Handle;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::mpsc;

/// An icon nearly every icon theme has, for when the application's own is
/// not installed, as in a build run from the source tree.
const FALLBACK_ICON: &str = "audio-x-generic";

/// How long to wait before each further try, where the desktop's tray
/// service was there and answered with an error, as one does that is just
/// ending. Then no more is made of it: nothing may wake azmusic for ever.
const TRY_AGAIN_AFTER: [Duration; 3] = [
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(15),
];

/// What the tray shows that the core does not know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayOptions {
    /// The application's id, which names the icon to the desktop.
    pub id: String,
    /// The application's name, shown beside or under the icon.
    pub title: String,
    /// The name of the icon in the desktop's icon theme. See [`icon_name`].
    pub icon: String,
}

/// Why there is no tray icon.
#[derive(Debug, thiserror::Error)]
#[error("the tray icon could not be set up: {0}")]
pub struct TrayError(#[from] ksni::Error);

/// The icon name to give the desktop: the application's own when an icon
/// of that name is installed for the current user or the system, and a
/// generic audio icon otherwise.
pub fn icon_name(app_id: &str) -> String {
    let home_data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")));
    let system = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|dirs| !dirs.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".to_owned());
    let dirs: Vec<PathBuf> = home_data
        .into_iter()
        .chain(system.split(':').map(PathBuf::from))
        .collect();
    if has_icon(app_id, &dirs) {
        app_id.to_owned()
    } else {
        FALLBACK_ICON.to_owned()
    }
}

/// Whether one of the data directories holds an application icon named
/// `app_id` in the theme every other theme falls back to.
fn has_icon(app_id: &str, data_dirs: &[PathBuf]) -> bool {
    data_dirs.iter().any(|dir| {
        let sizes = match std::fs::read_dir(dir.join("icons/hicolor")) {
            Ok(sizes) => sizes,
            Err(_) => return false,
        };
        sizes.flatten().any(|size| {
            ["svg", "png"]
                .iter()
                .any(|kind| is_file(&size.path().join(format!("apps/{app_id}.{kind}"))))
        })
    })
}

fn is_file(path: &Path) -> bool {
    path.is_file()
}

/// What the icon's menu and tooltip are drawn from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct View {
    /// Whether music is playing, or about to: the menu then offers Pause.
    playing: bool,
    /// Whether there is anything to play, pause or skip.
    has_queue: bool,
    /// `Title - Artist` of the current track.
    now_playing: Option<String>,
}

impl View {
    fn of(snapshot: &PlayerSnapshot) -> Self {
        Self {
            playing: matches!(
                snapshot.status,
                PlayerStatus::Playing | PlayerStatus::Loading
            ),
            has_queue: snapshot.queue_len > 0,
            now_playing: snapshot.track.as_ref().map(|track| {
                let artists = track.artist_line();
                if artists.is_empty() {
                    track.title.clone()
                } else {
                    format!("{} - {artists}", track.title)
                }
            }),
        }
    }

    /// The menu, as labels with whether each can be chosen and what it
    /// does. `None` is a separator.
    fn menu(&self, title: &str) -> Vec<Option<(String, bool, Command)>> {
        let toggle = if self.playing { "Pause" } else { "Play" };
        vec![
            Some((format!("Show {title}"), true, Command::ShowWindow(None))),
            None,
            Some((toggle.to_owned(), self.has_queue, Command::TogglePlayPause)),
            Some(("Next".to_owned(), self.has_queue, Command::Next)),
            Some(("Previous".to_owned(), self.has_queue, Command::Previous)),
            None,
            Some(("Settings".to_owned(), true, Command::ShowSettings)),
            Some(("Quit".to_owned(), true, Command::Quit)),
        ]
    }
}

/// The icon as the tray library sees it.
struct Icon {
    app: App,
    runtime: Handle,
    options: TrayOptions,
    view: View,
    /// Tells [`run`] when the desktop's tray service comes and goes.
    presence: mpsc::UnboundedSender<bool>,
}

impl Icon {
    /// Sends a command to the core. The tray library calls from its own
    /// task and expects an answer at once, so the command runs separately.
    fn send(&self, command: Command) {
        let app = self.app.clone();
        self.runtime.spawn(async move {
            // Failures reach the window as an `Event::Error` from the core.
            if let Err(error) = app.dispatch(command).await {
                tracing::debug!(%error, "a tray command failed");
            }
        });
    }
}

impl ksni::Tray for Icon {
    fn id(&self) -> String {
        self.options.id.clone()
    }

    fn title(&self) -> String {
        self.options.title.clone()
    }

    fn icon_name(&self) -> String {
        self.options.icon.clone()
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: self.options.title.clone(),
            description: self
                .view
                .now_playing
                .clone()
                .unwrap_or_else(|| "Nothing playing".to_owned()),
            ..ToolTip::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32, _token: Option<String>) {
        self.send(Command::ToggleWindow);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        self.view
            .menu(&self.options.title)
            .into_iter()
            .map(|entry| match entry {
                Some((label, enabled, command)) => StandardItem {
                    label,
                    enabled,
                    activate: Box::new(move |icon: &mut Self, _token| {
                        icon.send(command.clone());
                    }),
                    ..StandardItem::default()
                }
                .into(),
                None => MenuItem::Separator,
            })
            .collect()
    }

    fn tray_available(&self) {
        let _ = self.presence.send(true);
    }

    fn tray_unavailable(&self, reason: ksni::Error) -> bool {
        tracing::info!(error = %reason, "the desktop has no tray for now");
        let _ = self.presence.send(false);
        // Stay around: a tray that starts later, or comes back, gets the
        // icon then.
        true
    }
}

/// Shows the tray icon and keeps it up to date until the application
/// closes.
///
/// A desktop with no tray is not an error: the icon appears if a tray
/// starts later. Returns an error only when the session bus cannot be used,
/// or the desktop's tray service goes on refusing the icon.
pub async fn run(app: App, options: TrayOptions) -> Result<(), TrayError> {
    let mut events = app.subscribe();
    let (handle, mut presence_changes, mut view) = a_few_times(|| {
        let (presence, presence_changes) = mpsc::unbounded_channel();
        let view = View::of(&app.snapshot());
        let icon = Icon {
            app: app.clone(),
            runtime: Handle::current(),
            options: options.clone(),
            view: view.clone(),
            presence,
        };
        async move {
            // Carry on without a tray service: azmusic may be started at
            // login before the desktop's tray is.
            let handle = icon.assume_sni_available(true).spawn().await?;
            Ok((handle, presence_changes, view))
        }
    })
    .await?;
    // The library reports the tray service as missing while starting up,
    // and says nothing when it is there.
    let mut present = !matches!(presence_changes.try_recv(), Ok(false));
    report(&app, present).await;

    loop {
        tokio::select! {
            event = events.recv() => {
                let snapshot = match event {
                    Ok(Event::Player(snapshot)) => *snapshot,
                    // After missed events, start again from the truth.
                    Ok(Event::QueueChanged) | Err(RecvError::Lagged(_)) => app.snapshot(),
                    Ok(_) => continue,
                    Err(RecvError::Closed) => break,
                };
                let now = View::of(&snapshot);
                if now != view {
                    view = now.clone();
                    if handle.update(|icon| icon.view = now).await.is_none() {
                        break;
                    }
                }
            }
            Some(now) = presence_changes.recv() => {
                if now != present {
                    present = now;
                    report(&app, present).await;
                }
            }
        }
    }
    handle.shutdown().await;
    Ok(())
}

/// Tries to set the icon up, and again after each of the waits in
/// [`TRY_AGAIN_AFTER`] while the bus gives an error.
async fn a_few_times<T, F>(mut set_up: impl FnMut() -> F) -> Result<T, ksni::Error>
where
    F: Future<Output = Result<T, ksni::Error>>,
{
    for wait in TRY_AGAIN_AFTER {
        match set_up().await {
            Err(ksni::Error::Dbus(error)) => {
                tracing::info!(%error, "the tray icon could not be set up yet");
                tokio::time::sleep(wait).await;
            }
            done => return done,
        }
    }
    set_up().await
}

async fn report(app: &App, present: bool) {
    tracing::debug!(present, "tray icon");
    if let Err(error) = app.dispatch(Command::SetTrayPresent(present)).await {
        tracing::warn!(%error, "could not tell the application about the tray");
    }
}

#[cfg(test)]
mod tests {
    use azmusic_core::RepeatMode;
    use azmusic_model::{ArtistRef, Artwork, LikeStatus, Track};

    use super::*;

    fn snapshot(status: PlayerStatus, with_track: bool) -> PlayerSnapshot {
        let track = Track {
            id: "fake:t1".parse().expect("valid id"),
            title: "Paper Lanterns".into(),
            artists: vec![ArtistRef {
                id: None,
                name: "Nadia Rowe".into(),
            }],
            album: None,
            duration: Some(Duration::from_secs(214)),
            artwork: Artwork::default(),
            explicit: false,
            like: LikeStatus::Indifferent,
        };
        PlayerSnapshot {
            status,
            track: with_track.then_some(track),
            position: Duration::ZERO,
            duration: None,
            volume: 1.0,
            speed: 1.0,
            own_player: false,
            live: false,
            queue_index: with_track.then_some(0),
            queue_len: usize::from(with_track),
            repeat: RepeatMode::Off,
            shuffle: false,
        }
    }

    fn labels(view: &View) -> Vec<String> {
        view.menu("azmusic")
            .into_iter()
            .map(|entry| match entry {
                Some((label, true, _)) => label,
                Some((label, false, _)) => format!("({label})"),
                None => "-".to_owned(),
            })
            .collect()
    }

    #[test]
    fn the_menu_follows_the_player() {
        let idle = View::of(&snapshot(PlayerStatus::Stopped, false));
        assert_eq!(idle.now_playing, None);
        assert_eq!(
            labels(&idle),
            [
                "Show azmusic",
                "-",
                "(Play)",
                "(Next)",
                "(Previous)",
                "-",
                "Settings",
                "Quit"
            ]
        );

        let playing = View::of(&snapshot(PlayerStatus::Playing, true));
        assert_eq!(
            playing.now_playing.as_deref(),
            Some("Paper Lanterns - Nadia Rowe")
        );
        assert_eq!(
            labels(&playing),
            [
                "Show azmusic",
                "-",
                "Pause",
                "Next",
                "Previous",
                "-",
                "Settings",
                "Quit"
            ]
        );

        // Still finding the stream: a click should stop it starting.
        let loading = View::of(&snapshot(PlayerStatus::Loading, true));
        assert_eq!(labels(&loading)[2], "Pause");
        let paused = View::of(&snapshot(PlayerStatus::Paused, true));
        assert_eq!(labels(&paused)[2], "Play");
    }

    #[test]
    fn the_menu_entries_send_the_matching_commands() {
        let view = View::of(&snapshot(PlayerStatus::Playing, true));
        let commands: Vec<Command> = view
            .menu("azmusic")
            .into_iter()
            .flatten()
            .map(|(_, _, command)| command)
            .collect();
        assert_eq!(
            commands,
            [
                Command::ShowWindow(None),
                Command::TogglePlayPause,
                Command::Next,
                Command::Previous,
                Command::ShowSettings,
                Command::Quit
            ]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_tray_that_refuses_is_asked_a_few_times_and_no_more() {
        let refusal = || ksni::Error::Dbus(zbus::Error::Failure("ending".into()));
        for (refusals, tries, set_up) in [(0, 1, true), (2, 3, true), (3, 4, true), (99, 4, false)]
        {
            let mut asked = 0;
            let done = a_few_times(|| {
                asked += 1;
                let answer = if asked > refusals {
                    Ok(())
                } else {
                    Err(refusal())
                };
                std::future::ready(answer)
            })
            .await;
            assert_eq!((asked, done.is_ok()), (tries, set_up), "{refusals}");
        }
        // Anything but the bus's own errors is final.
        let mut asked = 0;
        let done = a_few_times(|| {
            asked += 1;
            std::future::ready(Err::<(), _>(ksni::Error::NoHost))
        })
        .await;
        assert!(done.is_err());
        assert_eq!(asked, 1);
    }

    #[test]
    fn finds_an_installed_icon() {
        let root = std::env::temp_dir().join(format!("azmusic-tray-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let apps = root.join("share/icons/hicolor/scalable/apps");
        std::fs::create_dir_all(&apps).expect("creates");
        std::fs::write(apps.join("org.example.Player.svg"), "<svg/>").expect("writes");

        let dirs = [root.join("nowhere"), root.join("share")];
        assert!(has_icon("org.example.Player", &dirs));
        assert!(!has_icon("org.example.Other", &dirs));
        assert!(!has_icon("org.example.Player", &dirs[..1]));
        let _ = std::fs::remove_dir_all(&root);
    }
}
