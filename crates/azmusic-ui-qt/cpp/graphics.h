// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// What the windows are drawn with, which Qt lets a program choose only
// from C++.

#pragma once

namespace azmusic {

// Has the windows drawn by the processor, with no graphics driver loaded.
// Call it after the application is made and before any window is.
void drawWithoutGraphicsCard();

// Has the windows drawn with eight bits a colour. Call it before the
// application is made.
void askForFullColour();

} // namespace azmusic
