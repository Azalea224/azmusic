// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// A round icon button, for the player bar and the track lists.
import QtQuick
import QtQuick.Controls.Basic
import io.github.azalea224.azmusic

AbstractButton {
    id: button

    // The icon: see TransportIcon for the names.
    property string glyph: "play"
    // The main button of the group is filled with the accent colour.
    property bool primary: false
    // For a button that switches something on and off: whether it is on.
    // Such a button is drawn muted while off, and at full strength with a
    // dot under the icon while on, so the difference does not rest on the
    // accent colour alone.
    property bool toggle: false
    property bool active: false
    // A button that should not draw the eye, such as one repeated on every
    // row of a list, is drawn muted until it is pointed at or focused.
    property bool subtle: false

    implicitWidth: Theme.baseSize * (button.primary ? 3 : 2.6)
    implicitHeight: implicitWidth
    opacity: button.enabled ? 1 : 0.5
    Keys.onReturnPressed: button.click()
    Keys.onEnterPressed: button.click()

    background: Rectangle {
        radius: width / 2
        color: button.primary ? Theme.accent : button.down || button.hovered ? Theme.surfaceRaised : "transparent"
        border.width: button.visualFocus ? 2 : 0
        border.color: Theme.text
    }

    contentItem: TransportIcon {
        glyph: button.glyph
        ink: {
            if (button.primary)
                return Theme.accentText;
            if (button.toggle && !button.active)
                return Theme.textMuted;
            if (button.subtle && !button.hovered && !button.visualFocus)
                return Theme.textMuted;
            return Theme.text;
        }

        Rectangle {
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.bottom: parent.bottom
            anchors.bottomMargin: Theme.spacing / 4
            visible: button.toggle && button.active
            width: Theme.spacing / 2
            height: width
            radius: width / 2
            color: Theme.accent
        }
    }
}
