// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// How the interface draws its text, which Qt lets a program choose only
// from C++ and only before the first text is made.

#pragma once

namespace azmusic {

// Has every text of the interface drawn the way the desktop draws text,
// from the font's own outlines at the size shown, where Qt Quick would
// otherwise keep a distance field for every glyph it has ever drawn. Call
// it before any QML is loaded.
void drawTextNatively();

} // namespace azmusic
