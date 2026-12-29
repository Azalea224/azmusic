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
- **`just measure` says what a build costs while a song plays**
  (`scripts/measure.sh`: memory, threads, processor and wake-ups from
  `/proc`, in a headless sway, a network and scratch folders of its own;
  the software renderer unless `--card` is given). It works azmusic with
  its keys, never by where something is drawn: keep that. `--songs 12`
  plays streamed songs of an ordinary size one after another; a song
  from a file shows nothing, since mpv reads only a stream ahead in
  full. The made-up service's radio is ten thousand songs, so the first
  time autoplay extends the queue costs 25 MB that is no leak.
  `docs/src/contributing/performance.md` has the figures to compare
  with.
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
  `AZMUSIC_DEMO_ADD_ON` (with `--demo`, set to 1: the made-up service has
  a notice to agree to, so it starts switched off and Local files is on
  show, and is signed in to by pasting
  `https://fake-music.invalid/signed-in?code=demo`),
  `AZMUSIC_SOURCES` (more folders of add-on sources, as `PATH` is
  written, looked in first),
  `AZMUSIC_DISCORD_APP_ID` (a Discord application to publish under in
  place of the built-in one; set and empty, no application at all).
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
- **A headless run must point `XDG_DATA_HOME` at scratch too**: the
  saved songs live in `$XDG_DATA_HOME/azmusic/offline` (`demo-offline`
  under `--demo`), and a run that saves or removes would otherwise do it
  in the developer's own library. A second azmusic on the same folder
  finds it locked and runs with no offline library at all (saving
  answers `CoreError::NoOfflineLibrary`): give a `--new-instance` test a
  folder of its own if it is to save.
- **With YouTube Music switched off in the scratch settings an ordinary
  run asks YouTube nothing**: `[sources] enabled = ["local", "jellyfin"]`
  and `[sources.folders] local = ["/a/folder"]`. That is how the Jellyfin
  sign-in was tried, against a few lines of Python on `127.0.0.1`
  answering Jellyfin's paths (plain `http` to this computer goes past
  `HTTPS_PROXY`), and Subsonic's the same way (`/rest/<endpoint>.view`,
  the token checked as the MD5 of password and salt).
- **An ordinary run (no `--demo`) can be tried without reaching YouTube**
  inside `unshare --map-current-user -n`, which has no network at all.
  Only an ordinary run keeps the login entry, so that is how to try it;
  point `XDG_CONFIG_HOME` at scratch or it writes the real one.
- **A target folder copied from another carries cxx-qt include links
  that point back at the original** (`debug/build/*/out/cxxqtbuild/include/*`).
  When the interface's build script runs again, cxx-qt-build panics with
  "Conflicting include_prefixes for cxx-qt!". Repoint those links into
  the copy.
