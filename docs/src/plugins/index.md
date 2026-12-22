# Plugins

> **Status:** draft. The API is written down and manifests are parsed and
> validated, but the host that runs plugins arrives in milestone 5 and the
> API will change before then. Do not build on it yet. Feedback on the
> design is very welcome.

A plugin adds behaviour to azmusic: a lyrics source, a sleep timer, a
scrobbler, and later a whole music service.

## How plugins work

A plugin is a folder with two files:

```text
lyrics-overlay/
├── plugin.toml     what the plugin is and what it may use
└── plugin.wasm     the plugin itself, a WebAssembly component
```

**It runs in a sandbox.** A plugin is WebAssembly. It cannot read your
files, open network connections or see other plugins. It can only call the
functions azmusic gives it, and only those its manifest asks for and you
agreed to.

**It can be written in any language** that compiles to a WebAssembly
component. Rust is supported first, through `azmusic-plugin-sdk`.

**It does not draw anything itself.** A plugin describes what it wants shown
(a button, a toggle, a list of lines) in one of a fixed set of places, and
azmusic draws it in the user's theme. This keeps plugins from breaking the
interface or each other, and keeps them working when the interface is
redesigned.

## What a plugin can do

| Ability | Permission needed |
|---|---|
| Keep small settings of its own | None |
| Write to the log | None |
| Show widgets in the player bar, sidebar, an overlay, or Settings | None |
| See what is playing | `player` |
| Play, pause, skip, seek, change volume or speed | `player_control` |
| Make HTTPS requests | The host listed under `network` |
| Supply lyrics when asked | `provides = ["lyrics"]` |

## Next

- [The manifest](manifest.md): every key in `plugin.toml`.
- [API reference](api.md): the full interface.
