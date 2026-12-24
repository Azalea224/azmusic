# azmusic

A native desktop music client for Linux, written in Rust with a Qt Quick
interface. It plays YouTube Music today and is built so other services can be
added as plugins.

> **Status: early development.** Searching for a song works. Playing one is
> built but not yet proven against live YouTube, so expect rough edges. See
> the [roadmap](ROADMAP.md) for what lands when.
> If you want something that works today, the Electron app this project
> replaces lives at [Azalea224/youtubemusic](https://github.com/Azalea224/youtubemusic).

azmusic is not affiliated with or endorsed by YouTube or Google.

## What it will be at 1.0

- Search, home, library, playlists, queue and radio for YouTube Music, in a
  native interface with no embedded browser
- Themes you can write yourself: one TOML file, reloaded as you save; a
  theme that follows your desktop's colours; and a set of built-in ones
- Sandboxed plugins (WebAssembly) that can add lyrics sources, timers,
  scrobblers and, later, whole music services
- Desktop integration: MPRIS media keys, tray icon, Discord Rich Presence,
  KDE accent colour, deep links
- Packages: an AppImage for x86_64 and aarch64 that keeps itself up to
  date, and an Arch `PKGBUILD`

The full list, and how each feature of the old app maps to the new one, is in
the [parity checklist](docs/src/contributing/parity.md).

## Build and run

You need current stable Rust (your distribution's package or `rustup`), Qt
6.8 or newer with Qt Quick, libmpv, OpenSSL, a C++ compiler, and yt-dlp to
run it. azmusic links the system's copies of those libraries; nothing is
bundled or built from vendored sources.

On Arch with the fish shell, `./install.fish` does all of it: packages,
build, and an install under `~/.local`. By hand:

```bash
# Arch
sudo pacman -S --needed base-devel rust qt6-base qt6-declarative mpv yt-dlp deno

# Debian 13 / Ubuntu 26.04
sudo apt install rustup qt6-base-dev qt6-declarative-dev qt6-declarative-dev-tools \
    qml6-module-qtqml qml6-module-qtqml-workerscript qml6-module-qtquick \
    qml6-module-qtquick-controls qml6-module-qtquick-dialogs \
    qml6-module-qtquick-layouts \
    qml6-module-qtquick-templates qml6-module-qtquick-window \
    libmpv-dev libssl-dev pkg-config g++ yt-dlp

cargo run             # against YouTube Music
cargo run -- --demo   # against a made-up catalogue, no network needed
```

The Tidal source, off until you switch it on, also needs
[TIDAL Hi-Fi](https://github.com/Mastermindzh/tidal-hifi) 9 or newer, a
separate program that plays its songs (`tidal-hifi-bin` in the AUR,
`com.mastermindzh.tidal-hifi` on Flathub). Saving a Tidal song for
offline playback is done by
[streamrip](https://github.com/nathom/streamrip) 2.2 or newer, also
optional; songs of YouTube Music are saved by yt-dlp.

If Qt's `qmake` is not on your `PATH` under that name, point the build at it:
`QMAKE=/usr/bin/qmake6 cargo run`.

Common tasks are in the [`justfile`](justfile): `just check` runs everything
CI runs.

## Documentation

| For | Read |
|---|---|
| Using azmusic | [User guide](docs/src/user/index.md) |
| Writing a theme | [Theme guide](docs/src/themes/index.md) |
| Writing a plugin | [Plugin guide](docs/src/plugins/index.md) |
| Contributing code | [CONTRIBUTING.md](CONTRIBUTING.md), then [ARCHITECTURE.md](ARCHITECTURE.md) |
| Maintaining and releasing | [Maintainer handbook](docs/src/maintainers/index.md) |
| Why things are the way they are | [Decision records](docs/src/adr/index.md) |

## Licence

azmusic is free software under the
[GNU General Public License, version 3 or later](LICENSE).

A plugin that uses azmusic only through its published plugin API may be
under any licence: see the [additional permission](LICENSE-PLUGINS.md).
The two crates a plugin is built with, `azmusic-plugin-api` and
`azmusic-plugin-sdk`, and the example plugin are under MIT or Apache-2.0
for the same reason.

The Electron app this project grew out of was released under the MIT licence
up to version 0.4.0-beta. Those releases stay MIT. Everything from the native
rewrite on is GPL-3.0-or-later.
