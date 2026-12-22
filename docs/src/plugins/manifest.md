# The manifest

`plugin.toml` tells azmusic what a plugin is and what it may use. It is read
before any of the plugin's code runs.

```toml
id = "lyrics-overlay"
name = "Lyrics Overlay"
version = "1.0.0"
description = "Synced lyrics from LRCLIB and NetEase."
kind = "background"
api = "0.1"
provides = ["lyrics"]

[permissions]
network = ["lrclib.net"]
player = true
```

## Keys

| Key | Required | Meaning |
|---|---|---|
| `id` | yes | Unique id: lowercase letters, digits and `-`, 3 to 64 characters. Also the folder name |
| `name` | yes | Shown in Settings |
| `version` | yes | The plugin's own version |
| `description` | no | One line shown under the name |
| `kind` | yes | `background` or `provider` |
| `api` | yes | The plugin API version it was built for, as `major.minor` |
| `component` | no | The WebAssembly file. Defaults to `plugin.wasm` |
| `provides` | no | Extra roles. `lyrics` makes the plugin a lyrics source |

## `[permissions]`

Everything is off unless listed.

| Key | Meaning |
|---|---|
| `network` | Hosts the plugin may send HTTPS requests to. Bare host names only: `"lrclib.net"`, not a URL |
| `player` | May read what is playing |
| `player_control` | May control playback |

Users see these before enabling a plugin. An update that asks for more
permissions has to be approved again.

## API versions

- While the API is `0.x`, a plugin must match the host's minor version
  exactly: a plugin built for `0.1` does not load on `0.2`.
- From `1.0`, a plugin loads on any host with the same major version and an
  equal or higher minor version.

## Validation

Unknown keys are errors, so a typo in a permission cannot silently grant
nothing or something else. The rules above are implemented, with tests, in
`crates/azmusic-plugin-host/src/manifest.rs`.
