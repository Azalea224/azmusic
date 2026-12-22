# Themes

> **Status:** the theme format and its loader exist and are tested
> (`azmusic-theme`). Loading themes from your config folder and reloading
> them as you save arrives in milestone 4, together with a *System* theme
> that follows your desktop's Qt colours, a *Portal* theme and more
> built-in themes (see the roadmap). Until then the app uses the built-in
> dark and light themes.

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

Then pick *Plum* in *Settings → Appearance*. Anything you leave out comes
from the theme you inherit.

## Tokens

### Top level

| Key | Meaning |
|---|---|
| `name` | Shown in Settings |
| `inherits` | `"dark"` or `"light"`: where missing tokens come from |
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

- **Accent**: a colour you pick, your KDE Plasma accent (followed live), or
  your desktop's accent colour.
- **Font size**: small (13 px), medium (14 px) or large (16 px).

These apply on top of whichever theme is active.

## The built-in themes

The files azmusic ships are a good starting point:
[`themes/dark.toml`](https://github.com/Azalea224/azmusic/blob/main/themes/dark.toml)
and
[`themes/light.toml`](https://github.com/Azalea224/azmusic/blob/main/themes/light.toml).
