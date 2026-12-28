# First-party plugins

The plugins that are developed with azmusic, one folder each:

| Plugin | What it does | Replaces, from the Electron app |
|---|---|---|
| `lyrics-overlay` | Shows a song's lyrics in time with the music where they come with times, as a caption over the page and on a page of their own: from [NetEase Cloud Music](https://music.163.com), then [LRCLIB](https://lrclib.net), then the music service itself | Multi-Source Lyrics |
| `sleep-timer` | Pauses playback after a chosen time, or when the song ends | Sleep Timer |
| `example` | Counts the songs played. The smallest useful plugin, the one the [plugin guide](../docs/src/plugins/guide.md) builds | |

They are ordinary plugins: each uses only the public plugin API, through
`azmusic-plugin-sdk`, so they double as worked examples and as tests of
the API.

`lyrics-overlay` says `provides = ["lyrics"]` in its manifest and
`sleep-timer` says `provides = ["sleep-timer"]`. That is how azmusic knows
whose page is the *Lyrics* page and whose panel opens from the player
bar's menu, and which plugin to offer where the lyrics would be while it
is off (the plugins that ship are off until switched on). The offer is
made only of a plugin that ships with azmusic.

azmusic also works `lyrics-overlay`'s two switches in the player bar, and
so draws neither. It knows them by their ids, so keep those:

- `visible` is the user's choice to have the line being sung over the
  other pages. The plugin keeps it from one run to the next and does
  nothing else about it.
- `look` is whether to look for lyrics now. azmusic switches it on while
  the Lyrics page is open or that choice is made, and off again after.
  The plugin starts with it off every time and never stores it, and
  **asks nobody anything while it is off**: that is what keeps a song's
  name from being sent to a lyrics service when nobody reads the lyrics.

`lyrics-overlay` asks NetEase first and LRCLIB second, as the Electron
plugin did, and then the host for what the music service itself has
(`lyrics::service`, the `service_lyrics` permission).

NetEase is asked at `music.163.com` itself, through two addresses its own
web player uses (`netease.rs` says which). It publishes no interface for
others, so either may change or stop answering without notice; the plugin
then goes on to LRCLIB, and says so in the log at `warn`. A search there
finds something for nearly any words, which is why a result is only taken
when its title, one of its artists and its length all match the track:
the rules, and what counts as the same title, are in `netease.rs` with
their tests. One song is taken without its artist's name matching: a
service shows "柊マグネタイト" as "Hiiragi Magnetite" and "テトリス" as
"テトリス - Tetoris", and NetEase has neither spelling. `read_search`
says what has to match in the name's place. Without it NetEase answered
for no song a listener sees under a name written over like that, which
are the songs it knows best. The recorded replies under `src/fixtures/` have made-up
lines in place of the lyrics. **Keep it that way**: no song's real lyrics
belong in the repository.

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
testing (the timer, the LRC parser, reading LRCLIB's and NetEase's
replies, telling whether a song NetEase found is the one playing) in modules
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
