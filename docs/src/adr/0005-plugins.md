# 5. Sandboxed WebAssembly plugins with a declarative interface

**Status:** Accepted, December 2026. The API is a draft until milestone 5.

## Context

The Electron app's plugins were scripts injected into the YouTube Music
page. They could do anything the page could, broke whenever the page's
markup changed, and had no permission model. azmusic needs plugins that
third parties can write, that add both behaviour and interface, that can
eventually add whole music services, and that a user can install without
trusting the author with their files.

Options considered:

| Option | Assessment |
|---|---|
| **WebAssembly components** (wasmtime, API in WIT) | Real sandbox with capabilities. Typed, versioned interface. Any language. The model Zed uses. Costs: a large runtime that releases monthly. |
| Lua or JavaScript embedded | Familiar, light. Sandbox is only as good as the bindings we write; one language. |
| Native shared libraries | No sandbox; Rust has no stable ABI; a crash takes the app down. |
| Separate processes over IPC | Strong isolation, but heavy to package per platform. |
| Plugins shipping QML | Qt states that running untrusted QML is not supported: QML can run arbitrary JavaScript and import any module. |

## Decision

- A plugin is a **WebAssembly component** plus a `plugin.toml` manifest.
- The API is defined in **WIT** in `azmusic-plugin-api`. Each released API
  version is kept as a snapshot so older plugins keep loading.
- **Permissions are declared in the manifest** and shown to the user:
  network hosts, reading the player, controlling the player. There is no
  filesystem and no raw socket access.
- **Plugins do not draw.** They describe widgets for fixed slots (player
  bar, sidebar, overlay, settings), and the host renders them in the user's
  theme.
- The built-in YouTube Music provider is compiled Rust behind the
  `Provider` trait. The plugin `provider` world will mirror that trait, so
  third-party providers answer the same contract.
- **Discord presence is first-party**, not a plugin: it needs a local socket
  a sandboxed plugin cannot open.

## Consequences

- A plugin cannot read a user's files or reach a host it did not declare.
- The declarative interface is a ceiling. Authors used to editing the page
  freely will find it restrictive. New widget kinds are added to the API as
  real plugins need them.
- wasmtime is a heavy, fast-moving dependency. It is pinned to a long-term
  support line and tracked by Dependabot.
- The API is unstable (`0.x`) at 1.0 of the app, and is frozen only once
  third-party plugins exist to learn from.
- After 1.0: a git-based index of plugins, with signed artefacts and
  automatic updates.
- The `provider` world is drafted only after the YouTube Music provider has
  proven the Rust trait it must mirror.

## Amendment, December 2026: the API after 1.0, and what ships switched on

Decided by the owner on 23 December 2026.

- **The plugin API stays `0.x` after azmusic 1.0**, as the consequences
  above already say, and while it does a change to it is **not a breaking
  change of azmusic**. A plugin built for API `0.1` does not load on a
  host that speaks `0.2`, and azmusic's own version does not go to 2.0
  because of it. The maintainer handbook's rule that "a plugin that
  worked stops loading" is breaking holds from API 1.0 on.
- **Snapshots of released API versions are kept from API 1.0 on.** The
  decision above promised them for "each released API version"; for the
  `0.x` drafts there are none, and an older plugin is rebuilt.
- **The API is frozen when third-party plugins exist to learn from.** No
  date and no count is set.
- **The plugins that ship with azmusic are off until the user switches
  them on**, like any other, so that switching a plugin on stays the one
  moment its permissions are agreed to. The Electron app had its lyrics
  plugin on from the start; azmusic offers its own with one click
  instead, in the settings and where the lyrics would be.

## Amendment, December 2026: files, signing and untrusted plugins

The decision above gives plugins no filesystem access at all. Planning what
follows 1.0 (see the
[roadmap](https://github.com/Azalea224/azmusic/blob/main/ROADMAP.md))
raised two needs it does not meet: a plugin may one day have good reason to
read the user's files, and plugins must stay usable if the project is no
longer maintained and nobody is left to sign them.

- **No file access remains the rule**, and the plugin API has none at 1.0.
  Should a plugin ever need it, it becomes a permission declared in the
  manifest and shown to the user, like the others.
- **Only a signed plugin may be given files.** Signing arrives with the
  plugin index.
- **A setting allows untrusted plugins.** With it on, an unsigned plugin
  may be given files too, after a permission prompt of its own.
- **An unsigned plugin that asks for no files does not need the setting**,
  only the usual permission prompt: the sandbox already contains it.
- **Local files are a built-in provider**, not a plugin, so playing them
  does not wait for any of this.
- **Plugins still cannot run programs.** Saving songs with yt-dlp or
  streamrip is therefore done by azmusic itself.

What follows from it: a plugin still cannot read a user's files without
being given them, but "no filesystem" is no longer a promise about every
plugin. A user who allows untrusted plugins and then grants one files is
trusting its author with them.
