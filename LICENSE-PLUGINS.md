# Additional permission for plugins

azmusic is free software under the GNU General Public License, version 3
or (at your option) any later version. The licence is in [LICENSE](LICENSE).

The following is granted in addition to it.

## Additional permission under GNU GPL version 3 section 7

Plugins that interact with azmusic only through its published plugin API
are not considered derivative works of azmusic and may be distributed
under any licence.

## What this refers to

The published plugin API is the interface in
[`crates/azmusic-plugin-api/wit/`](crates/azmusic-plugin-api/wit/),
described in the [plugin documentation](docs/src/plugins/index.md).

## The code a plugin is built with

Two parts of azmusic end up inside a plugin when it is built: the
interface itself (`crates/azmusic-plugin-api`) and the helpers for
writing a plugin in Rust (`crates/azmusic-plugin-sdk`). So that the
permission above is not undone by them, those two crates are not under
the GPL. They are under the MIT licence or the Apache License 2.0, at
your choice ([`LICENSES/MIT.txt`](LICENSES/MIT.txt),
[`LICENSES/Apache-2.0.txt`](LICENSES/Apache-2.0.txt)).

The example plugin in [`plugins/example`](plugins/example/), which the
plugin guide builds step by step, is under the same pair of licences, so
that it can be copied from and started from.

The other plugins in [`plugins/`](plugins/), the ones that ship with
azmusic, are GPL-3.0-or-later like the rest of it. A plugin that copies
from them takes that licence on for what it copied.

The permission was granted on 23 December 2026 by the project's owner,
who held the copyright in all of azmusic at that time. Why it exists is
in [decision record 7](docs/src/adr/0007-licence.md).
