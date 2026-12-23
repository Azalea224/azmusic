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
- Plugins: sandboxed WebAssembly components with declared permissions,
  switched on in the settings, which can show controls in the player bar,
  the sidebar, over the page and in the settings. Lyrics Overlay and
  Sleep Timer ship with azmusic.
- A plugin SDK for Rust and a guide to writing a plugin.
- Playback speed and a percentage volume in the player bar, a mini
  player (Ctrl+M), and gapless playback.
- The AppImage looks for newer releases and updates itself when asked.

### Changed

- The licence is now GPL-3.0-or-later. Releases of the Electron app up to
  0.4.0-beta remain MIT.

### Removed

- The Electron application. It continues in the
  [youtubemusic](https://github.com/Azalea224/youtubemusic) repository.
