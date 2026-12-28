# Architecture

This is the map of the codebase. It says what each part is for, which way
dependencies point, and the few rules that keep it changeable. For why each
choice was made, see the [decision records](docs/src/adr/index.md).

## The idea in one picture

```
 QML interface ─┐                                    ┌─ Provider ── YouTube Music
 Plugins ───────┤                                    │             └ Local files, servers, radio, podcasts
 MPRIS ─────────┼── App API ── core ─────────────────┼─ AudioEngine ── libmpv
 Discord ───────┤   (ask, tell, listen)              │
 Tray ──────────┘   queue · player · settings        └─ StreamResolver ── yt-dlp
```

Everything on the left is a **client**. Everything on the right is a
**backend**. The core sits between them and is the only thing either side
talks to.

- A client asks the core for data, tells it to do something with a
  `Command`, and listens for `Event`s. It never touches a provider or the
  audio engine.
- A backend implements a trait. It knows nothing about who is calling.

That is what makes the project extensible: a new music service is a new
`Provider`; a new front end or integration is a new client; neither needs
changes in the other.

## Crates

All crates live in `crates/`. Arrows mean "depends on".

```
azmusic (binary)
 ├─► azmusic-ui-qt ──────► azmusic-theme, azmusic-integrations
 ├─► azmusic-integrations ─► azmusic-core
 └─► ...                      ├─► azmusic-audio ────► azmusic-provider
                              └─► azmusic-provider ─► azmusic-model
azmusic-provider-ytmusic, -local, -jellyfin, -subsonic ─► azmusic-provider
azmusic-plugin-host ─► azmusic-plugin-api, azmusic-core
azmusic-plugin-sdk ──► azmusic-plugin-api
plugins/ (a workspace of its own, built for WebAssembly) ─► azmusic-plugin-sdk
```

