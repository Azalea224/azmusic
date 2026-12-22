// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// A round button for the player bar.

import QtQuick
import QtQuick.Controls.Basic
import io.github.azalea224.azmusic

AbstractButton {
    id: button

    // One of "play", "pause", "next" or "previous".
    property string glyph: "play"
    // The main button of the group is filled with the accent colour.
    property bool primary: false

    implicitWidth: Theme.baseSize * (button.primary ? 3 : 2.6)
    implicitHeight: implicitWidth
    opacity: button.enabled ? 1 : 0.5

    background: Rectangle {
        radius: width / 2
        color: button.primary ? Theme.accent : button.down || button.hovered ? Theme.surfaceRaised : "transparent"
        border.width: button.visualFocus ? 2 : 0
        border.color: Theme.text
    }

    contentItem: TransportIcon {
        glyph: button.glyph
        ink: button.primary ? Theme.accentText : Theme.text
    }
}
