// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! How the interface draws its text.
//!
//! Left to itself Qt Quick keeps a distance field for every glyph it has
//! drawn, which lets text be scaled and turned and still look sharp. For
//! an alphabet that is a few megabytes. A song title or a line of lyrics
//! in Chinese, Japanese or Korean brings glyphs nobody has drawn before,
//! and each one costs on the order of a megabyte: an azmusic left playing
//! such songs grew past a gigabyte (2026-12-25,
//! `docs/src/contributing/performance.md`). Drawn the way the desktop
//! draws text, the same characters cost next to nothing, and nothing in
//! the interface scales or turns its text.

// The CXX bridge declares a foreign C++ function, which needs `unsafe`.
#![allow(unsafe_code)]
// The bridge makes what it declares public, in a module that is not.
#![allow(unreachable_pub)]

#[cxx_qt::bridge]
mod ffi {
    #[namespace = "azmusic"]
    unsafe extern "C++" {
        include!("azmusic-ui-qt/cpp/text.h");

        /// Has every text drawn natively. Qt reads the choice as each
        /// text is made, so this comes before any QML is loaded.
        #[cxx_name = "drawTextNatively"]
        fn draw_text_natively();
    }
}

/// Chooses native text for the whole interface. Call it before the
/// interface is loaded: a text that is there already keeps what it had.
pub(crate) fn draw_natively() {
    ffi::draw_text_natively();
}
