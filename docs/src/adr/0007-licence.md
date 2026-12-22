# 7. GPL-3.0-or-later

**Status:** Accepted, December 2026. Decided by the project owner.
The plugin permission below is **proposed** and awaits the owner's
confirmation.

## Context

The Electron app was MIT-licensed. The owner asked to move to
GPL-3.0-or-later with the native rewrite. Every commit to that point was by
the owner, so no one else's agreement was needed. The rewrite shares no
code with the Electron app.

## Decision

- azmusic is **GPL-3.0-or-later** from the commit that removed the Electron
  code. Releases of the Electron app up to 0.4.0-beta stay MIT.
- Licence information follows the **REUSE** specification: SPDX headers in
  Rust and QML files, `REUSE.toml` for the rest, licence texts in
  `LICENSES/`. CI runs `reuse lint`.
- Contributions are accepted under the same licence, with a **Developer
  Certificate of Origin** sign-off. There is no contributor licence
  agreement.
- Dependencies must use a licence on the allow-list in `deny.toml`, checked
  by `cargo deny`.

## Proposed: a permission for plugins

Whether a plugin for a GPL application must itself be GPL is debated, and
the GPL FAQ does not address sandboxed WebAssembly. To remove the doubt for
plugin authors, the proposal is to add a GPLv3 section 7 additional
permission:

> Plugins that interact with azmusic only through its published plugin API
> are not considered derivative works of azmusic and may be distributed
> under any licence.

This is easy to add while there is one copyright holder, and needs every
contributor's consent later. It is the owner's call, and should be made
before the first outside contribution is merged.

## Consequences

- Anyone distributing a modified azmusic must share their source under the
  same terms.
- Qt (LGPL-3.0 or GPL), mpv (GPL-2.0-or-later), wasmtime (Apache-2.0 with
  LLVM exception) and MIT, Apache-2.0 and MPL-2.0 crates are all compatible.
- Without a contributor licence agreement, the licence cannot be changed
  again without every contributor's consent. That is intended.
