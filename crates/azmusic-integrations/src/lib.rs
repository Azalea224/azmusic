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

pub mod deep_link;
pub mod discord;
pub mod mpris;
pub mod single_instance;
pub mod tray;
