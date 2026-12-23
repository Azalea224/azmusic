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
just plugins        # the plugins in plugins/, as WebAssembly, into target/plugins
just check-plugins  # fmt, clippy and tests for the plugins workspace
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
- **The plugins are a workspace of their own** (`plugins/`, built for
  `wasm32-wasip2`, which `rust-toolchain.toml` asks rustup for), so
  `cargo` at the root never builds them and `just check` does not cover
  them. `AZMUSIC_PLUGINS=$PWD/target/plugins` makes a development build
  load what `just plugins` built. The plugin host's tests build a guest
  of their own (`crates/azmusic-plugin-host/tests/guest`) and are passed
  over when the target is missing unless `AZMUSIC_REQUIRE_PLUGINS=1`.
  In a headless run a plugin must be listed in the scratch
  `settings.toml` under `[plugins] enabled` and `[plugins.granted]` to
  run without clicking.
- **A full debug build can run out of memory** compiling the Qt glue on
  every core at once (`cc1plus` is killed); `CARGO_BUILD_JOBS=10` gets
  through.
- `AZMUSIC_NO_UPDATE=1` keeps an AppImage from looking for updates; the
  updater does nothing at all outside an AppImage, and is not started
  under `--demo`.
- Run-time switches: `AZMUSIC_LOG` (tracing filter, default `info`),
  `AZMUSIC_AUDIO_OUTPUT` (mpv `ao`; `null` for no sound device),
  `AZMUSIC_DEMO_AUDIO` (with `--demo`: a file every track plays; a short
  one makes tracks end, which is how to watch the queue advance),
  `AZMUSIC_SECRETS` (`keyring`, `file` or `memory`: where a sign-in is
  kept), `AZMUSIC_DEMO_REQUIREMENTS` (with `--demo`: the real check for
  yt-dlp and its runtime, so a `PATH` without them shows the notice),
  `AZMUSIC_DISCORD_APP_ID` (a Discord application to publish under in
  place of the built-in one, which is empty until the owner makes it).
- **A test of the real provider must set `AZMUSIC_SECRETS=memory`.**
  Without it azmusic asks the Secret Service for a kept sign-in at
  start-up, and a private bus starts a keyring daemon on demand, which
  then opens the developer's real keyring files. `--demo` has no secrets
  and needs nothing. In `--demo` the word to sign in with is `demo`.
- **A headless run must point `XDG_RUNTIME_DIR`, `TMPDIR`, `TMP` and
  `TEMP` at scratch as well** (the runtime folder mode 700): Discord's
  socket is looked for there, and a portal the private bus starts would
  otherwise try to mount over the developer's real runtime folder. Keep
  the scratch path short: a Unix socket's path may be 108 bytes.
- **An ordinary run (no `--demo`) can be tried without reaching YouTube**
  inside `unshare --map-current-user -n`, which has no network at all.
  Only an ordinary run keeps the login entry, so that is how to try it;
  point `XDG_CONFIG_HOME` at scratch or it writes the real one.
- **A target folder copied from another carries cxx-qt include links
  that point back at the original** (`debug/build/*/out/cxxqtbuild/include/*`).
  When the interface's build script runs again, cxx-qt-build panics with
  "Conflicting include_prefixes for cxx-qt!". Repoint those links into
  the copy.
- To drive the window without a display: `xvfb-run` with
  `QT_QPA_PLATFORM=xcb QT_QUICK_BACKEND=software`, and `xdotool` for input
  (click a field before typing; Xvfb gives nothing focus).
- The System theme under `xvfb-run` takes whatever palette the platform
  theme named in `QT_QPA_PLATFORMTHEME` gives, so screenshots differ from
  machine to machine unless a test picks a built-in theme. The portal a
  private bus starts offers light or dark through `gsettings set
  org.gnome.desktop.interface color-scheme` (kept in the scratch
  `XDG_CONFIG_HOME`), and no accent colour.
