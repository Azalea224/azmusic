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
| `provides` | no | What the plugin stands in for. See [below](#provides): in a plugin of your own it changes nothing, so leave it out |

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

A list of roles. The only one azmusic knows is `lyrics`, and it is heeded
only in a plugin that ships with azmusic: while such a plugin is not
running, the player bar has a *Lyrics* switch that opens the empty lyrics
page, where the plugin is named, what it asks to be allowed is listed,
and one button switches it on. That is how the Lyrics Overlay plugin,
which like every plugin is off until the user switches it on, is found by
someone looking for lyrics.

In a plugin the user installed the key is read and nothing is done with
it: a plugin does not get to put itself in the window before it has been
switched on. Nothing in API 0.1 asks a plugin for anything through a role
either, so a lyrics plugin of your own shows its lines with the `overlay`
slot and needs no `provides`. The one thing the key does for it: the
page of a running plugin that provides `lyrics` is called *Lyrics* in the
sidebar, and otherwise by the plugin's name.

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
