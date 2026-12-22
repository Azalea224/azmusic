// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The azmusic executable: reads the command line, sets up logging, and
//! starts the interface.

use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use azmusic_audio::{AudioEngine, MpvEngine, MpvOptions, NullEngine};
use azmusic_core::{App, SettingsFile};
use azmusic_integrations::mpris::{self, MprisOptions};
use azmusic_integrations::single_instance::{self, Activation, Claim};
use azmusic_integrations::tray::{self, TrayOptions};
use azmusic_provider::testkit::FakeProvider;
use azmusic_provider::{Provider, SecretError, SecretStore};
use azmusic_provider_ytmusic::{YtDlpResolver, YtMusicProvider};

const HELP: &str = "\
azmusic - a native desktop music client

Usage: azmusic [OPTIONS] [LINK]

Arguments:
  [LINK]  Open a link: azmusic://open?url=..., youtubemusic://open?url=...,
          or an https://music.youtube.com/... address

Options:
      --demo     Use a made-up catalogue and no sound, to try the interface
                 with no network
      --new-instance
                 Start even when azmusic is already running, instead of
                 bringing the running one to the front. The extra one does
                 not answer media keys and has no tray icon
  -h, --help     Print this help
  -V, --version  Print the version

Environment:
  AZMUSIC_LOG               Log filter, for example `debug` or
                            `azmusic_core=trace`
  AZMUSIC_AUDIO_OUTPUT      mpv audio output to use, for example `pipewire`,
                            `alsa`, or `null` for no sound
  AZMUSIC_DEMO_AUDIO        With --demo: an audio file or address that every
                            track plays
  AZMUSIC_QUIT_AFTER_START  Close the window once it has shown. For testing
                            that the interface starts

Settings are kept in $XDG_CONFIG_HOME/azmusic/settings.toml (usually
~/.config/azmusic/settings.toml).
";

/// How long the settings must stay unchanged before they are written, so a
/// dragged volume slider is one write.
const SETTINGS_QUIET: Duration = Duration::from_millis(500);

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print!("{HELP}");
        return ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "-V" || a == "--version") {
        println!("azmusic {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    let demo = args.iter().any(|a| a == "--demo");
    // A start-up check must test this build, not wake up a running one.
    let new_instance = args.iter().any(|a| a == "--new-instance")
        || std::env::var_os(azmusic_ui_qt::QUIT_AFTER_START_ENV).is_some();

    init_logging();
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        demo,
        "starting azmusic"
    );

    // Provider calls and stream resolving run here, off the Qt thread.
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("azmusic-core")
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("azmusic: could not start the async runtime: {error}");
            return ExitCode::FAILURE;
        }
    };

    // Before anything slow, so that two quick launches do not both start.
    let primary = if new_instance {
        None
    } else {
        let activation = Activation::from_args(&args);
        match runtime.block_on(single_instance::claim(azmusic_ui_qt::APP_ID, &activation)) {
            Ok(Claim::HandedOver) => {
                tracing::info!("azmusic is already running; handed over to it");
                return ExitCode::SUCCESS;
            }
            Ok(Claim::Primary(primary)) => Some(primary),
            Err(error) => {
                tracing::warn!(%error, "could not look for a running azmusic; starting anyway");
                None
            }
        }
    };

    // The audio engine must be created before the interface: see
    // `MpvEngine::new`.
    let (provider, engine) = if demo { demo_backends() } else { backends() };
    let provider_id = provider.id().clone();
    let app = App::new([provider], engine);
    let settings_file = SettingsFile::in_user_config();
    match &settings_file {
        Some(file) => app.restore(file.load()),
        None => tracing::warn!("no home directory is set, so settings will not be kept"),
    }
    {
        let _inside_runtime = runtime.enter();
        app.spawn_engine_listener();
        if let Some(link) = azmusic_integrations::deep_link::from_args(&args) {
            single_instance::open_link(&app, link);
        }
    }
    // Finds out who is signed in, which is when a sign-in kept from an
    // earlier run is taken up. It needs the network, so the window does
    // not wait for it.
    runtime.spawn({
        let app = app.clone();
        async move { app.refresh_accounts().await }
    });
    if let Some(file) = settings_file.clone() {
        runtime.spawn(azmusic_core::keep_settings_saved(
            app.clone(),
            file,
            SETTINGS_QUIET,
        ));
    }

    // An extra instance stays off the bus: offering MPRIS would take the
    // media keys away from the one already running, and a second tray icon
    // would be one too many.
    if !new_instance {
        runtime.spawn(offer_mpris(app.clone()));
        runtime.spawn(offer_tray(app.clone()));
    }
    if let Some(primary) = primary {
        runtime.spawn(primary.run(app.clone()));
    }

    // Keeps the Qt registration code generated in the UI crate from being
    // dropped by the linker.
    cxx_qt::init_crate!(azmusic_ui_qt);

    let code = azmusic_ui_qt::run(azmusic_ui_qt::Context {
        app: app.clone(),
        runtime: runtime.handle().clone(),
        provider: provider_id,
    });

    // A change made in the last moments may still be waiting to be written.
    if let Some(file) = &settings_file {
        let settings = app.settings();
        if file.load() != settings
            && let Err(error) = file.save(&settings)
        {
            tracing::warn!(%error, "could not save the settings");
        }
    }
    // Do not wait for requests still in flight when the window has closed.
    runtime.shutdown_background();
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}

