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
| 🟨 | Search | Songs, albums, artists and playlists together, with the top result first, or one kind at a time. In the app, checked against live YouTube Music and tried by hand in a development build (2026-12-22). Suggestions follow | 1, 3 |
| 🟨 | Play a track | A track found by search plays in the app on a home connection (heard 2026-12-22, in a development build). Starting takes about ten seconds without sign-in; the song after it starts in about one, because its stream is found while the current one plays, and a repeated song restarts at once (measured 2026-12-22). It cannot be tried from a hosted machine, which YouTube refuses | 1 |
| 🟨 | Queue, next, previous, repeat | A queue page (jump to a song, remove one, clear), Play next and Add to queue in a song's menu, and next, previous and repeat in the player bar. In the app and tried by hand in a development build on a Hyprland desktop (2026-12-22). Shuffle, and Move up and Move down in a queue row's menu, were tried by hand the same day. No reordering by dragging | 2 |
| 🟨 | Radio and autoplay | `Provider::radio`. Start radio in a song's menu; with autoplay on, the queue is extended when its last song starts. In the app, checked against live YouTube Music and listened to in a development build (2026-12-22) | 2 |
| 🟨 | Home and explore pages | Native pages, as lists under the service's headings; azmusic starts on Home. In the app, checked against live YouTube Music and tried by hand in a development build (2026-12-22). Rows of tiles are lists, and the "moods and genres" buttons are left out | 3 |
| 🟨 | Library: playlists, songs, albums, artists, history, likes | Native pages. In the app and tried by hand against a real account in a development build (2026-12-22). These pages are read without a recorded reply to test against | 3 |
| 🟨 | Album, artist and playlist pages | Native pages with cover art, Play, Shuffle and Add to queue, back through the pages opened, and Go to artist and Go to album from a song. In the app and checked against live YouTube Music; opening pages, going back and the two "Go to" entries tried by hand in a development build (2026-12-22), the three buttons at the top of a page only in a headless run. A long playlist is read to its end, up to about three thousand songs (checked against a live playlist of 182) | 3 |
| 🟨 | Signed-in playback (Premium-only songs, the "not a bot" check) | A switch in the settings, off by default, gives the sign-in to yt-dlp for each song, in a private file that lasts for that one call. Tested against a stand-in for yt-dlp; not yet tried against the real service. Premium's higher audio quality is not chosen yet | 3 |
| 🟨 | Like and dislike | Like and its removal, from a song row, a song's menu and the player bar. In the app and tried by hand against a real account (2026-12-22); taking a like back on the Liked tab too, where the service went on listing the song for a while and azmusic left it out. A song just liked may likewise take a while to appear there. Dislike is in the core (`Command::Rate`) with nothing in the window for it | 3 |
| 🟨 | Create and edit playlists | Adding a song to a playlist and removing one from a playlist of the user's own. In the app and tried by hand against a real account (2026-12-22). Creating, renaming and deleting a playlist are not built | 3 |
| 🟨 | Sign in on Google's page | **Replaced:** the cookies of a signed-in browser, as a `cookies.txt` file or pasted, kept in the desktop keyring. In the app; signing in, staying signed in across a restart and signing out were tried by hand against a real account on a desktop with KWallet (2026-12-22). The file is picked in the desktop's own file chooser, through the portal. Reading the cookies straight from a browser is not built | 3 |
| ⬜ | Music videos | **Deferred:** audio only at 1.0, video afterwards | after 1.0 |
| ✅ | Network and in-page ad blocking | **Not needed:** the audio azmusic plays has no ads | n/a |

## Window and system