- **The window is driven without a display in a headless sway, and never in
  Xvfb** (the owner's rule, 2026-12-27). An Xvfb a test had started with
  `-displayfd` took display `:0`, removed `/tmp/.X11-unix/X0` as it ended,
  and Steam and its games found no display any more. Never write to or
  remove `/tmp/.X11-unix/X0`, `X0_` or `/tmp/.X0-lock`. An X server is
  allowed only where it cannot reach the desktop's: with a `/tmp` of its own
  (`unshare --map-current-user --keep-caps -m`, then `mount -t tmpfs none
  /tmp`) and a display number given, 90 or above, never `-displayfd`. For a check that only
  has to start, `QT_QPA_PLATFORM=offscreen` is enough. How sway is run:
  - Its config holds `xwayland disable`, or sway takes an X display itself,
    and `output HEADLESS-1 resolution 1280x800`. Start it with
    `systemd-run --user --unit azmusic-test-sway --collect -E
    WLR_BACKENDS=headless -E WLR_RENDERER=pixman -E
    WLR_LIBINPUT_NO_DEVICES=1 -p UnsetEnvironment="WAYLAND_DISPLAY DISPLAY
    SWAYSOCK HYPRLAND_INSTANCE_SIGNATURE" sway -c <config>` (from a shell it
    is killed as it starts), and stop that unit afterwards.
  - Ask it for its display (`swaymsg exec` of a shell that writes
    `$WAYLAND_DISPLAY` to a file, with `SWAYSOCK` at
    `/run/user/<uid>/sway-ipc.<uid>.<its pid>.sock`) and check that it is not
    the desktop's own before sending it anything.
  - azmusic gets that display as a full path
    (`WAYLAND_DISPLAY=/run/user/<uid>/wayland-2`), since its
    `XDG_RUNTIME_DIR` is scratch, with `QT_QPA_PLATFORM=wayland`, `DISPLAY`
    unset and `dbus-run-session -- azmusic --new-instance`.
  - `grim` takes the picture. Clicks and the wheel need a client of
    wlroots' virtual pointer, which has to stay connected for as long as
    something is to be seen pointed at (a tooltip), with no `hide_cursor`
    in sway's config: hiding the cursor counts as leaving the window. Keys come from `wtype`, after a click in the
    window, and **in one call that begins with a pause**: `wtype -s 400 -M
    ctrl -k f -m ctrl -s 400 rain -k Return`. Each call is a keyboard of
    its own, and what one sends at once is lost. As it ends the window
    loses the keyboard and what had it: a walk with Tab is one call, with
    pauses for `grim` in between.
- The System theme in a headless run takes whatever palette the platform
  theme named in `QT_QPA_PLATFORMTHEME` gives, so screenshots differ from
  machine to machine unless a test picks a built-in theme. The portal a
  private bus starts offers light or dark through `gsettings set
  org.gnome.desktop.interface color-scheme` (kept in the scratch
  `XDG_CONFIG_HOME`), and no accent colour.
- **`qmllint` on `PATH` may be Qt 5's** (`/usr/bin/qmllint`, "qmllint
  1.0", on Arch with `qt5-declarative` installed): it checks syntax only
  and passes anything else, a planted mistake included. Qt 6's is
  `/usr/lib/qt6/bin/qmllint`. With Qt 6.12 it exits 0 and prints nearly 200
  warnings for this tree, nearly all "Unqualified access" from delegates
  and `Member "length" not found on type "QString"` on CXX-Qt
  properties; read what it says about a file you changed instead of
  trusting the exit code. A QML mistake that matters shows in a headless
  run's log.
- **The plugin host's tests build their guest beside the nearest
  `CACHEDIR.TAG` above the test program**, so every build folder under
  `target/` without a tag of its own shares `target/plugin-test-guest`,
  and so do several git worktrees building into one target folder. Cargo
  takes a guest built from another worktree's sources as up to date; the
  tests then fail fourteen at a time with "waited a minute for the plugin
  to run". Give a copied build folder its own `CACHEDIR.TAG`, or remove
  `target/plugin-test-guest/wasm32-wasip2` and run again.
- **A write to the disk can take a second on GitHub's machines.** Three
  tests that gave one 100 or 500 ms failed there on the day of 0.7.0 and
  never here (2026-12-29). A test waits for what it wants to see, never
  for a time in which it ought to have happened. To try one on such a disk, give the test program an
  `LD_PRELOAD` library of a few lines whose `fsync` and `fdatasync` sleep
  for a second and a half first.
- **A Unix socket's path is at most 107 bytes.** The Discord tests put
  their sockets under `/tmp` when `TMPDIR` is too long for that
  (`Scratch` in `discord/ipc.rs`); a new test that binds a socket should
  use it too.
- `HTTPS_PROXY=http://127.0.0.1:9` keeps a headless run's plugins off the
  network: every request fails at once and Lyrics Overlay falls through
  to the service's lyrics. The fake provider has plain lyrics for its
  first and fourth track, timed ones for its second, and none for the
  rest; comments under its first two tracks; one podcast; and, signed
  in, two uploaded songs.
- **Run every such check inside `dbus-run-session`.** The developer usually
  has their own azmusic open. On the real session bus a test launch hands
  over to it, and anything the test then sends over MPRIS (a `Quit`, a
  `Next`) lands on their player. A private bus
  keeps a test to itself; single instance, MPRIS and second-launch links
  all still work inside it. It leaves `xdg-desktop-portal` helpers behind:
  stop the ones the run started, and no others.
- **A service the private bus starts on demand gets the bus's
  environment, not the test's.** Started from the
  desktop with its display still set, a portal's file chooser opens on
  the developer's real screen. So `WAYLAND_DISPLAY` names the headless
  sway, `DISPLAY` is unset, and `HOME` and the `XDG_*_HOME` directories
  point at scratch, all before `dbus-run-session` starts the bus.
- **Qt opens a link through the desktop portal** (Qt 6.12), not through
  `xdg-open`, so a stand-in for that on `PATH` catches nothing: the
  portal of the private bus started the developer's own Firefox on the
  virtual display (2026-12-24). Before trying anything that opens a page,
  name a handler of your own for `x-scheme-handler/https` in the scratch
  `mimeapps.list`, and check it with `gio mime x-scheme-handler/https` in
  that environment. To ask azmusic something over MPRIS use `gdbus call`:
  `dbus-send` sends a signal, which nobody hears, unless it is given
  `--print-reply`.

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
- **There are several sources, and the window shows one.** The binary
  registers YouTube Music, Local files (`azmusic-provider-local`),
  Jellyfin and Emby (`azmusic-provider-jellyfin`), Subsonic
  (`azmusic-provider-subsonic`), Lyrion (`azmusic-provider-lyrion`),
  UPnP/DLNA (`azmusic-provider-upnp`), internet radio
  (`azmusic-provider-radio`), podcasts (`azmusic-provider-podcasts`)
  and the Internet Archive (`azmusic-provider-archive`);
  `--demo` has the made-up service and Local files. **Making a
  provider asks nothing and starts nothing**: no request, no name
  looked up, no folder made, no thread, until its source is on and
  asked something. Nine are made at every start-up, so one that did
  would cost every user whatever they have switched on.
  `settings.sources.enabled` says which are on; where it names no provider
  there is, the first registered one is on, and the last one on cannot be
  switched off. **A source that is off is asked nothing**: not who is
  signed in, not what it needs. `App::source` is the one on show and
  `App::sources` the list; the interface asks `Context::source()` wherever
  it used to hold one provider, and the `Sources` singleton (`sources.rs`)
  is what QML reads. On `Event::SourceChanged` every page model turns to
  the new source (see *Each source keeps its place* below). The queue
  holds tracks of any source, so anything about one
  track (like, comments, lyrics) goes by that track's own provider:
  `Sources.ratable` in QML, never `Account.state`, which is the source on
  show. A name in `enabled` that is no provider of this run (the demo's
  `fake` in an ordinary run) is left where it is. Decision record 11.
- **A provider says what sort of source it is** (`Provider::kind`), and
  the window picks its icon by that (`Icons.ofSource`): never a service's
  logo. It is the program's own word, so an add-on is always `AddOn` and
  is not asked.
- **Each source keeps its place.** `PageModel` has one `PageCache` for
  each source and the page and history the user left in each
  (`turn_to`, `take_up`, `resume` in `pages.rs`), `SearchModel` one
  search (`change_source`), and `Main.qml` which of the two was on show
  (`leaveSource`, `enterSource`). Two of the three hear of a switch apart
  from each other, so everything in `PageModel` that opens a page, asks
  for one or follows an event calls `turn` first. The settings close the
  open page, so a source left from there has no place. A search that
  failed, or whose source has another account or was looked at again
  since (`outdated_by`), is made again when it is gone back to. How far
  down a page or a search the user was is kept with it (`Place`). An
  answer goes into the cache of the source it was asked of, and **what
  the user changes is applied to all the caches** (`caches`): keep that
  when adding an event. Nothing is asked of a source that is not on show.
- **A source with a notice is off until the user has agreed to it**
  (`Provider::notice`, decision record 14). `App::on` leaves it out
  whatever the settings name, and `App::provider`, which is how the core
  gets a provider to ask something of, answers `CoreError::NotAgreed`:
  a song of it in an offline playlist or a link to it asks nothing
  either. Use `App::known` only for what a provider answers without
  being asked anything (its name, its capabilities). Neither may be
  called with the state locked. `Command::AgreeToSource` carries the
  words that were shown and is taken only if they are the ones the
  provider has now; `settings.sources.agreed` keeps a digest of them,
  never the words, so changed words are agreed to afresh.
  `SetSourceEnabled` never agrees to anything. In the interface the
  switch opens `SourceNoticeDialog.qml`, which hands the words back
  letter for letter. The switch is put back with `toggle()`: setting
  `checked` from QML ends the `Binding` that shows the setting.
- **azmusic lists add-on sources and installs none.** `add_ons.rs` in the
  core holds the ones it knows of (what each is, its risk, its page), and
  `App::add_ons` answers those whose id no registered provider has. The
  settings show them under "More sources" with a button that opens the
  page in the browser. Do not add a download.
- **An add-on source is a program azmusic starts and speaks to**
  (decision record 14, 2026-12-26). `azmusic-provider-remote` holds both
  ends: `RemoteProvider` is a `Provider` like any other to the core, made
  from a `source.toml` found in `AZMUSIC_SOURCES`,
  `$XDG_DATA_HOME/azmusic/sources` or `lib/azmusic/sources` beside the
  prefix, and `Link` is what the add-on's own `main` serves through. The
  link is lines of JSON over the program's standard input and output.
  `add_ons.rs` in the binary finds them in an ordinary run (never under
  `--demo`), lists them after the built-in sources, tells each
  provider whether its source is on (`set_switched_on`) and ends the
  programs at quit; `signals.rs` ends them without waiting
  (`RemoteProvider::end_now`) when azmusic is ended at once. Finding
  one reads its file only: the program is started at the first thing
  the core asks. That is not only of a source that is on: **a song
  queued from a source still plays after the source is switched off**,
  so nothing is refused of an off source; its program is ended by the
  provider instead, at once when nothing waits for it and else after
  three idle minutes, by a task that exists only while the source is off
  and a program runs. Until the program has run `source.toml` says what
  the source can do, so it must say what the program then says. An
  add-on runs with all the user's rights; what the crate guards is
  azmusic, and **every answer is walked before it is believed**
  (`answers.rs`): an id must be the add-on's own or its row is dropped
  (a row of `ytmusic:` would be rated or deleted there), and its own
  text plain and at most 256 bytes (`is_id`: the core logs ids as they
  are, and `azmusic-model` takes any text), a stream must
  be `https` or `http` on this computer (the engine checks only pieces),
  a picture `https`, and an add-on's own words (errors, notes,
  requirements, notices) go through `plain`. The structs are taken apart
  with no `..` on purpose: a new field of a model type, a new `Item` or
  a new answer type does not compile there until it is dealt with. Also:
  what is asked about the secret is answered one at a time with the
  reader waiting, and no built-in source's id is an add-on's
  (`RESERVED` in `manifest.rs`: add a new built-in source's there). **A call that runs out of time fails
  by itself; the program is ended only when it is stuck**: a call
  waited its whole two minutes and not a line came from the program in
  them (`Pace` in `host.rs`), and no sign-in waits for the user on the
  same program (`ForTheUser`). The time azmusic's own store takes to
  answer the add-on about its secret counts against no call, since a
  keyring waits for the user. Nothing keeps time for any of it: it is
  looked at when a call's own wait runs out, so do not add a watchdog.
  `auth_state` never answers "nobody" while a sign-in is kept for the
  source: last heard, else asked twice, else `Expired`. **`sign_out`
  works without the add-on** (`RemoteProvider::forget`): when the
  trouble is the link's and not an answer of the add-on's, azmusic ends
  any program that still runs, clears the store under the source's id
  and notes nobody. Asking the store for a program and clearing it take
  turns (`store_turn`), or a sign-in on its way would be kept again:
  ask the store for an add-on nowhere else. **A link taken
  out of the provider's state is always ended**: it is taken only as a
  `Taken`, which closes it when let go of, wherever the future that
  took it was dropped, and which keeps it listed (`LinkState::ending`)
  so that `shut_down`, `end_now` and a dropped provider still find the
  program. Take a link no other way before an `await`. A new method of `Provider` needs a `Call` in `wire.rs`
  and both ends, or an add-on never hears of it. It has met the Tidal
  add-on's program and the made-up one, never an AppImage.
- **To try an add-on headless**: an ordinary run with
  `AZMUSIC_SECRETS=memory`, `[sources] enabled = ["local"]` in the
  scratch settings, `AZMUSIC_SOURCES` at a folder holding one folder an
  add-on, the whole of it inside `unshare --map-current-user -n` so that
  neither azmusic nor the add-on reaches a service. The made-up service
  as an add-on is `cargo build -p azmusic-provider-remote --features
  fake-source --bin azmusic-fake-source`; give it a `source.toml` beside
  it. The sign-in dialog grows as it is used, so take a screenshot
  before each click by coordinate.
- **An address copied back is a secret** (`SignInMethod::PastedLink`,
  `Credentials::Address`): the code in it signs in. `Account` hands it to
  the core and keeps it nowhere, the field is emptied as it is sent, and
  no error or log line repeats it. A page to sign in on is opened only
  if it is `https`.
- **A provider says how it is signed in to and whether it plays from
  folders** (`sign_in_methods`, `sign_in_link`, `sign_in_page`, `plays_folders`);
  `SignInDialog.qml` and the settings draw from that and name no
  service. The folders are kept by provider id
  (`settings.sources.folders`, `Command::SetSourceFolders`), and the
  binary's `local.rs` tells the Local files provider, passes its scan on
  as the source's note (`Command::SetSourceNote`) and asks for the pages
  to be read again when a scan ends (`NoteSourceRefreshed`).
- **A provider also says what a server of it takes, what its library
  has and what its categories are** (`server_sign_in`,
  `library_sections`, `categories_name`; all three answer without
  asking anything, and an add-on says them in its description and its
  `source.toml`). The core carries them in `Source`, `Account.aim`
  turns the first into `serverUser`, `serverPassword` (`required`,
  `optional`, `unused`) and `passwordKept`, and `SignInDialog.qml`
  shows, hides and requires its fields by them and **says of the
  password what the provider says**: `password_kept` is for a provider
  that has nothing but the password to keep, and a provider that keeps
  it without saying so makes the window lie. `Account::sign_in_to_server`
  drops what the source does not take (`server_credentials`). The
  library's tabs are `Sources.librarySections`, the listed parts the
  source can also do (`shown_sections` in `pages.rs`); the library
  opens on the first, and a source with none has no Library in the
  sidebar. A category row's line and the heading over the moods are
  `categories_name` where there is one (`Sources.categoriesName`,
  `category_line` in `items.rs`): a folder is not a mood. The podcasts
  provider still lists every part, since another change owned that
  crate when this was written.
- **A source may be signed in to by picking from what it finds**
  (`SignInMethod::Pick`, `Provider::sign_in_choices`,
  `Credentials::Choice`). **A look may search the user's network, so it
  is made only when asked**: `App::sign_in_choices` is called by
  `Account.lookForChoices`, which `SignInDialog.qml` calls as it opens
  for such a source and from *Look again*, and by nothing else. Not at
  start-up, not on a timer, and never of a source that is off
  (`CoreError::SourceOff`) or not agreed to. Closing the window gives up
  a look under way (`forgetChoices`), and a late answer is dropped by
  its number. What was found is plain, at most 256 letters a text and
  64 rows (`SignInChoice::LONGEST`, `MOST`), in the provider, again in `answers.rs` for an add-on, and again
  in `choices_shown`. In the window the found are a list that is one Tab
  stop, a row is never disabled, and *Look again* stays enabled while
  it looks so that it keeps the keyboard.
- **Lyrion keeps the password itself**, where a server asks for one:
  it has HTTP Basic and nothing to keep in a password's place. The
  crate says so (`server_sign_in`), the window tells the user before
  they type it, and the server's refusal says it again. Most servers
  ask nobody who they are, so both fields may be left empty, and what
  is typed for such a server is neither sent nor kept. Looking for the
  server follows a redirect only on the host the user typed (another
  path, or `http` to `https`), since the password goes to what is found.
  It has met one real server, Lyrion Music Server 9.1.1.
- **UPnP/DLNA has no accounts: signing in is choosing a server**, from
  the list or by its address, and the user name and password are
  `unused`. **A server found again by its id is taken only at the
  address it was kept at**, on whatever port; one that answers from
  another address is asked nothing, and the user is to choose again. Until
  they do, the kept address is looked at again when something is asked
  after `HOLD_OFF`, so a server that was only away for a moment comes
  back by itself.
  Its folders are `Item::Category`, named "Folders". It has
  met one real server (MiniDLNA 1.3.3 in a container) and no device on
  a real network; the window has met it only with stand-ins. **To try
  it headless** the search has to reach a stand-in without touching the
  crate's address rules: `unshare --map-current-user -n -p -f
  --mount-proc --kill-child --keep-caps`, then `ip link set lo up`,
  `ip link set lo multicast on` and `ip route add 239.0.0.0/8 dev lo`
  inside it, with a stand-in that joins 239.255.255.250 on 127.0.0.1,
  port 1900, and answers with a `LOCATION` on 127.0.0.1. The process
  namespace ends the portal helpers of the private bus with the run.
- **Local files gives out only what it scanned.** A track id is a digest
  looked up among the scanned files, never a path, and a cover comes
  from inside a scanned folder or the provider's own cache
  (`$XDG_CACHE_HOME/azmusic/local`). Keep both: an id or a cover address
  from outside must not make it open a file. **Switched off it scans and
  lists nothing** (`switch_off`), and answers for a song, its album and its
  artist from what it read before (`recall`), of the folders the settings
  still name: a queued song outlives the switch.
- **Jellyfin's key goes in the `Authorization` header and nowhere else**,
  audio included (`StreamDescriptor` headers; its `Debug` hides header
  values). A redirect is never followed with a password or a key, and
  while looking for the server only on the host the user typed
  (`follow` in `address.rs`, for both flavours). The audio's redirects
  are the engine's relay's to judge (see *A stream with a sign-in*
  below). Plain
  `http` is tried unasked only for this computer, a private address or a
  `.local` name (`address.rs`), and a playlist is deleted only after the
  server says it is one the user may edit. It has never met a real
  server (2026-12-24): its tests and the headless window met stand-ins
  written from the same API description. Say so when changing it.
  **Emby is a second flavour of the same crate**
  (`JellyfinProvider::emby`, id `emby`; `flavour.rs` says where the two
  differ), held to the same rules and never tried on a real server
  either (2026-12-26). Its key goes in `X-Emby-Token` and nowhere else,
  though Emby's page on audio asks for `api_key` in the address. It
  neither saves nor gives lyrics: Emby sells both as Emby Premiere.
- **A Subsonic address is as good as a password.** The API has no
  header for a sign-in: `u`, a salt and the MD5 of password and salt go
  in the query of every request, the audio's included. So: one salt and
  token pair is made at sign-in and kept, never the password, and a
  server that only takes the password itself (API before 1.13, Nextcloud
  Music) is refused in words; nothing in the crate logs an address, only
  the endpoint's name, and no error repeats the HTTP library's words or
  the server's; **a cover's address never leaves the crate**, since
  MPRIS publishes cover addresses to the session bus: `covers.rs`
  fetches covers itself, four at a time and for at most four seconds a
  page, and hands out `file://` addresses of files that are there. The
  stream address has to reach the engine, so `StreamDescriptor`'s `Debug`
  leaves out everything after the path, and its `own_server` is set,
  since no header says that this stream needs care: mpv is then given an
  address of the relay and never this one. The engine also sets mpv's
  `title` and `force-media-title` to "azmusic": mpv otherwise names its
  stream to the sound server after the end of the address, query
  included. Keep all of that, and never add a log line, an event or an
  MPRIS field that carries a stream address. The leak test in the
  crate's `tests.rs` reads every value, error and log line at TRACE for
  the token, the salt and the password; a new request goes through it.
  It met Navidrome, Gonic, Koel, Ampache and Funkwhale on 2026-12-26,
  each in a container (`tests/real_server.rs`, ignored, is how:
  `AZMUSIC_TRY_SUBSONIC_URL`, `_USER`, `_PASSWORD`);
  `docs/src/user/subsonic-servers.md` says what each does differently,
  and the workarounds for Ampache are there on purpose.
- **The Internet Archive source is two collections and no more**
  (`etree`, the live music archive, and `netlabels`): what may be done
  with the rest of the archive differs item by item. The crate holds
  both what it asks for and what it is answered to those two, so an id
  from a link or an old queue that is of neither is refused. A
  recording the archive gives for listening only plays and answers
  `ProviderError::NotForSaving`, which the core tells the user and
  counts against no source (`only_this` in `app/saving.rs`): use it
  for any song a source can play and may not save.
- **The radio directory is asked at one of several servers, found by
  one name lookup** (`all.api.radio-browser.info`, shuffled, the next
  one on a failure, looked up again after an hour), as its own
  documentation asks; a station's address is the directory's word and
  is taken only as `http` or `https` with no user in it and no host on
  the listener's own network. **That rule is held on the address handed
  to the engine and no further**: mpv follows a redirect and opens the
  entries of a playlist it is served, and so does the relay that stands
  in for a UPnP server, so a station, or the server
  the user chose, can still have azmusic ask another machine for something
  (unheard, as a page in a browser can); nothing that works on both
  mpv 0.37 and 0.42 holds it back, and the docs must not promise it. The stations a listener keeps are whole
  in `stations.json` under the data folder, so they play with the
  directory out of reach. The count of listens goes through
  `report_played`, so `playback.report_plays` governs it. No real
  station had been played when it was built (2026-12-26).
- **Discord is sent a cover only for a track with a public link**
  (`Provider::track_url`), or a local or Jellyfin song would publish the
  user's own server's address.
- **Tidal is an add-on source in its own repository** since 2026-12-26
  (decision record 14): `Azalea224/azmusic-tidal`, which builds on
  `azmusic-model`, `azmusic-provider` and `azmusic-provider-remote` from
  this repository's `main`, so a change to those three is a change to
  it. Nothing in this repository may use an application id taken from
  Tidal's own programs, and nothing anywhere gets around copy
  protection.
- **A saved song stays the song it was** (decision record 13,
  2026-12-25). The core keeps an offline library (`offline/store.rs`:
  `library.json` and `files/` under the folder `App::with_offline` is
  given; `App::new` has none). A track that is saved keeps its id and
  its provider, so likes, radio and pages go on as before; only
  `resolve` changes, which asks `saved_stream` first and plays the
  file, the provider asked nothing. That holds for a song of a source
  with its own player too: a saved one plays in the engine
  (`plays_by_itself` is false for it). A file that has gone is noticed
  there, the save forgotten, and the song comes from its source again. The saved songs and the offline playlists are listed by a
  provider of the core's own, id `offline` (`offline/source.rs`,
  `OFFLINE_SOURCE`), which the core registers itself and switches on the
  first time the library stops being empty. An offline playlist's id is
  `offline:<16 hex>` and its tracks are of any source; it is made and
  filled with `Command::CreateOfflinePlaylist` and
  `AddToOfflinePlaylist`, and renamed, emptied and deleted with the
  ordinary playlist commands. Adding to one also saves, where the
  track's provider can.
