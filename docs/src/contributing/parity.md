# Parity checklist

Version 1.0 is the release where azmusic does everything the Electron app
(0.4.0-beta) did. This table is the definition of "everything". A row is
ticked when the feature works in a release build and has a test or a
documented manual check.

Some features cannot be copied literally into an app with no web page.
Those rows say what replaces them.

**Legend:** ⬜ not started · 🟨 built and tested, but either not yet wired
into the app or not yet checked against the live service · ✅ done

## Playback and browsing

| | Feature in the Electron app | In azmusic | Milestone |
|---|---|---|---|
| 🟨 | Search | Song search works in the app and against live YouTube Music (checked 2026-12-22). Suggestions and other result kinds follow | 1, 3 |
| 🟨 | Play a track | A track found by search plays in the app on a home connection (heard 2026-12-22, in a development build). Starting takes about ten seconds without sign-in. It cannot be tried from a hosted machine, which YouTube refuses | 1 |
| 🟨 | Queue, next, previous, repeat | Core queue and player; next and previous are in the player bar | 2 |
| ⬜ | Radio and autoplay | `Provider::radio` | 2 |
| ⬜ | Home and explore pages | Native pages | 3 |
| ⬜ | Library: playlists, songs, albums, artists, history, likes | Native pages | 3 |
| ⬜ | Album, artist and playlist pages | Native pages | 3 |
| ⬜ | Like and dislike | `Provider::rate` | 3 |
| ⬜ | Create and edit playlists | `Provider::playlist_add` and friends | 3 |
| ⬜ | Sign in on Google's page | **Replaced:** import cookies from a browser or a cookies file | 3 |
| ⬜ | Music videos | **Deferred:** audio only at 1.0, video afterwards | after 1.0 |
| ✅ | Network and in-page ad blocking | **Not needed:** the audio azmusic plays has no ads | n/a |

## Window and system

| | Feature in the Electron app | In azmusic | Milestone |
|---|---|---|---|
| ⬜ | Tray icon with Show, Settings, Quit | StatusNotifierItem tray | 2 |
| ⬜ | Close to tray; start minimised | Same | 2, 6 |
| ⬜ | Launch at login | Autostart through the desktop portal | 6 |
| 🟨 | Single instance; second launch focuses the window | The bus name `io.github.azalea224.azmusic` and the freedesktop Application interface. In the app and checked on the session bus; focusing the window on Wayland not yet tried. `--new-instance` starts a second one anyway | 2 |
| 🟨 | `youtubemusic://open?url=` links | Kept, plus `azmusic://`. Parsing is done, and a link given to a second launch reaches the running app. Acting on it waits for navigation | 2 |
| 🟨 | MPRIS: play, pause, next, previous, stop, raise, quit, metadata, position | Same, and seeking, volume, speed and repeat. In the app and checked over D-Bus; not yet tried with real media keys. No shuffle or `OpenUri` yet | 2 |
| ⬜ | Global shortcut for Settings (`Ctrl+Shift+S`, fallback `Ctrl+Alt+S`) | Global shortcuts portal | 6 |
| ⬜ | Custom title bar with File and View menus | System title bar by default; custom one optional | 4 |
| 🟨 | Native Wayland | Qt on Wayland; the AppImage bundles the Wayland plugins. Not yet tried on a Wayland session | 1 |
| ⬜ | Developer tools toggle | Log viewer and diagnostics page | 4 |

## Discord

| | Feature in the Electron app | In azmusic | Milestone |
|---|---|---|---|
| 🟨 | Presence shows title, artists, progress | Activity builder is done | 6 |
| 🟨 | Link buttons, switchable | Done in the builder | 6 |
| 🟨 | "Hide what I'm listening to" | Done in the builder | 6 |
| ⬜ | Discord desktop client transport | Local socket | 6 |
| ⬜ | arRPC over its socket, then WebSocket ports 6463 to 6472 | Same order | 6 |
| ⬜ | Re-send every 25 s for arRPC; clean disconnect on quit | Same | 6 |

## Settings and appearance

| | Feature in the Electron app | In azmusic | Milestone |
|---|---|---|---|
| 🟨 | Settings saved to disk | TOML; schema and defaults are done | 2 |
| 🟨 | Import of existing settings | New: reads the Electron `settings.json` | 4 |
| ⬜ | Settings window: General, Appearance, Discord, Plugins, Advanced | Native window; Advanced becomes Playback and Diagnostics | 4 |
| 🟨 | Theme: system, light, dark | The built-in dark and light themes are done. "System" becomes the *Portal* theme: light or dark, accent and contrast from the desktop portal, followed while the app runs | 4 |
| ⬜ | Follow the desktop's Qt colours | **New:** the *System* theme. Reads the desktop's `.colors` scheme (`kdeglobals`, or the file qtengine's configuration names), else Qt's palette (qt6ct and other platform themes), and restyles when they change, so matugen-generated colours are followed. Colours only, not widget styles | 4 |
| ⬜ | More built-in themes | **New:** Catppuccin (four), Dracula, Everforest (two), Gruvbox (two), Kanagawa, Nord, Rosé Pine (three), Tokyo Night, carried over from zx-player's theme files | 4 |
| 🟨 | Accent colour: custom | `Theme::with_accent` is done | 4 |
| 🟨 | Accent colour: KDE Plasma, followed live | `kdeglobals` reading is done; watching the file is not | 4 |
| 🟨 | Font size: small, medium, large | Sizes are defined | 4 |
| ⬜ | Custom CSS | **Replaced:** user theme files with live reload, which can inherit from `system`; `.colors` files can be used as themes | 4 |
| ⬜ | Custom JavaScript | **Replaced:** plugins | 5 |

## Plugins

| | Feature in the Electron app | In azmusic | Milestone |
|---|---|---|---|
| 🟨 | Plugins in a folder with a manifest | `plugin.toml`; manifest parsing is done | 5 |
| ⬜ | Enable and disable in Settings | Same, with a permission prompt | 5 |
| ⬜ | `window.ytm` API for page scripts | **Replaced:** the sandboxed plugin API | 5 |
| ⬜ | Multi-Source Lyrics (closed captions overlay) | First-party plugin `lyrics-overlay` | 5 |
| ⬜ | Sleep Timer | First-party plugin `sleep-timer` | 5 |
| ⬜ | Fine Volume Control | Built in: volume as a percentage | 5 |
| ⬜ | Playback Speed | Built in; core support is done | 5 |
| ⬜ | Picture in Picture | Built in: always-on-top mini player | 5 |
| ⬜ | Example plugin | Example in the plugin guide | 5 |

## Packaging

| | Feature in the Electron app | In azmusic | Milestone |
|---|---|---|---|
| 🟨 | AppImage, x86_64 and arm64 | The x86_64 build works and plays audio; arm64 is untested | 7 |
| 🟨 | Arch package | The `azmusic-git` `PKGBUILD` builds, tests and packages with makepkg. The release `PKGBUILD` waits for a tag; then AUR | 7 |
| ⬜ | `.deb` and `.rpm` | **Dropped for 1.0** by the owner's decision; AppImage covers those systems | n/a |
| ⬜ | Windows portable build | **Deferred** to after 1.0 | after 1.0 |
