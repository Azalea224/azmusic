# Contributing to azmusic

Thank you for wanting to help. This page gets you from a fresh clone to a
merged change. If anything here is wrong or unclear, that is a bug worth
reporting.

## Before you write code

- **Small fixes** (typos, obvious bugs, docs): just open a pull request.
- **Anything larger**: open an issue first and say what you plan to do. It
  saves you from building something that conflicts with the
  [roadmap](ROADMAP.md) or a [decision already made](docs/src/adr/index.md).
- Looking for something to do? Issues labelled `good first issue` are scoped
  to one crate and need no knowledge of the rest.

## Set up

Install the build requirements listed in the [README](README.md#build-and-run),
then:

```bash
git clone https://github.com/Azalea224/azmusic
cd azmusic
cargo test --workspace     # everything except the interface needs no display
cargo run                  # opens the window
```

`cargo install just` gives you the shortcuts in the [`justfile`](justfile).
`just check` runs the same checks as CI; run it before you push.

Only one crate, `azmusic-ui-qt`, needs Qt. If you are working on the core, a
provider or the plugin host and do not want to install Qt, build and test
just your crate: `cargo test -p azmusic-core`.

## Find your way around

[ARCHITECTURE.md](ARCHITECTURE.md) is the map: what each crate is for and
which way dependencies point. Read it once; it is short.

## Make the change

- **One change per pull request.** A fix and an unrelated refactor are two
  pull requests.
- **Tests come with the change.** A bug fix has a test that fails without it.
  New logic has tests for the cases that matter, including the failure cases.
- **Keep Qt in `azmusic-ui-qt`.** No other crate may depend on Qt or CXX-Qt.
- **Keep service knowledge in providers.** The core, the interface and
  integrations never mention a specific music service.
- **Comments say why, not what.** Public items get a doc comment.
- **No `unwrap()` outside tests.** Return the error, or use `expect` with a
  message that explains why it cannot fail.

## Commit messages

We use [Conventional Commits](https://www.conventionalcommits.org), because
the changelog and version numbers are generated from them:

```
feat(core): add shuffle to the queue
fix(ytmusic): handle playlists with no thumbnail
docs: explain how to sign in with a cookies file
```

Common types: `feat`, `fix`, `docs`, `refactor`, `test`, `ci`, `build`,
`chore`. Add `!` after the type for a breaking change to the plugin API or
the settings file.

Sign off each commit with `git commit -s`. The sign-off line certifies the
[Developer Certificate of Origin](https://developercertificate.org): that you
wrote the change, or have the right to submit it, under the project's
licence.

## Licence of contributions

azmusic is [GPL-3.0-or-later](LICENSE). Your contribution is accepted under
the same licence. New source files start with:

```
// SPDX-FileCopyrightText: <year> <your name> and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later
```

Three places are the exception: `crates/azmusic-plugin-api` and
`crates/azmusic-plugin-sdk` are `MIT OR Apache-2.0`, because their code
ends up inside plugins, which may be under any licence
([LICENSE-PLUGINS.md](LICENSE-PLUGINS.md)), and so is `plugins/example`,
which plugin authors start from. A contribution to them is
accepted under that pair, their files carry it in the second header
line, and nothing may be copied into them from the GPL parts of azmusic.

## Review

A maintainer will review your pull request. CI must be green. Expect
questions and requests for changes; that is the normal process, not a
rejection. If a pull request sits without a response for more than a week,
comment on it to bring it back up.

## Conduct

Everyone taking part is expected to follow the
[Code of Conduct](CODE_OF_CONDUCT.md).
