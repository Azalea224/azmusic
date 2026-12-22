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

To have pacman manage it instead, build the development package. It tracks
the latest commit and replaces itself with `azmusic` once releases exist:

```bash
cd azmusic/packaging/arch/azmusic-git
makepkg -si
```

While the repository is private, makepkg needs your git credentials to
clone it; the top of that `PKGBUILD` shows how to point it at SSH or at a
checkout you already have. `packaging/arch/azmusic/` holds the `PKGBUILD`
for tagged releases.

An AUR package is planned after 1.0.

## Other platforms

Flatpak and Windows are planned after 1.0. macOS is not planned.
