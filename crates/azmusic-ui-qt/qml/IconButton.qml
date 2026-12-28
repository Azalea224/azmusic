// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// A round button with an icon and no words, so what it does is said when
// it is pointed at or the keyboard is on it, and to a screen reader.
import QtQuick
import QtQuick.Controls.Basic
import io.github.azalea224.azmusic

AbstractButton {
    id: button

    // The icon: a name from `Icons`.
    property string glyph: ""
    // What the button does, in a few words. Every one of them says it.
    required property string says
    // What the pointer is told, where that is more: a shortcut, as a
    // rule. Or less, where `says` names the song for a screen reader.
    property string tip: button.says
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
    // One in a row of a list, with the smaller icon.
    property bool small: false

    implicitWidth: button.small ? Sizes.compact : button.primary ? Math.round(Theme.baseSize * 3) : Sizes.control
    implicitHeight: button.implicitWidth
    opacity: button.enabled ? 1 : 0.5
    Keys.onReturnPressed: button.click()
    Keys.onEnterPressed: button.click()
    Accessible.name: button.says

    ToolTip.visible: button.tip.length > 0 && (button.hovered || button.visualFocus)
    ToolTip.delay: 600
    ToolTip.text: button.tip

    background: Rectangle {
        radius: width / 2
        color: button.primary ? Theme.accent : button.down || button.hovered ? Theme.surfaceRaised : "transparent"
        border.width: button.visualFocus ? 2 : 0
        border.color: Theme.text
    }

    contentItem: Icon {
        glyph: button.glyph
        small: button.small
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
            anchors.bottomMargin: 1
            visible: button.toggle && button.active
            width: Theme.spacing / 2
            height: width
            radius: width / 2
            color: Theme.accent
        }
    }
}
