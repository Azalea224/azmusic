# Parity checklist

Version 1.0 is the release where azmusic does everything the Electron app
(0.4.0-beta) did. The Electron app showed the service's web app in a
window, so "everything" takes in what the web app does as well as what the
Electron app added to it. This table is the definition of "everything".

A row is ticked in two steps (decided 2026-12-23):

1. **Tried.** The feature was tried by hand in a development build. The
   row says what was tried, where and on which day, and stays 🟨. What was
   only seen in a headless run or is only covered by tests is written
   down too, and is not this step.
2. **Ticked.** It passed its line of the
   [manual checks](../maintainers/releasing.md#manual-checks-before-publishing)
   on a release candidate or a build after it: its AppImage, or a
   package built from it and installed (the owner's amendment of
   2026-12-24; what only the AppImage gets wrong is taken as an issue
   when it is reported). That list has a line for every
   row that is built (since 2026-12-24; the lines were written from this
   table and the user guide, and a first walk through them may show one
   that asks for the wrong thing). A row about a page that needs a
   sign-in needs one
   thing more: a recorded reply among the provider's fixtures, or a dated
   check against a real account.

Some features cannot be copied literally into an app with no web page.
Those rows say what replaces them. What was put off until after 1.0 is
gathered in the [last table](#put-off-until-after-10).

**The owner's round of 24 December 2026.** The owner went through the
checks on the `azmusic-git` package built from `main` (0.2.0-rc.1 and
the commits after it), installed on CachyOS with Hyprland, a Wayland
desktop, signed in to a real account. Rows say "the owner" and that day
where it passed. A row is ticked by it when everything the row
describes passed that day; a row with a part that was not reported on
stays 🟨 and says which.

**Legend:** ⬜ not started · 🟨 built, in whole or in part, and not yet
ticked: the row says what is missing and how far it was tried · ✅ ticked

## Playback and browsing

| | Feature in the Electron app | In azmusic | Milestone |
|---|---|---|---|
| ✅ | Search | Songs, albums, artists and playlists together, with the top result first, or one kind at a time; podcasts and episodes are two more kinds (milestone 7). In the app, checked against live YouTube Music and tried by hand in a development build (2026-12-22). Suggestions are listed under the field a little after typing pauses, and a search is made on Enter or by picking one, as in the web app: built (milestone 7), read from a signed-out recording and tried against the made-up catalogue, not yet by hand against the service. The songs and artists the web app shows under its suggestions are left out. Suggestions under the field tried by the owner against the live service (2026-12-24) | 1, 3, 7 |
| ✅ | Play a track | A track found by search plays in the app on a home connection (heard 2026-12-22, in a development build). Starting takes about ten seconds without sign-in; the song after it starts in about one, because its stream is found while the current one plays, and a repeated song restarts at once (measured 2026-12-22). It cannot be tried from a hosted machine, which YouTube refuses. A song running on into the next tried by the owner (2026-12-24) | 1 |
| 🟨 | Queue, next, previous, repeat | A queue page (jump to a song, remove one, clear), Play next and Add to queue in a song's menu, and next, previous and repeat in the player bar. In the app and tried by hand in a development build on a Hyprland desktop (2026-12-22). Shuffle, and Move up and Move down in a queue row's menu, were tried by hand the same day. Reordering by dragging is built (milestone 8): a line shows where the song lands, the edges scroll, and Alt+Up, Alt+Down and Delete do the same from the keyboard. A queued song has the whole song menu. Tried under Xvfb with a synthetic mouse; not yet by hand or on Wayland | 2, 8 |
| ✅ | Radio and autoplay | `Provider::radio`. Start radio in a song's menu; with autoplay on, the queue is extended when its last song starts. In the app, checked against live YouTube Music and listened to in a development build (2026-12-22). Both tried again by the owner (2026-12-24) | 2 |
| ✅ | Home and explore pages | Native pages under the service's headings, songs as rows and the rest as cover cards; azmusic starts on Home. In the app, checked against live YouTube Music and tried by hand in a development build (2026-12-22). Rows of tiles are grids of cards, two lines of them until *Show all* is pressed. "Moods & genres" on Explore opens the list of them as a grid and each one's playlists as lists: built (milestone 7) from recorded signed-out replies and tried in `--demo` only, not against the live service and not signed in. Headings inside a mood that lead to narrower ones do not open. The moods and genres, and one of them, tried by the owner against the live service (2026-12-24) | 3, 7 |
| 🟨 | Library: playlists, songs, albums, artists, history, likes | Native pages. In the app and tried by hand against a real account in a development build (2026-12-22). These pages are read without a recorded reply to test against. The first five hundred or so are read as a part is opened, and the rest as the user nears the end of them: tried with made-up songs and made-up replies only, not against the service (2026-12-29) | 3 |
| 🟨 | Album, artist and playlist pages | Native pages with cover art, Play, Shuffle and Add to queue, back through the pages opened, and Go to artist and Go to album from a song. In the app and checked against live YouTube Music; opening pages, going back and the two "Go to" entries tried by hand in a development build (2026-12-22), the three buttons at the top of a page only in a headless run. A long playlist is read to its end, up to about ten thousand songs (checked against a live playlist of 182). A playlist of more than a hundred songs listed in full for the owner (2026-12-24) | 3 |
| 🟨 | Signed-in playback (Premium-only songs, the "not a bot" check) | A switch in the settings, off by default, gives the sign-in to yt-dlp for each song, in a private file that lasts for that one call. Tested against a stand-in for yt-dlp. A choice of audio quality (low, normal, high) is built (milestone 7) as yt-dlp format selectors; high is above normal only for a paying member with the switch on. Tried against made-up format tables, not the service; the old app had no such setting, so nothing is imported. Tried by the owner against the real service (2026-12-24): with the switch on, songs played that the owner took for ones only a paid membership gets | 3, 7 |
| 🟨 | Like and dislike | Like, dislike and their removal, from a song row, a song's menu and the player bar. Like was tried by hand against a real account (2026-12-22). On the Liked tab the service went on listing a song for a while after its like was taken back; azmusic now takes it off the tab and keeps it off, which has not been tried by hand since it was built. A song just liked may likewise take a while to appear there. Dislike is built (milestone 7); its tests use the fake provider. Dislike and taking it back tried by the owner against a real account (2026-12-24) | 3, 7 |
| ✅ | Create and edit playlists | Adding a song to a playlist and removing one from a playlist of the user's own, tried by hand against a real account (2026-12-22). Creating (title, description, privacy), renaming and deleting, with a confirmation, are built (milestone 7) from what the web app is known to send. Changing a description or the privacy afterwards has no control in the window. Creating, renaming and deleting tried by the owner against a real account (2026-12-24) | 3, 7 |
| 🟨 | Sign in on Google's page | **Replaced:** the cookies of a signed-in browser, as a `cookies.txt` file or pasted, kept in the desktop keyring. In the app; signing in, staying signed in across a restart and signing out were tried by hand against a real account on a desktop with KWallet (2026-12-22). The file is picked in the desktop's own file chooser, through the portal. Reading the cookies straight from a browser is built (milestone 7): the sign-in dialog opens on the browsers yt-dlp can read, with the cookies file one press away, and yt-dlp reads them, asking no network. Tried against a made-up Firefox profile only, never a real browser or keyring | 3, 7 |
| ✅ | History and suggestions that follow what is played | The service is told once for each song that starts, while signed in, unless *Add what I play to my history* is switched off; it is on by default. Built (milestone 7) and tested against the fake provider. Only the start of a play is reported, not how long it was listened to. Tried by the owner against a real account (2026-12-24) and reported working | 7 |
| 🟨 | Lyrics from the service | The lyrics the service itself has for a song: `Provider::lyrics` for YouTube Music (the watch reply's lyrics tab, then its page), read through `App::lyrics`, and shown by the Lyrics Overlay plugin as its third source, as plain text with the service's source line. Asked for only when the lyrics are on and NetEase and LRCLIB had none. Seen in a headless `--demo` window with the made-up service's lyrics (2026-12-23); the YouTube Music pages are read from recordings and have not met the live service | 7 |
| ✅ | Comments | Reading a song's comments, twenty at a time, from the player bar's **…** menu, fetched only when asked for. Plain text; replies are counted, not shown. Built (milestone 7) from a recorded signed-out reply. Writing, liking and reporting a comment are not built, and whether they are part of 1.0 is not decided. Tried live by the owner, *More* included (2026-12-24) | 7 |
| 🟨 | Podcasts and uploads | Podcasts: search for shows and episodes, a show's page with its newest hundred or so episodes, episodes that play and queue as songs, and the saved shows in the library. Search and the show's page are read from recorded replies; what continues a long show and the library part were written without a reply to read. Saving a show is not built. Uploads: the songs the user uploaded, as a part of the library, signed in only; written without an account and never tried against the service; playing one is untried too, and probably needs *Fetch audio with my sign-in*. Uploading, deleting, and uploaded albums and artists are not built (milestone 7). The owner's round of 2026-12-24 reported a long show and the library's podcasts and uploads fine, without saying whether the account holds any saved shows or uploads | 7 |
| ⬜ | Music videos | **Deferred:** audio only at 1.0, video afterwards | after 1.0 |
| ✅ | Network and in-page ad blocking | **Not needed:** the audio azmusic plays has no ads | n/a |

## Window and system

| | Feature in the Electron app | In azmusic | Milestone |
|---|---|---|---|
| 🟨 | Tray icon with Show, Settings, Quit | StatusNotifierItem tray with Show, Play or Pause, Next, Previous and Quit; a click shows or hides the window. In the app and tried by hand in a development build on a Hyprland desktop (2026-12-22). Settings is in the menu too and opens the settings page; that entry is in the app and not yet tried by hand. Tried again by the owner in the installed package (2026-12-24) | 2, 4 |
| ✅ | Close to tray; start minimised | Both work when a tray is present and are ignored when there is none. Both tried by hand in a development build on a Hyprland desktop (2026-12-22), set in the settings file; the switches for them in the settings were checked in a headless run. Starting hidden tried by the owner in the installed package, from its switch (2026-12-24) | 2, 4 |
| 🟨 | Launch at login | azmusic writes the desktop's autostart file itself (`~/.config/autostart/io.github.azalea224.azmusic.desktop`, marked `X-Azmusic-Managed=true`; a file of that name it did not write is left alone) and rewrites it at start-up when the program has moved; the portal is not used for it. Not under `--demo` or `--new-instance`. A desktop that does not run autostart files by itself needs a helper that does: uwsm (through systemd's generator) or dex; systemd's generator alone starts nothing. In the app; switched on and off in a headless window, and the entry read by GLib's launcher and systemd's generator (2026-12-23). Logging out and in has not been tried | 9 |
| 🟨 | Single instance; second launch focuses the window | The bus name `io.github.azalea224.azmusic` and the freedesktop Application interface. In the app; a second launch brought the window forward when tried by hand in a development build on a Hyprland desktop (2026-12-22). `--new-instance` starts a second one anyway. The launcher's activation token is passed on to the window (`activation-token`, or failing that `desktop-startup-id`); with it a headless sway brought the window forward from another workspace (2026-12-23). Plasma has not been tried | 2, 9 |
| 🟨 | `youtubemusic://open?url=` links | Kept, plus `azmusic://` and plain `https://music.youtube.com/` addresses. A link to a song plays it and starts its radio, at start-up or handed to the running app (checked against live YouTube Music, 2026-12-22). Links to an album, an artist or a playlist open its page, including an album shared as a playlist link (checked the same way, in a headless run). A link given on the command line while azmusic ran opened in it (the owner, 2026-12-24) | 2, 3 |
| ✅ | MPRIS: play, pause, next, previous, stop, raise, quit, metadata, position | Same, and seeking, volume, speed and repeat. In the app; media keys and the lock screen's controls tried by hand in a development build on a Hyprland desktop (2026-12-22). Shuffle and `OpenUri` were tried by hand the same day. Media keys tried again by the owner in the installed package (2026-12-24) | 2 |
| 🟨 | Global shortcut for Settings (`Ctrl+Shift+S`, fallback `Ctrl+Alt+S`) | **Replaced** by Ctrl+, and Ctrl+Shift+S while the window has the keyboard, with the other window shortcuts (built, milestone 8; tried under Xvfb). A global one, through the desktop portal, is put off until after 1.0 | 8 |
| ⬜ | Custom title bar with File and View menus | **Replaced:** the system's title bar. Settings is a gear in the sidebar and in the tray menu, and Quit in the tray menu. A title bar drawn by azmusic is put off until after 1.0 | after 1.0 |
| 🟨 | Native Wayland | Qt on Wayland; the AppImage bundles the Wayland plugins. The development build was tried by hand on a Hyprland desktop, which is a Wayland one (2026-12-22); that its window does not go through XWayland was not looked at, and the AppImage has not been tried on a Wayland session | 1 |
| 🟨 | Developer tools toggle | **Replaced** by a log and diagnostics page (Settings → About, or `Ctrl+Shift+D`): versions, what playback needs, the audio output, folders, plugins, the update state and the last 2,000 log lines, with a filter and *Copy everything* for bug reports. A notice in the window says what is missing, and how to get it, when yt-dlp or its JavaScript runtime is not there, is too old or does not run; azmusic does not download either. In the app; tried in headless windows in the demo with stand-ins for yt-dlp (2026-12-23), not yet tried by hand | 8 |

## Discord

| | Feature in the Electron app | In azmusic | Milestone |
|---|---|---|---|
| ✅ | Presence shows title, artists, progress | Built: title, artists, album, the song's cover and progress, under a Discord application of azmusic's own. That application's id is built in since 2026-12-24 (the release candidate of that day is from before it); the tests speak to a stand-in for Discord. Seen on a real profile by the owner, through Vesktop (2026-12-24) | 9 |
| 🟨 | Rich Presence on unless switched off | **Changed:** off until switched on. A settings file that says on is kept as it is, and importing the Electron app's settings keeps what was set there | 9 |
| 🟨 | Link buttons, switchable | One button, to the song. **Dropped:** the button to the service's front page | 9 |
| 🟨 | "Hide what I'm listening to" | Built; seen to clear the presence at the stand-in | 9 |
| 🟨 | Discord desktop client transport | Local socket, built; not yet tried against Discord's client | 9 |
| 🟨 | arRPC over its socket, then WebSocket ports 6463 to 6472 | Over its socket, which is the same local socket Discord's client and Vesktop offer, with the same code; not yet tried against arRPC by itself. **Deferred:** the WebSocket ports, until after 1.0. The socket tried against Vesktop by the owner (2026-12-24): the presence showed | 9 |
| 🟨 | Re-send every 25 s for arRPC; clean disconnect on quit | Built; both seen at the stand-in | 9 |

## Settings and appearance

| | Feature in the Electron app | In azmusic | Milestone |
|---|---|---|---|
| 🟨 | Settings saved to disk | `settings.toml` in the user's configuration directory, read at start-up and written after a change. In the app; a file from before the settings page is read too | 2, 4 |
| 🟨 | Import of existing settings | New: the settings offer to import the Electron `settings.json` when it is there, and list what did not carry over. In the app; checked in a headless run against a made-up file (2026-12-22), not against a real one. The owner has no Electron settings file to try it with (2026-12-24): it stays unproven until somebody who has one tries | 4 |
| 🟨 | Settings window: General, Appearance, Discord, Plugins, Advanced | **Changed:** a page of the main window, reached from the gear in the sidebar and the tray menu, in six tabs: Sources, Playback, Appearance, Desktop (which has Discord), Plugins and About. In the app; checked in headless runs (2026-12-22). The Discord part and launch at login are there since milestone 9. The tabs were tried in a headless window with the made-up catalogue (2026-12-29), not yet by hand | 4, 5, 9 |
| 🟨 | Theme: system, light, dark | Dark and Light, and "system" as the *Portal* theme: light or dark, accent and contrast from the desktop portal, followed while the app runs. In the app; light and dark were seen to follow a portal in a headless run (2026-12-22), the accent and contrast were not, as that portal offered neither. The Portal theme was tried by hand on a Hyprland desktop the same day | 4 |
| 🟨 | Follow the desktop's Qt colours | **New:** the *System* theme. Reads the desktop's `.colors` scheme (`kdeglobals`, or the file qtengine's configuration names), else Qt's palette (qt6ct and other platform themes), and restyles when they change, so matugen-generated colours are followed. Colours only, not widget styles. In the app; seen in a headless run to take Qt's palette, then a scheme file named in a qtengine configuration, and to follow that file being rewritten (2026-12-22). Tried by hand on a Hyprland desktop with qtengine, where the window took the desktop's colours and followed them as they were regenerated (2026-12-22). Not yet tried on Plasma or with qt6ct; the `kdeglobals` path is covered by tests only | 4 |
| 🟨 | More built-in themes | **New:** Catppuccin (four), Dracula, Everforest (two), Gruvbox (two), Kanagawa, Nord, Rosé Pine (three), Tokyo Night, carried over from zx-player's theme files. In the app; tests check each one's text can be read | 4 |
| 🟨 | Accent colour: custom | The theme's own, a colour typed as `#rrggbb`, or one of the swatches a theme suggests. In the app; checked in a headless run (2026-12-22) | 4 |
| 🟨 | Accent colour: KDE Plasma, followed live | Offered where `kdeglobals` has an accent, and read again when the file changes. In the app; covered by tests only, not tried on Plasma | 4 |
| 🟨 | Font size: small, medium, large | In the settings, measured from the theme's own size (13, 14 and 16 for the built-in themes). In the app; checked in a headless run (2026-12-22) | 4 |
| 🟨 | Custom CSS | **Replaced:** user theme files in `~/.config/azmusic/themes`, read again as they are saved, which can inherit from `system` or any built-in theme; `.colors` files can be used as themes. In the app; live reload and the report of a mistake were seen in a headless run (2026-12-22), and a theme file reloading as it was saved was tried by hand on a Hyprland desktop the same day | 4 |
| 🟨 | Custom JavaScript | **Replaced:** plugins. See the Plugins table | 5 |

## Plugins

| | Feature in the Electron app | In azmusic | Milestone |
|---|---|---|---|
| 🟨 | Plugins in a folder with a manifest | A folder with `plugin.toml` and a WebAssembly component, in `~/.local/share/azmusic/plugins` or shipped beside the program. In the app; checked in headless runs (2026-12-23). A folder copied into the user's own plugins folder has not been tried by hand. The shipped plugins were found in the installed package and used by the owner (2026-12-24) | 5 |
| 🟨 | Enable and disable in Settings | A switch for each plugin, with what it asks to be allowed listed under it; switching it on agrees to that list, and a plugin that later asks for more waits to be switched on again. In the app; a plugin was switched on and off from the settings in a headless window, and started and stopped as it was (2026-12-23); not yet tried by hand. The plugins that ship with azmusic stay off until switched on, are listed first in the settings, and the lyrics plugin is offered where the lyrics would be: the *Lyrics* button in the player bar opens a page with what it asks to be allowed and one button to switch it on, and the offer can be turned down for good. Tried in a headless window (2026-12-23): switched on from the offer, declined and gone after a restart, and the needs-approval and failed-to-start cases; not yet tried by hand | 5, 8 |
| 🟨 | `window.ytm` API for page scripts | **Replaced:** the sandboxed plugin API (WIT, draft 0.1) and a Rust SDK. A plugin can see and control playback, make HTTPS requests to hosts it names, keep small settings, and have text, buttons, switches, sliders and lines drawn in the player bar, the sidebar, over the page and in the settings. The host's limits and permissions are tested by running a real plugin | 5 |
| 🟨 | Multi-Source Lyrics (closed captions overlay) | First-party plugin `lyrics-overlay`: lyrics over the page, the line being sung picked out where they come with times, opened and closed by one button in the player bar. The line floats over the other pages only if that is chosen, and lyrics are looked up only then or while their page is open (seen in a headless window, 2026-12-29). Asks NetEase Cloud Music (at `music.163.com`, taking a song only when title, artist and length match), then LRCLIB, then the service's own lyrics, and says where they came from. In the app; real lyrics from NetEase were seen following the clock in a headless `--demo` window (2026-12-23), not against the song's own audio. Translations and romanisations are not shown. YouTube's captions as a source are put off until after 1.0. Tried by the owner on live songs (2026-12-24): lyrics showed, and NetEase answered once its matching took a romanised artist and a title given twice, mended that day. Later that day the lyrics stopped taking the page over: the line being sung floats over the page as a caption (one line or scrolling, *Settings → Appearance → Floating lyrics*) and all of them are on a *Lyrics* page in the sidebar. A press on a timed line of that page takes the song there, and the mini player shows the line beside the title. All of that was tried in a headless window with the made-up catalogue only, so the row waits for a round by hand. | 5, 7 |
| ✅ | Sleep Timer | First-party plugin `sleep-timer`: 15, 30, 45 or 60 minutes, or the end of the song, from the player bar's **…** menu, with a running one shown in the bar. In the app; seen to arm in a headless window (2026-12-23). It only notices the time while music plays, and "the end of the song" pauses as the next one starts. Tried by the owner and reported working (2026-12-24) | 5 |
| 🟨 | Fine Volume Control | Built in: the volume as a percentage that can be typed (in the bar, or behind *Volume…* in its **…** menu where the window is narrow), a loudspeaker that mutes, 2% a wheel notch (1% with Shift) and 1% an arrow key. In the app; checked in headless runs (2026-12-23), not yet tried by hand, and the wheel under X11 only | 5 |
| 🟨 | Playback Speed | Built in: presets from 0.5× to 2× in the player bar's **…** menu, and in the bar itself while the speed is not the normal one; pitch kept. In the app; checked in headless runs (2026-12-23), not yet tried by hand or by ear | 5 |
| ✅ | Picture in Picture | Built in: a mini player that asks to stay on top, with the cover, title, controls and a position you can seek in, and a word when a song cannot be played; Ctrl+M or the player bar's **…** menu switches to it and back. In the app; checked in headless runs (2026-12-23). Under Wayland staying on top is up to the compositor. The mini player tried by the owner on a Hyprland desktop (2026-12-24) | 5 |
| 🟨 | Example plugin | `plugins/example`, which the plugin guide builds step by step and includes its code from. Followed in a scratch folder exactly as the guide is written, with the SDK taken from the published repository, and the plugin it gave started in a headless run (2026-12-23). Not yet followed by somebody who did not write it | 5 |

## Packaging

| | Feature in the Electron app | In azmusic | Milestone |
|---|---|---|---|
| 🟨 | AppImage, x86_64 and arm64 | The x86_64 build works and plays audio; the arm64 one builds and has not been run. Built by the workflow with the plugins and the update information inside and started in a Debian 13 container with no display (2026-12-23); it needs glibc 2.39 and does not start on a system without the JACK, PipeWire and libusb client libraries, which a desktop has. **New:** it updates itself: looks for a newer release at start-up, fetches it when asked, checks it against the release's checksums and restarts into it. Tested against a stand-in for GitHub; not tried against a real release, of which there is none yet. Before 1.0 the update is to be checked against a signature as well ([decision record 10](../adr/0010-signed-releases.md)) | 6, 10 |
| 🟨 | Arch package | The `azmusic-git` `PKGBUILD` builds, tests and packages with makepkg, the plugins and the plugin licence permission included (2026-12-23, with rustup's toolchain in place of `rust-wasm`); the package was unpacked and its program started, not installed. The release `PKGBUILD` waits for a tag; then AUR, at a time that is not decided. Built with makepkg and installed by the owner on CachyOS, and used for a day's testing (2026-12-24) | 6, 10 |
| ⬜ | `.deb` and `.rpm` | **Dropped for 1.0** by the owner's decision; AppImage covers those systems | n/a |
| ⬜ | Windows portable build | **Deferred** to after 1.0 | after 1.0 |

## Put off until after 1.0

Decided on 2026-12-23, beside the rows above that already say "after 1.0"
(music videos, the Windows build).

| What | What 1.0 has in its place |
|---|---|
| Discord through arRPC's WebSocket ports | The local socket, which arRPC offers too |
| A global shortcut through the desktop portal | A shortcut in the window |
| A title bar drawn by azmusic, with menus | The system's title bar |
| YouTube's captions as a source for the lyrics layer | NetEase and LRCLIB in the plugin, and the service's own lyrics |
| azmusic downloading and updating yt-dlp | A check that says what is missing and how to get it |

## More sources

The Electron app played YouTube Music and nothing else. azmusic has
further sources built in (Local files, Jellyfin, Emby, Subsonic, Lyrion
Music Server, UPnP/DLNA media servers, internet radio, podcasts by their
feeds and the Internet Archive's live music), none of which is part of
what 1.0 is measured by. The
[roadmap](https://github.com/Azalea224/azmusic/blob/main/ROADMAP.md)
says what each has been tried against.

## Tidal

The Electron app had no Tidal. The source azmusic had built in was taken
out on 2026-12-26 and is now an add-on in
[its own repository](https://github.com/Azalea224/azmusic-tidal)
([decision record 14](../adr/0014-add-on-sources.md)).
