// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The azmusic executable: reads the command line, sets up logging, and
//! starts the interface.

use std::process::ExitCode;
use std::sync::Arc;

use azmusic_audio::{AudioEngine, NullEngine};
use azmusic_core::App;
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
  -h, --help     Print this help
  -V, --version  Print the version

Environment:
  AZMUSIC_LOG               Log filter, for example `debug` or
                            `azmusic_core=trace`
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

    let (provider, engine) = if demo { demo_backends() } else { backends() };
    let provider_id = provider.id().clone();
    let app = App::new([provider], engine);
    {
        let _inside_runtime = runtime.enter();
        app.spawn_engine_listener();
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

/// The real service and the real audio output.
fn backends() -> (Arc<dyn Provider>, Arc<dyn AudioEngine>) {
    let resolver = Arc::new(YtDlpResolver::new());
    let provider = Arc::new(YtMusicProvider::new(resolver));
    // The libmpv engine replaces this in the next step of milestone 1.
    (provider, Arc::new(NullEngine::new()))
}

/// A made-up catalogue and a silent engine, for working on the interface
/// with no network and no sound.
fn demo_backends() -> (Arc<dyn Provider>, Arc<dyn AudioEngine>) {
    let provider = Arc::new(FakeProvider::new().with_generated(10_000));
    (provider, Arc::new(NullEngine::new()))
}

fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_env("AZMUSIC_LOG")
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();
}
