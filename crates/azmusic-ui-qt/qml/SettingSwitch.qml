// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// A setting that is on or off: its name and a sentence about it, with the
// switch at the end of the row. The whole row can be pressed.
//
// `on` is what the setting says, and is the only thing to bind. Send the
// change from `onToggled`, with `checked`, and leave `checked` itself
// alone: setting it would end the binding that shows the setting.
import QtQuick
import QtQuick.Layouts
import io.github.azalea224.azmusic

ThemedSwitch {
    id: control

    property bool on: false
    property string hint: ""
    property string more: ""

    Layout.fillWidth: true
    atEnd: true
    leftPadding: 0
    rightPadding: 0
    Accessible.description: control.hint

    Binding {
        control.checked: control.on
    }

    contentItem: Item {
        implicitWidth: words.implicitWidth
        implicitHeight: words.implicitHeight

        SettingWords {
            id: words

            width: parent.width - control.indicator.width - Theme.spacing * 3
            text: control.text
            hint: control.hint
            more: control.more
        }
    }
}
