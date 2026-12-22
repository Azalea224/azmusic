# Changelog

All notable changes to azmusic are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com), and versions follow
[Semantic Versioning](https://semver.org).

From the first tagged release this file is generated from commit messages by
`release-plz`; do not edit released sections by hand.

## [Unreleased]

### Added

- The native rewrite: a Cargo workspace with the core, provider, audio,
  theme, plugin and interface crates.
- Search for songs, a results list and a player bar.
- Playback through libmpv.
- `--demo`, which runs the interface against a made-up catalogue.
- `install.fish`, which builds and installs azmusic on Arch Linux.
- An `azmusic-git` `PKGBUILD` that builds the latest commit.
- An application icon: an azalea blossom.

### Changed

- The licence is now GPL-3.0-or-later. Releases of the Electron app up to
  0.4.0-beta remain MIT.

### Removed

- The Electron application. It continues in the
  [youtubemusic](https://github.com/Azalea224/youtubemusic) repository.