| Crate | What it is for | Knows about |
|---|---|---|
| `azmusic-model` | Tracks, albums, artists, playlists, lyrics, namespaced ids | Nothing else |
| `azmusic-provider` | The `Provider`, `StreamResolver` and `SecretStore` traits, capabilities, errors, a fake provider and the conformance suite | model |
| `azmusic-provider-ytmusic` | The YouTube Music provider and the yt-dlp resolver | provider, model |
| `azmusic-provider-local` | Music in folders on this computer: a scan on a thread of its own, tags, covers, `.m3u` playlists, and what was read kept in the cache folder | provider, model |
| `azmusic-provider-jellyfin` | The music on a Jellyfin server, signed in to with an address, a name and a password; and, as a second flavour under an id of its own, on an Emby server | provider, model |
| `azmusic-provider-subsonic` | The music on a server that speaks the Subsonic API (Navidrome, Gonic and others). Its sign-in goes in every address, so it fetches covers itself and hands them out as files | provider, model |
| `azmusic-provider-lyrion` | The music on a Lyrion Music Server, asked over its JSON-RPC. Most such servers are open; one with a password has it kept, since the server gives nothing to keep in its place, and sent only in the `Authorization` header | provider, model |
| `azmusic-provider-upnp` | The UPnP/DLNA media servers on the user's own network: a search that is only made when asked for, and then one server's folders and songs. Nothing a server names is believed: every address must be at the number the server answered from | provider, model |
| `azmusic-provider-radio` | Internet radio through the Radio Browser directory. A station is a broadcast (`StreamDescriptor::live`); the ones the user keeps are in a file of the provider's own | provider, model |
| `azmusic-provider-podcasts` | Podcasts read from their feeds, a show being added by its feed's address. What is followed and how far each episode was heard is kept in a folder of the provider's own | provider, model |
| `azmusic-provider-archive` | The Internet Archive's live music archive and its netlabels, and nothing else of the archive | provider, model |
| `azmusic-provider-remote` | Both ends of the link to an add-on source, a music source that is a program of its own (decision record 14): its `source.toml` and where it is looked for, the provider that starts the program and asks it in lines of JSON, and what an add-on serves its own provider with | provider, model |
| `azmusic-audio` | The `AudioEngine` trait; the libmpv engine (feature `mpv`), with the relay that fetches streams carrying a sign-in in its place (decision record 15); a silent engine for tests | provider (for the stream type) |
| `azmusic-core` | The `App` API, the queue, player state, settings, and the offline library: the songs saved as files, the offline playlists, and the Offline source that lists them; what the user agreed to before a source was switched on, and the add-on sources there are to install | model, provider, audio |
| `azmusic-theme` | Design tokens, theme files, the built-in themes, and turning a desktop's colours (a `.colors` scheme, Qt's palette, the portal's settings) into a theme | Nothing else |
| `azmusic-plugin-api` | The plugin API as a WIT file | Nothing else |
| `azmusic-plugin-host` | Finds plugins, reads their manifests, and runs the ones switched on as WebAssembly components (wasmtime), each shut in with only what its manifest asks for. A client of the `App`; only the binary depends on it | plugin-api, core |
| `azmusic-plugin-sdk` | What a plugin written in Rust is built on: a `Plugin` trait, `export!`, and the host's functions as modules | plugin-api |
| `azmusic-integrations` | Deep links, Discord, MPRIS, tray, shortcuts, the autostart entry, the desktop keyring, file chooser, appearance settings and the AppImage's updater | core, provider (for `SecretStore`) |
| `azmusic-ui-qt` | The interface. QML files and the Rust types QML can see | theme, core, model, integrations (for the desktop's file chooser and appearance settings) |
| `azmusic` | The executable: command line, logging, wiring | everything |

## Rules

These are checked in review. Each exists to keep a specific kind of change
cheap.

1. **Only `azmusic-ui-qt` depends on Qt.** The interface toolkit can then be
   replaced, and everything else builds and tests without Qt installed.
2. **Only provider crates know a service's name.** The core, the interface
   and the integrations work with any provider. If you find yourself writing
   `if provider == "ytmusic"` outside a provider crate, the `Provider` trait
   is missing something; extend it.
3. **Clients go through the `App` API.** No client holds a provider or the
   audio engine.
4. **Ids carry their provider.** A `TrackId` is `provider:opaque-id`. Never
   strip the prefix and pass a bare id across a crate boundary.
5. **Finding the audio stream is separate from the provider.** It is the
   part that breaks when a service changes, so it sits behind
   `StreamResolver` where it can be swapped or updated alone.
6. **Themes are data, plugins are sandboxed.** A theme file has no code.
   A plugin runs in WebAssembly with only the permissions its manifest
   declares. Neither can read the user's files.

## How a click becomes sound

1. The user picks a track in the QML interface.
2. The bridge object in `azmusic-ui-qt` sends
   `Command::PlayTracks { tracks, start }` to `App::dispatch`.
3. The core replaces the queue, marks the player as loading, and emits
   `Event::QueueChanged` and `Event::Player`.
4. The core looks up the track's provider by the prefix of its id and calls
   `Provider::playback`.
5. The YouTube Music provider asks its `StreamResolver` for a stream. The
   resolver runs `yt-dlp` and returns a URL with headers.
6. The core passes the stream to `AudioEngine::load`. mpv fetches it,
   unless it carries a sign-in: then the engine's relay does, on the
   same Tokio runtime, and mpv reads from the relay.
7. The engine reports `Playing`; the core emits `Event::Player` with the new
   state. The interface, MPRIS and Discord each update from that one event.
8. When the engine reports `Finished`, the core advances the queue and goes
   back to step 4.

A provider may answer step 4 with a player of its own instead of a stream
(`Playback::Session`, advertised as `Capability::OwnPlayer`). The core then sends play, pause, seek and volume to that session,
leaves the engine empty, and takes position, end and failure from the
session's reports. Such a provider is never asked ahead of time, because
asking is playing.

## Threads

- The Qt event loop owns the main thread. QML and the bridge objects live
  there and must never block.
- The core runs on a Tokio runtime. Provider calls and the stream resolver
  are async and run there.
- The audio engine has its own threads and reports through a channel.
- Each running plugin has a thread of its own, which is the only place
  its code runs. The plugin host feeds it one call at a time and a
  plugin that is busy misses position updates rather than queueing them.
- Results come back to the interface by queuing a closure onto the Qt
  thread. Nothing else crosses the boundary. `search.rs` and `player.rs`
  in `azmusic-ui-qt` are the two places this happens, and the pattern to
  copy.
- Threads are kept few, and none waits about for work that may never
  come: mpv's own scripts are off, plugins are compiled on the plugin's
  thread, and the runtime's blocking threads are limited. Each thread
  has a heap of its own in the C library, and memory freed in one is
  of no use to another; `memory.rs` in `azmusic-ui-qt` has it given
  back to the system after a song change.
  [Measuring what azmusic costs](docs/src/contributing/performance.md)
  has the figures.

## Where to add things

| I want to... | Go to |
|---|---|
| Add something the user can do | A `Command` in `azmusic-core`, then the interface |
| Show something new in the player | `PlayerSnapshot` in `azmusic-core` |
| Support a feature of a service | The `Provider` trait and its `Capability`, then the provider |
| Add a music service | A new crate implementing `Provider`; run the conformance suite |
| Let a service's songs be saved | `Provider::save` and `Capability::Saving` in its crate: write into the `SaveTarget`'s scratch folder and hand back a file the target holds. The core queues, checks, names and keeps it |
| Add a colour or size the interface can use | A token in `azmusic-theme` (and in every file in `themes/`), then `ThemeTokens` in `theme.rs` (QML sees it as `Theme`). A size worked out from the text size goes in `Sizes.qml` |
| Add an icon | Its outline from Tabler Icons in `Icons.qml`, under azmusic's own name for it |
| Add a built-in theme | A file in `themes/` and its id in `azmusic-theme`'s `library.rs` |
| Let plugins do something new | The WIT file in `azmusic-plugin-api`, then the host (`runtime.rs`) and the SDK |
| Let plugins draw something new | A widget in the WIT file, the host's mapping, `PluginWidget` in the core, then `extensions.rs` and `PluginWidgets.qml` |
| Ship another plugin with azmusic | A crate in `plugins/`, and its id where `packaging/build-plugins.sh` is called |
| Add a setting | `azmusic-core::settings`; give it a default. A `Command` changes it, and `Preferences` (or `Theme`) and one of the tabs of `SettingsPage.qml` (`SettingsPlayback.qml` and its like) show it |
| Add a desktop integration | A module in `azmusic-integrations` that listens to `App` events |
