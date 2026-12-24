# Testing

Tests are how this project stays changeable. Most of them need no network,
no display and no audio device, so they run anywhere in seconds.

## What is tested where

| Layer | How | Where |
|---|---|---|
| Data types, queue, settings, themes, manifests | Plain unit tests | Next to the code, in `mod tests` |
| The core's behaviour | Against the fake provider and the silent audio engine | `azmusic-core/src/app.rs` |
| Every provider | The shared conformance suite | `azmusic_provider::testkit::check_conformance` |
| Parsing a service's responses | Recorded samples checked in as fixtures | In the provider crate |
| The audio engine | Plays a generated tone through libmpv with a null output, and over HTTP from a local server | `azmusic-audio/src/mpv.rs` |
| Replies from YouTube Music are read correctly | A trimmed recording of a real reply, plus hand-made odd ones | `azmusic-provider-ytmusic/src/catalog.rs`, `src/fixtures/` |
| The live service still answers the way we expect | `just probe "a song"` searches YouTube Music and resolves the first result. Not part of `just check`: it needs the network | `azmusic-provider-ytmusic/examples/probe.rs` |
| The interface loads at all | `just smoke`: starts the app with no display and closes it | `azmusic-ui-qt` |
| The interface's behaviour | Qt Quick Test, run headless | From milestone 1 |
| The plugin host | Runs a real plugin, built for the tests from `tests/guest/`, against the fake provider and the silent engine: permissions, storage, the fuel and memory limits, what it may fetch. Needs Rust's `wasm32-wasip2` target; without it these tests are passed over, and `AZMUSIC_REQUIRE_PLUGINS=1` (set in CI) makes that a failure | `azmusic-plugin-host/src/tests.rs` |
| The plugins that ship | Their own unit tests (the timer, the lyrics format, reading recorded replies from NetEase and matching its songs to the track), run for the machine's own target | `just check-plugins`, in `plugins/` |
| The updater | A stand-in for GitHub on 127.0.0.1: finding a release, a download that is cut short or does not match its checksum, replacing the file | `azmusic-integrations/src/updater.rs` |

## The fake provider and the silent engine

`azmusic_provider::testkit::FakeProvider` serves a small made-up catalogue
from memory. `azmusic_audio::NullEngine` accepts every command, tracks state
like a real engine, and makes no sound. Together they let a test drive the
whole core:

```rust
let provider = FakeProvider::new();
let engine = Arc::new(NullEngine::new());
let app = App::new([Arc::new(provider) as Arc<dyn Provider>], engine.clone());

app.dispatch(Command::PlayTracks { tracks, start: 0 }).await?;
engine.finish();   // pretend the track played to the end
```

Enable the fake provider in your crate's dev-dependencies with the `testkit`
feature of `azmusic-provider`.

Three of its five tracks have lyrics of the made-up service's own
(`Provider::lyrics`): the first and the fourth as plain text, the second
with a time for each line, a line every four seconds. The third and the
fifth have none. That is how the lyrics layer can be seen following a
song in `--demo`, with `AZMUSIC_DEMO_AUDIO` set so that playback moves.
The lyrics plugin asks NetEase and LRCLIB before it asks the service,
`--demo` or not; to keep such a run off the network, start it with
`HTTPS_PROXY=http://127.0.0.1:9` (a port nothing listens on), and both
are passed over as unreachable.

## What playback needs, without a real yt-dlp

The check for yt-dlp and its JavaScript runtime
(`azmusic-provider-ytmusic/src/requirements.rs`) is tested against small
shell scripts named `yt-dlp` and `deno`, written into a temporary folder
that the test passes as the `PATH` to look along. Tests that start a
program hold one lock (`ONE_AT_A_TIME`), because a script that another
thread is still writing cannot be started.

`--demo` needs neither program, so it reports nothing missing. Set
`AZMUSIC_DEMO_REQUIREMENTS=1` to give the demo the real check, and choose
what it finds with `PATH`: an empty folder for "missing", a folder with a
script that prints an old version for "too old".

```bash
mkdir -p /tmp/none
AZMUSIC_DEMO_REQUIREMENTS=1 PATH=/tmp/none target/debug/azmusic --demo --new-instance
```

## Tidal and TIDAL Hi-Fi, without either

The Tidal provider is tested against two stand-ins that listen on
`127.0.0.1`: one for Tidal's API and sign-in (`src/tests/stand.rs`), one
for the program that plays its songs (`src/hifi/tests/stand.rs`). The
second behaves as the real one does by its source: it says yes at once and
tries afterwards, writes down what plays twice a second, goes on to the
next song by itself, and hears nothing while its page loads. It keeps
count of what sounded, so a test can say that no second of another song
was heard.

Its music runs faster than a clock (`Hifi::with_second`), which makes
these tests sensitive to a busy computer. After changing `hifi.rs`, run
the crate's tests several times side by side.

No test starts a program that is installed: `PlayerPlaces::default()` is
nowhere, and only `PlayerPlaces::of_this_desktop` reads the real menu
entries.

## Tests never touch the network

A test that calls a real service fails when the service is slow, changes,
or blocks the CI machine's address, and none of those is a bug in the
change under review. Record a response once, check it in as a fixture, and
test the parsing against that.

Whether the live service still works is a separate question, answered by a
scheduled job. See [When playback breaks](../maintainers/playback-broke.md).

## Running

```bash
cargo test --workspace            # everything
cargo test -p azmusic-core        # one crate
cargo test -p azmusic-core queue  # tests whose name contains "queue"
```

Interface tests need no display server: set `QT_QPA_PLATFORM=offscreen`.
