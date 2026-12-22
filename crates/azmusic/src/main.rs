// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The azmusic executable: reads the command line, sets up logging, and
//! starts the interface.

use std::process::ExitCode;
use std::sync::Arc;

use azmusic_audio::{AudioEngine, MpvEngine, MpvOptions, NullEngine};
use azmusic_core::App;
use azmusic_integrations::mpris::{self, MprisOptions};
use azmusic_integrations::single_instance::{self, Activation, Claim};
use azmusic_provider::Provider;
use azmusic_provider::testkit::FakeProvider;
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
                 not answer media keys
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
";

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

    if let Some(link) = azmusic_integrations::deep_link::from_args(&args) {
        // Acting on the link needs navigation, which arrives in milestone 2.
        tracing::info!(%link, "started with a link; navigation is not implemented yet");
    }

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
    {
        let _inside_runtime = runtime.enter();
        app.spawn_engine_listener();
    }
    // An extra instance stays off the bus: offering MPRIS would take the
    // media keys away from the one already running.
    if !new_instance {
        runtime.spawn(offer_mpris(app.clone()));
    }
    if let Some(primary) = primary {
        runtime.spawn(primary.run(app.clone()));
    }

    // Keeps the Qt registration code generated in the UI crate from being
    // dropped by the linker.
    cxx_qt::init_crate!(azmusic_ui_qt);

    let code = azmusic_ui_qt::run(azmusic_ui_qt::Context {
        app,
        runtime: runtime.handle().clone(),
        provider: provider_id,
    });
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

/// The real service and the real audio output.
fn backends() -> (Arc<dyn Provider>, Arc<dyn AudioEngine>) {
    let resolver = Arc::new(YtDlpResolver::new());
    let provider = Arc::new(YtMusicProvider::new(resolver));
    (provider, mpv_engine())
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
