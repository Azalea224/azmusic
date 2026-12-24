// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// One entry of a menu, in the theme's colours. An entry that is not
// `visible` takes no room.
import QtQuick
import QtQuick.Controls.Basic
import io.github.azalea224.azmusic

MenuItem {
    id: entry

    implicitHeight: Theme.baseSize * 2.4
    height: entry.visible ? entry.implicitHeight : 0
    leftPadding: Theme.spacing * 1.5
    rightPadding: Theme.spacing * 1.5

    contentItem: Label {
        textFormat: Text.PlainText
        text: entry.text
        color: entry.enabled ? Theme.text : Theme.textMuted
        verticalAlignment: Text.AlignVCenter
        elide: Text.ElideRight
    }

    background: Rectangle {
        radius: Theme.radius / 2
        color: entry.highlighted ? Theme.border : "transparent"
    }
}
