// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Desktop integrations.
//!
//! Each integration is a client of the core's App API: it listens for events
//! and sends commands, and knows nothing about providers or audio.
//!
//! The logic of each integration needs no system services, so it is tested
//! anywhere: deep-link parsing, building the Discord activity, and working
//! out what MPRIS and the tray show. Three integrations also talk to the
//! session bus: MPRIS, through `mpris-server`; single instance, through
//! `zbus`; and the tray icon, through `ksni`. The other parts that talk to
//! the desktop arrive with their milestones:
//!
//! | Integration | Milestone | Planned crate |
//! |---|---|---|
//! | Discord transports | 6 | `discord-rich-presence`, a WebSocket client |
//! | Global shortcut, autostart | 6 | `ashpd` |
//!
//! [`secrets`] is the odd one out: it serves providers, not the App API. It
//! is where a provider's sign-in is kept, in the desktop keyring (through
//! `zbus`) or, where there is none, in a private file.

pub mod appearance;
pub mod deep_link;
pub mod discord;
pub mod file_chooser;
pub mod mpris;
pub mod secrets;
pub mod single_instance;
pub mod tray;
