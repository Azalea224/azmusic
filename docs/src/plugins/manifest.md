# The manifest

`plugin.toml` tells azmusic what a plugin is and what it may use. It is read
before any of the plugin's code runs. This is the one of the Lyrics Overlay
plugin that ships with azmusic:

```toml
{{#include ../../../plugins/lyrics-overlay/plugin.toml}}
```

## Keys

| Key | Required | Meaning |
|---|---|---|
| `id` | yes | Unique id: lowercase letters, digits and `-`, 3 to 64 characters. Also the folder name |
| `name` | yes | Shown in Settings |
| `version` | yes | The plugin's own version |
| `description` | no | One line shown under the name |
| `kind` | yes | `background`. `provider`, for a plugin that adds a music service, is reserved: such a plugin is not run yet |
| `api` | yes | The plugin API version it was built for, as `major.minor` |
| `component` | no | The WebAssembly file. Defaults to `plugin.wasm` |
| `provides` | no | What the plugin is for, where azmusic has a place for that: `["lyrics"]` or `["sleep-timer"]`. See [below](#provides) |

## `[permissions]`

Everything is off unless listed.

| Key | Meaning |
|---|---|
| `network` | Hosts the plugin may send HTTPS requests to. Bare host names only: `"lrclib.net"`, not a URL |
| `player` | May read what is playing, and is told when the player changes and where playback is |
| `player_control` | May control playback: play, pause, skip, seek, volume, speed |
| `service_lyrics` | May read the lyrics the music service itself has for the track that is loaded, and for no other |

A plugin that uses something it has no permission for is not stopped, and
the call does not fail: without `player` it is told that nothing is
playing, without `player_control` the controls do nothing, and a request
to a host that is not listed comes back as `not-allowed`, as does asking
for the service's lyrics without `service_lyrics`. Each is noted in the
log once.

A plugin asks for the lyrics of a track by its id and is answered only
while that track is the one loaded. It learns the id through `player`, so
`service_lyrics` is of little use without it; with both, bear in mind
that the words say which song is playing to wherever the plugin may send
them. Asking for the lyrics is a request to the music service, so azmusic
answers a second question about the same track from what it heard the
first time, and waits half a minute before asking again after a failure.

Requests go over HTTPS only, to the standard port, and redirects are not
followed. A subdomain is a different host: `"api.example.org"` has to be
listed as such.

Users see these before enabling a plugin. An update that asks for more
permissions has to be approved again.

## `provides`

A list of roles. azmusic knows two, and what a role does is give what the
plugin shows a place in the window that people look for it in.

**`lyrics`**: while the plugin runs, what it shows in the `overlay` slot is
the *Lyrics* page, which a button in the player bar opens, and not a page
of its own in the sidebar. The line picked out there floats over the other
pages as the *Floating lyrics* setting says.

**`sleep-timer`**: while the plugin runs, what it shows in the `sidebar`
slot opens from *Sleep timer…* in the player bar's **…** menu, and not in
the sidebar. The second line of text in the panel is shown beside that
entry, so begin with what it is ("Sleep timer") and go on with how it
stands ("Pauses in 14 min"), or leave that line out while nothing runs.
What the plugin shows in the `player-bar` slot while a timer runs has a
place in the bar before other plugins' controls.

Both are heeded in a plugin of your own too. Any other name is read and
nothing is done with it, and a plugin that provides nothing keeps its page
and its panel in the sidebar.

For one thing `lyrics` counts only in a plugin that ships with azmusic:
while that plugin is not running, the *Lyrics* button opens an offer of
it, which lists what it asks to be allowed and has the button that
switches it on. That is how the Lyrics Overlay plugin, which like every
plugin is off until the user switches it on, is found by someone looking
for lyrics. A plugin the user installed does not get to put itself in the
window before it has been switched on.

## Licence

The manifest has no key for a licence, and azmusic does not ask for one. A
plugin that uses only the plugin API may be under any licence
([the additional permission](https://github.com/Azalea224/azmusic/blob/main/LICENSE-PLUGINS.md));
the interface and the Rust SDK it is built with are under the MIT licence
or the Apache License 2.0, at your choice.

## API versions

- While the API is `0.x`, a plugin must match the host's minor version
  exactly: a plugin built for `0.1` does not load on `0.2`.
- From `1.0`, a plugin loads on any host with the same major version and an
  equal or higher minor version.
- The API stays `0.x` for some time after azmusic 1.0, until plugins by
  others exist to learn from. A new `0.x` of the API is not a new major
  version of azmusic.

## Validation

Unknown keys are errors, so a typo in a permission cannot silently grant
nothing or something else. The rules above are implemented, with tests, in
`crates/azmusic-plugin-host/src/manifest.rs`.
