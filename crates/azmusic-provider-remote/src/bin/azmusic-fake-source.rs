// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The made-up service as an add-on's program, for this crate's tests:
//! what an add-on's `main` looks like, and nothing that ships.
//!
//! With a file called `with-helper` beside it, it first starts a program
//! of its own that outlives it unless its process group is ended, which
//! is what a test of that needs. If that file says `holds-output`, the
//! helper also keeps this program's output open, so that nobody reading
//! it learns that this program has ended.
//!
//! With a file called `stays` beside it, it does not end when azmusic
//! closes the link, as an add-on of another making might not: it is
//! then azmusic's to end.

use std::process::{ExitCode, Stdio};
use std::sync::Arc;

use azmusic_provider::testkit::FakeProvider;
use azmusic_provider_remote::{About, Link, LinkKind, LinkPattern};

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let folder = std::env::current_exe()
        .ok()
        .and_then(|program| Some(program.parent()?.to_owned()));
    let beside = folder.as_ref().map(|folder| folder.join("with-helper"));
    let stays = folder.is_some_and(|folder| folder.join("stays").exists());
    if let Some(how) = beside.and_then(|marker| std::fs::read_to_string(marker).ok()) {
        let output = || match how.trim() {
            "holds-output" => Stdio::inherit(),
            _ => Stdio::null(),
        };
        // In the group it inherits.
        let helper = std::process::Command::new("sleep")
            .arg("600")
            .stdin(Stdio::null())
            .stdout(output())
            .stderr(output())
            .spawn();
        if helper.is_err() {
            eprintln!("the helper could not be started");
            return ExitCode::FAILURE;
        }
    }

    let link = Link::stdio();
    // A provider that kept a sign-in would be handed this.
    let _secrets = link.secrets();
    // An add-on's stream is at an https address, or azmusic refuses it.
    let provider = FakeProvider::new().with_stream_url("https://fake.example/audio.flac");
    let page = |path: &str, kind| LinkPattern {
        host: "fake.example".into(),
        path: path.into(),
        kind,
    };
    let about = About {
        track_url: Some("https://fake.example/track/{id}".into()),
        links: vec![
            page("/track/", LinkKind::Track),
            page("/album/", LinkKind::Album),
            page("/artist/", LinkKind::Artist),
            page("/playlist/", LinkKind::Playlist),
        ],
    };
    eprintln!("the made-up source is serving");
    let served = link.serve(Arc::new(provider), about).await;
    if stays {
        eprintln!("the link closed, and the made-up source stays");
        std::future::pending::<()>().await;
    }
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("the link broke: {}", error.kind());
            ExitCode::FAILURE
        }
    }
}
