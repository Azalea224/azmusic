// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// What a row of the settings says: the setting's name, and under it a
// sentence about it, which takes no room where there is none.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

ColumnLayout {
    id: words

    property string text: ""
    property string hint: ""

    spacing: Theme.spacing / 4

    Label {
        textFormat: Text.PlainText
        Layout.fillWidth: true
        text: words.text
        color: Theme.text
        wrapMode: Text.WordWrap
    }

    Label {
        textFormat: Text.PlainText
        Layout.fillWidth: true
        visible: words.hint.length > 0
        text: words.hint
        color: Theme.textMuted
        font.pixelSize: Sizes.small
        wrapMode: Text.WordWrap
    }
}
