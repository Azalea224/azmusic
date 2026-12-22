# Installing

> **Status:** no release exists yet. Packages are published from milestone 7.
> Until then, [build from source](../contributing/index.md).

## AppImage

Download the `.AppImage` for your processor (`x86_64` or `aarch64`) from the
[releases page](https://github.com/Azalea224/azmusic/releases), make it
executable, and run it:

```bash
chmod +x azmusic-*.AppImage
./azmusic-*.AppImage
```

The AppImage contains Qt and the audio player. It needs `yt-dlp` installed
on your system, or it will offer to download it on first start. yt-dlp in
turn needs a JavaScript runtime for YouTube; [Deno](https://deno.com) is
the one it looks for by default.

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

A `PKGBUILD` is kept under `packaging/arch/` for releases:

```bash
cd azmusic/packaging/arch
makepkg -si
```

An AUR package is planned after 1.0.

## Other platforms

Flatpak and Windows are planned after 1.0. macOS is not planned.
