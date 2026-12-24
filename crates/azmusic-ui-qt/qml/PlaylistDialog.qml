// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The window for making a playlist, renaming one and deleting one.
//
// It only asks: what the user settles on goes to `Account`, which sends it
// to the core, and the window closes when the core says it was done. A
// failure is shown here and the window stays, so a title is not typed
// twice.
//
// A playlist kept on this computer alone (an offline playlist) has a
// title and nothing else: no description, and nobody else to see it or
// not. A new one is made by the list that holds the songs it starts
// with, which have to be handed over whole, or by `Offline` when it
// starts empty; the window closes at once, and a failure is told by the
// core as any other is.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

Popup {
    id: dialog

    // "new", "rename" or "delete".
    property string mode: "new"
    // The playlist to rename or delete, and its title as it is now.
    property string playlistId: ""
    property string playlistTitle: ""
    // A track to put in a new playlist; empty for none.
    property string trackId: ""
    // Who may see a new playlist: "private", "unlisted" or "public".
    property string privacy: "private"

    // Whether a new playlist is to be an offline one, and where what it
    // starts with comes from: "page", "search" or "queue" for the track
    // with `trackId`, which was on `row` of that list; "copy" for every
    // track of the open page; "empty" for nothing.
    property bool makesOffline: false
    property string origin: "empty"
    property int row: -1

    // Whether the playlist the window is about is an offline one.
    readonly property bool onThisComputer: dialog.mode === "new" ? dialog.makesOffline : Offline.sourceId.length > 0 && dialog.playlistId.split(":")[0] === Offline.sourceId

    readonly property bool titleGiven: title.text.trim().length > 0
    readonly property var privacies: [
        {
            "name": "private",
            "text": qsTr("Private"),
            "hint": qsTr("Only you can see it.")
        },
        {
            "name": "unlisted",
            "text": qsTr("Unlisted"),
            "hint": qsTr("Anyone with its link can see it.")
        },
        {
            "name": "public",
            "text": qsTr("Public"),
            "hint": qsTr("Anyone can find it and see it.")
        }
    ]

    // Asks for a new playlist, with a track to start it with or "".
    function openNew(trackId) {
        dialog.mode = "new";
        dialog.makesOffline = false;
        dialog.playlistId = "";
        dialog.playlistTitle = "";
        dialog.trackId = trackId;
        dialog.open();
    }

    // Asks for a new offline playlist. `origin`, `row` and `trackId` say
    // what it starts with, as above; `suggested` is a title to start
    // from, or "".
    function openOffline(origin, row, trackId, suggested) {
        dialog.mode = "new";
        dialog.makesOffline = true;
        dialog.origin = origin;
        dialog.row = row;
        dialog.playlistId = "";
        dialog.playlistTitle = suggested;
        dialog.trackId = trackId;
        dialog.open();
    }

    // Makes the offline playlist the window was opened for.
    function makeOffline() {
        if (dialog.origin === "page")
            PageModel.newOfflinePlaylist(dialog.row, dialog.trackId, title.text);
        else if (dialog.origin === "search")
            SearchModel.newOfflinePlaylist(dialog.row, dialog.trackId, title.text);
        else if (dialog.origin === "queue")
            QueueModel.newOfflinePlaylist(dialog.row, dialog.trackId, title.text);
        else if (dialog.origin === "copy")
            PageModel.copyToOffline(title.text);
        else
            Offline.createPlaylist(title.text);
        dialog.close();
    }

    // Asks for another title for a playlist.
    function openRename(id, currentTitle) {
        dialog.mode = "rename";
        dialog.playlistId = id;
        dialog.playlistTitle = currentTitle;
        dialog.trackId = "";
        dialog.open();
    }

    // Asks whether a playlist is to be deleted.
    function openDelete(id, currentTitle) {
        dialog.mode = "delete";
        dialog.playlistId = id;
        dialog.playlistTitle = currentTitle;
        dialog.trackId = "";
        dialog.open();
    }

    // Sends what the window holds, if it can be sent.
    function submit() {
        if (Account.playlistBusy)
            return;
        if (dialog.mode === "delete") {
            Account.deletePlaylist(dialog.playlistId);
            return;
        }
        if (!dialog.titleGiven)
            return;
        if (dialog.mode === "rename") {
            // The title it has already: nothing to ask the service for.
            if (title.text.trim() === dialog.playlistTitle)
                dialog.close();
            else
                Account.renamePlaylist(dialog.playlistId, title.text);
            return;
        }
        if (dialog.makesOffline)
            dialog.makeOffline();
        else
            Account.createPlaylist(title.text, description.text, dialog.privacy, dialog.trackId);
    }

    anchors.centerIn: Overlay.overlay
    width: Math.min(Theme.baseSize * 32, (Overlay.overlay ? Overlay.overlay.width : 640) - Theme.spacing * 6)
    modal: true
    focus: true
    padding: Theme.spacing * 3
    closePolicy: Account.playlistBusy ? Popup.NoAutoClose : Popup.CloseOnEscape | Popup.CloseOnPressOutside

    onAboutToShow: {
        Account.dismissPlaylistError();
        // A new offline playlist may come with a title to start from.
        title.text = dialog.mode === "rename" || (dialog.mode === "new" && dialog.makesOffline) ? dialog.playlistTitle : "";
        description.clear();
        dialog.privacy = "private";
        if (dialog.mode === "delete") {
            // The safe answer is the one Space and Enter give.
            cancel.forceActiveFocus(Qt.TabFocusReason);
        } else {
            title.forceActiveFocus();
            title.selectAll();
        }
    }

    Connections {
        target: Account

        function onPlaylistDone() {
            dialog.close();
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

    // A one-line field in the theme's colours.
    component Field: TextField {
        id: field

        Layout.fillWidth: true
        implicitHeight: Theme.baseSize * 2.8
        leftPadding: Theme.spacing * 1.5
        rightPadding: Theme.spacing * 1.5
        enabled: !Account.playlistBusy
        color: Theme.text
        placeholderTextColor: Theme.textMuted
        selectionColor: Theme.accent
        selectedTextColor: Theme.accentText
        onAccepted: dialog.submit()

        background: Rectangle {
            radius: Theme.radius
            color: Theme.background
            border.width: field.activeFocus ? 2 : 1
            border.color: field.activeFocus ? Theme.accent : Theme.border
        }
    }

    contentItem: ColumnLayout {
        spacing: Theme.spacing * 2

        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            text: dialog.mode === "new" ? (!dialog.makesOffline ? qsTr("New playlist") : dialog.origin === "copy" ? qsTr("Copy to an offline playlist") : qsTr("New offline playlist")) : dialog.mode === "rename" ? qsTr("Rename playlist") : qsTr("Delete this playlist?")
            color: Theme.text
            font.pixelSize: Theme.baseSize * 1.4
            font.weight: Font.DemiBold
            wrapMode: Text.WordWrap
            Accessible.role: Accessible.Heading
        }

        // Deleting: what goes, by name, and that it does not come back.
        Label {
            Layout.fillWidth: true
            visible: dialog.mode === "delete"
            text: dialog.onThisComputer ? qsTr("“%1” will be deleted from this computer, with the list of songs in it. The songs it lists stay saved. This cannot be undone.").arg(dialog.playlistTitle) : qsTr("“%1” will be deleted from your %2 library, with the list of songs in it. This cannot be undone.").arg(dialog.playlistTitle).arg(Account.service)
            color: Theme.text
            wrapMode: Text.WordWrap
            // A title is the user's own words, not markup.
            textFormat: Text.PlainText
        }

        Field {
            id: title

            visible: dialog.mode !== "delete"
            maximumLength: Account.playlistTitleLimit
            placeholderText: qsTr("Title")
            Accessible.name: qsTr("Playlist title")
        }

        Field {
            id: description

            visible: dialog.mode === "new" && !dialog.onThisComputer
            maximumLength: 5000
            placeholderText: qsTr("Description (optional)")
            Accessible.name: qsTr("Playlist description, optional")
        }

        ColumnLayout {
            Layout.fillWidth: true
            visible: dialog.mode === "new"
            spacing: Theme.spacing

            Flow {
                Layout.fillWidth: true
                visible: !dialog.onThisComputer
                spacing: Theme.spacing

                Repeater {
                    model: dialog.privacies

                    PageButton {
                        required property var modelData

                        text: modelData.text
                        primary: dialog.privacy === modelData.name
                        enabled: !Account.playlistBusy
                        onClicked: dialog.privacy = modelData.name
                        Accessible.role: Accessible.RadioButton
                        Accessible.name: qsTr("%1: %2").arg(modelData.text).arg(modelData.hint)
                        Accessible.checked: dialog.privacy === modelData.name
                    }
                }
            }

            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                // An offline playlist is nobody else's to see.
                text: dialog.onThisComputer ? qsTr("Kept on this computer only. It can hold songs from any of your music sources; the ones that can be saved are saved to play offline.") : (dialog.privacies.find(entry => entry.name === dialog.privacy) ?? dialog.privacies[0]).hint
                color: Theme.textMuted
                wrapMode: Text.WordWrap
            }

            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                visible: dialog.trackId.length > 0 || (dialog.makesOffline && dialog.origin === "copy")
                text: dialog.makesOffline && dialog.origin === "copy" ? qsTr("It starts with the songs of the page that is open.") : qsTr("The song you picked will be its first.")
                color: Theme.textMuted
                wrapMode: Text.WordWrap
            }
        }

        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            visible: text.length > 0
            text: {
                if (!Account.playlistBusy)
                    return Account.playlistError;
                return dialog.mode === "delete" ? qsTr("Deleting...") : qsTr("Saving...");
            }
            color: Account.playlistBusy ? Theme.textMuted : Theme.danger
            wrapMode: Text.WordWrap
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.spacing

            Item {
                Layout.fillWidth: true
            }

            PageButton {
                id: cancel

                text: qsTr("Cancel")
                enabled: !Account.playlistBusy
                onClicked: dialog.close()
            }

            PageButton {
                visible: dialog.mode !== "delete"
                text: dialog.mode === "new" ? qsTr("Create") : qsTr("Rename")
                primary: true
                enabled: !Account.playlistBusy && dialog.titleGiven
                onClicked: dialog.submit()
            }

            // Not the window's main action, and in the colour of a
            // warning: it is the one answer that cannot be taken back.
            PageButton {
                id: confirm

                visible: dialog.mode === "delete"
                text: qsTr("Delete playlist")
                enabled: !Account.playlistBusy
                onClicked: dialog.submit()

                contentItem: Label {
                    textFormat: Text.PlainText
                    text: confirm.text
                    color: Theme.danger
                    horizontalAlignment: Text.AlignHCenter
                    verticalAlignment: Text.AlignVCenter
                    font.weight: Font.DemiBold
                }
            }
        }
    }
}
