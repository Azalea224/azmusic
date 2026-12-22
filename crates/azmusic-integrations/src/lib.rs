// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Desktop integrations.
//!
//! Each integration is a client of the core's App API: it listens for events
//! and sends commands, and knows nothing about providers or audio.
//!
//! What exists so far is the logic that needs no system services, so it can
//! be tested anywhere: deep-link parsing and building the Discord activity.
//! The parts that talk to the desktop arrive with their milestones:
//!
//! | Integration | Milestone | Planned crate |
//! |---|---|---|
//! | MPRIS | 2 | `mpris-server` |
//! | Tray icon | 2 | `ksni` |
//! | Single instance and link activation | 2 | `zbus` |
//! | Discord transports | 6 | `discord-rich-presence`, a WebSocket client |
//! | Global shortcut, autostart | 6 | `ashpd` |

pub mod deep_link;
pub mod discord;
