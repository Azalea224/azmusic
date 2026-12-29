// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// A button with words on it: "Play", "Sign in", "Clear".
import QtQuick
import QtQuick.Controls.Basic
import io.github.azalea224.azmusic

Button {
    id: button

    // Whether this is the main thing to do where it stands, drawn in the
    // accent colour.
    property bool primary: false

    // What it says. Words of a service or a plugin are given here and not
    // as `text`, where Qt takes the letter after an "&" for a shortcut:
    // Alt and B would press "R&B".
    property string words: button.text

    leftPadding: Theme.spacing * 2
    rightPadding: Theme.spacing * 2
    implicitHeight: Sizes.control
    opacity: button.enabled ? 1 : 0.5
    Accessible.name: button.words
    Keys.onReturnPressed: button.click()
    Keys.onEnterPressed: button.click()

    contentItem: Label {
        textFormat: Text.PlainText
        text: button.words
        color: button.primary ? Theme.accentText : Theme.text
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
        elide: Text.ElideRight
        font.weight: button.primary ? Font.DemiBold : Font.Normal
    }

    background: Rectangle {
        radius: Theme.radius
        color: button.primary ? Theme.accent : button.down || button.hovered ? Theme.surfaceRaised : "transparent"
        opacity: button.primary && (button.down || button.hovered) ? 0.85 : 1
        border.width: button.visualFocus ? 2 : button.primary ? 0 : 1
        border.color: button.visualFocus ? Theme.text : Theme.border
    }
}
