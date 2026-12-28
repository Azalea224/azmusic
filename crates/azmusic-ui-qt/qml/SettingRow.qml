// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// One setting: its name, with a sentence about it where it needs one, and
// at the end of the row what changes it, which is its child. Where there
// is no room for both side by side, that goes under the words. A setting
// that is on or off is a `SettingSwitch`.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

GridLayout {
    id: row

    property string text: ""
    property string hint: ""
    property string more: ""
    property bool trouble: false
    default property alias control: slot.data

    readonly property bool beside: row.width >= slot.implicitWidth + Theme.baseSize * 28

    Layout.fillWidth: true
    Layout.topMargin: Theme.spacing / 2
    Layout.bottomMargin: Theme.spacing / 2
    columns: row.beside ? 2 : 1
    columnSpacing: Theme.spacing * 3
    rowSpacing: Theme.spacing

    SettingWords {
        Layout.fillWidth: true
        text: row.text
        hint: row.hint
        more: row.more
        trouble: row.trouble
    }

    RowLayout {
        id: slot

        Layout.fillWidth: !row.beside
    }
}
