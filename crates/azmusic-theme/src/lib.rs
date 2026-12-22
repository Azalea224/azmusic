// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Themes.
//!
//! A theme is a set of design tokens: colours, type and shape. The interface
//! binds to tokens and never hard-codes a colour, so swapping the token set
//! restyles everything at once.
//!
//! Themes are plain TOML with no code in them, which is what makes it safe to
//! install one from a stranger. A user theme names the built-in theme it
//! `inherits` from and overrides only the tokens it cares about.

mod color;
pub mod desktop;
pub mod kde;
pub mod library;
mod theme;

pub use color::{Color, ColorError};
pub use theme::{Accent, Palette, Scheme, Shape, Theme, ThemeError, Typography};
