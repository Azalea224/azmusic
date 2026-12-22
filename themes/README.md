# Built-in themes

Every file here is compiled into azmusic. `dark.toml` and `light.toml`
are azmusic's own and are what a user theme inherits from unless it names
another; the rest use the colours of well-known palettes. Each file must
define every token.

A theme is listed in `crates/azmusic-theme/src/library.rs`, whose tests
load each one and check that its text can be read. To add one, add the
file and its id there.

Changing a value here changes how azmusic looks. Renaming or removing a
token breaks user themes and needs a migration; see
[decision record 6](../docs/src/adr/0006-themes.md).

The [theme guide](../docs/src/themes/index.md) explains each token.

## Credits

The palette themes were carried over from
[zx-player](https://github.com/Azalea224/zx-player) (same author,
GPL-3.0-or-later). Only colour values are taken from the palettes; which
colour plays which part is ours.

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