- **Run every such check inside `dbus-run-session`.** The developer usually
  has their own azmusic open. On the real session bus a test launch hands
  over to it, and anything the test then sends over MPRIS (a `Quit`, a
  `Next`) lands on their player. `dbus-run-session -- xvfb-run -a ...`
  keeps a test to itself; single instance, MPRIS and second-launch links
  all still work inside it. It leaves `xdg-desktop-portal` helpers behind:
  stop the ones the run started, and no others.
- **A service the private bus starts on demand gets the bus's
  environment, not the test's.** With `dbus-run-session -- xvfb-run ...`
  the bus is older than the virtual display, so a portal's file chooser
  would open on the developer's real screen. For anything that makes the
  desktop show a window, put the display first and clear the real one:
  `env -u WAYLAND_DISPLAY xvfb-run -a dbus-run-session -- ...`, with the
  `XDG_*_HOME` directories pointed at scratch before the bus starts.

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
  MPRIS, the tray, single instance, Discord presence and the login entry
  are live, started by the binary.
- **Integrations reach the window through the App API too.** MPRIS and a
  second launch ask for `Command::ShowWindow` and `Command::Quit`; the interface hears
  `Event::ShowWindowRequested` and `Event::QuitRequested`. A track that
  cannot be loaded is sent as `Event::Error` whoever asked, so a failed
  media-key press still shows in the window. The WIT file in `azmusic-plugin-api/wit/` is a draft.
  `Command::ShowWindow` and `Event::ShowWindowRequested` carry an
  `Option<ActivationToken>`: a second launch passes on the one its
  launcher gave it, MPRIS and the tray pass `None`. The interface puts it
  in `XDG_ACTIVATION_TOKEN` for the length of the signal (`activation.rs`
  in `azmusic-ui-qt`, the one place that changes the environment), which
  is where Qt's Wayland plugin looks. A token is never logged. An
  integration that has to tell the user something in words sends
  `Command::ReportError`.
