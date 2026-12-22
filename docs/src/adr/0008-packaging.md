# 8. Linux only for now; one pinned toolchain

**Status:** Accepted, December 2026. Platforms decided by the project
owner.

## Context

The Electron app shipped an AppImage, `.deb`, `.rpm` and Arch package for
two processor architectures, plus a Windows portable build. Each format is
ongoing work to build and test. The owner asked to narrow this for the
rewrite: AppImages, and an Arch `PKGBUILD` ready for a later AUR release,
with no Windows or macOS builds.

Qt complicates distribution packages: an app built against a distribution's
Qt must be rebuilt for each distribution release.

## Decision

- **AppImage** for x86_64 and aarch64, bundling Qt and libmpv, built with
  linuxdeploy and its Qt plugin on the oldest supported Ubuntu LTS runner.
- **Arch `PKGBUILD`** in `packaging/arch/`, using system Qt and mpv.
  Publication to the AUR follows 1.0.
- **No `.deb`, `.rpm`, Flatpak, Windows or macOS builds before 1.0.**
- **yt-dlp is not bundled.** It is a dependency in the `PKGBUILD`, and the
  AppImage uses the system's or downloads it to the user's data folder, so
  it can be updated separately.
- **One Rust toolchain is pinned** in `rust-toolchain.toml` and is the
  minimum supported version. azmusic is an application, not a library, so a
  range of supported compilers buys nothing.

## Consequences

- Users on Debian, Fedora and others use the AppImage.
- Nothing in the code is Linux-specific by accident: desktop integrations
  sit in `azmusic-integrations` behind the App API, so Windows equivalents
  can be added there later.
- Bumping the Rust toolchain is a deliberate commit, and Arch's rolling
  compiler must stay at or above it.
