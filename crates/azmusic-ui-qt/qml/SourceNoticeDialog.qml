// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// What a music source wants the user to read and agree to before it is
// switched on at all, and the question whether to go on.
//
// The words are the source's own: they are drawn as plain text, and given
// back to the core as they came, which takes an agreement only to the
// words the source has at that moment. Any answer but the one button
// leaves the source off.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

ThemedDialog {
    id: dialog

    property string sourceId: ""
    property string sourceName: ""
    property string words: ""

    // Asks about the source with this id, which is called `name` and has
    // `words` to be agreed to.
    function openFor(id, name, words) {
        dialog.sourceId = id;
        dialog.sourceName = name;
        dialog.words = words;
        dialog.open();
    }

    heading: qsTr("Switch on %1?").arg(dialog.sourceName)
    closePolicy: Popup.CloseOnEscape

    // The safe answer is the one Space and Enter give.
    onAboutToShow: notNow.forceActiveFocus(Qt.TabFocusReason)

    // The source's own words, as many as there are: a long notice
    // scrolls, and the buttons stay in sight.
    Label {
        textFormat: Text.PlainText
        Layout.fillWidth: true
        text: dialog.words.trim()
        color: Theme.text
        wrapMode: Text.WordWrap
    }

    buttons: [
        PageButton {
            id: notNow

            text: qsTr("Not now")
            Accessible.description: qsTr("The source stays off")
            onClicked: dialog.close()
        },
        PageButton {
            text: qsTr("I understand, switch it on")
            primary: true
            Accessible.name: qsTr("I understand, switch %1 on").arg(dialog.sourceName)
            onClicked: {
                Sources.agree(dialog.sourceId, dialog.words);
                dialog.close();
            }
        }
    ]
}
