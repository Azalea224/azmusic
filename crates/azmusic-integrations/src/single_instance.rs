// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! One running azmusic per session.
//!
//! The first launch takes the application's name on the session bus and
//! offers the freedesktop [`org.freedesktop.Application`] interface there.
//! A later launch finds the name taken, asks the running application to
//! show itself (or to open the link it was started with) and exits.
//!
//! The interface is the standard one desktops use for D-Bus activation, so
//! a launcher that speaks it reaches the running application directly.
//!
//! Like every integration this is a client of the App API: a request to
//! show the window becomes [`Command::ShowWindow`], and a link becomes
//! [`Command::OpenLink`].
//!
//! Known limit: on Wayland the compositor decides whether a window asking
//! for attention gets focus. The activation token a launcher hands the
//! second process is not passed on yet, so the window may be marked as
//! wanting attention instead of coming to the front.
//!
//! [`org.freedesktop.Application`]: https://specifications.freedesktop.org/desktop-entry-spec/latest/dbus.html

use std::collections::HashMap;
use std::time::Duration;

use azmusic_core::{App, Command};
use tokio::sync::mpsc;
use zbus::fdo::{self, RequestNameFlags, RequestNameReply};
use zbus::{Connection, OwnedVariant, Variant, interface};

use crate::deep_link;

const INTERFACE: &str = "org.freedesktop.Application";

/// How long a launch waits for the running application to answer before
/// deciding it cannot be reached.
const HAND_OVER_TIMEOUT: Duration = Duration::from_secs(5);

/// How many times to try again when the running application disappears
/// between finding its name taken and asking it something.
const ATTEMPTS: u32 = 3;

/// What a launch wants from the application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Activation {
    /// Show the window.
    Show,
    /// Open these addresses, then show the window. They come from another
    /// program and are untrusted until [`deep_link::parse`] has accepted
    /// them.
    Open(Vec<String>),
}

impl Activation {
    /// What a launch with these command-line arguments asks for.
    pub fn from_args<I, S>(args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        match deep_link::from_args(args) {
            Some(link) => Self::Open(vec![link.into()]),
            None => Self::Show,
        }
    }
}

