# Getting started

The short version lives in
[CONTRIBUTING.md](https://github.com/Azalea224/azmusic/blob/main/CONTRIBUTING.md)
at the top of the repository. This chapter adds detail.

## Requirements

| Tool | Version | For |
|---|---|---|
| Rust | Current stable, from your distribution or `rustup` | Everything |
| Qt | 6.8 or newer, with Qt Quick and Qt Quick Controls | The interface crate and the executable |
| libmpv | 0.35 or newer (client API 2) | The audio engine, and so the executable |
| A C++ compiler | Any recent GCC or Clang; whichever `c++` is | Compiling the generated Qt glue |
| OpenSSL, with headers | 3.x | Talking to services over TLS |
| yt-dlp, with a JavaScript runtime such as Deno | Recent | Finding streams when you run the app against YouTube Music |
| `just` | Any | Optional task shortcuts |

Packages for common distributions are listed in the
[README](https://github.com/Azalea224/azmusic#build-and-run).

Older distributions ship Qt older than 6.8. The code currently builds
against them, but that is not checked in CI and can stop at any time.

## The five-minute tour

```bash
cargo test --workspace     # the whole test suite
cargo run                  # open the window
cargo run -- --demo        # the same, with a made-up catalogue and no network
just check                 # what CI runs
```

If azmusic is already open, a second launch brings that one to the front
and exits; add `--new-instance` to start the build you are working on
beside it.

`--demo` swaps the real service for a fake one with 10,000 generated tracks
(search for "track" to see them all) and plays nothing. Use it when working
on the interface.

Then read
[ARCHITECTURE.md](https://github.com/Azalea224/azmusic/blob/main/ARCHITECTURE.md).
It explains what each crate is for and the rules that keep them apart.

## Working without Qt

Only `azmusic-ui-qt` and the `azmusic` executable need Qt, and only the
executable and the `mpv` feature of `azmusic-audio` need libmpv. Everything
else builds and tests on a machine with nothing but Rust:

```bash
just test-core
```

Most logic lives in those crates on purpose.

## Working on the interface

The QML files are in `crates/azmusic-ui-qt/qml/`. The Rust types QML can see
are in `crates/azmusic-ui-qt/src/`: `bridge.rs` (`App`, `Theme`),
`search.rs` (`SearchModel`) and `player.rs` (`Player`). QML reaches each as
a singleton by the name in brackets.

A new QML file or bridge file must be listed in the crate's `build.rs`.

- Take colours and sizes from the `Theme` singleton (`Theme.accent`,
  `Theme.spacing`) and the `Sizes` one, which has the heights of controls,
  the sizes of text and those of icons. Never write a colour or a pixel
  size directly in QML.
- Use the controls that are there: `IconButton` for a button with an icon
  and no words (`says` is what a tooltip and a screen reader get),
  `PageButton` for one with words, `SettingSwitch`, `SettingRow` and
  `SegmentedChoice` in the settings. An icon is `Icon` with a name from
  `Icons.qml`; never a character or an image file.
- Wrap user-visible text in `qsTr()` so it can be translated later.
- Keep logic out of QML. If a QML function is more than a few lines, it
  belongs in Rust where it can be tested.
- Run `just qml-lint` before pushing; CI does. It must report nothing.

## Conventions

- Commits follow [Conventional Commits](https://www.conventionalcommits.org).
- Every source file starts with the two SPDX header lines.
- Public items have doc comments. Comments explain why.
- No `unwrap()` outside tests.
