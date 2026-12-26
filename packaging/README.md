# Packaging

| Folder | What it holds |
|---|---|
| `linux/` | The desktop entry, AppStream metadata and icon every package installs |
| `appimage/` | `build.sh`, which turns a release build into an AppImage and, with `zsyncmake` installed, the `.zsync` file other update tools read |
| `arch/azmusic/` | The Arch `PKGBUILD` for tagged releases |
| `arch/azmusic-git/` | The Arch `PKGBUILD` that builds the latest commit. Its twin: keep the two in step |
| `arch/release-files.sh` | Packs the two `PKGBUILD`s as a release carries them, the tagged one with its checksum. The release workflow runs it |
| `build-plugins.sh` | Builds the plugins in `plugins/` into folders azmusic can load |
| `release-signing.sh` | Makes the release key, signs a release's `SHA256SUMS` and checks a signature, with `openssl` alone. See *Signing a release* in the maintainer handbook |

The icon is an azalea blossom, drawn for azmusic. It must stay an original
design: the Electron app's icon was the YouTube Music logo, which azmusic
may not ship. Check any change to it at 16, 24 and 32 pixels as well as
large; that is where launchers and task bars show it. It is modelled on a
pale lilac azalea: five pointed petals, magenta freckles on the upper three,
and long stamens that droop and curl up.

How releases are built and published is described in the
[maintainer handbook](../docs/src/maintainers/releasing.md).
