# 3. No embedded browser

**Status:** Accepted, December 2026. Decided by the project owner.

## Context

The Electron app showed the YouTube Music website in a window and modified
it with injected scripts. A rewrite could keep that model inside a native
shell (Qt WebEngine), keep a hidden web view only for sign-in and playback,
or drop the browser entirely.

Keeping the web view was the lower-risk route to parity: sign-in, Premium
audio, custom CSS and page plugins would all keep working, and stream
extraction would be Google's own code. Dropping it is what makes the
application actually native: a small footprint, an interface that can be
themed and extended properly, and an architecture that is not shaped around
one website.

The owner chose to drop it, knowing the costs below.

## Decision

azmusic embeds no browser engine.

- **Catalogue, search and library** use YouTube Music's unpublished
  interface through the `ytmapi-rs` crate.
- **Audio streams** are found by running the external program **yt-dlp**,
  behind the `StreamResolver` trait.
- **Sign-in** is by cookies the user imports from their browser, or a
  cookies file.

## Consequences

Accepted costs:

- **Playback will break from time to time.** YouTube changes its player;
  yt-dlp adapts, typically within days. azmusic can update yt-dlp without a
  release of its own, runs a daily canary, and has a
  [runbook](../maintainers/playback-broke.md).
- **Signing in is less convenient** than a login page, and cookies expire.
  Google's device sign-in for this interface has not worked since 2025.
- **Accounts used with unofficial clients can be restricted**, as yt-dlp's
  documentation warns. The documentation says so plainly.
- **These uses conflict with YouTube's terms of service.** The name and icon
  avoid Google's marks, and the documentation carries a disclaimer.
- **Custom CSS, custom JavaScript and page plugins cannot carry over.**
  Theme files and sandboxed plugins replace them.
- **No ads appear**, because resolved audio streams carry none. The Electron
  app's ad blocking has no counterpart.
- **Music videos are deferred** to after 1.0.

Kept open:

- `Provider::playback` can return a provider-driven *session* instead of a
  stream, so a provider that must use its own player remains possible.
- `StreamResolver` is a trait, so a built-in resolver can be added beside
  yt-dlp later without touching the provider.