| | Feature in the Electron app | In azmusic | Milestone |
|---|---|---|---|
| 🟨 | Tray icon with Show, Settings, Quit | StatusNotifierItem tray with Show, Play or Pause, Next, Previous and Quit; a click shows or hides the window. In the app and tried by hand in a development build on a Hyprland desktop (2026-12-22). Settings is in the menu too and opens the settings page; that entry is in the app and not yet tried by hand | 2, 4 |
| 🟨 | Close to tray; start minimised | Both work when a tray is present and are ignored when there is none. Both tried by hand in a development build on a Hyprland desktop (2026-12-22), set in the settings file; the switches for them in the settings were checked in a headless run | 2, 4 |
| ⬜ | Launch at login | Autostart through the desktop portal | 6 |
| 🟨 | Single instance; second launch focuses the window | The bus name `io.github.azalea224.azmusic` and the freedesktop Application interface. In the app; a second launch brought the window forward when tried by hand in a development build on a Hyprland desktop (2026-12-22). `--new-instance` starts a second one anyway | 2 |
| 🟨 | `youtubemusic://open?url=` links | Kept, plus `azmusic://` and plain `https://music.youtube.com/` addresses. A link to a song plays it and starts its radio, at start-up or handed to the running app (checked against live YouTube Music, 2026-12-22). Links to an album, an artist or a playlist open its page, including an album shared as a playlist link (checked the same way, in a headless run) | 2, 3 |
| 🟨 | MPRIS: play, pause, next, previous, stop, raise, quit, metadata, position | Same, and seeking, volume, speed and repeat. In the app; media keys and the lock screen's controls tried by hand in a development build on a Hyprland desktop (2026-12-22). Shuffle and `OpenUri` were tried by hand the same day | 2 |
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
| 🟨 | Settings saved to disk | `settings.toml` in the user's configuration directory, read at start-up and written after a change. In the app; a file from before the settings page is read too | 2, 4 |
| 🟨 | Import of existing settings | New: the settings offer to import the Electron `settings.json` when it is there, and list what did not carry over. In the app; checked in a headless run against a made-up file (2026-12-22), not against a real one | 4 |
| 🟨 | Settings window: General, Appearance, Discord, Plugins, Advanced | **Changed:** a page of the main window, reached from the sidebar and the tray menu, with Appearance, Window, Playback and About. In the app; checked in headless runs (2026-12-22). The Discord and Plugins parts arrive with what they configure | 4, 5, 6 |
| 🟨 | Theme: system, light, dark | Dark and Light, and "system" as the *Portal* theme: light or dark, accent and contrast from the desktop portal, followed while the app runs. In the app; light and dark were seen to follow a portal in a headless run (2026-12-22), the accent and contrast were not, as that portal offered neither | 4 |
| 🟨 | Follow the desktop's Qt colours | **New:** the *System* theme. Reads the desktop's `.colors` scheme (`kdeglobals`, or the file qtengine's configuration names), else Qt's palette (qt6ct and other platform themes), and restyles when they change, so matugen-generated colours are followed. Colours only, not widget styles. In the app; seen in a headless run to take Qt's palette, then a scheme file named in a qtengine configuration, and to follow that file being rewritten (2026-12-22). Not yet tried on a real desktop; the `kdeglobals` path is covered by tests only | 4 |
| 🟨 | More built-in themes | **New:** Catppuccin (four), Dracula, Everforest (two), Gruvbox (two), Kanagawa, Nord, Rosé Pine (three), Tokyo Night, carried over from zx-player's theme files. In the app; tests check each one's text can be read | 4 |
| 🟨 | Accent colour: custom | The theme's own, a colour typed as `#rrggbb`, or one of the swatches a theme suggests. In the app; checked in a headless run (2026-12-22) | 4 |
| 🟨 | Accent colour: KDE Plasma, followed live | Offered where `kdeglobals` has an accent, and read again when the file changes. In the app; covered by tests only, not tried on Plasma | 4 |
| 🟨 | Font size: small, medium, large | In the settings, measured from the theme's own size (13, 14 and 16 for the built-in themes). In the app; checked in a headless run (2026-12-22) | 4 |
| 🟨 | Custom CSS | **Replaced:** user theme files in `~/.config/azmusic/themes`, read again as they are saved, which can inherit from `system` or any built-in theme; `.colors` files can be used as themes. In the app; live reload and the report of a mistake were seen in a headless run (2026-12-22) | 4 |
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
