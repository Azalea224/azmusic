# Installing

> **Status:** there is one release candidate for early testing,
> `v0.2.0-rc.1`, under *Pre-release* on the releases page. The first
> release proper, `v0.2.0`, comes with milestone 6. You can also
> [build from source](../contributing/index.md).

## AppImage

Download the `.AppImage` for your processor (`x86_64` or `aarch64`) from the
[releases page](https://github.com/Azalea224/azmusic/releases), make it
executable, and run it:

```bash
chmod +x azmusic-*.AppImage
./azmusic-*.AppImage
```

The AppImage contains Qt and the audio player. It needs `yt-dlp` installed
on your system. yt-dlp in turn needs a JavaScript runtime for YouTube;
[Deno](https://deno.com) is the one it looks for by default. azmusic
downloads neither, so that you can update them without waiting for a
release of azmusic. When one is missing, or too old to work, a notice at
the top of the window [says which and how to get
it](index.md#when-something-is-missing).

One more program is optional: [TIDAL
Hi-Fi](https://github.com/Mastermindzh/tidal-hifi), version 9 or newer,
which plays the songs of the [Tidal source](sources.md#tidal). You need it
only if you switch that source on. And
[streamrip](https://github.com/nathom/streamrip), 2.2 or newer, is what
[saves a Tidal song](offline.md#tidal-and-streamrip) for offline playback;
without it azmusic does not offer that, and nothing else is missing.

It also expects what a desktop already has: glibc 2.39 or newer (Ubuntu
24.04, Debian 13, Fedora 40 and what came after them), the graphics,
font and X11 or Wayland libraries, and the client libraries of JACK
(`libjack.so.0`), PipeWire and libusb. Nearly every desktop has those
three because its media players need them; on one that does not, the
AppImage stops with "error while loading shared libraries" and the name
of the one to install.

Keep the AppImage somewhere you own, such as `~/Applications`. It can then
[update itself](updating.md): it tells you when a newer release is out and
replaces its own file when you ask it to. Each release also lists
`SHA256SUMS` for checking a download by hand:

```bash
sha256sum --check --ignore-missing SHA256SUMS
```

## Arch Linux

Until there is a release, build from a checkout. With the fish shell:

```bash
git clone https://github.com/Azalea224/azmusic
cd azmusic
./install.fish
```

The script installs the packages azmusic needs with `pacman` (which asks
first), builds it, and installs it for your user under `~/.local`, with a
launcher entry. `./install.fish --uninstall` removes it again, and
`./install.fish --help` lists the options.

To have pacman manage it instead, build the development package. It tracks
the latest commit and replaces itself with `azmusic` once releases exist.
A package is updated by pacman or by building it again, never by azmusic
itself:

```bash
cd azmusic/packaging/arch/azmusic-git
makepkg -si
```

The plugins are built for WebAssembly. With Arch's `rust` package,
makepkg installs `rust-wasm` for that. With rustup, the build adds the
`wasm32-wasip2` target to the `stable` toolchain, which is the one it
builds with whatever your default is. To add it yourself:

```bash
rustup target add --toolchain stable wasm32-wasip2
```

The top of that `PKGBUILD` shows how to point it at a checkout you
already have. `packaging/arch/azmusic/` holds the `PKGBUILD` for tagged
releases.

When the packages are published to the AUR is not decided.

## Other platforms

Flatpak and Windows are planned after 1.0. macOS is not planned.
