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
- **Arch `PKGBUILD`s** in `packaging/arch/`, one for tagged releases and
  one (`azmusic-git`) for the latest commit, using system Qt and mpv.
  Publication to the AUR follows 1.0.
- **No `.deb`, `.rpm`, Flatpak, Windows or macOS builds before 1.0.**
- **yt-dlp is not bundled.** It is a dependency in the `PKGBUILD`, and the
  AppImage uses the system's or downloads it to the user's data folder, so
  it can be updated separately.
- **azmusic builds with the current stable Rust**, from a distribution's
  package or rustup, and declares no minimum version. A pinned toolchain was
  tried first and dropped: distribution packages ignore the pin, and it set
  a floor the code did not need.
- **Native libraries are the system's, linked as shared libraries**: Qt,
  libmpv and OpenSSL. Nothing is built from vendored sources, so a packaged
  azmusic gets security fixes with the rest of the system. The build uses
  the default C++ compiler and needs no extra tools.

## Consequences

- Users on Debian, Fedora and others use the AppImage.
- Nothing in the code is Linux-specific by accident: desktop integrations
  sit in `azmusic-integrations` behind the App API, so Windows equivalents
  can be added there later.
- Bumping the Rust toolchain is a deliberate commit, and Arch's rolling
  compiler must stay at or above it.

## Amendment, December 2026: azmusic does not download yt-dlp

Decided by the owner on 23 December 2026. The decision above has the
AppImage use the system's yt-dlp "or downloads it to the user's data
folder". The second half was never built, and at 1.0 it is not going to
be: azmusic **checks** at start-up, and on its diagnostics page, whether
yt-dlp and the JavaScript runtime it needs are there and recent enough,
and **says what is missing and how to get it**. Fetching and updating
yt-dlp from inside azmusic is put off until after 1.0. It would mean
azmusic downloading and running a program from elsewhere, which needs a
way to know the download is the right one, and it would still leave the
JavaScript runtime to the user.

yt-dlp stays unbundled, for the reason given above.