/// Why the session bus could not be used to find a running azmusic.
#[derive(Debug, thiserror::Error)]
pub enum InstanceError {
    /// The bus is missing or refused the request.
    #[error("the session bus could not be used: {0}")]
    Bus(#[from] zbus::Error),
    /// A running azmusic owns the name but did not answer.
    #[error("the running azmusic did not answer: {0}")]
    HandOver(String),
}

/// How a launch turned out.
#[derive(Debug)]
pub enum Claim {
    /// This process is the application. Keep the value: dropping it gives
    /// the name up.
    Primary(Primary),
    /// azmusic was already running and has been told what this launch
    /// wanted. This process should exit.
    HandedOver,
}

/// The right to be the running azmusic, and the requests later launches
/// have made of it.
#[derive(Debug)]
pub struct Primary {
    // Holds the name for as long as it lives.
    _connection: Connection,
    requests: mpsc::UnboundedReceiver<Activation>,
}

/// Becomes the running azmusic, or hands `activation` to the one that
/// already is.
///
/// `app_id` is the reverse-DNS application id, which is also the bus name.
/// Call it from inside the Tokio runtime, before anything slow: the sooner
/// the name is taken, the smaller the window in which two launches both
/// start.
pub async fn claim(app_id: &str, activation: &Activation) -> Result<Claim, InstanceError> {
    let (sender, requests) = mpsc::unbounded_channel();
    let connection = Connection::session().await?;
    // Served before the name is asked for, so a launch that finds the name
    // taken always finds the object too. Requests wait in the channel until
    // `Primary::run` takes them.
    connection
        .object_server()
        .at(object_path(app_id), Application { requests: sender })
        .await?;

    let mut last_failure = String::new();
    for _ in 0..ATTEMPTS {
        let reply = connection
            .request_name_with_flags(app_id, RequestNameFlags::DO_NOT_QUEUE)
            .await;
        match reply {
            Ok(RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner) => {
                return Ok(Claim::Primary(Primary {
                    _connection: connection,
                    requests,
                }));
            }
            // zbus reports a name that is taken as an error, not as the
            // bus's `Exists` reply; both mean azmusic is running.
            Ok(RequestNameReply::Exists | RequestNameReply::InQueue)
            | Err(zbus::Error::NameTaken) => {
                match hand_over(&connection, app_id, activation).await {
                    Ok(()) => return Ok(Claim::HandedOver),
                    // It may have quit in between; the next request for the
                    // name settles it.
                    Err(failure) => last_failure = failure,
                }
            }
            Err(error) => return Err(error.into()),
        }
    }
    Err(InstanceError::HandOver(last_failure))
}

/// Asks the running application to do what this launch wanted.
async fn hand_over(
    connection: &Connection,
    app_id: &str,
    activation: &Activation,
) -> Result<(), String> {
    let platform_data: HashMap<&str, Variant<'_>> = HashMap::new();
    let path = object_path(app_id);
    let call = async {
        match activation {
            Activation::Show => {
                connection
                    .call_method(
                        Some(app_id),
                        path.as_str(),
                        Some(INTERFACE),
                        "Activate",
                        &(platform_data,),
                    )
                    .await
            }
            Activation::Open(uris) => {
                connection
                    .call_method(
                        Some(app_id),
                        path.as_str(),
                        Some(INTERFACE),
                        "Open",
                        &(uris, platform_data),
                    )
                    .await
            }
        }
    };
    match tokio::time::timeout(HAND_OVER_TIMEOUT, call).await {
        Ok(Ok(_reply)) => Ok(()),
        Ok(Err(error)) => Err(error.to_string()),
        Err(_) => Err(format!(
            "no answer within {} seconds",
            HAND_OVER_TIMEOUT.as_secs()
        )),
    }
}

/// The object path the Application interface lives at: the application id
/// with its dots turned into slashes, as the specification asks.
fn object_path(app_id: &str) -> String {
    format!("/{}", app_id.replace('.', "/").replace('-', "_"))
}

impl Primary {
    /// Carries out what later launches ask for, until the application
    /// closes.
    pub async fn run(mut self, app: App) {
        while let Some(activation) = self.requests.recv().await {
            tracing::debug!(?activation, "another launch handed over to this one");
            if let Err(error) = app.dispatch(Command::ShowWindow).await {
                tracing::warn!(%error, "could not show the window");
            }
            if let Activation::Open(uris) = &activation {
                // One launch opens one thing: the first link that is ours.
                if let Some(link) = uris.iter().find_map(|uri| deep_link::parse(uri)) {
                    open_link(&app, link);
                }
            }
        }
    }
}

/// Asks the core to open a link that [`deep_link::parse`] accepted.
///
/// Opening can take seconds (the track is looked up and its stream found),
/// so it runs in its own task and the next request is not kept waiting. A
/// failure reaches the window as an error from the core.
pub fn open_link(app: &App, link: url::Url) {
    let app = app.clone();
    tokio::spawn(async move {
        tracing::info!(%link, "opening a link");
        if let Err(error) = app.dispatch(Command::OpenLink(link.into())).await {
            tracing::warn!(%error, "could not open the link");
        }
    });
}

/// The D-Bus object later launches talk to.
struct Application {
    requests: mpsc::UnboundedSender<Activation>,
}

impl Application {
    fn request(&self, activation: Activation) {
        // Fails only while the application is closing.
        let _ = self.requests.send(activation);
    }
}

#[interface(name = "org.freedesktop.Application")]
impl Application {
    /// The application was launched again with nothing to open.
    fn activate(&self, _platform_data: HashMap<String, OwnedVariant>) {
        self.request(Activation::Show);
    }

    /// The application was launched again with addresses to open.
    fn open(&self, uris: Vec<String>, _platform_data: HashMap<String, OwnedVariant>) {
        self.request(Activation::Open(uris));
    }

    /// One of the desktop file's actions was chosen. azmusic declares none.
    fn activate_action(
        &self,
        action_name: String,
        _parameter: Vec<OwnedVariant>,
        _platform_data: HashMap<String, OwnedVariant>,
    ) -> fdo::Result<()> {
        Err(fdo::Error::NotSupported(format!(
            "azmusic has no action named {action_name}"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_object_path_follows_the_application_id() {
        assert_eq!(
            object_path("io.github.azalea224.azmusic"),
            "/io/github/azalea224/azmusic"
        );
        // A hyphen is legal in a bus name and not in an object path.
        assert_eq!(object_path("org.example.my-app"), "/org/example/my_app");
    }

    #[test]
    fn a_launch_with_a_link_asks_to_open_it() {
        let link = "https://music.youtube.com/watch?v=dQw4w9WgXcQ";
        assert_eq!(
            Activation::from_args(["--demo", link]),
            Activation::Open(vec![link.to_owned()])
        );
        // The wrapped forms are handed over as the address they point at.
        assert_eq!(
            Activation::from_args([format!(
                "azmusic://open?url={}",
                "https%3A%2F%2Fmusic.youtube.com%2Fwatch%3Fv%3DdQw4w9WgXcQ"
            )]),
            Activation::Open(vec![link.to_owned()])
        );
    }

    #[test]
    fn a_launch_without_a_usable_link_asks_for_the_window() {
        assert_eq!(Activation::from_args(["--demo"]), Activation::Show);
        assert_eq!(
            Activation::from_args(["https://example.org/watch?v=dQw4w9WgXcQ"]),
            Activation::Show
        );
        assert_eq!(
            Activation::from_args(Vec::<String>::new()),
            Activation::Show
        );
    }
}
