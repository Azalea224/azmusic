// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// What a music source wants the user to know before it saves a song to
// play offline for the first time, and the question whether to go on.
//
// It shows itself: `Offline.noticeSource` names the source while songs of
// it wait for the answer, and is empty again once the answer is given, so
// an answered notice does not come back and another one does. The words
// are the source's own and are drawn as plain text.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

ThemedDialog {
    id: dialog

    // Whether an answer was given with a button. Closed any other way,
    // with Escape, the answer is "not now": the songs would otherwise
    // wait for an answer nobody is asked for any more.
    property bool answered: false

    function answer(agreed) {
        dialog.answered = true;
        Offline.answerNotice(agreed);
        dialog.close();
    }

    // Opens for the notice there is, or closes when there is none.
    function follow() {
        if (Offline.noticeSource.length > 0)
            dialog.open();
        else
            dialog.close();
    }

    heading: qsTr("Save songs from %1?").arg(Offline.noticeName)
    closePolicy: Popup.CloseOnEscape

    onAboutToShow: {
        dialog.answered = false;
        // The safe answer is the one Space and Enter give.
        notNow.forceActiveFocus(Qt.TabFocusReason);
    }

    onClosed: {
        if (!dialog.answered && Offline.noticeSource.length > 0)
            Offline.answerNotice(false);
    }

    Component.onCompleted: dialog.follow()

    Connections {
        target: Offline

        function onNoticeSourceChanged() {
            dialog.follow();
        }
    }

    // The source's own words.
    Label {
        textFormat: Text.PlainText
        Layout.fillWidth: true
        text: Offline.noticeWords
        color: Theme.text
        wrapMode: Text.WordWrap
    }

    Label {
        textFormat: Text.PlainText
        Layout.fillWidth: true
        text: (Offline.noticeWaiting === 1 ? qsTr("1 song is waiting.") : qsTr("%L1 songs are waiting.").arg(Offline.noticeWaiting)) + " " + qsTr("After \u201cSave\u201d, songs from %1 are saved without this question.").arg(Offline.noticeName)
        color: Theme.textMuted
        wrapMode: Text.WordWrap
    }

    buttons: [
        PageButton {
            id: notNow

            text: qsTr("Not now")
            Accessible.description: qsTr("The songs are not saved")
            onClicked: dialog.answer(false)
        },
        PageButton {
            text: qsTr("Save")
            primary: true
            Accessible.name: qsTr("Save songs from %1").arg(Offline.noticeName)
            onClicked: dialog.answer(true)
        }
    ]
}
