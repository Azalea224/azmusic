# Themes

> **Status:** built, in development builds. The System and Portal themes
> were checked in headless runs; how they follow a real desktop is still
> to be tried by hand (see the roadmap).

A theme is one TOML file of *design tokens*: named colours, sizes and
spacing. The interface never hard-codes a colour; it asks the theme. Change
a token and everything that uses it changes.

A theme contains no code, so it is safe to install one someone else wrote.

## Your first theme

Create `~/.config/azmusic/themes/plum.toml`:

```toml
name = "Plum"
inherits = "dark"

[palette]
accent = "#c678dd"
background = "#16121c"
surface = "#1e1826"
```

Then pick *Plum* in *Settings → Appearance*; it appears there within a
second of being saved. Anything you leave out comes from the theme you
inherit.

**The file is read again whenever you save it**, so you can keep the
settings open beside your editor and watch a colour change. A mistake in
the file does not lose your place: the dark theme is shown with a note
saying what is wrong and on which line, until the file is mended.

## Tokens

### Top level

| Key | Meaning |
|---|---|
| `name` | Shown in Settings |
| `inherits` | Where missing tokens come from: `"dark"`, `"light"`, any other built-in theme by its id (`"nord"`, `"catppuccin-mocha"`, ...), or `"system"` for your desktop's colours. A theme file cannot inherit from another file |
| `scheme` | `"dark"` or `"light"`. Used when `inherits` is absent, and to decide whether this theme suits a dark or light desktop |

### `[palette]`

Colours are written `#rrggbb`, or `#rrggbbaa` with transparency.

| Token | Used for |
|---|---|
| `background` | The window background |
| `surface` | The sidebar, cards and the player bar |
| `surface_raised` | Hovered and selected rows, menus, popovers |
| `border` | Hairlines and outlines |
| `text` | Primary text |
| `text_muted` | Secondary text: artist names, times, hints |
| `accent` | Links, progress, focus rings, primary buttons |
| `on_accent` | Text and icons on top of the accent |
| `danger` | Errors and destructive actions |

If you set `accent` and not `on_accent`, azmusic picks black or white for
you, whichever is readable.

### `[typography]`

| Token | Meaning |
|---|---|
| `family` | Font family. Empty means the system font |
| `base_size` | Body text size in pixels. Headings scale from it |

### `[[accents]]`

A theme can suggest accent colours beside the one it uses. Settings shows
them as swatches to pick from.

```toml
[[accents]]
name = "Mauve"
color = "#ca9ee6"
```

### `[shape]`

| Token | Meaning |
|---|---|
| `radius` | Corner radius in pixels |
| `spacing` | The base spacing unit in pixels. Gaps and padding are multiples of it |

## Mistakes are reported

A misspelt key or an unreadable colour is an error that names the key, not
something silently ignored:

```text
unknown field `acent`, expected one of `background`, `surface`, ...
```

## Accent colour and font size settings

*Settings → Appearance* can override two tokens without a theme file:

- **Accent**: the theme's own, a colour you pick (as `#rrggbb`, or one of
  the swatches the theme suggests), your KDE Plasma accent, or your
  desktop's accent colour from the portal. The last two are offered where
  the desktop has one, and are followed as they change.
- **Text size**: small, medium or large. Medium is the theme's own
  `base_size`; small is one pixel less and large two more, which for the
  built-in themes is 13, 14 and 16.

These apply on top of whichever theme is active.

## Following your desktop

Two themes take their colours from the desktop and change with it while
azmusic runs.

**System** uses your desktop's Qt colours:

- On KDE Plasma, the colour scheme in `~/.config/kdeglobals`.
- With qtengine as the Qt platform theme (`QT_QPA_PLATFORMTHEME=qtengine`),
  the `.colors` file named by `theme.colorScheme` in
  `~/.config/qtengine/config.json`. When something rewrites that file, as
  matugen and the shells built on it do when the wallpaper changes,
  azmusic follows within a second.
- Anywhere else, the palette Qt was given by its platform theme (qt6ct,
  LXQt, GTK and the rest), followed when Qt says it changed.

A desktop names fewer colours than azmusic has tokens, and generated
schemes often give one colour to things azmusic tells apart. So the
hairline is worked out from the background and the text, panels are set a
little apart from the page where the scheme does not do it, and text
colours are only taken as given when they can be read. Only colours are
followed: widget styles such as Kvantum or Breeze shape Qt Widgets, which
azmusic does not use.

**Portal** uses the desktop portal's appearance settings, as GNOME
applications do: the built-in light or dark theme according to the
desktop's preference, the desktop's accent colour where it has one, and
stronger text and outlines when more contrast is asked for.

To change single tokens on top of your desktop's colours, write a theme
with `inherits = "system"`.

## A `.colors` file as a theme

A KDE-format colour scheme (`something.colors`) placed in the themes
folder can be picked like any other theme, and is read again when it
changes. It is turned into tokens the way the System theme's scheme is.

## The built-in themes

Beside azmusic's own **Dark** and **Light**:

| Theme | Id |
|---|---|
| Catppuccin Latte, Frappé, Macchiato, Mocha | `catppuccin-latte`, `catppuccin-frappe`, `catppuccin-macchiato`, `catppuccin-mocha` |
| Dracula | `dracula` |
| Everforest Dark, Light | `everforest-dark`, `everforest-light` |
| Gruvbox Dark, Light | `gruvbox-dark`, `gruvbox-light` |
| Kanagawa | `kanagawa` |
| Nord | `nord` |
| Rosé Pine, Moon, Dawn | `rose-pine`, `rose-pine-moon`, `rose-pine-dawn` |
| Tokyo Night | `tokyo-night` |

Every one is an ordinary theme file in
[`themes/`](https://github.com/Azalea224/azmusic/tree/main/themes), and
any of them is a good starting point for your own.

### Credits

The built-in themes use the colours of these palettes, with thanks. Only
colour values are taken; which colour plays which part in azmusic is ours,
carried over from [zx-player](https://github.com/Azalea224/zx-player), and
where a palette's own pairing would be hard to read (text on the accent,
in the light themes) a readable colour is used instead.

| Palette | By | Licence |
|---|---|---|
| Catppuccin | the Catppuccin organization, github.com/catppuccin/catppuccin | MIT |
| Rosé Pine | the Rosé Pine team, github.com/rose-pine/rose-pine-theme | MIT |
| Gruvbox | Pavel Pertsev, github.com/morhetz/gruvbox | MIT/X11 |
| Everforest | Sainnhe Park, github.com/sainnhe/everforest | MIT |
| Nord | Sven Greb and Arctic Ice Studio, github.com/nordtheme/nord | MIT |
| Tokyo Night | enkia, github.com/tokyo-night/tokyo-night-vscode-theme | MIT |
| Dracula | Zeno Rocha and the Dracula team, github.com/dracula/dracula-theme | MIT |
| Kanagawa | Tommaso Laurenzi, github.com/rebelot/kanagawa.nvim | MIT |
