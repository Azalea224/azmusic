# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

azmusic is a native Linux music client: a Rust core with a Qt 6 Quick (QML)
interface, playing YouTube Music first, with the service behind a provider
interface so others can follow. It is a rewrite of an Electron app (the
`youtubemusic` repository, kept as a behaviour reference only). It is in early
development: `ROADMAP.md` says which milestone is current and
`docs/src/contributing/parity.md` tracks each feature of the old app. Update
both when a feature lands or its status changes.

## Commands

`just` wraps everything (`just` alone lists the recipes).

```bash
just check          # everything CI runs: fmt-check, lint, test, qml-lint, smoke
just run -- --demo  # the interface against a made-up catalogue, no network
just run            # against live YouTube Music (needs yt-dlp and a JS runtime such as deno)
just test-core      # crates that need neither Qt nor libmpv
just probe "a song" # live check: search YouTube Music and resolve the first result
```

Without `just`:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test -p azmusic-core queue::                 # one module's tests
cargo test -p azmusic-provider-ytmusic reads_a_recorded_reply   # one test
cargo test -p azmusic-audio --features mpv         # the libmpv engine tests
qmllint -I target/cxxqt/qml_modules crates/azmusic-ui-qt/qml/*.qml   # after a build
AZMUSIC_QUIT_AFTER_START=1 QT_QPA_PLATFORM=offscreen target/debug/azmusic --demo  # start-up check
```

CI's `hygiene` job also runs `cargo deny check`, `typos`, `reuse lint`,
`actionlint`, `zizmor --offline --min-severity medium .github/workflows` and
`mdbook build docs`. Run the ones your change could affect.

Environment notes:

- On Debian/Ubuntu the Qt tools are not on `PATH`: `export QMAKE=$(which qmake6)`
  before building and use `/usr/lib/qt6/bin/qmllint`.
- **A second launch hands over to a running azmusic and exits 0.** To start
  a build while another azmusic is open, pass `--new-instance`; it runs
  without MPRIS or a tray icon so it does not take the media keys. `AZMUSIC_QUIT_AFTER_START`
  implies it, so the start-up check always tests the build it was given.
- Run-time switches: `AZMUSIC_LOG` (tracing filter, default `info`),
  `AZMUSIC_AUDIO_OUTPUT` (mpv `ao`; `null` for no sound device),
  `AZMUSIC_DEMO_AUDIO` (with `--demo`: a file every track plays; a short
  one makes tracks end, which is how to watch the queue advance).
- To drive the window without a display: `xvfb-run` with
  `QT_QPA_PLATFORM=xcb QT_QUICK_BACKEND=software`, and `xdotool` for input
  (click a field before typing; Xvfb gives nothing focus).

## Architecture

`ARCHITECTURE.md` is the full description and `docs/src/adr/` records why each
choice was made. The shape to keep in mind:

```
 QML UI ─┐                                 ┌─ Provider trait ── ytmusic
 Plugins ─┤                                │
 MPRIS  ──┼── App (ask / tell / listen) ── core ── AudioEngine trait ── libmpv
 Discord ─┤                                │
 Tray ────┘                                └─ StreamResolver trait ── yt-dlp
```

- **One App API.** `azmusic_core::App` is the only way in: queries, `dispatch(Command)`,
  and `subscribe()` for `Event`s. The interface, and later plugins, MPRIS,
  Discord and the tray, are all clients of it and never reach around it to a
  provider or the audio engine.
- **Only `azmusic-ui-qt` may depend on Qt.** Everything else builds and tests
  with plain Rust. libmpv is likewise confined to the optional `mpv` feature of
  `azmusic-audio`, which only the `azmusic` binary enables.
- **Ids are namespaced by provider** (`ytmusic:<id>`), so the core never
  assumes one service.
- **Providers are judged by a shared conformance suite**
  (`azmusic_provider::testkit::check_conformance`); a capability a provider
  advertises must work. `FakeProvider` and `NullEngine` back the core's tests
  and `--demo`.
- Several crates are still mostly groundwork for later milestones
  (`azmusic-plugin-*`, parts of `azmusic-theme`). In `azmusic-integrations`
  MPRIS, the tray and single instance are live, started by the binary; the
  rest is logic waiting for its transport.
- **Integrations reach the window through the App API too.** MPRIS and a
  second launch ask for `Command::ShowWindow` and `Command::Quit`; the interface hears
  `Event::ShowWindowRequested` and `Event::QuitRequested`. A track that
  cannot be loaded is sent as `Event::Error` whoever asked, so a failed
  media-key press still shows in the window. The WIT file in `azmusic-plugin-api/wit/` is a draft.
- **The tray decides what closing the window means.** The tray task tells
  the core whether a tray host is there (`Command::SetTrayPresent`); the
  window only hides on close, or starts hidden, while one is. `Qt.quit()`
  closes windows first, so `Main.qml` sets `quitting` before calling it or
  a hidden-on-close window would cancel the quit.
- **Loads and queue extensions are numbered.** Finding a stream and asking
  for radio both take seconds, and the user can move on meanwhile. Each
  load bumps `load_generation` and each queue replacement `queue_epoch`;
  an answer for an older number is dropped. Keep that when adding a command
  that changes what is playing.
- **Streams are found once and ahead of time.** `streams.rs` keeps the last
  few stream addresses while they are valid; `stream_for` is the only way
  the core asks a provider for one, and `prepare_next` finds the next
  track's while the current one plays. Call `prepare_next` wherever a
  command changes which track follows. A kept stream that fails to open is
  looked for afresh once (`reused_stream`).
- **Settings** live in `$XDG_CONFIG_HOME/azmusic/settings.toml`. The binary
  loads them into the core (`App::restore`) and `keep_settings_saved`
  writes them after `Event::SettingsChanged`. Tests and the headless checks
  must point `XDG_CONFIG_HOME` at a scratch directory.

### Talking to YouTube Music

Everything in `azmusic-provider-ytmusic` depends on behaviour YouTube changes
without notice, and none of it can be exercised from CI.

- `ytmapi-rs` only **makes requests**. Replies are parsed in `catalog.rs`, row
  by row, skipping rows that cannot be read. Do not switch to `ytmapi-rs`'s own
  parsers: they reject a whole reply over one unusual row, which happens on
  real searches. Tests run against trimmed recordings in `src/fixtures/`.
- Streams come from the external `yt-dlp` program (`ytdlp.rs`). It is not
  bundled on purpose, so users can update it without an azmusic release. Ids are
  validated (`is_video_id`) before reaching its command line.
- A stream address is refused (HTTP 403, shown as "the stream could not be
  opened") until the time yt-dlp reports as `available_at`, a few seconds
  after resolving. `YtDlpResolver::resolve` waits for it; keep that wait.
- YouTube refuses stream requests from hosting-provider addresses ("confirm
  you're not a bot", shown as "sign in to use this"), so resolving cannot be
  verified from a cloud machine. Say so rather than claiming it works.
- `docs/src/maintainers/playback-broke.md` is the runbook when playback fails.

### The Qt bridge (CXX-Qt, pinned to an exact version)

Things that cost time once and are not obvious from the code:

- Bridge objects are exposed to QML as **singletons** (`App`, `Theme`,
  `Player`, `SearchModel`), and numeric properties as `f64`. `qmllint` cannot
  check `i32` properties or CXX-Qt types used as child objects.
- A `#[qproperty]` declared with explicit `READ, NOTIFY` flags gets no Rust
  setter; leave the flags off.
- Results from async work reach QML through `qt_thread().queue(...)`; nothing
  blocks the Qt thread. The Tokio runtime is owned by the binary and handed to
  the interface in `Context`.
- **libmpv needs the C numeric locale**, which Qt changes at start-up. The
  engine is created before the Qt application, and the interface resets
  `LC_NUMERIC` afterwards. Keep both.
- A QML load failure must exit non-zero (see `run` in the UI crate's `lib.rs`);
  the start-up check in CI relies on it.
- `qmlformat` output differs between Qt versions, so it is not enforced.

## Conventions that are enforced or easy to break

- **System libraries only.** Qt, libmpv and OpenSSL are linked as shared
  libraries. Do not enable a crate feature that builds its own copy of a C
  library (`vendored`, `bundled`, rustls with its own crypto), and do not add
  build-time tools beyond a C++ compiler. Rust is current stable, unpinned.
- **Licensing is checked by `reuse lint`.** New source files need the two-line
  SPDX header used everywhere else (GPL-3.0-or-later). `cargo deny` has an
  allow-list of dependency licences in `deny.toml`.
- **Lints:** `unsafe_code` is denied workspace-wide and `unwrap_used` is a
  warning (so an error in CI) outside tests.
- **Commits** follow Conventional Commits (release notes are generated from
  them). Contributors sign off with `git commit -s` (DCO).
- **GitHub Actions are pinned by commit SHA.** Publishing workflows are gated
  behind repository variables (`docs/src/maintainers/ci.md`).
- **Platforms:** Linux only, shipped as an AppImage and Arch `PKGBUILD`s
  (`packaging/arch/azmusic` for tags, `azmusic-git` for the latest commit;
  keep the two in step). They need `-ffat-lto-objects` to link under
  makepkg's LTO flags.
- The application icon must stay original artwork (no service's logo), and
  azmusic must not present itself as affiliated with YouTube or Google.
