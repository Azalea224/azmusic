// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Writing to azmusic's log. Needs no permission.
//!
//! Each line is tagged with the plugin's id. Which levels are shown is the
//! user's choice, through the `AZMUSIC_LOG` environment variable. Never log
//! anything private.
//!
//! The macros [`debug!`](crate::debug), [`info!`](crate::info),
//! [`warn!`](crate::warn) and [`error!`](crate::error) take a format string
//! like `println!`.

use crate::bindings::azmusic::plugin::log as host;

pub use host::Level;

/// Writes one line at the given level.
pub fn write(level: Level, message: &str) {
    host::write(level, message);
}

/// Writes a line for someone debugging the plugin.
pub fn debug(message: &str) {
    write(Level::Debug, message);
}

/// Writes a line about something that happened.
pub fn info(message: &str) {
    write(Level::Info, message);
}

/// Writes a line about something that went wrong and was worked around.
pub fn warn(message: &str) {
    write(Level::Warn, message);
}

/// Writes a line about something that failed.
pub fn error(message: &str) {
    write(Level::Error, message);
}

/// Logs at debug level, with `format!` arguments.
#[macro_export]
macro_rules! debug {
    ($($arg:tt)*) => { $crate::log::debug(&::std::format!($($arg)*)) };
}

/// Logs at info level, with `format!` arguments.
#[macro_export]
macro_rules! info {
    ($($arg:tt)*) => { $crate::log::info(&::std::format!($($arg)*)) };
}

/// Logs at warn level, with `format!` arguments.
#[macro_export]
macro_rules! warn {
    ($($arg:tt)*) => { $crate::log::warn(&::std::format!($($arg)*)) };
}

/// Logs at error level, with `format!` arguments.
#[macro_export]
macro_rules! error {
    ($($arg:tt)*) => { $crate::log::error(&::std::format!($($arg)*)) };
}
