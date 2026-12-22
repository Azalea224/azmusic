# Roadmap

azmusic replaces an Electron wrapper around the YouTube Music website with a
native application. **Version 1.0 is the release that can do everything the
Electron app could**, tracked row by row in the
[parity checklist](docs/src/contributing/parity.md). Versions before that are
`0.x` alphas.

There are no dates here on purpose. Milestones finish when their exit check
passes. ✅ is done, 🟨 is in progress, ⬜ is not started.

**Where milestone 1 stands** (22 December 2026): the interface, the core
and libmpv playback work together, and a YouTube Music track can be
searched for, picked and **heard**, in the app, on a real desktop and a
home connection.

Two things stood in the way of hearing a track, and both still shape how
playback behaves:

- From a hosted machine YouTube refuses it outright ("confirm you're not a
  bot"), so it cannot be settled from CI or a cloud session.
- YouTube refuses a stream address for the first seconds after issuing it,
  which the app showed as "the stream could not be opened". yt-dlp reports
  when the address becomes usable (`available_at`) and the resolver now
  waits for it. Without sign-in, starting a track therefore takes about ten
  seconds: four or so for yt-dlp and five for that wait.

What remains is to look at the interface on real hardware for the toolkit
review in decision record 2, and close the milestone.

If YouTube starts answering with the bot check on a home connection ("sign
in to use this"; the log line `yt-dlp could not find the stream` and
`just probe "a song"` carry yt-dlp's own words): confirm yt-dlp has a
JavaScript runtime (deno), try without a VPN, then try
`--cookies-from-browser <browser>` in yt-dlp's own configuration file,
which azmusic honours. If cookies become what it takes, sign-in
(milestone 3) moves ahead of milestone 2.

**Where milestone 2 stands**: started while milestone 1 waits for its
review.

- MPRIS is in the app: the desktop sees what is playing and can play,
  pause, skip, seek, set the volume, speed and repeat mode, raise the
  window and quit. It was checked over D-Bus with a silent player; pressing
  real media keys and the lock screen are still to be tried.
- Single instance is in the app: a second launch hands over to the running
  one, with the link it was started with, and exits. Checked on the session
  bus without a display; whether the window then comes to the front on a
  Wayland desktop is still to be tried, and no activation token is passed
  on yet.
- A link reaches the running app but is only logged: acting on it needs
  navigation.
- Radio, the tray and settings on disk have not been started.

## Milestones to 1.0

| | Milestone | What you get | Done when |
|---|---|---|---|
| ✅ | **0. Foundation** | Workspace, licence, CI, docs, a first window | CI is green on a building workspace |
| 🟨 | **1. Walking skeleton** | Search for a track and hear it: real YouTube Music search, yt-dlp, libmpv, a list in the window | The interface toolkit passes its [go/no-go review](docs/src/adr/0002-ui-toolkit.md); an AppImage builds in CI |
| 🟨 | **2. Player core** | Queue, radio, MPRIS, tray, settings on disk, single instance, deep links | Media keys and lock-screen controls work |
| ⬜ | **3. Account and library** | Sign in with browser cookies; home, explore, library, album, artist and playlist pages; likes; history; playlist editing | It is usable as a daily player when signed in |
| ⬜ | **4. Theming and settings** | User themes with live reload; a *System* theme that follows the desktop's Qt colours as they change; a *Portal* theme; a set of built-in themes; KDE accent; font size; the full settings window; import of Electron settings. See [theming in milestone 4](#theming-in-milestone-4) | A theme file edited on disk restyles the running app, and so does a change to the desktop's colours |
| ⬜ | **5. Plugins** | The plugin host and permissions, interface contributions, first-party lyrics overlay and sleep timer; built-in playback speed, fine volume and mini player | The example plugin can be built from the plugin guide alone |
| ⬜ | **6. Integrations** | Discord Rich Presence (desktop client and arRPC), global shortcut, autostart, start minimised | Every row of the parity checklist passes |
| ⬜ | **7. Release** | AppImage for x86_64 and aarch64, Arch `PKGBUILD`, release automation, complete docs | **1.0.0** is tagged |

### Theming in milestone 4

azmusic draws its own controls from design tokens
([decision record 6](docs/src/adr/0006-themes.md)), so a desktop's Qt theme
does not reach it by itself. Milestone 4 makes the desktop one of the places
token values can come from. *Settings → Appearance* will offer:

- **System**: your desktop's Qt colours. They are read from the KDE-format
  `.colors` scheme the desktop points at (Plasma's `kdeglobals`, or the file
  named in qtengine's configuration), and otherwise from the palette Qt is
  given by whichever platform theme is loaded (qt6ct, qtengine, Plasma,
  LXQt, GTK). They are **followed while the app runs**: when the scheme file
  is rewritten, or Qt reports a new palette, the app restyles without a
  restart. That is what makes wallpaper-driven desktops work, where matugen
  or a shell built on it regenerates the colours.
- **Portal**: follows the desktop portal's appearance settings the way
  GNOME applications do: light or dark, accent colour and contrast, also
  while the app runs. This is what the Electron app's "system" theme
  becomes.
- **Built-in themes**, beside azmusic's own dark and light: Catppuccin
  (Latte, Frappé, Macchiato, Mocha), Dracula, Everforest (Dark, Light),
  Gruvbox (Dark, Light), Kanagawa, Nord, Rosé Pine (Rosé Pine, Moon, Dawn)
  and Tokyo Night. They are carried over from zx-player's theme files
  (same author, GPL-3.0-or-later) as ordinary azmusic theme files, and the
  palettes' own projects and licences, all MIT or MIT/X11, are credited as
  they are there.
- **Your own** theme files, reloaded as you save. `inherits` may name
  `system`, to change single tokens on top of the desktop's colours, and a
  `.colors` file placed in the themes folder can be picked as a theme.

Only colours are followed. Widget styles (Kvantum, Breeze, Darkly) shape
Qt Widgets, which azmusic does not use, and libadwaita is a GTK library;
the Portal theme is how azmusic fits a GNOME desktop.

## After 1.0

Roughly in this order. Each will get its own milestone when it starts.

1. A plugin index with signed plugins and automatic updates
2. Freeze the plugin API at 1.0
3. Provider plugins: Subsonic and Jellyfin first, then local files
4. Music videos
5. A built-in stream resolver alongside yt-dlp
6. Scrobbling, equaliser, offline cache
7. Translations
8. AUR package, Flatpak, then Windows

## Not planned

- An embedded web browser. Being native is the point of the rewrite.
- macOS. Linux comes first, then Windows.

## Known limits of the approach

These follow from having no embedded browser, and are accepted trade-offs:

- **Signing in** means importing cookies from your browser or pasting a
  cookies file. There is no login page inside the app.
- **Playback depends on yt-dlp**, which occasionally breaks when YouTube
  changes and is usually fixed within days. azmusic can update yt-dlp
  without a new release of its own.
- **Custom CSS and JavaScript from the Electron app do not carry over.**
  Theme files and plugins replace them.
