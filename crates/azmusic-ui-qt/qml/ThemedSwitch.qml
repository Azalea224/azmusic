// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// A switch drawn from the theme, with its words beside it.
//
// The setting a switch shows is changed by way of the core, so bind
// `checked` with a `Binding` and send the change from `onToggled`; a
// plain binding would be broken by the first click.

import QtQuick
import QtQuick.Controls.Basic
import io.github.azalea224.azmusic

Switch {
    id: control

    // Whether the switch stands at the end of its row, after the words,
    // as in the settings.
    property bool atEnd: false

    spacing: Theme.spacing
    opacity: control.enabled ? 1 : 0.5
    Keys.onReturnPressed: control.click()
    Keys.onEnterPressed: control.click()

    indicator: Rectangle {
        x: control.atEnd ? control.width - width - control.rightPadding : control.leftPadding
        y: control.topPadding + (control.availableHeight - height) / 2
        implicitWidth: Theme.baseSize * 2.6
        implicitHeight: Theme.baseSize * 1.4
        radius: height / 2
        color: control.checked ? Theme.accent : Theme.border
        border.width: control.visualFocus ? 2 : 0
        border.color: Theme.text

        Rectangle {
            x: control.checked ? parent.width - width - 3 : 3
            y: 3
            width: parent.height - 6
            height: width
            radius: width / 2
            color: control.checked ? Theme.accentText : Theme.text
        }
    }

    contentItem: Label {
        textFormat: Text.PlainText
        leftPadding: control.indicator.width + control.spacing
        text: control.text
        color: Theme.text
        verticalAlignment: Text.AlignVCenter
        wrapMode: Text.WordWrap
    }
}
