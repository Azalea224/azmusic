// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// A button with words on it, for the top of a page: "Play", "Shuffle".
import QtQuick
import QtQuick.Controls.Basic
import io.github.azalea224.azmusic

Button {
    id: button

    // Whether this is the page's main action, drawn in the accent colour.
    property bool primary: false

    leftPadding: Theme.spacing * 2.5
    rightPadding: Theme.spacing * 2.5
    implicitHeight: Theme.baseSize * 2.6
    opacity: button.enabled ? 1 : 0.5
    Keys.onReturnPressed: button.click()
    Keys.onEnterPressed: button.click()

    contentItem: Label {
        textFormat: Text.PlainText
        text: button.text
        color: button.primary ? Theme.accentText : Theme.text
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
        font.weight: Font.DemiBold
    }

    background: Rectangle {
        radius: height / 2
        color: button.primary ? Theme.accent : button.down || button.hovered ? Theme.surfaceRaised : "transparent"
        opacity: button.primary && (button.down || button.hovered) ? 0.85 : 1
        border.width: button.visualFocus ? 2 : button.primary ? 0 : 1
        border.color: button.visualFocus ? Theme.text : Theme.border
    }
}