- **A provider saves; the core believes nothing it says**
  (`Provider::save`, `Capability::Saving`, `SaveTarget` in
  `azmusic-provider/src/save.rs`). A provider writes inside the target's
  scratch folder (`<stem>.part`) and hands back `<stem>.<ext>` in the
  target's folder; the core takes it only if `SaveTarget::holds` says
  so and it is a regular file that is not empty, never a link, and then
  gives it a readable name (`offline/names.rs`). The stem is a digest of
  the track's id, never the id itself or a title: nothing from outside
  is ever a path. A new saver keeps to the limits the others have: a
  time limit, a size limit, its program ended as a group, its scratch
  folder removed whatever happens, and no secret in an error. A
  `SavedFile::note` is the provider's own sentences, never a program's
  or a server's words: it is shown and logged.
- **Saves go one at a time, slowly, and give up early**
  (`app/saving.rs`): one song at a time, `SAVE_GAP` between two,
  `SAVE_LIMIT` for one, and after `FAILURES_IN_A_ROW` failures in a row
  from one source the rest of that source's songs is marked not tried
  and it is asked nothing more. Only a save the source was asked for
  counts; a failure nobody was asked about (the source is off, the
  folder cannot be used) is told to all that wait of that source at
  once, since nothing slows such failures down. **What changes for many
  tracks is one `Event::SaveChanged` that names them all**, never one
  event each: the channel holds 256. Only the first failure of a batch goes through `emit_error`;
  the rest are read from `App::saves`. `SaveTracks` on a page of mixed
  sources passes over the songs whose source cannot save, unless none
  can. `queue_saves` asks which sources can save before it takes the
  state lock: `on()` and `can_save` take it too, and the lock is not
  one that can be taken twice. What waits is not kept across a restart. Do not
  add a retry, a second save at a time, or anything that saves without
  the user asking for those tracks: every save is a request to a
  service, and a burst of them is what gets an address refused.
- **A YouTube Music save is always made as the account**, whatever
  `playback.signed_in_streams` says, and so is offered only signed in.
  The provider says so in `Provider::save_notice`; the core holds the
  tracks (`App::save_notice`, `Event::SaveNoticeChanged`) until the
  user has answered once (`Command::AnswerSaveNotice`, kept as
  `settings.offline.agreed`), and a no drops them. A provider whose
  saving carries a risk the user should hear of says it the same way.
  The save runs yt-dlp in the scratch folder with what a configuration
  of the user's could spoil overruled (`OVERRULED` in `ytdlp.rs`), and
  takes a file only when yt-dlp says it is the song asked for
  (`saving::SAID`); keep both when changing the command. The command
  line can be tried against the real yt-dlp with no network:
  `--enable-file-urls --load-info-json` and a made-up info file whose
  `url` is a `file://` address, in place of the song's address, with
  `HOME` and `XDG_CONFIG_HOME` at scratch. That was done on 2026-12-25
  with yt-dlp 2026.12.12; a save from YouTube itself was not.
- **Jellyfin saves through `Items/<id>/Download`**, which the server
  refuses for an account that may not download, and Subsonic through
  `download`: the file the server has, untouched. Both keep their
  crates' rules about the key and the address, and the leak tests read
  a save too. Neither has met a real server.
