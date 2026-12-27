# Summary

[Introduction](introduction.md)

# Using azmusic

- [User guide](user/index.md)
  - [Installing](user/install.md)
  - [Updating](user/updating.md)
  - [Starting at login](user/launch-at-login.md)
  - [Signing in](user/signing-in.md)
  - [Music sources](user/sources.md)
    - [Subsonic servers that were tried](user/subsonic-servers.md)
  - [Saving songs and offline playlists](user/offline.md)
  - [Coming from the Electron app](user/migrating.md)

# Customising

- [Themes](themes/index.md)
- [Plugins](plugins/index.md)
  - [Write your first plugin](plugins/guide.md)
  - [The manifest](plugins/manifest.md)
  - [API reference](plugins/api.md)

# Contributing

- [Getting started](contributing/index.md)
- [Testing](contributing/testing.md)
- [Measuring what azmusic costs](contributing/performance.md)
- [Adding a music service](contributing/adding-a-provider.md)
- [Parity checklist](contributing/parity.md)

# Maintaining

- [Maintainer handbook](maintainers/index.md)
  - [Releasing](maintainers/releasing.md)
  - [When playback breaks](maintainers/playback-broke.md)
  - [CI and automation](maintainers/ci.md)

# Decisions

- [Decision records](adr/index.md)
  - [1. A Rust core](adr/0001-rust-core.md)
  - [2. Qt Quick for the interface](adr/0002-ui-toolkit.md)
  - [3. No embedded browser](adr/0003-no-web-view.md)
  - [4. libmpv for audio](adr/0004-audio-engine.md)
  - [5. WebAssembly plugins](adr/0005-plugins.md)
  - [6. Themes are token files](adr/0006-themes.md)
  - [7. GPL-3.0-or-later](adr/0007-licence.md)
  - [8. Linux packaging and one pinned toolchain](adr/0008-packaging.md)
  - [9. One App API for every client](adr/0009-app-api.md)
  - [10. Signed releases](adr/0010-signed-releases.md)
  - [11. Music sources are built in](adr/0011-music-sources.md)
  - [12. Tidal plays in TIDAL Hi-Fi](adr/0012-tidal.md)
  - [13. Saved songs](adr/0013-saving.md)
  - [14. Add-on sources](adr/0014-add-on-sources.md)
  - [15. A relay for streams with a sign-in](adr/0015-stream-relay.md)
