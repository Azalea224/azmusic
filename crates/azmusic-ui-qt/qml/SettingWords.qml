// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// What a row of the settings says: the setting's name, and under it a
// sentence about it, which takes no room where there is none.
//
// The sentence is a dozen words or so: what the setting does that its name
// does not say. The rest is `more`, which a button beside the name shows
// and hides. Not there but in the sentence: what is handed to whom, what
// the user agrees to and what they risk.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

ColumnLayout {
    id: words

    property string text: ""
    property string hint: ""
    property string more: ""
    // Whether the sentence says that something is wrong.
    property bool trouble: false

    spacing: Theme.spacing / 4

    RowLayout {
        Layout.fillWidth: true
        spacing: Theme.spacing / 2

        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            // The button stands right after the name.
            Layout.maximumWidth: about.visible ? Math.ceil(implicitWidth) : Number.POSITIVE_INFINITY
            text: words.text
            color: Theme.text
            wrapMode: Text.WordWrap
        }

        IconButton {
            id: about

            // No taller than the name beside it, or this row would be
            // further from the next than the others are.
            Layout.topMargin: -Theme.spacing
            Layout.bottomMargin: -Theme.spacing
            visible: words.more.length > 0
            glyph: "info"
            small: true
            // What it opened says that it is on: no dot, for which there
            // is no room above the sentence.
            subtle: !about.active
            says: about.active ? qsTr("Show less about: %1").arg(words.text) : qsTr("Show more about: %1").arg(words.text)
            tip: about.active ? qsTr("Show less") : qsTr("Show more")
            onClicked: about.active = !about.active
        }

        Item {
            Layout.fillWidth: true
            visible: about.visible
        }
    }

    SettingHint {
        visible: words.hint.length > 0
        text: words.hint
        trouble: words.trouble
    }

    SettingHint {
        visible: about.visible && about.active
        text: words.more
    }
}
