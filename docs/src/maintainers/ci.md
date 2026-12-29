# CI and automation

All automation is in `.github/workflows/`. Every action is pinned to a
commit, and Dependabot keeps the pins current.

## Workflows

| File | Runs on | Does |
|---|---|---|
| `ci.yml` | Pull requests, pushes to `main` | Formatting, Clippy, tests, the plugins (lint, tests and a WebAssembly build), QML lint, a start-up check of the interface, dependency licences and advisories, spelling, licence headers, workflow lint, docs build |
| `build-appimage.yml` | Called by the two below; can be run by hand | Builds the AppImage for x86_64 and, optionally, aarch64, with the plugins it carries and its `.zsync` file, and checks that it starts |
| `release-plz.yml` | Pushes to `main` | Keeps the release pull request up to date; tags when it is merged |
| `release.yml` | Tags `v*` | Builds the AppImages; creates a draft release with checksums, a bill of materials and, on a public repository, build provenance |
| `nightly.yml` | Every night | Builds `main` if it changed and replaces the `nightly` pre-release |
| `extractor-canary.yml` | Every day | Checks that azmusic can still search and resolve a track; see [When playback breaks](playback-broke.md) |
| `docs.yml` | Pushes to `main` that touch `docs/` | Publishes this book to GitHub Pages |
| `wiki-sync.yml` | Pushes to `main` that touch `wiki/` | Copies `wiki/` to the GitHub Wiki |

Ubuntu's packages are installed by `.github/scripts/apt-install.sh`, which
leaves a mirror that is too slow for the next one: now and then a machine
is given one that takes twenty minutes over half a minute's work. It
belongs to what is checked out. To build a tag from before it (`v0.7.1`
and older) again, start the release workflow with that tag chosen under
*Use workflow from* as well.

## Required check

Branch protection needs one required status: **`ci-ok`**. It passes only
when every job in `ci.yml` passed. Jobs can then be added or renamed without
touching the repository settings.

## Switches

Some jobs are off until the repository is ready for them. They read
repository variables (*Settings → Secrets and variables → Actions →
Variables*):

| Variable | Set to `true` when | Enables |
|---|---|---|
| `PUBLISH_DOCS` | GitHub Pages is enabled for the repository, with GitHub Actions as its source | Publishing this book |
| `PUBLISH_WIKI` | The Wiki is enabled and has a first page | Syncing `wiki/` |
| `RUN_CANARY` | You want the daily yt-dlp check | The extractor canary |
| `RUN_NIGHTLY` | You want nightly builds | The nightly workflow |
| `RUN_RELEASE_PLZ` | A release is to be cut by release-plz: from the release after `v0.7.1` on | The release pull request and tagging |

They default to off because each publishes something or runs every day,
which is the owner's to switch on, and because the repository began as a
private one, where Pages and the Wiki need a paid plan and Actions minutes
are counted. It is public now (since 23 December 2026), so none of that
holds any more and the build provenance of a release is made. `ci.yml`
always runs. The nightly, canary and AppImage workflows can also be
started by hand from the Actions tab whatever the variables say.

## Setting up release-plz

Two things are needed once, before `RUN_RELEASE_PLZ` is switched on:

1. In *Settings → Actions → General*, allow GitHub Actions to create pull
   requests.
2. Add a secret named `RELEASE_PLZ_TOKEN`: a fine-grained personal access
   token for this repository with read and write access to *Contents* and
   *Pull requests*.

The token matters because of a GitHub rule: something done with the
built-in Actions token does not start other workflows. Without the secret,
release-plz still works, but CI does not run on the release pull request,
and the tag it pushes does not start `release.yml`. In that case start the
release workflow by hand and give it the tag.

## Tools CI installs

| Check | Tool | Run it locally |
|---|---|---|
| Tests | `cargo-nextest` | `just test` |
| QML | `qmllint`, from Qt | `just qml-lint` |
| The interface starts | the app itself, with no display | `just smoke` |
| Dependencies | `cargo-deny` | `just deny` |
| Spelling | `typos` | `typos` |
| Licence headers | `reuse` | `just reuse` |
| Workflows | `actionlint`, `zizmor` | `actionlint && zizmor .github/workflows` |
| Docs | `mdbook` | `just docs` |

QML formatting is not checked: `qmlformat` gives different results in
different Qt versions.

## Qt in CI

`ci.yml` installs the oldest Qt version azmusic supports, so a change that
uses a newer Qt API fails there. `build-appimage.yml` sets the Qt that is
bundled into the AppImage; today that is the same version, and it should
move to the newest long-term-support release as those appear. Each version
is set in the `env` block at the top of its workflow.

## The wiki

The GitHub Wiki is generated from the `wiki/` folder. Edit the files there,
through a pull request like any other change. Edits made directly on the
wiki are overwritten by the next sync.
