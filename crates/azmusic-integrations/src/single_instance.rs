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
//! On Wayland a window comes to the front only with an *activation token*
//! from the compositor. A launcher gives one to the program it starts, in
//! `XDG_ACTIVATION_TOKEN` (and, the older way, in `DESKTOP_STARTUP_ID`).
//! A later launch reads them ([`Launch::from_env`]) and passes them on in
//! the call's platform data, under the keys the specification names; the
//! running application reads them there, whoever called, and sends the
//! token with [`Command::ShowWindow`] for the interface to give to its
//! window. A token is a capability and is never logged.
//!
//! Known limit: a launch from a terminal, or from a launcher that gives no
//! token, has none to pass on. The compositor then decides, and may mark
//! the window as wanting attention instead of bringing it to the front.
//!
//! [`org.freedesktop.Application`]: https://specifications.freedesktop.org/desktop-entry-spec/latest/dbus.html

use std::collections::HashMap;
use std::time::Duration;

use azmusic_core::{ActivationToken, App, Command};
use tokio::sync::mpsc;
use zbus::fdo::{self, RequestNameFlags, RequestNameReply};
use zbus::{Connection, OwnedVariant, Variant, interface};

use crate::deep_link;

const INTERFACE: &str = "org.freedesktop.Application";

/// Where a launcher puts the activation token for the program it starts,
/// and the key it travels under in a call's platform data.
const TOKEN_ENV: &str = "XDG_ACTIVATION_TOKEN";
const TOKEN_KEY: &str = "activation-token";

/// The same for the startup-notification id.
const STARTUP_ID_ENV: &str = "DESKTOP_STARTUP_ID";
const STARTUP_ID_KEY: &str = "desktop-startup-id";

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

/// What the desktop gave this launch to show the user asked for it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Launch {
    /// The Wayland activation token, from `XDG_ACTIVATION_TOKEN`.
    pub activation_token: Option<ActivationToken>,
    /// The startup-notification id, from `DESKTOP_STARTUP_ID`. Under
    /// Wayland some launchers put the activation token here instead.
    pub startup_id: Option<ActivationToken>,
}

impl Launch {
    /// What this process was started with.
    ///
    /// The variables are read and left in place: a launch that hands over
    /// exits at once, and one that becomes the application needs them
    /// where they are, for Qt to give to its first window.
    pub fn from_env() -> Self {
        Self::from_vars(
            std::env::var(TOKEN_ENV).ok(),
            std::env::var(STARTUP_ID_ENV).ok(),
        )
    }

    fn from_vars(activation_token: Option<String>, startup_id: Option<String>) -> Self {
        Self {
            activation_token: activation_token.and_then(ActivationToken::new),
            startup_id: startup_id.and_then(ActivationToken::new),
        }
    }

    /// The platform data to send with a call: each id under the key the
    /// specification gives it, and nothing for one that is missing.
    fn platform_data(&self) -> HashMap<&'static str, Variant<'_>> {
        let mut data = HashMap::new();
        if let Some(token) = &self.activation_token {
            data.insert(TOKEN_KEY, Variant::from(token.as_str()));
        }
        if let Some(id) = &self.startup_id {
            data.insert(STARTUP_ID_KEY, Variant::from(id.as_str()));
        }
        data
    }
}

/// The token in a call's platform data: the activation token, or failing
/// that the startup id, which is where launchers put the token before the
/// specification had a key for it.
fn token_in(platform_data: &HashMap<String, OwnedVariant>) -> Option<ActivationToken> {
    [TOKEN_KEY, STARTUP_ID_KEY].into_iter().find_map(|key| {
        match platform_data.get(key).map(|value| &**value) {
            Some(Variant::Str(token)) => ActivationToken::new(token.as_str()),
            _ => None,
        }
    })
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
    requests: mpsc::UnboundedReceiver<Request>,
}

/// What a later launch, or a desktop that starts applications over the
/// bus, asked of the running application.
#[derive(Debug, PartialEq, Eq)]
struct Request {
    activation: Activation,
    /// The desktop's token for bringing the window forward, if the caller
    /// had one.
    token: Option<ActivationToken>,
}

/// Becomes the running azmusic, or hands `activation` to the one that
/// already is, together with what the desktop gave this `launch`.
///
/// `app_id` is the reverse-DNS application id, which is also the bus name.
/// Call it from inside the Tokio runtime, before anything slow: the sooner
/// the name is taken, the smaller the window in which two launches both
/// start.
pub async fn claim(
    app_id: &str,
    activation: &Activation,
    launch: &Launch,
) -> Result<Claim, InstanceError> {
    claim_on(Connection::session().await?, app_id, activation, launch).await
}

