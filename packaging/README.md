# Packaging

| Folder | What it holds |
|---|---|
| `linux/` | The desktop entry, AppStream metadata and icon every package installs |
| `appimage/` | `build.sh`, which turns a release build into an AppImage |
| `arch/` | The `PKGBUILD` for Arch Linux |

The icon is a placeholder to be replaced with final artwork before 1.0. It
must stay an original design: the Electron app's icon was the YouTube Music
logo, which azmusic may not ship.

How releases are built and published is described in the
[maintainer handbook](../docs/src/maintainers/releasing.md).
