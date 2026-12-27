# Write your first plugin

This page goes from nothing to a plugin running in azmusic. The plugin
counts the songs played since azmusic started, shows the count in the
sidebar, and has a switch in Settings to hide it. It is the `example`
plugin in the repository (`plugins/example`); the code on this page is
included from there, so it is the code that is built and checked with
every change.

You need Rust (current stable, installed with [rustup](https://rustup.rs))
and azmusic itself. The plugin is written in Rust with the
`azmusic-plugin-sdk` crate.

> The plugin API is draft 0.1 and will change. A plugin built today has to
> be rebuilt, and perhaps edited, for a later azmusic.

## 1. Install the WebAssembly target

A plugin is a WebAssembly component. Rust builds one directly for the
`wasm32-wasip2` target:

```sh
rustup target add wasm32-wasip2
```

## 2. Create the crate

```sh
cargo new --lib example
cd example
```

Replace `Cargo.toml` with:

```toml
[package]
name = "example"
version = "0.1.0"
edition = "2024"

[lib]
# A plugin is loaded by azmusic, not linked into a Rust program.
crate-type = ["cdylib"]

[dependencies]
# Not on crates.io: taken from the azmusic repository.
azmusic-plugin-sdk = { git = "https://github.com/Azalea224/azmusic" }

# A small file loads faster. A panic ends the plugin either way.
[profile.release]
opt-level = "s"
lto = true
strip = true
panic = "abort"
```

The SDK moves with the API. To build for a released azmusic instead of
the latest commit, name its tag: `{ git = "...", tag = "v0.6.0" }`.

The SDK is under MIT or Apache-2.0, unlike azmusic itself, and so is the
example on this page, so that your plugin can start from it and be under
whatever licence you choose.

## 3. Write the plugin

Replace `src/lib.rs` with:

```rust,ignore
{{#include ../../../plugins/example/src/lib.rs}}
```

What is in it:

- **One type is the plugin.** `Example` implements `Plugin`, and
  `export!(Example)` at the bottom registers it. azmusic makes one value
  of it with `Default` and keeps it for as long as the plugin is on, so
  its fields are the plugin's memory.
- **azmusic calls, the plugin answers.** `start` is called once when the
  plugin is switched on. `player_changed` is called when the track, the
  status, the volume or the speed changes. `action` is called when the
  user uses a widget, with the widget's id; a toggle also passes `"true"`
  or `"false"`. The methods not written here (`position`, about twice a
  second while music plays, and `stop`) do nothing by default.
- **Widgets are described, not drawn.** `ui::render` takes a slot and a
  list of widgets and replaces what the plugin showed in that slot
  before. To change one thing, render the slot again. An empty list, or
  `ui::clear`, takes it away. A toggle shows what was last rendered, which
  is why `action` renders again after the switch is flipped.
- **`storage` outlives the plugin.** It is a small store of text values
  that only this plugin sees. The count is not kept there, so it starts
  from nothing each time; the switch is.
- **`info!` writes to azmusic's log**, like `println!` with a level. There
  are `debug!`, `warn!` and `error!` too.

Everything the SDK offers is in its documentation: run `cargo doc --open`
and look at `azmusic_plugin_sdk`. The [API reference](api.md) is the
interface underneath it.

## 4. Write the manifest

Create `plugin.toml` beside `Cargo.toml`:

```toml
{{#include ../../../plugins/example/plugin.toml}}
```

`id` is also the name of the folder the plugin is installed in. `api` is
the version of the plugin API the plugin was built for. The plugin is told
about the player, so it asks for the `player` permission; it changes
nothing and makes no requests, so it asks for nothing else.
[The manifest](manifest.md) lists every key.

## 5. Build it

```sh
cargo build --release --target wasm32-wasip2
```

The plugin is `target/wasm32-wasip2/release/example.wasm`, some tens of
kilobytes. (Cargo names the file after the crate, with `-` turned into
`_`.)

## 6. Install it

A plugin is a folder named after its id, holding `plugin.toml` and
`plugin.wasm`:

```sh
mkdir -p ~/.local/share/azmusic/plugins/example
cp plugin.toml ~/.local/share/azmusic/plugins/example/
cp target/wasm32-wasip2/release/example.wasm \
    ~/.local/share/azmusic/plugins/example/plugin.wasm
```

If `XDG_DATA_HOME` is set, the folder is `$XDG_DATA_HOME/azmusic/plugins`
instead.

## 7. Switch it on

Start azmusic and open Settings. The plugin is listed under Plugins as
"Example", switched off. Switch it on: azmusic shows that it asks to see
what is playing, and runs it once you agree. Play a few songs and the
sidebar counts them. The plugin's own switch is on the settings page too.

After building the plugin again, copy the new `plugin.wasm` over the old
one and restart azmusic.

## When it does not work

**Read the log.** azmusic writes its log to the terminal it was started
from. What a plugin writes with `info!` and the rest appears there with
the plugin's id, and so does the reason a plugin was not loaded or was
stopped. `debug!` lines are hidden unless asked for:

```sh
AZMUSIC_LOG=info,azmusic_plugin_host=debug azmusic
```

If azmusic is already running, a second launch only hands over to it;
quit it first, or pass `--new-instance`.

**The plugin is not listed, or is listed as unusable.** The folder's name
has to be the manifest's `id`, and the folder has to hold both files.
A key azmusic does not know in `plugin.toml` is an error, as is an `api`
other than the one this azmusic provides. Settings says which.

**The plugin stopped.** A plugin that panics is stopped, and so is one
whose call runs out of its ration of work or that asks for too much memory
(see the limits below). Settings and the log say which. A panic's message
is not shown, because a plugin has nowhere to print it: when hunting one,
log what the plugin is about to do with `debug!`. Switch the plugin off
and on again to start it afresh.

**Nothing arrives in `player_changed` or `position`.** They are only
called for a plugin with `player = true` under `[permissions]`. Using
something without its permission is not an error: the player says nothing
is playing, the controls do nothing, and the log says so once.

**Test the logic without azmusic.** The SDK also builds for your own
machine, so ordinary unit tests work for everything that does not call
azmusic (`cargo test --target x86_64-unknown-linux-gnu`, or whatever your
machine is, if you made WebAssembly the default target). The functions
that call azmusic (`ui::render`, `storage`, `player`, `http::fetch`,
`lyrics::service`, the log) panic outside it. The Sleep Timer and Lyrics Overlay plugins in the
repository keep their logic in separate modules for this reason.

## Limits

A plugin lives inside these. The numbers are those of this version of
azmusic and may change.

- **No waiting.** There is no sleep, no timer and no thread. To do
  something later, do it in a later call: `position` arrives about twice a
  second while music plays (and not while it is paused). `std::time` tells
  the time.
- **Each call has a ration of work**, about a thousand million WebAssembly
  instructions: plenty for reading a few megabytes of JSON, and used up by
  an endless loop in about a second. A call that uses it up ends the
  plugin.
- **Each call has a minute.** A plugin that has not returned from a call
  by then, because it waits on something, is switched off.
- **Memory:** 64 MiB, for everything the plugin keeps while it runs.
- **Storage:** 256 KiB for all keys and values together.
- **Requests:** HTTPS only, only to hosts in the manifest, no redirects
  followed, ten seconds at most, and a reply of at most 4 MiB. The call
  returns when the reply is in, and the plugin is not called with anything
  else until then; azmusic itself carries on.
- **Nothing after it is switched off.** `stop` is the last call, and the
  time to put things into `storage`. Requests fail in it, nothing is said
  to be playing and widgets are not drawn, so a plugin that has something
  to tell a server does it as it happens. A plugin that is switched off in
  the middle of another call is refused the same for the rest of it, and
  stores nothing there.
- **Widgets:** at most 64 in a slot, 2000 lines in a list, and long texts
  are cut.
- **No files, no environment variables, no sockets.** Clocks and random
  numbers work.

## Where to go from here

- The [Sleep Timer](https://github.com/Azalea224/azmusic/tree/main/plugins/sleep-timer)
  uses `position` as its clock and controls the player.
- The [Lyrics Overlay](https://github.com/Azalea224/azmusic/tree/main/plugins/lyrics-overlay)
  makes HTTPS requests and follows playback line by line.
- Missing something? The API grows from what real plugins need:
  [open an issue](https://github.com/Azalea224/azmusic/issues).
