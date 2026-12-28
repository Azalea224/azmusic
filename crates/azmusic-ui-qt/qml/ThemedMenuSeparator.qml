// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The line between two groups of a menu's entries. One that is not
// `visible` takes no room, as an entry that is not does not: a menu whose
// groups can be empty shows a line only where there is something on both
// sides of it.
import QtQuick
import QtQuick.Controls.Basic
import io.github.azalea224.azmusic

MenuSeparator {
    id: separator

    height: separator.visible ? separator.implicitHeight : 0
    padding: Theme.spacing / 2

    contentItem: Rectangle {
        implicitHeight: 1
        color: Theme.border
    }
}
