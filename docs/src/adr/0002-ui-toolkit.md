# 2. Qt Quick for the interface, through CXX-Qt

**Status:** Accepted, December 2026. **Reviewed at the end of milestone 1**
against the criteria below.

## Context

The interface must show large virtualised lists and grids of cover art,
animate smoothly, render synced lyrics, be deeply themable, be accessible,
and feel at home on KDE and GNOME under Wayland. With no embedded browser
([record 3](0003-no-web-view.md)), a pure-Rust toolkit is a real option.

Candidates considered:

| | For | Against |
|---|---|---|
| **Qt Quick (QML)** via CXX-Qt | Proven for exactly this kind of app (Elisa, AudioTube, Kasts). Mature lists, grids, animation, text, accessibility, Wayland. Theming falls out of QML bindings. | Needs a C++ toolchain and Qt. CXX-Qt is pre-1.0, changes between minor versions, and has no flagship app. |
| **Slint** (pure Rust) | One toolchain; `cargo build` is the whole build. GPL-compatible licence. Live preview, tray, accessibility. | Thinner control set; list virtualisation only, no grid. Smaller ecosystem; one vendor. |
| iced, egui, GPUI, Dioxus native | Pure Rust | Pre-1.0 or experimental; weak accessibility or thin widget sets for a media app |
| Qt with a C++ core | Most mature overall | Loses everything in [record 1](0001-rust-core.md) |

Qt's own "Qt Bridge for Rust" was a technology preview at the time, expected
to stabilise in 2027.

## Decision

The interface is Qt Quick. Rust talks to it through **CXX-Qt 0.10, pinned to
the exact version**, and the build is driven by Cargo, not CMake.

To contain the risk of a pre-1.0 binding:

- **Exactly one crate, `azmusic-ui-qt`, may depend on Qt or CXX-Qt.**
- That crate holds no logic. Its bridge types translate between Qt types
  and the core's [App API](0009-app-api.md).
- The minimum Qt version is 6.8. Features from newer versions are used only
  behind a runtime check.

## Review criteria at milestone 1

Milestone 1 builds the first real screen. At its end, CXX-Qt stays only if
all of these hold:

1. A list model of 10,000 tracks scrolls without visible stutter on a
   five-year-old laptop.
2. Results computed on the Tokio runtime reach QML without blocking the Qt
   thread, using only documented CXX-Qt API.
3. The app builds in CI from a clean checkout in under 15 minutes, and an
   AppImage built there starts on another distribution.
4. No workaround was needed that would have to be redone at each CXX-Qt
   update.

If any fails, the fallback is **Slint**. Because the interface is only a
client of the App API, switching costs the interface crate and nothing else.

## Consequences

- Contributors to the interface need Qt and a C++ compiler. Contributors to
  everything else do not.
- AppImages must bundle Qt, which adds size and a packaging step.
- CXX-Qt updates are deliberate, manual events (see the maintainer
  handbook).
- Third-party QML is never loaded: Qt does not support running untrusted
  QML. Plugin interfaces are declarative instead
  ([record 5](0005-plugins.md)).
- Milestone 0 confirmed the basic arrangement works: a library crate
  exports the QML module, and the executable links it with
  `cxx_qt::init_crate!`.

## Interim review, milestone 1

Written when the first real screen existed: search, a results list and a
player bar. It is interim because one criterion needs real hardware.

| Criterion | Finding |
|---|---|
| 1. A 10,000-track list scrolls smoothly | **Open.** A 10,000-row model loads at once and scrolls correctly (`azmusic --demo`, search "track"), with rows created only for what is visible. Smoothness has only been seen with software rendering in a virtual machine and must be judged on a real laptop. |
| 2. Async results reach QML without blocking, by documented API | **Met.** `qt_thread().queue(...)` from a Tokio task, in `search.rs` and `player.rs`. |
| 3. CI builds from clean in under 15 minutes; an AppImage starts elsewhere | **Partly met.** CI takes about 10 minutes cold and 4 cached. The AppImage builds, bundles Qt and libmpv, starts and plays; it has not been started on a second distribution. |
| 4. No workaround that must be redone at each update | **Met so far.** Three things to know, none of them recurring work: sizes are exposed as `f64` and bridge objects as QML singletons, because `qmllint` cannot check `i32` properties or CXX-Qt types used as plain child objects; and a property declared read-only gets no Rust setter. |

Nothing so far argues for switching. The decision stands unless criterion
1 fails on real hardware.