/// [`claim`], on a connection the caller made.
async fn claim_on(
    connection: Connection,
    app_id: &str,
    activation: &Activation,
    launch: &Launch,
) -> Result<Claim, InstanceError> {
    let (sender, requests) = mpsc::unbounded_channel();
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
                match hand_over(&connection, app_id, activation, launch).await {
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
    launch: &Launch,
) -> Result<(), String> {
    let platform_data = launch.platform_data();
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
        while let Some(Request { activation, token }) = self.requests.recv().await {
            tracing::debug!(
                ?activation,
                with_token = token.is_some(),
                "another launch handed over to this one"
            );
            if let Err(error) = app.dispatch(Command::ShowWindow(token)).await {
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
    requests: mpsc::UnboundedSender<Request>,
}

impl Application {
    fn request(&self, activation: Activation, platform_data: &HashMap<String, OwnedVariant>) {
        let token = token_in(platform_data);
        // Fails only while the application is closing.
        let _ = self.requests.send(Request { activation, token });
    }
}

#[interface(name = "org.freedesktop.Application")]
impl Application {
    /// The application was launched again with nothing to open.
    fn activate(&self, platform_data: HashMap<String, OwnedVariant>) {
        self.request(Activation::Show, &platform_data);
    }

    /// The application was launched again with addresses to open.
    fn open(&self, uris: Vec<String>, platform_data: HashMap<String, OwnedVariant>) {
        self.request(Activation::Open(uris), &platform_data);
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
    use std::sync::Arc;

    use azmusic_audio::NullEngine;
    use azmusic_core::Event;
    use azmusic_provider::Provider;
    use azmusic_provider::testkit::FakeProvider;

    use super::*;

    fn token(text: &str) -> Option<ActivationToken> {
        let token = ActivationToken::new(text);
        assert!(token.is_some(), "{text} is a usable token");
        token
    }

    fn data(entries: &[(&str, Variant<'static>)]) -> HashMap<String, OwnedVariant> {
        entries
            .iter()
            .map(|(key, value)| {
                let value = OwnedVariant::try_from(value).expect("an owned value");
                ((*key).to_owned(), value)
            })
            .collect()
    }

    #[test]
    fn a_launch_takes_what_the_launcher_gave_it() {
        let launch = Launch::from_vars(Some("wayland-token".into()), Some("host_TIME12".into()));
        assert_eq!(launch.activation_token, token("wayland-token"));
        assert_eq!(launch.startup_id, token("host_TIME12"));

        // Started from a terminal: nothing, and an empty variable is
        // nothing too.
        assert_eq!(Launch::from_vars(None, None), Launch::default());
        assert_eq!(
            Launch::from_vars(Some(String::new()), Some(String::new())),
            Launch::default()
        );
    }

    #[test]
    fn the_platform_data_names_each_id_as_the_specification_does() {
        let launch = Launch::from_vars(Some("wayland-token".into()), Some("host_TIME12".into()));
        let sent = launch.platform_data();
        assert_eq!(sent.len(), 2);
        assert_eq!(
            sent.get("activation-token"),
            Some(&Variant::from("wayland-token"))
        );
        assert_eq!(
            sent.get("desktop-startup-id"),
            Some(&Variant::from("host_TIME12"))
        );
        assert!(Launch::default().platform_data().is_empty());
    }

    #[test]
    fn the_token_is_read_from_any_callers_platform_data() {
        let both = data(&[
            ("activation-token", Variant::from("wayland-token")),
            ("desktop-startup-id", Variant::from("host_TIME12")),
        ]);
        assert_eq!(token_in(&both), token("wayland-token"));

        // A launcher from before the key existed.
        let old = data(&[("desktop-startup-id", Variant::from("host_TIME12"))]);
        assert_eq!(token_in(&old), token("host_TIME12"));

        // Nothing usable: no key, another type, an empty string, a value
        // with a line break in it.
        assert_eq!(token_in(&HashMap::new()), None);
        assert_eq!(
            token_in(&data(&[("activation-token", Variant::from(7_u32))])),
            None
        );
        assert_eq!(
            token_in(&data(&[("activation-token", Variant::from(""))])),
            None
        );
        assert_eq!(
            token_in(&data(&[("activation-token", Variant::from("two\nlines"))])),
            None
        );
    }

    /// A second launch on a real bus: the first becomes the application,
    /// the second hands over, and the token it was started with reaches
    /// the interface's side of the App.
    ///
    /// Passed over where there is no session bus. The name it takes is
    /// its own, so on a developer's bus it meets no running azmusic.
    #[tokio::test]
    async fn a_second_launch_hands_its_token_to_the_running_one() {
        let (Ok(first), Ok(second), Ok(third)) = (
            Connection::session().await,
            Connection::session().await,
            Connection::session().await,
        ) else {
            eprintln!("no session bus: the hand-over is not tested");
            return;
        };
        let app_id = format!("io.github.azalea224.azmusic.Test.p{}", std::process::id());
        let nothing = Launch::default();

        let claim = claim_on(first, &app_id, &Activation::Show, &nothing).await;
        let Ok(Claim::Primary(primary)) = claim else {
            panic!("the first launch is the application: {claim:?}");
        };
        let app = App::new(
            [Arc::new(FakeProvider::new()) as Arc<dyn Provider>],
            Arc::new(NullEngine::new()),
        );
        let mut events = app.subscribe();
        let running = tokio::spawn(primary.run(app));

        // From a launcher that gave it a token.
        let launch = Launch::from_vars(Some("wayland-token".into()), Some("host_TIME12".into()));
        let claim = claim_on(second, &app_id, &Activation::Show, &launch).await;
        assert!(matches!(claim, Ok(Claim::HandedOver)), "{claim:?}");
        assert_eq!(
            events.recv().await,
            Ok(Event::ShowWindowRequested(token("wayland-token")))
        );

        // From a terminal, with a link the application will not take.
        let link = Activation::Open(vec!["https://example.org/".into()]);
        let claim = claim_on(third, &app_id, &link, &nothing).await;
        assert!(matches!(claim, Ok(Claim::HandedOver)), "{claim:?}");
        assert_eq!(events.recv().await, Ok(Event::ShowWindowRequested(None)));

        running.abort();
    }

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
