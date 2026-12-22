# 9. One App API for every client

**Status:** Accepted, December 2026.

## Context

The owner asked for "a sophisticated interface for future updates and
changes and potentially more platforms besides YouTube Music". In the
Electron app, one 900-line file knew about the window, the website, Discord,
MPRIS, plugins and settings at once, so every change touched everything.

Many things want to drive and observe the player: the interface, plugins,
MPRIS, Discord, the tray, deep links, and later perhaps a remote control or
a second front end.

## Decision

`azmusic-core` exposes one type, `App`, with three kinds of operation:

- **Ask:** async query methods that return data (`search`, `snapshot`,
  `queue`).
- **Tell:** `dispatch(Command)`, where `Command` is an enum of everything
  that can be requested.
- **Listen:** `subscribe()`, a stream of `Event`s describing what changed.

Every client uses only this. No client holds a provider or the audio
engine. Behind the core, services implement `Provider`, and audio
implements `AudioEngine`.

## Consequences

- Adding a service, a front end or an integration does not require changes
  in the others.
- The whole application can be tested without a display, network or sound
  card, by driving `App` with a fake provider and a silent engine.
- The plugin API is a restricted projection of the same commands and
  events, not a second mechanism.
- Anything a client needs must be expressible as a query, a command or an
  event. When it is not, the API grows; clients do not reach around it.
- `Command` and `Event` are the application's vocabulary. Changing them is
  cheap now and gets more expensive once plugins depend on their
  projection.
