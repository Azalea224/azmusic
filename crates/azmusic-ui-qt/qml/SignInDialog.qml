// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The window for signing in: it takes the cookies of a browser that is
// signed in to the service, as a file or pasted.
//
// azmusic never sees a password. The cookies go to `Account.signIn`, which
// hands them to the core; nothing here keeps them.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Dialogs
import QtQuick.Layouts
import io.github.azalea224.azmusic

Popup {
    id: dialog

    anchors.centerIn: Overlay.overlay
    width: Math.min(Theme.baseSize * 36, (Overlay.overlay ? Overlay.overlay.width : 640) - Theme.spacing * 6)
    modal: true
    focus: true
    padding: Theme.spacing * 3
    closePolicy: Account.busy ? Popup.NoAutoClose : Popup.CloseOnEscape | Popup.CloseOnPressOutside

    onAboutToShow: {
        Account.dismissError();
        given.clear();
        given.forceActiveFocus();
    }
    // What was typed or pasted is not kept once the window is gone.
    onClosed: given.clear()

    Connections {
        target: Account

        function onSignedIn() {
            dialog.close();
        }

        // The answer of the desktop's file chooser, which can come after
        // this window was closed.
        function onFileChosen(path) {
            if (dialog.opened)
                given.text = path;
        }

        // A desktop with no portal to ask: Qt's own chooser will do.
        function onChooserUnavailable() {
            if (dialog.opened)
                chooser.open();
        }
    }

    Overlay.modal: Rectangle {
        color: "#99000000"
    }

    background: Rectangle {
        radius: Theme.radius
        color: Theme.surface
        border.width: 1
        border.color: Theme.border
    }

    // Only used where the desktop has no file chooser of its own to ask:
    // see `Account.chooseFile`.
    FileDialog {
        id: chooser

        title: qsTr("Choose a cookies file")
        nameFilters: [qsTr("Cookies files (*.txt)"), qsTr("All files (*)")]
        // The file comes as an address, with spaces and the like escaped.
        onAccepted: given.text = decodeURIComponent(chooser.selectedFile.toString().replace(/^file:\/\//, ""))
    }

    contentItem: ColumnLayout {
        spacing: Theme.spacing * 2

        Label {
            Layout.fillWidth: true
            text: qsTr("Sign in to %1").arg(Account.service)
            color: Theme.text
            font.pixelSize: Theme.baseSize * 1.4
            font.weight: Font.DemiBold
            wrapMode: Text.WordWrap
            Accessible.role: Accessible.Heading
        }

        Label {
            Layout.fillWidth: true
            text: qsTr("%1 takes no password. Sign in to the service in your web browser, export the cookies it holds for the service as a cookies.txt file, and choose that file here. The cookies of a request, pasted, work too.").arg(App.name)
            color: Theme.textMuted
            wrapMode: Text.WordWrap
        }

        Label {
            Layout.fillWidth: true
            text: qsTr("The sign-in is kept in your desktop keyring, or in a file only you can read where there is no keyring, until you sign out.")
            color: Theme.textMuted
            wrapMode: Text.WordWrap
        }

        ScrollView {
            Layout.fillWidth: true
            Layout.preferredHeight: Theme.baseSize * 6

            TextArea {
                id: given

                enabled: !Account.busy
                color: Theme.text
                placeholderText: qsTr("The path of a cookies file, or the cookies themselves")
                placeholderTextColor: Theme.textMuted
                selectionColor: Theme.accent
                selectedTextColor: Theme.accentText
                wrapMode: TextEdit.WrapAnywhere
                // Cookies are not prose.
                inputMethodHints: Qt.ImhNoPredictiveText | Qt.ImhSensitiveData
                Accessible.name: qsTr("Cookies file or cookies")
                // Tab moves on, as in a one-line field.
                KeyNavigation.priority: KeyNavigation.BeforeItem
                KeyNavigation.tab: choose

                background: Rectangle {
                    radius: Theme.radius
                    color: Theme.background
                    border.width: given.activeFocus ? 2 : 1
                    border.color: given.activeFocus ? Theme.accent : Theme.border
                }
            }
        }

        Label {
            Layout.fillWidth: true
            visible: text.length > 0
            text: Account.busy ? qsTr("Signing in...") : Account.error
            color: Account.busy ? Theme.textMuted : Theme.danger
            wrapMode: Text.WordWrap
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.spacing

            PageButton {
                id: choose

                text: qsTr("Choose file...")
                enabled: !Account.busy && !Account.choosing
                onClicked: Account.chooseFile(qsTr("Choose a cookies file"), qsTr("Cookies files"), qsTr("All files"))
            }

            Item {
                Layout.fillWidth: true
            }

            PageButton {
                text: qsTr("Cancel")
                enabled: !Account.busy
                onClicked: dialog.close()
            }

            PageButton {
                text: qsTr("Sign in")
                primary: true
                enabled: !Account.busy && given.text.trim().length > 0
                onClicked: Account.signIn(given.text)
            }
        }
    }
}
