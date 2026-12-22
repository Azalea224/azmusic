// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The azmusic executable: reads the command line, sets up logging, and
//! starts the interface.

use std::process::ExitCode;

const HELP: &str = "\
azmusic - a native desktop music client

Usage: azmusic [OPTIONS] [LINK]

Arguments:
  [LINK]  Open a link: azmusic://open?url=..., youtubemusic://open?url=...,
          or an https://music.youtube.com/... address

Options:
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

    init_logging();
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "starting azmusic");

    if let Some(link) = azmusic_integrations::deep_link::from_args(&args) {
        // Acting on the link needs navigation, which arrives in milestone 2.
        tracing::info!(%link, "started with a link; navigation is not implemented yet");
    }

    // Keeps the Qt registration code generated in the UI crate from being
    // dropped by the linker.
    cxx_qt::init_crate!(azmusic_ui_qt);

    let code = azmusic_ui_qt::run();
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}

fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_env("AZMUSIC_LOG")
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();
}
