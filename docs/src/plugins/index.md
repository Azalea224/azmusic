# Plugins

> **Status:** the API is draft 0.1. Plugins run, and the ones that ship
> with azmusic are built on it, but it will change as real plugins show
> what is missing. While it is `0.x`, a plugin built for one version does
> not load on the next and has to be rebuilt. Feedback on the design is
> very welcome.

A plugin adds behaviour to azmusic: lyrics over the page, a sleep timer, a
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

**It reacts; it does not run by itself.** azmusic calls a plugin when
something happens: it was switched on, the player changed, playback moved
on a second, the user pressed one of its buttons. Each call has to return.
There are no threads and no timers, and a call that runs too long ends the
plugin.

**It can be written in any language** that compiles to a WebAssembly
component. Rust is supported first, through the `azmusic-plugin-sdk` crate.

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
| Show widgets in the player bar, the sidebar, an overlay, or Settings | None |
| See what is playing, and be told when it changes | `player` |
| Play, pause, skip, seek, change volume or speed | `player_control` |
| Read the lyrics the music service has for the song that is loaded | `service_lyrics` |
| Make HTTPS requests | The host listed under `network`, and only where that name leads to a public address, not to the user's own computer or network (the stand-in addresses in 198.18.0.0/15 that some VPN programs answer lookups with count as public) |

The places a plugin can show widgets:

| Slot | What it is for |
|---|---|
| `player-bar` | Small controls at the right of the player bar; in a window too narrow for them they are under *From plugins…* in the bar's **…** menu |
| `sidebar` | A panel in the sidebar. That of a [sleep timer](manifest.md#provides) opens from the player bar's **…** menu instead |
| `overlay` | A page of the plugin's own in the sidebar; a list of lines put there also floats its picked-out line over the other pages as a caption. That of a plugin that [provides lyrics](manifest.md#provides) is the Lyrics page, which has a button in the player bar |
| `settings` | The plugin's own part of *Settings → Plugins* |

The widgets are a line of text, a button, a toggle, a slider, and a list of
lines with one picked out. A list may say when in the track each line
begins (`ui::timed_lines` in the SDK); a press on a line then takes the
player there, which azmusic does for the listener and the plugin needs no
permission for.

## Installing a plugin

Put the plugin's folder, named after its id, in
`~/.local/share/azmusic/plugins/` (`$XDG_DATA_HOME/azmusic/plugins/` if
that variable is set), then switch it on in *Settings → Plugins*. azmusic shows what
the plugin asks to be allowed before it runs for the first time. Plugins
that ship with azmusic are listed there first and are off until switched
on. The lyrics plugin is also offered where the lyrics would be: until it
runs, the *Lyrics* button in the player bar opens a page that lists what
it asks to be allowed and has the button to switch it on.

Only install plugins you trust as far as their permissions go: the sandbox
keeps a plugin away from your files, but a plugin allowed to control the
player can pause your music, and one allowed a network host can send that
host what you are listening to.

## The plugins that ship with azmusic

| Plugin | What it does | Permissions |
|---|---|---|
| Lyrics Overlay | Shows a song's lyrics in time with the music where they come with times: the line being sung over the page you are on, and all of them on a page of their own. Asks [NetEase Cloud Music](https://music.163.com), then [LRCLIB](https://lrclib.net), then the music service itself | `player`, `service_lyrics`, network: `music.163.com`, `lrclib.net` |
| Sleep Timer | Pauses playback after a chosen time, or when the song ends | `player`, `player_control` |

Their source is in `plugins/` in the repository, beside the example the
guide builds. They use nothing but the public API.

## Next

- [Write your first plugin](guide.md): from nothing to a plugin running in
  azmusic.
- [The manifest](manifest.md): every key in `plugin.toml`.
- [API reference](api.md): the full interface.
