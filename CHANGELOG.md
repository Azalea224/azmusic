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
- A notice in the window when yt-dlp or its JavaScript runtime is
  missing, too old or unable to run, saying how to get it, with *Check
  again*. azmusic downloads neither.
- A log and diagnostics page (Settings → About, or `Ctrl+Shift+D`):
  versions, what playback needs, the audio output, folders, plugins, the
  update state and the recent log, with *Copy everything* for bug
  reports.
- An offer to switch on the lyrics plugin that ships with azmusic: a
  *Lyrics* switch in the player bar opens a layer that lists what the
  plugin asks to be allowed, with one button to switch it on and another
  to never be asked again. The settings list the plugins that come with
  azmusic first.
- Discord Rich Presence: the song that plays on your Discord profile,
  with its cover and a link, over the local socket of Discord's app,
  Vesktop and arRPC. Off until switched on in the settings, and not
  working in any build until azmusic's Discord application exists.
- Launch at login: a switch in the settings that writes and removes the
  desktop's autostart entry, and keeps it pointing at the AppImage when
  that is moved.
- A second launch from a launcher brings the running window to the front
  under Wayland: the activation token is passed on.

### Changed

- Showing the song on Discord is off by default. Importing the Electron
  app's settings keeps what was set there.
- Playing a song without yt-dlp installed now says how to get it, in the
  same words as the notice.
- The licence is now GPL-3.0-or-later. Releases of the Electron app up to
  0.4.0-beta remain MIT.

### Removed

- The Electron application. It continues in the
  [youtubemusic](https://github.com/Azalea224/youtubemusic) repository.
