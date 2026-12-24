# Install

> No release exists yet. For now, build from source.

## Build from source

You need current stable Rust, Qt 6.8 or newer, libmpv, OpenSSL, a C++
compiler, and yt-dlp to run it.

**Arch**

On Arch with the fish shell, `./install.fish` in the repository does all of
it: packages, build, and an install under `~/.local`. By hand:

```bash
sudo pacman -S --needed base-devel rust qt6-base qt6-declarative mpv yt-dlp deno
```

**Debian 13 / Ubuntu 26.04**

```bash
sudo apt install rustup qt6-base-dev qt6-declarative-dev qt6-declarative-dev-tools \
    qml6-module-qtqml qml6-module-qtqml-workerscript qml6-module-qtquick \
    qml6-module-qtquick-controls qml6-module-qtquick-dialogs \
    qml6-module-qtquick-layouts \
    qml6-module-qtquick-templates qml6-module-qtquick-window \
    libmpv-dev libssl-dev pkg-config g++ yt-dlp
```

Then:

```bash
git clone https://github.com/Azalea224/azmusic
cd azmusic
cargo run --release
```

The Tidal source, off until you switch it on, also needs
[TIDAL Hi-Fi](https://github.com/Mastermindzh/tidal-hifi) 9 or newer, a
separate program that plays its songs (`tidal-hifi-bin` in the AUR,
`com.mastermindzh.tidal-hifi` on Flathub).

If the build cannot find Qt, tell it where `qmake` is:
`QMAKE=/usr/bin/qmake6 cargo run --release`.

## Once releases exist

- **AppImage** for x86_64 and aarch64, from the
  [releases page](https://github.com/Azalea224/azmusic/releases)
- **Arch**: `makepkg -si` in `packaging/arch/azmusic/` (or `azmusic-git/` for
  the latest commit, which works today); an AUR package after 1.0

Flatpak and Windows are planned after 1.0.