- **The interface reads saving through the `Offline` singleton**
  (`offline.rs` in `azmusic-ui-qt`) and sends a save from the list that
  holds the track (`saveRow`, `addRowToOffline`, `newOfflinePlaylist` on
  `PageModel`, `SearchModel` and `QueueModel`): a command needs the
  whole track, and only the list has it. The two that open a window
  or a dialog first take the track's id beside the row, since the
  row may be another song by then. Each track row has the role `saved`
  (`no`, `waiting`, `saving`, `saved`, `failed`); a binding that calls
  `Offline.stateOf` reads `Offline.revision` to run again. Saving is
  offered by `Sources.canSave(trackId)`, asked as a menu opens, never by
  the source on show. A playlist made in a source that is not on show
  is kept out of that source's lists (`PageModel`,
  `Account.playlistNames`): keep that, or an offline playlist turns up
  under a service's "Add to playlist". The fake service saves only
  signed in (`demo`), as YouTube Music does, and its saves never fail:
  a failed save has only met unit tests.
- **Ctrl+C and SIGTERM are a quit** (`signals.rs` in the binary): the
  first one dispatches `Command::Quit`, so `App::shut_down` ends a save
  under way and silences a source's own player; a second one, or ten
  seconds, ends azmusic at once. A headless test may therefore end its
  azmusic with `kill` and expect exit 0.
- **A song's link is made from its id** (`Provider::track_url`,
  `Sources.trackLink`), never taken from the service's own share
  answer, so it carries no tracker. `LinkClipboard.qml` copies it and
  `App.say` shows a passing notice (`Notice.qml`), which is for words
  that need no answer; a failure still goes through `emit_error`.
- **What plays may be a provider's own player** (`Capability::OwnPlayer`,
  `Playback::Session`). `App::steer` is how a transport command reaches
  the engine or that player: never call the engine directly for the
  current track. While the track is still being found neither has it: a
  Play or a Pause is kept (`State::to_play`) and shown at once, a track
  that is to wait being `Paused` and not `Loading`, which MPRIS takes for
  playing. The same while the engine buffers (`State::buffering`): paused
  as it goes straight on to a song of another format, mpv 0.37 never says
  so, and with "loading" left on show the next press is another pause.
  A provider with its own player is asked only when it is the track's
  turn (`plays_by_itself` keeps it out of `prepare_next`), since asking is
  playing. The player is told to stop before the next track is asked for
  (`let_go`, three seconds at most), what it says about an earlier load is
  dropped, and `App::shut_down`, which the binary waits for after the
  window has closed, silences it. It plays at normal speed only, which is
  what `PlayerSnapshot::own_player` is for.
- **Providers are judged by a shared conformance suite**
  (`azmusic_provider::testkit::check_conformance`); a capability a provider
  advertises must work. `FakeProvider` and `NullEngine` back the core's tests
  and `--demo`. A service that answers nobody signed out is held to
  `testkit::check_members_only` instead.
- Several crates are still mostly groundwork for later milestones
  (`azmusic-plugin-*`, parts of `azmusic-theme`). In `azmusic-integrations`
  MPRIS, the tray, single instance, Discord presence and the login entry
  are live, started by the binary.
