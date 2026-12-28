// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The sizes text, controls and icons come in. All of them follow the
// text size the user has chosen, and all are whole pixels, which keeps
// icons and borders sharp. Take one of these rather than a new multiple of
// `Theme.baseSize`; ordinary text is `Theme.baseSize` itself.
pragma Singleton

import QtQuick
import io.github.azalea224.azmusic

QtObject {
    // Text that says something about what stands beside it: an artist
    // under a title, a hint, a time.
    readonly property int small: Math.round(Theme.baseSize * 0.9)
    // The name of a page, the same on all of them.
    readonly property int title: Math.round(Theme.baseSize * 1.8)
    // The name of a part of a page.
    readonly property int heading: Math.round(Theme.baseSize * 1.2)

    // How tall a control is: a button, a field, an entry of the sidebar.
    readonly property int control: Math.round(Theme.baseSize * 2.6)
    // And one that stands in a row of others, or in a list.
    readonly property int compact: Math.round(Theme.baseSize * 2.3)

    // An icon, and one beside small text or in a row of a list.
    readonly property int icon: Math.round(Theme.baseSize * 1.4)
    readonly property int iconSmall: Math.round(Theme.baseSize * 1.15)
}
