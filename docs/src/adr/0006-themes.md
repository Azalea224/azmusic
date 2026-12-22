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

## Consequences

- Installing a stranger's theme cannot harm the user.
- Themes keep working across interface redesigns, as long as token names
  are kept. Renaming a token is a breaking change and needs a migration.
- Themes cannot change layout. If that is wanted later, it is added as
  explicit options (density, where the player bar sits), not as code.
- Every colour in QML must come from a token. Reviewers check this.