- **What playback needs is reported as data, and the core does not know
  yt-dlp by name.** A `StreamResolver` or `Provider` answers
  `requirements()` (default: nothing); `requirements.rs` in the YouTube
  Music provider is the only place that knows yt-dlp and its JavaScript
  runtime. It asks yt-dlp itself which runtime it found (`--verbose` with
  no address, plus `--no-cookies-from-browser --no-cookies` so the user's
  yt-dlp configuration cannot make that read a browser's cookies), with a
  time limit on every program and no request to the network. The core
  asks once at start-up (`App::check_requirements`, spawned like
  `refresh_accounts`) and on `Command::CheckRequirements`, and sends
  `Event::RequirementsChanged` only when the answer differs. The notice
  (`RequirementsNotice.qml`) is part of the window's layout: it covers
  nothing and takes no focus. Raise `OLDEST_YT_DLP` when a playback break
  needs a newer yt-dlp.
- **The log is kept in a `LogBuffer` of the core**, which the binary's
  tracing layer writes to and the interface reads through `Context`; it
  is not part of `App`. Lines reach QML in batches (`Diagnostics`, at
  most one queued call each quarter second, and only while the page is
  on show). Qt's own messages go into the same buffer through
  `cpp/qtmessages.cpp`. The diagnostics page says nothing about the
  account beyond signed in or not and writes the home folder as `~`. Do
  not log a request body, a header, a cookie or a whole reply: *Copy
  everything* is what people paste into bug reports.
- **Discord presence is a client of the App, and never meets a real
  Discord in a test.** `azmusic_integrations::discord` builds what is
  shown (`discord.rs`), speaks the local socket (`discord/ipc.rs`) and
  follows the player (`discord/presence.rs`); it tells the core how it
  stands with `Command::SetDiscordState`, read through `App::discord`.
  The socket search takes its folders as a parameter; only
  `ipc::socket_dirs` reads the real environment. With no application id
  (`discord::APPLICATION_ID`, empty until the owner makes the
  application, or `AZMUSIC_DISCORD_APP_ID`) nothing is started;
  `--new-instance` and plain `--demo` leave Discord alone. The link
  comes from `Provider::track_url`. Keep the activity free of a `name`
  and of anything about the account.
- **The login entry is kept by a task, and only in an ordinary run.**
  `azmusic_integrations::autostart` writes
  `$XDG_CONFIG_HOME/autostart/<app id>.desktop` while
  `general.launch_at_login` is on and removes it when off, at start-up
  and when that setting changes. It only ever touches a file with
  `X-Azmusic-Managed=true`; on failure it tells the user and puts the
  setting back. `--demo` and `--new-instance` do not start it
  (`keeps_login_entry` in `main.rs`). `Exec` is the running program's
  full path; a path with `%`, `\`, `=` or a control character is
  refused, because GLib and systemd do not read the specification's
  spelling of the first two. Keep that.
- **The plugin host and the updater are clients of the App too, and the
  core keeps what they say.** Neither is known to the interface. The
  plugin host (`azmusic-plugin-host`) tells the core which plugins there
  are (`Command::SetPlugins`) and what each wants drawn
  (`SetPluginWidgets`); the updater (`azmusic_integrations::updater`)
  tells it how far an update has got (`SetUpdateState`). The interface
  reads `App::plugins`, `App::plugin_widgets` and `App::update`, and its
  answers go back as `SetPluginEnabled`, `PluginAction`,
  `CheckForUpdate`, `InstallUpdate` and `Restart`, which the two hear as
  events. The types are in `extras.rs` of the core. Only `azmusic` (the
  binary) depends on the plugin host, so wasmtime stays out of every
  other crate.
- **Switching a plugin on is agreeing to what it asks for.** The core
  writes the plugin's permissions at that moment into
  `settings.plugins.granted`; the host runs a plugin only while what its
  manifest asks for is covered by that, and otherwise reports
  `needs_approval`. Keep that when adding a permission.
- **A shipped plugin is offered where what it shows would be, and only
  a shipped one.** A manifest's `provides = ["lyrics"]` is carried in
  `PluginInfo`; `App::plugin_offer` (the rule is `offered` in
  `extras.rs`) answers only for a first-party plugin that is not running
  and whose role the user has not declined
  (`settings.plugins.declined_offers`, `Command::SetOfferDeclined`).
  `PlayerBar.qml` puts a "Lyrics" switch where the plugin's own will be,
  and `PluginOffer.qml` is the layer, which shows the permissions
  through `PluginAsks.qml`, the same sentence the settings use.
  `Plugins.acceptOffer` then flips the first switch the plugin draws in
  the player bar, so keep that plugin's "Lyrics" switch first. Opening
  the offer clears `overlayAway`, which is how every navigation closes
  it. An older `target/plugins` without the key shows no offer: run
  `just plugins` again.
- **Plugins do not draw.** They describe widgets for four slots
  (`PluginSlot`); `extensions.rs` hands them to QML as JSON text and
  `PluginWidgets.qml` draws them, with `PluginOverlay.qml` for lines of
  lyrics. A new widget kind goes into the WIT file, the host's mapping,
  `PluginWidget`, `widget_json` and `PluginWidgets.qml`, in that order.
  The core keeps widgets only for a plugin it lists as running, so the
  host says a plugin runs before it starts it. `PluginWidgets.qml`
  builds every control afresh on each render and so holds a render back
  while one is pressed; keep that, or clicks are lost under a plugin
  that renders every second. The overlay is put away by any navigation
  (`overlayAway` in `Main.qml`) and has a sidebar entry to come back by.
- **A plugin's call is limited twice**: by a ration of work (fuel), which
  ends one that loops, and by a minute on the clock, after which the
  host switches off one that waits. The second cannot end the thread,
  only leave it unable to change anything.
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
- **The next stream is handed to the engine, and taken back.** Once
  `prepare_next` has the following track's stream and the current one
  has started, `queue_ahead` gives it to the engine
  (`AudioEngine::queue_next`), which goes on to it by itself and says so
  with `AudioEvent::Advanced`; the core then moves the cursor without a
  load. Every `prepare_next` call takes the handed-over stream back at
  once, so calling it wherever the following track changes is what
  keeps the engine from playing the wrong one. It asks the provider
  nothing. Engine state events are ignored while the core holds the
  engine unloaded (`State::unloaded`).
- **Asking for a stream waits until the user has settled.** Every request
  to yt-dlp is one to YouTube, and a burst of them gets the address
  refused as a bot. A track whose stream is not at hand is asked about
  only after it has stayed current for `LOAD_DELAY`; `prepare_next` asks
  only once the queue has been left alone for `AHEAD_DELAY`, and only
  ever about the one track that follows. A failed load stops playback and
  does not move on to the next track. Keep all three, and do not add
  anything that asks about more of the queue.
- **Catalogue pages are read through the App, and shown by the interface.**
  `App::album`, `App::artist` and `App::playlist` pass through to the
  provider. A link to one makes the core send `Event::OpenPageRequested`;
  nothing plays. In the interface `PageModel` (`pages.rs`) holds the open
  page and the ones before it, and `items.rs` holds what it shares with
  `SearchModel`: rows that are a track, an album, an artist or a playlist,
  with one set of roles. Playing a row queues the tracks under the same
  heading. Home, explore and the parts of the library are pages of
  `PageModel` too (`home`, `explore`, `library`), read through
  `App::home`, `App::explore` and `App::library`.
- **A page fetched in the last five minutes is shown again without
  asking** (`PageCache` in `pages.rs`): going back and switching library
  tabs would otherwise repeat requests the service answered seconds ago,
  some thirty of them for a long playlist. The cache follows what the
  user changes: a rating is marked on the kept rows, a changed playlist
  is dropped, a like drops the lists it adds the song to, and a change of
  account drops everything. `PageModel.reload` (the Try again button, F5)
  always asks. When adding a command that changes what a page lists,
  drop or mend the kept page too.
- **Who is signed in is the core's to know.** `App::account` answers from
  what the core last heard; `Command::SignIn` and `SignOut`, a provider
  answering `AuthExpired`, and `App::refresh_accounts` (spawned once at
  start-up, which is when a kept sign-in is taken up) change it and send
  `Event::AccountChanged`. `Command::Rate` and the playlist commands send
  `Event::Rated` and `Event::PlaylistChanged`, which is how every list
  showing the track or the playlist catches up; their failures are sent as
  `Event::Error` too. In the interface the `Account` singleton
  (`account.rs`) is the only thing that sends those commands.
- **Sign-in secrets go through `SecretStore`** (`azmusic-provider`). The
  binary hands the provider the desktop's store
  (`azmusic_integrations::secrets`): the Secret Service over zbus, then a
  0600 file under `$XDG_STATE_HOME/azmusic/secrets`, looked in and saved
  to in that order. Never log a secret, put one in an error, or keep one
  in settings. The keyring code speaks the `plain` session algorithm on
  purpose (no crypto crate); the secret still only crosses the user's own
  session bus.
- **A file is asked for through the desktop portal**
  (`azmusic_integrations::file_chooser`, reached from `Account.chooseFile`),
  not through QtQuick.Dialogs. Qt only shows a native file dialog when the
  platform theme offers one to an application without widgets, and
  several themes (qtengine among them) do not; it then shows its own,
  which has no way to show hidden files. QtQuick's `FileDialog` stays as
  the fallback for a desktop with no portal. The portal's chooser is not
  tied to the window, since nothing outside the interface knows the
  window.
- **Cover art is fetched by QML** (`CoverArt.qml`, an `Image`) straight
  from the address the provider gives; the core never downloads pictures.
  It needs Qt's TLS and JPEG plugins at run time.
- **Shuffle keeps places.** The queue remembers each track's place in the
  unshuffled order, so switching shuffle off restores it; only what
  follows the cursor is ever mixed.
- **Settings** live in `$XDG_CONFIG_HOME/azmusic/settings.toml`. The binary
  loads them into the core (`App::restore`) and `keep_settings_saved`
  writes them after `Event::SettingsChanged`. Tests and the headless checks
  must point `XDG_CONFIG_HOME` at a scratch directory. The settings page
  keeps nothing: `Preferences` and `Theme` send `Command::SetGeneral`,
  `SetAppearance` and the rest, and show what comes back.
- **The theme is worked out in the interface, from a setting the core
  keeps.** `azmusic-theme` turns the choice into tokens with no Qt and no
  D-Bus in it: `library.rs` has the built-in themes (`themes/*.toml`,
  each listed there) and `resolve`; `desktop.rs` turns a KDE-format
  `.colors` scheme, Qt's palette or the portal's settings into a theme.
  `theme.rs` in the interface gathers what those need: it reads the
  desktop's scheme file and the user's theme files off the Qt thread and
  looks at their time and size about once a second (no file watcher, on
  purpose: decision record 6), takes Qt's palette from QML
  (`SystemPalette` in `Main.qml`), and follows the portal through
  `azmusic_integrations::appearance`. Resolving reads nothing from disk.
- **A desktop's colours are not trusted to be usable.** A generated
  scheme may give one colour to the page and its panels, or muted text
  nobody can read; `theme_from_roles` works such colours out afresh, and
  the tests hold every built-in theme and every desktop theme to a
  readable contrast. Keep that when adding a token.
- **`Theme`'s first colours are set in its `initialize`**, before the
  window is drawn, which is why that one place reads files and may wait
  up to 300 ms for the portal on the Qt thread. Nowhere else does.

### Talking to YouTube Music

Everything in `azmusic-provider-ytmusic` depends on behaviour YouTube changes
without notice, and none of it can be exercised from CI.

- `ytmapi-rs` only **makes requests**. Replies are parsed in `catalog.rs`, row
  by row, skipping rows that cannot be read. Do not switch to `ytmapi-rs`'s own
  parsers: they reject a whole reply over one unusual row, which happens on
  real searches. Tests run against trimmed recordings in `src/fixtures/`.
  `catalog.rs` reads song searches, the queue after a track and single
  rows; `browse.rs` reads mixed and filtered searches and the album,
  artist and playlist pages.
- A playlist page is asked for as `VL` + its id; the rest of a long one
  is fetched with the token at the end of its track list, a hundred
  tracks a time. An album asked for as a playlist (an
  `OLAK5uy_` id, which is what the service's share link gives) comes back
  with tracks and no header; the page is then named after the album the
  tracks are on.
- `ytmapi-rs` has no query for home, explore, the account or playlist
  edits, so `request.rs` defines one generic `Post` query (a path and a
  JSON body) and everything new goes through it and `Catalog::send`.
- **Pages whose layout is not known for certain are searched, not
  walked.** `listing.rs` looks through a whole reply for the list
  renderers it knows (carousels, shelves, grids and their continuations)
  instead of following a fixed path, because the signed-in pages could
  not be recorded when it was written. Keep that when fixing it against
  real replies, and add a trimmed recording as a fixture when you can.
- **"More" comes in two styles.** An old-style token (`nextContinuationData`)
  is sent as `ctoken` and `continuation` URL parameters with the same
  page asked for again; a new-style one (`continuationItemRenderer`) as
  `{"continuation": token}` in the body. Tokens arrive URL-escaped and
  only work in the visitor session that got them, so a test recording
  must fetch a page and its continuation in one process. A playlist page
  also carries a section-level token for related playlists: `more_tracks_of`
  takes only the one inside the track list.
- **Sign-in is the browser's cookies** (`cookies.rs` turns a `cookies.txt`
  file or a pasted header into the header to send; its errors never
  repeat a value). The signed-in side (the account menu, the library and
  history pages, ratings and playlist edits) was written without an
  account to test with and then tried by hand against a real one
  (2026-12-22). There is still no recording of a signed-in reply among
  the fixtures, so the tests do not cover how those pages are read: a
  change to that code can only be proved by someone signing in. Say so.
  The cookies reach yt-dlp only if the user switched on "Fetch audio with
  my sign-in" (`playback.signed_in_streams`, off by default): the core
  then sets `ResolveOptions::as_account`, and the provider writes them to
  a 0600 file under `$XDG_RUNTIME_DIR/azmusic` for the length of that one
  call (`CookieFile`). That path has only met the fake resolver.
- **The service's lists lag behind a change.** Asked for the liked songs
  straight after a like is taken back, it still lists the song. So the
  Liked tab takes the row out itself on `Event::Rated` instead of
  fetching again, and every song read from that list is marked liked
  whatever its row says (`liked_tracks`). The provider also remembers
  the ratings made in the last ten minutes (`ratings.rs`) and puts them
  over what a part of the library lists, so a song does not come back
  when the tab is opened again. Expect the same lag of any list re-read
  right after an edit.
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
  `Preferences`, `Player`, `SearchModel`, `Plugins`, `Updates`, `Diagnostics`), and numeric properties as `f64`.
  `qmllint` cannot check `i32` properties or CXX-Qt types used as child
  objects.
- **`qmllint` can fail with exit code 255 and print nothing.** It did for
  a `property list<string>` bound to the result of `split()`; a
  `property var` was fine. It also does for any file that starts with
  `pragma ComponentBehavior: Bound`. When that happens, lint the files one at a
  time to find which, then take parts out of a copy.
- An attribute such as `#[allow(...)]` is not accepted on an item inside
  the bridge; put the allowance at the top of the file.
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
- **Lists scroll through `WheelScroll.qml`**, not Qt Quick's own wheel
  handling, which is several times slower than other applications. It
  tells a wheel from a touchpad by the scroll phase: under Wayland a wheel
  notch also carries a pixel distance (about 15), so `pixelDelta` cannot
  be used for that. `QT_LOGGING_RULES="azmusic.wheel.debug=true"` prints
  each event.
- **Xvfb is not Wayland.** Under X11 a wheel notch has no pixel distance
  and there is no touchpad at all, so scrolling and anything else that
  depends on the platform has to be tried under Wayland: a headless sway
  (`WLR_BACKENDS=headless WLR_RENDERER=pixman`) started with
  `systemd-run --user`, since started from a shell it is killed as it
  starts, with input from a client of wlroots' virtual pointer (wheel:
  `axis_source` 0 and `axis_discrete`; touchpad: `axis_source` 1, `axis`,
  then `axis_stop`) and `grim` for screenshots. The unit inherits the
  real session bus, so start azmusic in it as
  `dbus-run-session -- azmusic --new-instance`.
- **Qt's messages, QML warnings included, go to the journal when stderr is
  not a terminal.** Set `QT_FORCE_STDERR_LOGGING=1` in a headless run, or
  a log file that looks clean proves nothing.
- `qmlformat` output differs between Qt versions, so it is not enforced.

## Conventions that are enforced or easy to break

- **System libraries only.** Qt, libmpv and OpenSSL are linked as shared
  libraries. Do not enable a crate feature that builds its own copy of a C
  library (`vendored`, `bundled`, rustls with its own crypto), and do not add
  build-time tools beyond a C++ compiler. Rust is current stable, unpinned.
- **Licensing is checked by `reuse lint`.** New source files need the two-line
  SPDX header used everywhere else (GPL-3.0-or-later). `cargo deny` has an
  allow-list of dependency licences in `deny.toml`.
- **`azmusic-plugin-api` and `azmusic-plugin-sdk` are `MIT OR Apache-2.0`,
  not GPL**, because their code ends up inside plugins and a plugin may be
  under any licence (`LICENSE-PLUGINS.md`, decision record 7). So is
  `plugins/example`, which authors copy from; the other plugins in
  `plugins/` are GPL. New files in those three places take that header. Never copy code into them from the rest of
  azmusic, and never make them depend on a GPL crate of the workspace.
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
