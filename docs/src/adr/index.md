# Decision records

Each record captures one decision that shapes azmusic: what the situation
was, what was chosen, and what follows from it. They are short on purpose.

Records are not edited after they are accepted, except to fix typos. To
change a decision, write a new record that supersedes the old one, so the
history of *why* stays readable. A decision that is filled in or narrowed,
not overturned, is added to its record as a dated amendment (records 5,
6, 7 and 8 have them).

| # | Decision | Status |
|---|---|---|
| [1](0001-rust-core.md) | A Rust core | Accepted |
| [2](0002-ui-toolkit.md) | Qt Quick for the interface, through CXX-Qt | Accepted, with a review at milestone 1 |
| [3](0003-no-web-view.md) | No embedded browser; yt-dlp finds streams; sign-in by cookies | Accepted |
| [4](0004-audio-engine.md) | libmpv for audio | Accepted |
| [5](0005-plugins.md) | Sandboxed WebAssembly plugins with a declarative interface | Accepted |
| [6](0006-themes.md) | Themes are token files with no code | Accepted |
| [7](0007-licence.md) | GPL-3.0-or-later, DCO; plugin permission | Accepted |
| [8](0008-packaging.md) | Linux only for now; one pinned toolchain | Accepted |
| [9](0009-app-api.md) | One App API for every client | Accepted |
| [10](0010-signed-releases.md) | Releases are signed, and the updater checks | Accepted; not built yet |
| [11](0011-music-sources.md) | Music sources are built in | Accepted; 12 replaces the part on Tidal |
| [12](0012-tidal.md) | Tidal plays in TIDAL Hi-Fi, a separate program | Replaced by 14 |
| [13](0013-saving.md) | Songs are saved by programs the user installs, and kept by azmusic | Accepted; 14 replaces the part on streamrip |
| [14](0014-add-on-sources.md) | A music source can be a program installed afterwards, and Tidal is one | Accepted; replaces 12 |
| [15](0015-stream-relay.md) | Streams that carry a sign-in are fetched by azmusic, not by mpv | Accepted |

## Writing a new record

Copy the structure of an existing one: **Status**, **Context**,
**Decision**, **Consequences**. Number it next in sequence, add it to this
table and to `SUMMARY.md`, and open a pull request. The discussion on that
pull request is the decision process.