- **Integrations reach the window through the App API too.** MPRIS and a
  second launch ask for `Command::ShowWindow` and `Command::Quit`; the interface hears
  `Event::ShowWindowRequested` and `Event::QuitRequested`. A track that
  cannot be loaded is sent as `Event::Error` whoever asked, so a failed
  media-key press still shows in the window. An event is only heard by
  who is listening, and tasks started with the application can fail
  before there is a window: the core sends every failure through
  `emit_error`, which keeps the first few until the player bar takes
  them with `App::subscribe_from_the_start`. Send a new failure that
  way, never as a bare `Event::Error`. **A listener that falls behind
  misses events.** `App::listen` (`app/listener.rs`) gives it
  `Heard::Missed`, on which it reads what it shows from the `App` again,
  and then the missed events that are said only once (a failure, a quit,
  a rating, a change to a playlist or an account), of which the last 64
  are kept. `said_once` names every event: a new one has to be sorted
  there, and one that is said often must not be among the kept.
  Whatever shows failures, obeys requests or follows ratings and
  playlists uses `listen`; plain `subscribe` is for a client that can
  read everything again. The WIT file in `azmusic-plugin-api/wit/` is a draft.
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
  `Event::RequirementsChanged` only when the answer differs. **Both ask
  the sources that are on at the same time and take each answer as it
  comes**, and switching a source on or off waits for neither, since an
  add-on's program may be silent for a while. An answer that is late is
  dropped: `requirements_asked` counts the looks, and `account_turns`
  the times who is signed in was asked, heard, or ended by a switch.
  Send a new way of learning either through the same counts. The notice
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
  `ipc::socket_dirs` reads the real environment. The application is
  `discord::APPLICATION_ID` (azmusic's own, built in since 2026-12-24)
  or the one `AZMUSIC_DISCORD_APP_ID` names; with none nothing is
  started. `--new-instance` and plain `--demo` leave Discord alone, so
  an ordinary run on the developer's desk now shows on their Discord
  when the setting is on. The link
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
- **A release is signed, and the updater checks before it believes the
  checksums.** `updater/signature.rs` holds the keys built in
  (`RELEASE_KEYS`, empty until the owner makes the key: then nothing is
  asked for) and the check, which is the system OpenSSL's Ed25519 over
  the whole of `SHA256SUMS`. With a key built in, `signed` refuses a
  release with no `SHA256SUMS.sig` or whose AppImage is not named
  `azmusic-<version>-<arch>.AppImage` for the tag's version, and
  `download_and_replace` verifies before it asks for the AppImage. Keep
  the name check: the signature covers the list, and the list only
  vouches for the names in it. For the same reason a signed list is read
  by `checksum_in_signed`, never by the lenient `checksum_for`: every
  line exactly as `sha256sum` writes it, the file named once, no other
  version's AppImage; and `release-signing.sh sign` holds a list to the
  same rules and to the files beside it before it signs. Change the two
  together. A build with a key installs no pre-release. A key that
  cannot be read, or one of the keys anyone can sign for
  (`NOBODYS_KEYS`), makes the check stricter, never laxer. No environment variable or setting may add a
  key or skip the check; a test gets its keys through `Setup`.
  `packaging/release-signing.sh` is the maintainer's side.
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
  The offer is what the Lyrics page is until the plugin runs:
  `PluginOffer.qml`, which shows the permissions through
  `PluginAsks.qml`, the same sentence the settings use. Declined for
  good, the bar's Lyrics button goes until the plugin runs. An older `target/plugins` without the key shows no offer: run
  `just plugins` again.
- **Lyrics are asked for only when someone is looking.** `App::lyrics`
  passes through to `Provider::lyrics`; nothing in the core calls it. The
  plugin host offers it to plugins as `lyrics.service` behind the
  `service_lyrics` permission, only for the track that is loaded, keeps
  what it heard and waits half a minute after a failure. Lyrics Overlay
  asks NetEase (`music.163.com`, unsigned,
  `plugins/lyrics-overlay/src/netease.rs`), then LRCLIB, then the
  service. A NetEase result is taken only when title, an artist and the
  length match; an artist the service shows in Latin letters and NetEase
  in the artist's own writing is taken on a title in that writing or the
  same album, and a length within two seconds (`read_search`). Do not
  loosen that further: lyrics of another song are worse than none. No song's real lyrics go into the repository: fixtures
  keep the shape and the time tags with made-up lines.
- **Plugins do not draw.** They describe widgets for four slots
  (`PluginSlot`); `extensions.rs` hands them to QML as JSON text and
  `PluginWidgets.qml` draws them, with `PluginOverlay.qml` for lines of
  lyrics. A new widget kind goes into the WIT file, the host's mapping,
  `PluginWidget`, `widget_json` and `PluginWidgets.qml`, in that order.
  The core keeps widgets only for a plugin it lists as running, so the
  host says a plugin runs before it starts it. `PluginWidgets.qml`
  builds every control afresh on each render and so holds a render back
  while one is pressed; keep that, or clicks are lost under a plugin
  that renders every second. A control built afresh takes the keyboard
  back only if it had it with a focus ring (`visualFocus`): after a
  mouse click it must not, or Space presses it instead of pausing.
- **azmusic works the lyrics plugin's two switches and draws neither**
  (`work_the_lyrics` in `extensions.rs`; only for the plugin that ships
  with azmusic). `visible` is the user's stored choice, the line being
  sung over the other pages. `look` is whether to ask for lyrics now: it
  is off at every start, is never stored, and while it is off the plugin
  asks nobody anything. The Lyrics page being open and seen
  (`lyricsRead` in `Main.qml`; a window hidden for the mini player or in
  the tray does not count) and that choice (`line_over_pages`) are the
  only two reasons to look. **Add no third, and store nothing that would
  have it look after a restart.** Keep the two names, and change both
  sides together. A lyrics plugin the user installed is not worked: its
  switches are drawn, for the user to press.
- **Lyrics are one button and one page.** `Plugins.lyrics` is `running`,
  `offered` or empty; the page and its offer are the same page to the
  user (`lyricsOpen` in `Main.qml`). What another plugin puts in the
  `overlay` slot is a second `PluginOverlay` with an entry in the
  sidebar. Either opens only when the user asks and any navigation puts
  it away (`overlayAway`, which starts true): a plugin showing something
  never takes the page from the user. `floating` in `Main.qml` says
  whose line floats, in the captions and in the mini player alike.
  `PluginCaptions.qml` floats the picked-out line over the foot of the
  page, or the first text the plugin shows there when no line is picked
  out, which then fades after six seconds. It takes no keyboard and is
  disabled while it shows nothing, so a press goes to the page under it.
  How it shows is `appearance.floating_lyrics` (`off`, `line`,
  `scroll`), read as `Theme.floatingLyrics`. The mini player shows the
  same lines beside the title (`MiniLyrics.qml`), rolling only where
  three rows fit. A `lines` widget may
  carry `starts-ms`, one for each line or none (the host drops any other
  count); on the page a press on such a line seeks through `Player`, so
  the plugin needs no `player_control` for it. That field changed the
  WIT record in place: a `target/plugins` from before 2026-12-24 does
  not load until `just plugins` is run again. Lyrics Overlay puts "These
  lyrics are not timed" before the source for that reason: keep a
  plugin's most useful words first.
- **A role gives what a plugin draws its place** (`provides` in the
  manifest, `Place` in `extensions.rs`): `lyrics` makes its overlay the
  Lyrics page, `sleep-timer` puts its sidebar panel behind *Sleep timer…*
  in the player bar's menu. Both hold for any plugin; only the offer is
  for shipped ones alone. With a `target/plugins` from before 2026-12-29
  the lyrics switch is drawn in the bar and the timer stays in the
  sidebar: run `just plugins`.
- **The player bar's widths are worked out in one place**, at the top of
  `PlayerBar.qml`, in multiples of `Theme.baseSize`. A new control needs
  a share there, and an entry in `PlayerMenu.qml` for when it has no
  room. The song's name keeps its room before anything else.
- **What a plugin may fetch from is judged by the address too**
  (`is_public` in `http.rs`): nothing at home, on this computer or kept
  for something else. 198.18.0.0/15 is let through on purpose: Clash,
  Mihomo and sing-box answer a lookup with an address out of it and take
  the request to the host that was asked for, whose certificate is still
  checked.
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
  that changes what is playing. A stop is numbered as a load is, and the
  end of a track, or a wish to move on when more tracks arrive, counts
  only while the load it was of is still the last. A load has two halves:
  `State::begin_load` is done in the same breath as the queue is moved,
  with the state held from the one to the other (`App::move_and_begin`
  for a command; let go of in between, the end of the track before moves
  the cursor a second time), and `finish_load` asks the service; the task
  that listens to the engine runs the second on a task of its own and
  never waits for a service. Once `App::shut_down` was called nothing is
  begun (`State::closing`): no load, no look ahead, no radio, no play
  report, whatever the engine says or a command asks, since the sources'
  programs are ended next. Anything new that asks a source to play, or
  for what to play, looks at it too.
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
  nothing. What the engine says of a state, an end or a failure is
  dropped while the core holds the engine unloaded (`State::unloaded`),
  and an end or a failure also until the engine has said a first word of
  the stream it was handed (`State::unheard`): an engine says that it is
  buffering, playing or paused before it says either. The engine is
  handed a stream, or stopped a moment after the state was changed, with
  its turn held (`engine_turn`, `silence`), never the state: a load may
  take it a second.
- **A broadcast is a stream that says `live`** (`StreamDescriptor::live`,
  carried to `PlayerSnapshot::live` as `own_player` is). It has no
  length whatever the engine reports, a `Seek` is dropped in
  `App::steer`, and it plays at normal speed, the set speed coming back
  with the next song. While one plays nothing is found or handed over
  to follow it, and one that follows a song is found ahead but never
  given to `queue_next`: what comes after a broadcast is the user's to
  ask for. Its end is a failure (`broadcast_ended`): playback stops,
  the queue stays where it is and the user is told once; a play (Space,
  MPRIS) loads the station again, the bar's button being off while
  nothing is loaded. The window shows "Live" where the length would be and
  MPRIS says `CanSeek` false and no `mpris:length`.
- **A stream with a sign-in is fetched by the engine's relay, not by
  mpv** (`relay.rs` in `azmusic-audio`, decision record 15). mpv follows
  a redirect with the headers it was given (0.37 with all of them, 0.42
  with all but `Authorization` and `Cookie`, which it then drops even
  for `http` to `https` on one host), and asks the system's proxy for
  everything. So a stream that `StreamDescriptor::needs_care` is loaded
  as an address on 127.0.0.1, and **mpv is never told a secret header
  nor the address of a user's own server**. It needs care when
  `own_server` is set (Jellyfin, Emby, Lyrion, Subsonic and UPnP set it,
  Podcasts for an episode on the user's own network, and `answers.rs` for
  an add-on that says nothing of a stream wholly on this computer;
  `direct` says that the provider's own client goes past the proxy) or
  when it has a header that is not on the short list of plain ones
  (`is_plain_header`): a name nobody knows counts as a secret. A new
  provider of a user's own server sets `own_server`. Everything else,
  YouTube's streams included, goes to mpv as it is, and so does an
  episode of a private podcast, though its address may be a secret.
  - **Redirects** (`relay/road.rs`): each request begins at the
    provider's address again and is judged at each step. The same host,
    scheme and port is home, and so is `https` on the same host after
    `http`; only home gets the stream's headers. Anywhere else is
    followed with none of them, and nothing brings them back in that
    request. Another port of the stream's own host is still asked past
    the proxy where home is, since the address may hold the sign-in.
    `https` to `http` is never followed. In a playlist
    (`relay/playlist.rs`) every address is replaced by one of the
    relay's and judged the same way, within limits in bytes.
  - **A connection that is lost and a server that is not there are told
    to mpv apart** (`Nothing`): a server that took the request and hung
    up is asked once more, and then mpv's connection is closed, on which
    0.42 tries again to pick up a song that broke off; a status ends the
    song there. One that takes no connection, or is silent for a minute,
    is a status, so that it fails at once.
  - **The listener is there only while a `Ticket` is held**, which the
    engine has for the loaded stream, the queued one and the last one
    taken back, which is kept for two seconds after a stop: asked for the
    next song the core stops the engine and then loads that very stream.
    Dropping it ends its transfers. The same descriptor gets
    the same address while a ticket for it lives, or mpv would fetch
    again what it already read ahead, at every `prepare_next`. A
    connection is answered only if its socket is among this process's
    own (`relay/ours.rs`, from `/proc`); without `/proc`, or without
    `MpvOptions::runtime`, such a stream is refused. Never play it
    unguarded instead.
  - The relay is also set as mpv's `http-proxy` for such a stream, since
    mpv would send even a request to 127.0.0.1 to the one the
    environment names. That is a global option, so it is a part of what
    is kept apart between streams (`Manner`).
  - The tests' https servers have a certificate made for the run, which
    only `Relay::trusting` takes. No setting or variable may add one.
- **A stream in pieces is played as an EDL the engine writes**
  (`StreamDescriptor::pieces`, `pieces.rs` in `azmusic-audio`, mpv's
  `!mp4_dash` header); a provider never writes one, `url` is then only
  for information, and only `https` addresses, or this computer's, are
  let through. mpv opens each part as it gets to it with the headers set
  at that moment, a stream it reads ahead and that was taken back
  included. So `queue_next` refuses a stream whose headers or proxy
  (`Manner`) differ from
  those of a stream in pieces mpv may still hold (the change then has a
  short gap), and `load` has mpv close everything first (`let_go`, a
  second at most, since the core waits with its state locked): keep
  both, or one service's headers go to another's server, and its parts
  to the wrong proxy. mpv 0.42 opens the parts of an HLS playlist the
  same way, so both hold for a loaded one too (`is_opened_as_it_plays`).
  The same headers
  are never set again while they are held (`use_manner`): setting them
  is several commands, and a part opened in between goes out without
  some. They are held until mpv is seen to have opened a later playlist
  entry (`is_past`), not until the song ends: what mpv read ahead stays
  open past that. A part that cannot
  be fetched ends the song early, and mpv reports that as its end.
  The AppImage has Ubuntu 24.04's mpv 0.37, which fetches with FFmpeg;
  0.42 as Arch builds it fetches with libcurl. Every valid address
  arrives as written on both, but for an escape in small letters in a
  path, which libcurl capitalises (`%2f` to `%2F`); a `%` that begins no
  escape becomes `%25` on the older one, and a test must not use one.
  Try a change to the engine on both: `cargo test -p azmusic-audio
  --features mpv` here, and again in an `ubuntu:24.04` container with
  `libmpv-dev`, `libssl-dev`, `ffmpeg`, `build-essential`, `pkg-config` and rustup, on
  a target folder of its own. Without ffmpeg the tests of streams in
  pieces and of HLS pass over themselves.
- **A change of audio quality is a change of what follows.**
  `Command::SetAudioQuality` clears the kept streams and calls
  `prepare_next`, exactly as `SetSignedInStreams` does: the track playing
  is never asked about again, and the next one is asked about after the
  usual wait. The mapping to yt-dlp's format selection is `format_for` in
  `ytdlp.rs`; every selector must end in a fallback.
- **The service is told what was played by the core, once per load that
  reaches "playing"** (`track_started`, `State::play_noted`): behind
  `Capability::PlayReporting`, only signed in (or to a source with no
  `Capability::Auth`, as the radio directory's count of listens), only with
  `playback.report_plays` on, on a task of its own, and a failure is
  logged at debug and nothing more. It asks the provider nothing about
  streams; keep it out of `stream_for` and `prepare_next`.
- **How far the listener got in an episode is the source's to keep,
  and the core's to tell** (`app/listening.rs`, `Capability::Positions`,
  `Listened`). For a track of a source that keeps places, `follow_place`
  asks `resume_at` beside the load, never in it: no load waits for the
  answer, and the track is sent there when it starts to play or when the
  answer comes, whichever is later. The source is told `SoFar` at most
  every fifteen seconds while the track plays, `LeftAt` when it is
  paused or left (`State::leave`, called by `begin_load`,
  `engine_unloaded`, `own_player_over` and `shut_down`, before the
  position is another track's), and `ToTheEnd` when it ended
  (`leave_at_the_end`), unless the end came more than half a minute
  short of its length, which is a stream that broke off. **Nothing is
  told of a track that never got as far as playing**, of one whose
  place could not be learned, or of one still on its way to its place
  (`settling`), so a load that was replaced leaves the kept place
  alone. Everything goes through one task in order (`keep_places`), the
  asking included, so a place is never asked before the one the track
  was just left at was told; `shut_down` waits three seconds for it and
  then closes it. A track of any other source costs one look at its
  capabilities a load and nothing while it plays: keep that. A
  broadcast has no place.
- **A podcast is followed at its own source** (`Capability::Subscriptions`,
  `Command::SetSubscribed`, `Event::SubscriptionChanged`), and a page
  says whether it is in `Podcast::subscribed`, which costs no request.
  `PageModel` shows the button only where the page's provider has the
  capability (`canSubscribe`), mends the kept page and drops the lists
  of what is followed. A show whose page cannot be read is still let go
  of: `show` takes `subscribed` from the row that led there. A list of
  shows (`Command::ImportSubscriptions`, `Capability::SubscriptionImport`)
  is read by the core, two mebibytes at most, and handed over as bytes;
  the window says how it went through `App.listImported`. What a source
  has the search field say (`Provider::search_hint`) is drawn by a
  `Label` of its own in `SearchPage.qml`, since a field's placeholder
  cannot be held to plain text.
  **What a stranger names (a redirect, a page, a feed's new address, a
  link) is asked as `Place::strangers`**, by a client whose name lookup
  drops numbers on the user's own network; only the host the user typed,
  or a list they imported, may lead there, and behind a proxy only the
  spelling of the address is judged. An address typed without a scheme
  goes out over plain `http` only when no connection was taken at all
  (`no_connection` in `http.rs`), never after a failed handshake or
  certificate. An episode's audio is opened by the player, which goes
  wherever it is led: the docs must not promise otherwise.
- **New episodes are looked for by the binary, and only while Podcasts
  is on show** (`podcasts.rs`, beside `local.rs`): when it comes on
  show, a little over half an hour after each look has ended while it
  stays, and once a list was imported.
  Nothing keeps time while another source is on show. A feed that could
  not be asked is the source's note, counted from what the provider
  keeps, never an error. The FakeProvider follows nothing until asked
  to, and only signed in.
- **A track that does not say its length is taken for a long one** when
  a kept stream is judged (`UNKNOWN_LENGTH` in `streams.rs`, two hours):
  what says nothing is as a rule a podcast episode. And no track asks for
  more than `MOST_NEEDED` of a stream, or one longer than a stream lasts
  would be asked about afresh at every turn.
- **Asking for a stream waits until the user has settled.** Every request
  to yt-dlp is one to YouTube, and a burst of them gets the address
  refused as a bot. A track whose stream is not at hand is asked about
  only after it has stayed current for `LOAD_DELAY`; `prepare_next` asks
  only once the queue has been left alone for `AHEAD_DELAY`, and only
  ever about the one track that follows. A failed load stops playback and
  does not move on to the next track. Keep all three, and do not add
  anything that asks about more of the queue.
  After a track that ended the engine is stopped within that first wait
  (`Begun::to_silence`), since mpv answers a stop only once it has played
  out the sound it holds, some 0.4 s. Keep the stop: of a list of several
  songs mpv goes on to the next. And keep it over before anything is
  asked: asking a source with its own player is playing.
  For the same reason do not stop the engine with the state held where a
  track may have ended by itself: the window asks for the state as it
  draws, and stood still. Use `App::silence` with the load's number. Only
  a stream that was taken back as mpv went on to it is still stopped so.
- **Catalogue pages are read through the App, and shown by the interface.**
  `App::album`, `App::artist` and `App::playlist` pass through to the
  provider. A link to one makes the core send `Event::OpenPageRequested`;
  nothing plays. The last one asked for before there was a window, as by
  a link that starts azmusic, is kept and given once to who calls
  `App::listen_for_pages`, which is `App` in the interface and nobody
  else. In the interface `PageModel` (`pages.rs`) holds the open
  page and the ones before it, and `items.rs` holds what it shares with
  `SearchModel`: rows that are a track, an album, an artist or a playlist,
  with one set of roles. On a page all but songs and episodes are drawn
  as cards; in the search results everything is a row. Playing a row queues the tracks under the same
  heading. Home, explore and the parts of the library are pages of
  `PageModel` too (`home`, `explore`, `library`), read through
  `App::home`, `App::explore` and `App::library`.
- **A page's list goes by lines, and everything else by `place`.**
  `cards.rs` lays a page out as lines: a song has one to itself, cards
  share one, as many as `CardGrid.qml` says there is room for. `index` in
  a delegate of `BrowsePage.qml` is the line; `place` is the number of
  the row in the model, which is what `play`, `enqueue`, `saveRow` and
  the song menu take. Hand them `index` and they act on another song. A
  `Layout` holds stretches and not an entry for each song: keep that, or
  a playlist of ten thousand costs memory.
- **The rows of `PageModel` change only through `stepped`, `take_out`,
  `put_in` and `changed`**, which work out which lines come, go or are
  drawn anew. A `begin_remove_rows` with a row's number is wrong on a
  page with cards.
- **Where the user was is asked of the list as they leave a page**
  (`placeAsked`, `notePlace`, `placeFound`; `ListPlace.qml`) and kept as
  a line and what is on it, never as pixels: with lines of several
  heights a `ListView` only estimates how long it is. Whatever is new
  that leaves a page goes through `leaving`. Set `rows.currentIndex`
  before opening a page or a menu from a row, or Back returns to another
  one.
- **The head of a page is in its list**, and a `ListView` hands the
  keyboard to its current row whenever that changes, taking it from the
  head. `BrowsePage.qml` hands it back (`head`, `headBy`).
- **The moods and genres are two more pages of `PageModel`** (`moods`,
  `category`), read through `App::moods` and `App::category`, which ask
  only a provider that advertises `Capability::Moods`. A mood or genre is
  a row of its own kind (`Item::Category`); on the moods page the rows
  are drawn by `CategoryGrid.qml` as buttons under the headings in
  `PageModel.groups`, not as list rows. Its colour reaches QML only as
  `#rrggbb` written from a number (role `stripe`) and is only ever a
  stripe beside theme-coloured text: keep both.
- **An episode of a podcast is a track.** `Item::Episode` wraps a `Track`
  with the day it came out and what it is about; `Item::track()` gives
  the track of either. To QML its `kind` is `track`, so it plays, queues
  and is rated like one. Its artist is whoever makes the show and its
  album the show's name with no id. A show is `Item::Podcast`, a page of
  `PageModel` (`podcast`). A new kind of `Item` needs an arm in every
  `match` on it, the test helpers `kinds` in `browse.rs` and `listing.rs`
  included.
- **Search suggestions are asked for by the interface and shown only for
  the text they answer.** `App::search_suggestions` passes through to the
  provider and asks nothing for a blank prefix. The `Suggestions`
  singleton (`suggestions.rs`) numbers its requests and sets `rows` and
  `prefix` together; `SearchSuggestions.qml` asks 200 ms after the last
  key and shows the rows only while the field holds `prefix`. A failure
  is silent. A search itself is made on Enter or a pick only: do not
  bring back a search at every pause beside the suggestions. The
  keyboard stays in the field, which forwards its keys to the list
  (`Keys.forwardTo`) and answers a shortcut's claim to a key with
  `suggestions.wants`; keep both when adding a window shortcut on
  Escape, Up, Down or Enter. Down brings the list back only after Escape
  put it away (`putAway`): after a search Down is the way from the field
  to the results.
- **Comments are asked for only when the user opens them.**
  `App::comments(track, more)` passes through to the provider and nothing
  in the core calls it. `CommentsModel` (`comments.rs` in the interface)
  holds one track's comments and keeps them while other tracks play;
  `CommentsPage.qml` offers the playing track's with a button. Keep that:
  asking per track would be a request to the service for every song.
- **Words from outside are plain text.** Every `Label` and `Text` in the
  interface says `textFormat: Text.PlainText`: left to itself Qt guesses,
  and draws a title, a name, a comment or a plugin's words as markup when
  they look like it, pictures included. A new label says so too. The one
  tooltip Qt keeps for every `ToolTip.text` is held to it as `Main.qml`
  starts, once it was made to exist; a `ToolTip` of one's own is not. And a
  picture's address is only passed on when it starts with `https://`
  (`is_picture_address` in the YouTube Music provider), since QML's
  `Image` would load a `file:` one as readily.
- **A control inside a list must not be disabled while it has the
  keyboard.** Qt then hands the keyboard to the list, `WheelScroll` hands
  it to the current row, and the view jumps there. The comments' *More*
  stays enabled while it loads (the model ignores a second press), and
  the page puts the first new comment at the top itself (`moreFrom` in
  `CommentsPage.qml`). A `ListView` hears of new rows a moment after the
  model has them, so nothing there may be reset on the model's signal.
- **A long part of the library comes in parts** (`Provider::library_part`,
  `App::library_part`, `PageModel.more`). `BrowsePage.qml` asks for the
  next with two screens left (`rows.ending`), one at a time, and never
  again by itself after one failed: the foot (`ListFoot.qml`) then has *Try
  again*. What is kept grows with the page (`read_on`), and the two stay
  one list: a copy for each part is 21 MB at 20,000 songs. The default of
  `library_part` gives `library` whole, which is also how an add-on is
  asked. In `--demo` *Songs* is ten thousand long.
- **A page fetched in the last five minutes is shown again without
  asking** (`PageCache` in `pages.rs`): going back and switching library
  tabs would otherwise repeat requests the service answered seconds ago,
  some thirty of them for a long playlist. The cache follows what the
  user changes: a rating is marked on the kept rows, a changed playlist
  is dropped, a like drops the lists it adds the song to, Home among
  them (the radio's lists the stations kept), and a change of
  account drops that source's pages and reads the open page again only if
  it is one of them (`source_of`). `PageModel.reload` (the Try again button, F5)
  always asks. When adding a command that changes what a page lists,
  drop or mend the kept page too.
- **Playlists are made, renamed and deleted through the core**
  (`Command::CreatePlaylist`, `EditPlaylist`, `DeletePlaylist`), which
  answers with `Event::PlaylistCreated`, `PlaylistEdited` and
  `PlaylistDeleted`. Nothing re-reads the service's lists after one: the
  page cache, `Account.playlistNames` and the search results are mended
  from the event, and the provider keeps its own changes over the lagging
  lists for ten minutes (`playlists.rs`, beside `ratings.rs`). Rename and
  delete are offered only where `Playlist.editable` is set; the lists the
  service keeps (`LM`, `SE`, `RD…`, `OLAK5uy_…`) are never editable.
- **Who is signed in is the core's to know.** `App::account` answers from
  what the core last heard; `Command::SignIn` and `SignOut`, a provider
  answering `AuthExpired`, and `App::refresh_accounts` (spawned once at
  start-up, which is when a kept sign-in is taken up) change it and send
  `Event::AccountChanged`. A source that named nobody, or could not be
  reached while nobody was signed in, is asked again after the next
  thing it answers (`App::heard`), since a sign-in may be kept that had
  no network at start-up, and three times at most while it goes on naming
  nobody; never at every answer. `Command::Rate` and the playlist commands send
  `Event::Rated` and `Event::PlaylistChanged`, which is how every list
  showing the track or the playlist catches up; their failures are sent as
  `Event::Error` too. In the interface the `Account` singleton
  (`account.rs`) is the only thing that sends those commands.
- **Sign-in secrets go through `SecretStore`** (`azmusic-provider`). The
  binary hands the provider the desktop's store
  (`azmusic_integrations::secrets`): the Secret Service over zbus, then a
  0600 file under `$XDG_STATE_HOME/azmusic/secrets`, saved to in that
  order and looked in from the last to the first: a save to the keyring
  removes the file, so what the file holds is always the later. An empty
  file says that the user signed out while the keyring could not be told,
  whose copy then counts no more. Never log a secret, put one in an error, or keep one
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
  writes them after `Event::SettingsChanged`. Where the file is a
  symbolic link, as into a dotfiles repository, `SettingsFile::save`
  replaces the file it leads to and the link stays; it makes that file
  but never its folder. **A file that could not be taken up is never
  written over without a copy** (`settings.toml.unreadable`), nor is one
  that turns up after a load that found none, as on a disk connected
  later; after a save the file is the run's own. What cannot
  be copied either is left as it is, the save is refused, and
  `keep_settings_saved` tells the user once of any save that fails. Tests
  and the headless checks must point `XDG_CONFIG_HOME` at a scratch
  directory. The settings pages keep nothing: `Preferences` and `Theme`
  send `Command::SetGeneral`, `SetAppearance` and the rest, and show what
  comes back.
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
  tracks a time, all of it at once, since *Play* needs it. A part of the
  library is read some five hundred rows far as it is opened, the liked
  songs three thousand, and then a hundred a time (`read_on` and
  `read_tracks_on` in `catalog.rs`): one that cannot be had or
  read is still there to be asked for, never the end of the list. An album asked for as a playlist (an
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
- Search suggestions are read in `suggestions.rs` from
  `music/get_search_suggestions`: `searchSuggestionRenderer` and
  `historySuggestionRenderer` rows, the typed part marked `bold`. Rows
  that are songs or artists are left out. The history rows have only met
  a hand-built reply.
- `moods.rs` reads the moods and genres (`FEmusic_moods_and_genres`,
  searched for its grids of buttons) and one of them
  (`FEmusic_moods_and_genres_category` with the `params` its button
  carried, read by `listing.rs`). The `params` is the category's id and
  comes back from the interface, so `is_category_params` checks it before
  it goes into a request. Both were written from signed-out recordings
  (2026-12-23); the recorded category has no continuation and none is
  followed.
- A song's lyrics are on a page of their own, named by the watch reply's
  tab whose browse id starts with `MPLY` (`lyrics.rs`). `Catalog::watch`
  notes that id whenever the queue after a track is asked for, so lyrics
  for that track cost one more request, not two. Read from recordings
  only; never tried against the live service. A reply whose tabs cannot
  be found is not noted (`known_page_of`): "no lyrics" is only
  remembered when the reply says so.
- **Comments come in two halves.** The token for a song's first comments
  is built from its id (`comments::first_token`, a small protobuf message
  as base64) and sent to `next` in the body; each reply carries the token
  for the next twenty. The reply lists threads that hold only keys, and a
  batch of records apart from them holds the words: `parse_comments`
  matches the two by key. Each thread has a token of its own for its
  replies and the header has one per sort order, so the token for more is
  looked for outside both. The fixture's comments are made up: never put
  a real commenter's words, name, channel or picture in the repository.
- **A podcast is a page whose id starts `MPSP`**, and an episode's page
  is `MPED` + its video id. A show's episodes are
  `musicMultiRowListItemRenderer` rows, found wherever they sit
  (`podcasts.rs`); the rest of a long show comes with the old style of
  token, a few parts of it on opening. What continues a show, the saved
  podcasts (`FEmusic_library_non_music_audio_list`) and the uploads
  (`FEmusic_library_privately_owned_tracks`) were written without a
  reply to read. The owner's round of 2026-12-24 reported them fine
  without saying what the account holds, and nothing is recorded. Say
  so.
- **The address a play is reported to comes from the service and is then
  requested with the account's cookies** (`played.rs`). It is taken only
  if it is `https`, on a host listed there, with the one path listed
  there; it is never logged and never put in an error, and the ping's own
  error is replaced by fixed words because the HTTP library's names the
  address. Adding a host is a decision, not a fix.
- Dislike, playlist create/rename/delete and play reporting were written
  without an account to try them with (2026-12-23). The owner tried
  them by hand against a real account on 2026-12-24 and they worked;
  they still have no recorded reply, so a change to them can only be
  proved the same way. Say so when changing them.
- **"More" comes in two styles.** An old-style token (`nextContinuationData`)
  is sent as `ctoken` and `continuation` URL parameters with the same
  page asked for again; a new-style one (`continuationItemRenderer`) as
  `{"continuation": token}` in the body. Tokens arrive URL-escaped and
  only work in the visitor session that got them, so a test recording
  must fetch a page and its continuation in one process. A playlist page
  also carries a section-level token for related playlists: `more_tracks_of`
  takes only the one inside the track list.
- **A browser's cookies are read by yt-dlp, with no address**
  (`browser.rs`): `--cookies-from-browser <name> --cookies <file>` makes
  it write the jar as it closes and stop with a usage error, asking the
  network nothing. That is yt-dlp's behaviour, not a promise;
  `Failure::NothingRead` is what the user sees if it ends. The file holds
  every site's cookies, so it lives in a 0700 folder of its own under the
  runtime directory, with `TMPDIR` pointed there too, and is removed
  before the result is judged. The browser's name comes from `Known`,
  never from text; yt-dlp's output for this call is never logged. A test
  of it uses a stand-in script or a made-up profile under a scratch
  `HOME`, never the developer's.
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
  call (`CookieFile`). In tests that path only meets the fake resolver;
  the owner tried it against the service on 2026-12-24 and songs played.
- **The service's lists lag behind a change.** Asked for the liked songs
  straight after a like is taken back, it still lists the song. So the
  Liked tab takes the row out itself on `Event::Rated` instead of
  fetching again, and every song read from that list is marked liked
  whatever its row says (`liked_tracks`). The provider also remembers
  the ratings made in the last ten minutes (`ratings.rs`) and puts them
  over what a part of the library lists, so a song does not come back
  when the tab is opened again. Expect the same lag of any list re-read
  right after an edit.
- **A fixture is a recording with the people taken out.** Released
  music's titles, artists and ids stay as recorded. What names a person
  does not: a commenter, a playlist's owner, an uploader, a podcast and
  whoever makes it, with their ids and picture addresses, are made up,
  keeping each value's shape (an id's length and prefix), and so is
  every tracking value. Three listeners' names were in fixtures that
  reached `main` on 2026-12-22 and were replaced two days later; they are
  still in that history.
- **A program run with a time limit is started as the leader of a
  process group** (`process_group(0)`), and the group is ended when the
  limit runs out (`end_group` in `requirements.rs`): yt-dlp starts the
  JavaScript runtimes, and one of those hanging is what keeps it. What
  such a program prints is read up to a limit.
- **Nothing asks YouTube without a time limit.** Every catalogue request
  goes through `within` in `catalog.rs` (`WAIT`, thirty seconds for each
  request, since `ytmapi-rs` sets none), and yt-dlp has `RESOLVE_LIMIT`
  (a minute) to find a stream, which does not count the wait for
  `available_at` after it. A new request goes through `Catalog::send` or
  `Catalog::ask`, never straight to the client.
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
  `Preferences`, `Player`, `SearchModel`, `Plugins`, `Updates`, `Diagnostics`,
  `Suggestions`, `CommentsModel`, `Sources`), and numeric properties as `f64`.
  `qmllint` cannot check `i32` properties or CXX-Qt types used as child
  objects.
- **A QML property must not be named `state`** either, on anything that
  is an `Item`: it has one. And a binding that calls a function reading
  nothing reactive does not run again; `void Sources.current;` inside the
  function is how `BrowsePage.qml` ties one to the source.
- **A QML property must not be named `on` and a capital letter**
  (`onLine`, `onShow`): QML reads the name as a signal handler, the
  property is declared without complaint, and its binding never runs.
  Nothing is logged.
- **`qmllint` can fail with exit code 255 and print nothing.** It did for
  a `property list<string>` bound to the result of `split()`; a
  `property var` was fine. It also does for any file that starts with
  `pragma ComponentBehavior: Bound`. When that happens, lint the files one at a
  time to find which, then take parts out of a copy.
- **A child's `visible` is false while its parent is hidden**: a parent's
  `visible` bound to a child's never comes on. And a role of a delegate
  hides an id of the same name.
- **`DelegateChooser` comes from `Qt.labs.qmlmodels`**, a package of its
  own on Debian and Ubuntu: `QtQml.Models` has it only from Qt 6.9, and
  CI builds with 6.8.
- An attribute such as `#[allow(...)]` is not accepted on an item inside
  the bridge; put the allowance at the top of the file.
- A `#[qproperty]` declared with explicit `READ, NOTIFY` flags gets no Rust
  setter; leave the flags off.
- Results from async work reach QML through `qt_thread().queue(...)`; nothing
  blocks the Qt thread. The Tokio runtime is owned by the binary and handed to
  the interface in `Context`.
- **mpv's own scripts stay off** (`OWN_SCRIPTS` in `mpv.rs`):
  `load-scripts=no` covers only the user's folder, and each built-in one
  left on is a Lua interpreter and a thread. And wasmtime's
  `parallel-compilation` stays out of `Cargo.toml`: it starts a thread
  for every processor that never ends.
- **An idle thread is not free.** glibc gives each a heap of its own,
  and with some forty of them about, every song's read-ahead (12 MB,
  freed when the song closes, and kept by glibc) was left in a
  different heap: 665 MB to 1.3 GB in 78 minutes on the owner's desk
  (2026-12-25). Before adding a thread that stays, and a pool of them
  above all, run `just measure --songs 12` with and without it. The
  Tokio runtime's blocking threads are limited to eight for the same
  reason. What is still left behind is given back: `memory.rs` in the
  interface calls glibc's `malloc_trim` ten seconds after a song
  change and once after start-up, on a Tokio thread. Keep it tied to
  something that happened; a timer would wake an idle azmusic.
- **libmpv needs the C numeric locale**, which Qt changes at start-up. The
  engine is created before the Qt application, and the interface resets
  `LC_NUMERIC` afterwards. Keep both.
- A QML load failure must exit non-zero (see `run` in the UI crate's `lib.rs`);
  the start-up check in CI relies on it.
- **Icons, sizes and controls have one home each.** `Icons.qml` holds
  the outlines, all from Tabler Icons (MIT, so `LICENSE-ICONS.md` is
  shipped with every package) under azmusic's own names; `Icon.qml` draws
  one, with `QtQuick.Shapes`, and paints it on a `Canvas` for the
  software renderer: that one draws the shapes of rows just scrolled out
  over what is beside the list, and a layer in the wrong place or not at
  all on a scaled screen. An icon of another size is given a `side`,
  never a `scale`, which would enlarge that picture.
  An unknown name is a warning in the log and draws nothing. `Sizes.qml`
  has the heights of controls and the sizes of text and icons. An
  `IconButton` must have `says`. A setting is a `SettingSwitch`
  (bind `on`, never `checked`) or a `SettingRow` with its control in it,
  mostly a `SegmentedChoice`. Both singletons are QML files listed apart
  in `build.rs`, which is what makes them ones.
- **The settings are six tabs, each a file of its own**
  (`SettingsSources.qml`, `SettingsPlayback.qml` and so on, in a
  `SettingsTab`), built when first shown by `SettingsPage.qml`, which
  also names them. `showSettings(tab)` in `Main.qml` opens one of them,
  `showMainPage("settings")` the last one used. A hint is a sentence,
  and only where the name does not say it; the rest is `more`, behind
  the *i*. **What is handed to whom, what the user agrees to and what
  they risk is never put behind it.** A source is a `SourceSettings`: its
  line, and under it what a press shows. "Fetch audio with my sign-in"
  is there for a source that has words for it
  (`Provider::account_streams`). It is one setting for all of them, so
  only YouTube Music has words, and an add-on is not asked for any: who
  agreed to a second source's words would hand YouTube's cookies over
  too. A second source needs a setting for each first.
- **Signing out in the sidebar asks first**, in a popup over the foot,
  since the way out is beside the gear, and stands where the gear is for a source
  with nobody signed in.
- **Every window shortcut is in `Shortcuts.qml`**, used by the main
  window and the mini player (but for `Ctrl+Shift+D`, which is in
  `Main.qml` so it also works from the mini player). Add one there, then
  to `ShortcutList.qml` and the user guide. They are off while a text
  field has the keyboard, and Qt Quick Controls blocks them while a menu
  or dialog is open. To ask whether something is a button, use
  `QtQuick.Templates`' `AbstractButton`: the Basic style's
  `AbstractButton` is a QML type that `Button` and `Switch` do not derive
  from.
- **Qt leaves the keyboard on a control that is hidden or destroyed.**
  `settleKeyboard` in `Main.qml` moves it; `keyboardAdrift` says when. A
  page that can be shown needs a `takeFocus()`, or a branch in
  `focusPage()`.
- **A list is one Tab stop.** `ItemDelegate` is not a Tab stop by
  default, and the buttons inside a row (`TrackRow.qml`) are
  `focusPolicy: Qt.NoFocus`: the row's menu has what they do. A
  `ListView` filled by a model reset keeps its old `currentIndex`, which
  may be past the end, and then has no current row; `WheelScroll.handOn`
  mends that and `WheelScroll.takeKeyboard` is how a page gives a list
  the keyboard.
- **A `Binding` with `when: !slider.pressed` needs `restoreMode:
  Binding.RestoreNone`**: a key press counts as a press, and the default
  restores the value from before the binding.
- **Every dialog is a `ThemedDialog`**: the safe choice first, the main
  one last, the buttons always in sight. Its body stays `visible`
  however little it holds, since what gets the keyboard while out of
  sight loses it to the page behind. Do not name a member of a dialog or
  a menu after one of `Popup`'s or `Menu`'s (`enter`, `exit`, `title`):
  it is hidden or refused.
- **There is one song menu**, `TrackMenu.qml`, the queue's included, in
  four groups. A page opens it with `openFor`, the song's title last, and
  makes the row current first (`TrackRow.askForMenu`), which is how the
  keyboard comes back to it.
- **The service's playlists and the offline ones meet in one window**
  (`AddToPlaylistDialog.qml`, made on first use) **and in no model.**
  The first come from `Account` and take songs of the source on show
  only; the second come from `Offline`, take any song and save it too,
  which the window says. "Added … to …" is said once the core confirms
  it (`Account.addToPlaylist`, `Offline.sayWhenAdded`); the promise for
  an offline playlist lapses after ten seconds, or it would speak for a
  later add.
- **`settleKeyboard` does nothing while the window is not the active
  one**, and runs again when it is. Qt gives the keyboard back to what
  had it; settled meanwhile, it went to the page behind an open dialog.
- **Until `Account.browsersLooked` is set nobody knows that there are no
  browsers**: the sign-in window opens on them, and goes over to the
  cookies file by itself only once they were looked for.
- **A hidden menu entry must also be disabled**, or the arrow keys stop
  on it.
- **A row menu goes by the row's number**, so each page puts its menu
  away when its model is reset or loses rows (the `Connections` beside
  each list).
- **A queue drag is kept by the model** (`dragRow`, `follow` in
  `queue.rs`), so a drop never carries a row number from before a queue
  change. Keep that when adding a `Change`. `move_row` lets one move
  through at a time and refuses one the core would refuse, since a move
  that changes nothing would never be shown and would hold up the next.
- **Text is drawn natively** (`text.rs` and `cpp/text.cpp`, before any
  QML is loaded). Qt Quick's own way keeps a distance field for every
  glyph ever drawn, and on the owner's NVIDIA card a Chinese, Japanese
  or Korean one costs the better part of a megabyte: 980 of them took
  azmusic from 338 MB to 1.4 GB (2026-12-25). Never give a `Text` or a
  `Label` a `renderType`, and do not scale or turn text: native text is
  sharp only at the size it was drawn for. A text whose size is
  animated keeps a picture of each glyph at every size it passes
  through, as the lyrics page's sung line does through five.
- **The settings, the diagnostics and the comments are built on first
  visit, and the three dialogs on first use** (`built(loader)`,
  `signInDialog()`, `playlistDialog()` and `sourceNoticeDialog()` in
  `Main.qml`): 9 MB that
  most sessions never need. A page or dialog that is seldom opened
  goes the same way, and nothing may reach into one that is not built:
  ask through those functions. The mini player stays built from the
  start, because a window a `Loader` makes is tied to the window that
  made it, and `MiniPlayer.qml` says `transientParent: null` on
  purpose.
- **The windows ask for eight bits a colour** (`ask_for_full_colour` in
  `graphics.rs`, before the application is made). Asked for nothing, Qt
  takes the smallest there is under Wayland, 16 bits a pixel, and covers
  have bands in them. `QSG_INFO=1` prints what a window got.
- **The window may be drawn without the graphics card**
  (`general.software_rendering`, read once in `run`, `graphics.rs`):
  Qt Quick's software renderer, 92 MB less on NVIDIA. It draws no
  shader effects, so the interface has none: no `ShaderEffect`,
  `MultiEffect` or `layer.effect` without something for that renderer
  to show in its place. Having a hidden window give back its graphics
  memory (`setPersistentGraphics(false)`) was measured and left out:
  10 MB less while hidden, 30 MB more for good once shown again.
- **A list that can have rows before its page is first shown waits for
  its height** (`placed` in `QueuePage.qml`). A page in the
  `StackLayout` has no size until it is shown once, and a `ListView`
  with rows and no room for one builds them and lets them go again at
  every frame: the whole window was redrawn at the screen's rate from
  the first queued song (a quarter of a core at 240 Hz, 2026-12-25).
  Nothing is logged; the sign is `QSGRenderThread` waking hundreds of
  times a second with no animation running, which `just measure` shows.
- **Lists scroll through `WheelScroll.qml`**, not Qt Quick's own wheel
  handling, which is several times slower than other applications. It
  tells a wheel from a touchpad by the scroll phase: under Wayland a wheel
  notch also carries a pixel distance (about 15), so `pixelDelta` cannot
  be used for that. `QT_LOGGING_RULES="azmusic.wheel.debug=true"` prints
  each event.
- **Scrolling differs between X11 and Wayland**: under X11 a wheel notch has
  no pixel distance and there is no touchpad at all. In the headless sway
  (see the environment notes) a client of wlroots' virtual pointer sends
  both (wheel: `axis_source` 0 and `axis_discrete`; touchpad:
  `axis_source` 1, `axis`, then `axis_stop`). With `WLR_RENDERER=gles2` the same sway gives azmusic the real graphics
  driver and still no screen, which is the only way to see what the
  driver's memory does (`QSG_INFO=1` prints which OpenGL Qt got). A
  scratch home has no shaders cached, so the driver compiles them all
  and keeps 62 MB more than a desk does from its second start on: for
  a desk's figure keep `XDG_CACHE_HOME` and
  `__GL_SHADER_DISK_CACHE_PATH` between runs and read the second.
  The unit inherits the real session bus, so azmusic in it always starts
  under `dbus-run-session`.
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
  makepkg's LTO flags, and have no `check()`: the owner wants one build,
  and CI has run the tests on the commit. The AppImage is built on Ubuntu
  24.04 and stays there (glibc 2.39 is the floor; a newer runner would shut out the
  systems it is built for), and the JACK, PipeWire and libusb client
  libraries are left to the host on purpose (decision record 8's
  amendment of 2026-12-24).
- The application icon must stay original artwork (no service's logo), and
  azmusic must not present itself as affiliated with YouTube or Google.
