# 6. Themes are token files with no code

**Status:** Accepted, December 2026.

## Context

The Electron app offered an accent colour, a font size, and a box for custom
CSS. Custom CSS was powerful and fragile: it depended on the website's class
names. azmusic needs theming that is at least as expressive for colours and
type, survives interface redesigns, and is safe to share.

In March 2024 a KDE Plasma global theme deleted users' files, because
Plasma themes can contain code. That is the case against code in themes.

## Decision

- The interface binds only to **design tokens**: named colours, type sizes,
  radius and spacing, exposed to QML by one singleton, `Theme`.
- A theme is a **TOML file of token values**, nothing else. A user theme
  inherits from the built-in dark or light theme and overrides what it
  wants.
- Unknown keys and unreadable colours are **errors that name the key**.
- The accent colour and font size settings override single tokens on top of
  any theme. The accent can follow KDE Plasma (`kdeglobals`) or the desktop
  portal.
- Windows use the **system title bar by default**. A custom title bar is an
  opt-in setting, because frameless windows on Wayland have known bugs with
  dragging and resizing.

## Amendment, December 2026: themes that follow the desktop

Because the interface draws its own controls from tokens, a desktop's Qt
theme (qt6ct, Kvantum, qtengine, Plasma) changes nothing in azmusic by
itself. People who theme their whole desktop, often from the wallpaper
with matugen, expect an application to follow. This is planned for
milestone 4.

- The desktop becomes a **source of token values**, not a second styling
  system. QML still binds only to `Theme`.
- **System** takes its values from the KDE-format `.colors` scheme the
  desktop points at (`kdeglobals`, or the file named in qtengine's
  `config.json`), and otherwise from the palette Qt has been given by the
  platform theme. A `.colors` file is preferred because it says more than a
  Qt palette does, such as the colours for errors.
- **Portal** takes light or dark, the accent and contrast from the desktop
  portal's appearance settings, on top of the built-in light and dark
  themes.
- Both are **followed while the app runs**: the scheme file is watched, and
  Qt's palette-change and the portal's setting-changed notifications are
  listened to.
- Reading and mapping `.colors` files belongs in `azmusic-theme`, next to
  the `kdeglobals` reader, and is tested against recorded scheme files.
  Reading Qt's palette belongs in `azmusic-ui-qt`, the only crate that may
  depend on Qt, which hands plain colours to `azmusic-theme`.
- `inherits` accepts `system` beside `dark` and `light`, and a `.colors`
  file in the themes folder can be used as a theme. Both are still data
  with no code.
- More themes ship built in (the list is in the roadmap), carried over
  from zx-player, a GPL-3.0-or-later project by the same author whose
  themes use the same idea of colour roles. Each becomes an ordinary theme
  file. The palettes they use belong to other projects, all under MIT or
  MIT/X11; the themes guide credits each one, as zx-player's does, and the
  files carry the licence information `reuse lint` needs.
- There is no theme for one particular shell. A shell that writes a
  `.colors` scheme for Qt, as Caelestia does for qtengine, is followed by
  **System**.
- Only colours are followed. Widget styles do not apply to an interface
  that does not use Qt Widgets, and following the desktop's fonts and icon
  theme is not part of this.

## Amendment, December 2026: how it was built

- **Files are looked at, not watched.** About once a second
  azmusic asks for the time and size of the desktop's scheme file, the
  configuration that names it, and the files in the themes folder, and
  reads again what changed. That is a handful of `stat` calls, needs no
  further dependency, and does not care how a file is replaced: written
  in place, renamed over, or a link pointed elsewhere, which is where
  file-watching interfaces differ and generators differ too.
- **Qt's palette is read by QML** (`SystemPalette`) and handed to the
  `Theme` object, so no C++ is written for it.
- **The portal's settings are read over D-Bus** in `azmusic-integrations`
  and passed on as the portal gives them; `azmusic-theme` says what they
  mean.
- **A desktop's colours are checked before they are used.** A scheme names
  fewer colours than there are tokens, and a generated one may give the
  same colour to the page and its panels, or muted text that cannot be
  read. Missing and unusable colours are worked out from the background
  and the text.
- **`inherits` takes any built-in theme**, not only `dark`, `light` and
  `system`. It does not take another file, so files cannot form a loop.
- **A theme may list accents** (`[[accents]]`) for settings to offer.
- **The text size setting is measured from the theme's own**, so a theme
  that sets `base_size` keeps its say at "medium".
- **Settings are a page of the main window**, not a second window, which
  a tiling desktop would lay out beside the player.

## Consequences

- Installing a stranger's theme cannot harm the user.
- Themes keep working across interface redesigns, as long as token names
  are kept. Renaming a token is a breaking change and needs a migration.
- Themes cannot change layout. If that is wanted later, it is added as
  explicit options (density, where the player bar sits), not as code.
- Every colour in QML must come from a token. Reviewers check this.
