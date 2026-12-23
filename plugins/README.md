# First-party plugins

The plugins that are developed with azmusic, one folder each:

| Plugin | What it does | Replaces, from the Electron app |
|---|---|---|
| `lyrics-overlay` | Shows lyrics from [LRCLIB](https://lrclib.net) over the page, in time with the music | Multi-Source Lyrics |
| `sleep-timer` | Pauses playback after a chosen time, or when the song ends | Sleep Timer |
| `example` | Counts the songs played. The smallest useful plugin, the one the [plugin guide](../docs/src/plugins/guide.md) builds | |

They are ordinary plugins: each uses only the public plugin API, through
`azmusic-plugin-sdk`, so they double as worked examples and as tests of
the API.

`lyrics-overlay` says `provides = ["lyrics"]` in its manifest. That is
how azmusic knows which plugin to offer where the lyrics would be while it
is off (the plugins that ship are off until switched on), and it counts
only for a plugin that ships with azmusic. When the offer is accepted
azmusic also flips the first switch the plugin puts in the player bar, so
the lyrics show without a second click: keep the *Lyrics* switch first.

`lyrics-overlay` asks LRCLIB only. The Electron plugin also asked NetEase;
that is not done here.

## Building

This folder is a cargo workspace of its own, apart from the one at the
root of the repository, because everything in it is built for WebAssembly
(`wasm32-wasip2`, set in `.cargo/config.toml`) with a release profile
tuned for a small file.

```sh
rustup target add wasm32-wasip2   # once
just plugins                      # from the root of the repository
```

`just plugins` builds all three and gathers them as azmusic loads them:

```text
target/plugins/
├── example/
│   ├── plugin.toml
│   └── plugin.wasm
├── lyrics-overlay/
│   └── ...
└── sleep-timer/
    └── ...
```

To try one, copy its folder into `~/.local/share/azmusic/plugins/` and
switch it on in Settings.

## Testing

A plugin cannot be run outside azmusic, so each keeps the logic worth
testing (the timer, the LRC parser, reading LRCLIB's replies) in modules
that call nothing in azmusic, with unit tests that run on the build
machine:

```sh
cd plugins
cargo test --target x86_64-unknown-linux-gnu
cargo clippy --all-targets -- -D warnings
```

## Adding one

Add a folder with a `Cargo.toml` (package `azmusic-plugin-<id>`, a
`cdylib`), `src/lib.rs` and `plugin.toml`, and list it under `members` in
`Cargo.toml` here. `just plugins` picks up every folder with a
`plugin.toml`.