/// Media keys and the desktop's player controls, for as long as the
/// application runs. Without a session bus the application still works.
async fn offer_mpris(app: App) {
    let options = MprisOptions {
        identity: "azmusic".into(),
        desktop_entry: azmusic_ui_qt::APP_ID.into(),
    };
    if let Err(error) = mpris::run(app, options).await {
        tracing::warn!(%error, "media keys and desktop player controls are unavailable");
    }
}

/// The tray icon, for as long as the application runs. Without a session
/// bus, or on a desktop with no tray, the application still works; the
/// window then closes instead of hiding.
async fn offer_tray(app: App) {
    let options = TrayOptions {
        id: azmusic_ui_qt::APP_ID.into(),
        title: "azmusic".into(),
        icon: tray::icon_name(azmusic_ui_qt::APP_ID),
    };
    if let Err(error) = tray::run(app, options).await {
        tracing::warn!(%error, "there will be no tray icon");
    }
}

/// The real service and the real audio output.
fn backends() -> (Arc<dyn Provider>, Arc<dyn AudioEngine>) {
    let resolver = Arc::new(YtDlpResolver::new());
    let mut provider =
        YtMusicProvider::new(resolver).with_secrets(Arc::new(SignInStore::default()));
    // Where the sign-in is put for yt-dlp, for a user who chose to fetch
    // audio as their account: a directory that is theirs alone and gone
    // at logout.
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR").filter(|dir| !dir.is_empty()) {
        provider = provider.with_cookie_dir(std::path::Path::new(&runtime).join("azmusic"));
    }
    (Arc::new(provider), mpv_engine())
}

/// Where the sign-in is kept: the desktop keyring, or a private file on a
/// desktop that has none.
///
/// Which of the two is found out the first time the store is used, not at
/// start-up: asking the keyring can take seconds, and the window should
/// not wait for it.
#[derive(Default)]
struct SignInStore(tokio::sync::OnceCell<Arc<dyn SecretStore>>);

impl SignInStore {
    async fn store(&self) -> &Arc<dyn SecretStore> {
        self.0
            .get_or_init(azmusic_integrations::secrets::default_store)
            .await
    }
}

#[async_trait::async_trait]
impl SecretStore for SignInStore {
    fn place(&self) -> String {
        match self.0.get() {
            Some(store) => store.place(),
            None => "the desktop keyring, or a private file where there is none".into(),
        }
    }

    async fn load(&self, key: &str) -> Result<Option<String>, SecretError> {
        self.store().await.load(key).await
    }

    async fn save(&self, key: &str, secret: &str) -> Result<(), SecretError> {
        self.store().await.save(key, secret).await
    }

    async fn clear(&self, key: &str) -> Result<(), SecretError> {
        self.store().await.clear(key).await
    }
}

/// A made-up catalogue, for working on the interface with no network.
///
/// Silent by default. With `AZMUSIC_DEMO_AUDIO` set to an audio file or
/// address, every track plays that through the real audio engine.
fn demo_backends() -> (Arc<dyn Provider>, Arc<dyn AudioEngine>) {
    let provider = FakeProvider::new().with_generated(10_000);
    match std::env::var("AZMUSIC_DEMO_AUDIO") {
        Ok(url) if !url.is_empty() => (Arc::new(provider.with_stream_url(url)), mpv_engine()),
        _ => (Arc::new(provider), Arc::new(NullEngine::new())),
    }
}

/// The libmpv engine, or a silent one if mpv cannot start, so the rest of
/// the application stays usable and the reason is visible.
fn mpv_engine() -> Arc<dyn AudioEngine> {
    let options = MpvOptions {
        audio_output: std::env::var("AZMUSIC_AUDIO_OUTPUT")
            .ok()
            .filter(|output| !output.is_empty()),
    };
    match MpvEngine::new(&options) {
        Ok(engine) => Arc::new(engine),
        Err(error) => {
            tracing::error!(%error, "could not start the audio engine; there will be no sound");
            Arc::new(NullEngine::new())
        }
    }
}

fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_env("AZMUSIC_LOG")
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();
}
