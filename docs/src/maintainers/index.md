# Maintainer handbook

This is for people who can merge and release. It collects the routines so
that none of them live only in someone's head.

## Day to day

**Triage new issues within a week.** Label each one, and close duplicates
with a link to the original.

| Label | Meaning |
|---|---|
| `bug`, `feature`, `docs` | What kind of issue it is |
| `area: core`, `area: ui`, `area: ytmusic`, `area: plugins`, `area: packaging` | Which part of the code |
| `playback-broken` | YouTube changed something; see [the runbook](playback-broke.md) |
| `good first issue` | Scoped to one crate, with pointers to the code in the issue text |
| `needs info` | Waiting on the reporter; close after 30 days of silence |

**Review pull requests against the rules in
[ARCHITECTURE.md](https://github.com/Azalea224/azmusic/blob/main/ARCHITECTURE.md).**
The ones most often broken: Qt leaking out of `azmusic-ui-qt`, a service's
name appearing outside its provider crate, and a client reaching past the
App API.

**Merge with a squash** and a Conventional Commit title. The changelog is
generated from those titles, so the title is the changelog entry.

## Dependencies

- Dependabot opens update pull requests weekly for Cargo crates and GitHub
  Actions.
- `cargo deny` blocks dependencies with known vulnerabilities or licences
  that are not on the allow-list in `deny.toml`.
- **CXX-Qt is pinned to an exact version.** Update it deliberately, read its
  changelog first, and run the interface by hand afterwards.
- **The Rust toolchain is pinned** in `rust-toolchain.toml`. Bump it in a
  commit of its own.
- Add a dependency only when a crate first needs it, and prefer ones with
  more than one maintainer.

## Decisions

A change to something a [decision record](../adr/index.md) covers needs a
new record that supersedes the old one. Do not edit an accepted record
beyond fixing typos; its value is that it shows what was known at the time.

## More

- [Releasing](releasing.md)
- [When playback breaks](playback-broke.md)
- [CI and automation](ci.md)
