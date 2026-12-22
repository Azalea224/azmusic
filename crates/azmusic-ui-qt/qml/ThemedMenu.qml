// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// A pop-up menu in the theme's colours. Give it `Action` children; each
// becomes an entry.
import QtQuick
import QtQuick.Controls.Basic
import io.github.azalea224.azmusic

Menu {
    id: menu

    padding: Theme.spacing / 2

    background: Rectangle {
        implicitWidth: Theme.baseSize * 14
        radius: Theme.radius
        color: Theme.surfaceRaised
        border.width: 1
        border.color: Theme.border
    }

    delegate: MenuItem {
        id: entry

        implicitHeight: Theme.baseSize * 2.4
        leftPadding: Theme.spacing * 1.5
        rightPadding: Theme.spacing * 1.5

        contentItem: Label {
            text: entry.text
            color: Theme.text
            verticalAlignment: Text.AlignVCenter
            elide: Text.ElideRight
        }

        background: Rectangle {
            radius: Theme.radius / 2
            color: entry.highlighted ? Theme.border : "transparent"
        }
    }
}
