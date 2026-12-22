# 4. libmpv for audio

**Status:** Accepted, December 2026. Implemented in milestone 1.

## Context

With no browser, azmusic plays audio itself. It needs: HTTP streams with
custom headers, Opus and AAC, gapless playback, volume and speed control,
ReplayGain, output device selection, and PipeWire. Later: an equaliser and
video.

| Option | Assessment |
|---|---|
| **libmpv** | Does all of the above today. Widely packaged. Used by other streaming clients for the same reasons. GPL, which suits this project. |
| GStreamer | Most flexible, but heavier to bundle and to learn |
| Qt Multimedia | No gapless playback or equaliser; KDE's AudioTube reports its FFmpeg backend cannot stream continuously from YouTube |
| symphonia + cpal | Pure Rust, but every feature above would have to be built |

## Decision

Audio goes through an `AudioEngine` trait in `azmusic-audio`. The shipped
implementation wraps libmpv. A silent `NullEngine` implements the same trait
for tests and CI.

## Consequences

- libmpv is a system dependency on Arch and is bundled in the AppImage.
- Crossfade is not built into mpv; if wanted, it is our work.
- Video later means rendering mpv's output into a Qt Quick item, which needs
  C++ in the interface crate.
- The core never names mpv, so the engine can be replaced behind the trait.
- mpv requires the C numeric locale, which Qt changes at start-up. The
  engine is therefore created before the interface, and the interface sets
  the numeric locale back. Both places are commented.
- The engine is an optional feature of `azmusic-audio`, so the core and its
  tests still build with nothing but Rust.
