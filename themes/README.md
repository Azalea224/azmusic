# Built-in themes

`dark.toml` and `light.toml` are compiled into azmusic and are the base
every user theme inherits from. They must define every token.

Changing a value here changes the default look. Renaming or removing a
token breaks user themes and needs a migration; see
[decision record 6](../docs/src/adr/0006-themes.md).

The [theme guide](../docs/src/themes/index.md) explains each token.
