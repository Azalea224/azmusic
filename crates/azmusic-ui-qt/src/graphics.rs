// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the windows are drawn with.
//!
//! A graphics driver is most of what a window costs in memory: on an
//! NVIDIA card some 90 MB more than drawing with the processor, measured
//! on 2026-12-25 (`docs/src/contributing/performance.md`). So the user
//! may choose to have the windows drawn by the processor
//! (`general.software_rendering`), which is read once, as azmusic starts.
//!
//! Having a hidden window give back what it holds of the driver
//! (`setPersistentGraphics(false)`) was tried the same day and left out:
//! on NVIDIA it gave back 10 MB while the window was hidden and cost 30 MB
//! more, for good, once it was shown again.

// The CXX bridge declares a foreign C++ function, which needs `unsafe`.
#![allow(unsafe_code)]
// The bridge makes what it declares public, in a module that is not.
#![allow(unreachable_pub)]

#[cxx_qt::bridge]
mod ffi {
    #[namespace = "azmusic"]
    unsafe extern "C++" {
        include!("azmusic-ui-qt/cpp/graphics.h");

        /// Has the windows drawn by the processor.
        #[cxx_name = "drawWithoutGraphicsCard"]
        fn draw_without_graphics_card();

        /// Has the windows drawn with eight bits a colour.
        #[cxx_name = "askForFullColour"]
        fn ask_for_full_colour();
    }
}

/// Asks the graphics driver for eight bits a colour, where Qt leaves it to
/// the driver and under Wayland got five or six (seen with NVIDIA's driver and
/// Mesa's, Qt 6.8 and 6.12, 2026-12-29). Call it before the application is made.
pub(crate) fn ask_for_full_colour() {
    ffi::ask_for_full_colour();
}

/// Has the windows drawn by the processor, with no graphics driver. Call
/// it after the application is made and before the interface is loaded:
/// Qt asks once, when the first window is made.
pub(crate) fn draw_without_card() {
    ffi::draw_without_graphics_card();
}
