// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The play queue: what is playing, what comes after it, and whether the
// queue carries on with similar tracks when it runs out.
//
// A song is moved by dragging its row with the mouse, or with Alt+Up and
// Alt+Down, or from its menu. Which row is being dragged is the model's
// to know (`QueueModel.dragRow`): the queue changes while music plays, and
// the model keeps the drag on the song it began with, or ends it if that
// song has gone. This page only works out where the pointer is.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

Item {
    id: page

    // Sent when a song's menu asks for a new offline playlist to put the
    // song in: where the song is ("queue"), its row, its id, and a title
    // to start from, which is empty.
    signal offlinePlaylistRequested(string origin, int row, string trackId, string title)

    // Gives the keyboard to the list, on the song that is playing.
    function takeFocus() {
        if (QueueModel.currentRow >= 0)
            list.currentIndex = QueueModel.currentRow;
        scroller.takeKeyboard();
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.topMargin: Theme.spacing * 3
        spacing: Theme.spacing * 2

        RowLayout {
            Layout.fillWidth: true
            Layout.leftMargin: Theme.spacing * 3
            Layout.rightMargin: Theme.spacing * 3
            spacing: Theme.spacing * 2

            ColumnLayout {
                Layout.fillWidth: true
                spacing: Theme.spacing / 4

                Label {
                    textFormat: Text.PlainText
                    text: qsTr("Queue")
                    color: Theme.text
                    font.pixelSize: Theme.baseSize * 1.6
                    font.weight: Font.DemiBold
                    Accessible.role: Accessible.Heading
                }

                Label {
                    textFormat: Text.PlainText
                    color: Theme.textMuted
                    font.pixelSize: Theme.baseSize * 0.9
                    text: {
                        if (QueueModel.length === 0)
                            return qsTr("Empty");
                        if (QueueModel.length === 1)
                            return qsTr("1 song");
                        return qsTr("%L1 songs").arg(QueueModel.length);
                    }
                }
            }

            ThemedSwitch {
                id: autoplay

                text: qsTr("Autoplay")
                Accessible.description: qsTr("When the queue ends, carry on with similar songs")
                onToggled: QueueModel.changeAutoplay(checked)

                // Follow the setting, which the click above changes by way
                // of the core.
                Binding {
                    autoplay.checked: QueueModel.autoplay
                }
            }

            Button {
                id: clear

                implicitHeight: Theme.baseSize * 2.4
                leftPadding: Theme.spacing * 2
                rightPadding: Theme.spacing * 2
                enabled: QueueModel.length > 0
                opacity: enabled ? 1 : 0.5
                text: qsTr("Clear")
                Accessible.name: qsTr("Clear the queue")
                onClicked: QueueModel.clear()
                Keys.onReturnPressed: clear.click()
                Keys.onEnterPressed: clear.click()

                contentItem: Label {
                    textFormat: Text.PlainText
                    text: clear.text
                    color: Theme.text
                    horizontalAlignment: Text.AlignHCenter
                    verticalAlignment: Text.AlignVCenter
                }

                background: Rectangle {
                    radius: Theme.radius
                    color: clear.down || clear.hovered ? Theme.surfaceRaised : "transparent"
                    border.width: clear.visualFocus ? 2 : 1
                    border.color: clear.visualFocus ? Theme.text : Theme.border
                }
            }
        }

        ListView {
            id: list

            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            // Until the page has been shown once the list has no height,
            // and a list with rows and no room for one builds them and
            // lets them go again at every frame: the whole window was
            // redrawn at the screen's rate for as long as songs were
            // queued. So it is given its rows once it has room.
            property bool placed: false
            onHeightChanged: {
                if (list.height > 0)
                    list.placed = true;
            }
            onPlacedChanged: Qt.callLater(list.showCurrent)
            model: list.placed ? QueueModel : null
            reuseItems: true
            boundsBehavior: Flickable.StopAtBounds
            // How soon a glide after a touchpad swipe comes to rest.
            flickDeceleration: 3500
            Accessible.role: Accessible.List
            Accessible.name: qsTr("Queue")
            // The row the keyboard is on is brought into view at once.
            highlightMoveDuration: 0
            // The mouse drags a row, so it does not drag the list as
            // well. A wheel, a touchpad and a finger on a screen move the
            // list as before. The arrow keys would otherwise go the way
            // of `interactive`.
            interactive: !press.active
            keyNavigationEnabled: true

            // The title of the song being dragged.
            property string dragTitle: ""

            // The row the dragged song would go in front of if it were
            // let go now, or the number of rows for the end.
            property int gap: -1

            // Whether letting go there would move the song at all.
            readonly property bool wouldMove: QueueModel.dragRow >= 0 && list.gap >= 0 && list.gap !== QueueModel.dragRow && list.gap !== QueueModel.dragRow + 1

            // Set when a drag was taken away rather than let go: the
            // page went out of sight under it, say.
            property bool dragLost: false

            // Where the pointer of the drag is, or was pressed, in the
            // list as it is on the screen. The handler itself counts in
            // the list's contents, which scroll under a pointer that is
            // keeping still.
            function pointer() {
                return list.mapFromItem(null, reorder.centroid.scenePosition);
            }

            function pressed() {
                return list.mapFromItem(null, reorder.centroid.scenePressPosition);
            }

            // Works out `gap` from where the pointer is.
            function aim() {
                if (!reorder.active)
                    return;
                const y = Math.max(0, Math.min(list.height, list.pointer().y)) + list.contentY;
                const row = list.indexAt(list.width / 2, y);
                const item = row >= 0 ? list.itemAtIndex(row) : null;
                if (!item)
                    list.gap = y <= list.originY ? 0 : list.count;
                else
                    list.gap = y > item.y + item.height / 2 ? row + 1 : row;
            }

            // Brings the track that is playing into view. Not under a
            // drag: the list would move away from the pointer.
            function showCurrent() {
                if (list.placed && QueueModel.currentRow >= 0 && !reorder.active)
                    list.positionViewAtIndex(QueueModel.currentRow, ListView.Contain);
            }

            // The drag is over: move the song, unless the drag was lost.
            function settle() {
                if (list.dragLost)
                    QueueModel.cancelDrag();
                else
                    QueueModel.dropBefore(list.gap);
                list.dragLost = false;
                list.gap = -1;
            }

            delegate: TrackRow {
                id: queued

                // How the song stands with being saved to play offline.
                required property string saved

                savedMark: queued.saved
                savedWhy: queued.saved === "failed" ? Offline.failureOf(QueueModel.trackId(index)) : ""
                width: ListView.view.width
                current: index === QueueModel.currentRow
                movable: true
                opacity: index === QueueModel.dragRow ? 0.4 : 1
                onActivated: QueueModel.play(index)
                onMenuRequested: byKey => {
                    rowMenu.row = index;
                    rowMenu.popupFor(byKey ? queued : null);
                }
                onMoveRequested: by => QueueModel.moveRow(index, index + by)
                onRemoveRequested: QueueModel.remove(index)
            }

            ScrollBar.vertical: ScrollBar {
                id: bar

                policy: ScrollBar.AsNeeded
            }

            WheelScroll {
                id: scroller

                view: list
            }

            // Whether a mouse button is down over the list.
            PointHandler {
                id: press

                target: null
                acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad
                acceptedButtons: Qt.LeftButton
            }

            // Dragging a row. Until the pointer has travelled a little
            // this only watches, so a click on a row is still a click;
            // then it takes the press away from the row.
            DragHandler {
                id: reorder

                target: null
                acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad
                acceptedButtons: Qt.LeftButton
                grabPermissions: PointerHandler.CanTakeOverFromAnything
                // The scroll bar is dragged too, and is not a row.
                enabled: !bar.hovered && !bar.pressed

                onActiveChanged: {
                    if (reorder.active) {
                        const at = list.pressed();
                        const row = list.indexAt(at.x + list.contentX, at.y + list.contentY);
                        const item = row >= 0 ? list.itemAtIndex(row) : null;
                        list.dragTitle = item ? item.title : "";
                        list.dragLost = false;
                        QueueModel.beginDrag(row);
                        list.aim();
                    } else {
                        // Once Qt has said whether the drag was let go or
                        // taken away, which it does around this moment.
                        Qt.callLater(list.settle);
                    }
                }
                onCentroidChanged: list.aim()
                onGrabChanged: (transition, point) => {
                    if (transition === PointerDevice.CancelGrabExclusive)
                        list.dragLost = true;
                }
            }

            // Near the top or the bottom edge a drag scrolls the list,
            // faster the nearer the edge.
            Timer {
                interval: 16
                repeat: true
                running: reorder.active && QueueModel.dragRow >= 0
                onTriggered: {
                    const edge = Theme.baseSize * 3;
                    const y = list.pointer().y;
                    const over = y < edge ? y - edge : y > list.height - edge ? y - (list.height - edge) : 0;
                    if (over === 0)
                        return;
                    const to = scroller.clamped(list.contentY + Math.max(-1, Math.min(1, over / edge)) * Theme.baseSize * 1.5);
                    if (to !== list.contentY) {
                        list.contentY = to;
                        list.aim();
                    }
                }
            }

            // Where the dragged song will land: a line between two rows,
            // which scrolls with them.
            Rectangle {
                readonly property Item under: list.wouldMove ? list.itemAtIndex(Math.min(list.gap, list.count - 1)) : null

                parent: list.contentItem
                visible: under !== null
                z: 3
                x: Theme.spacing * 2
                y: under ? (list.gap < list.count ? under.y : under.y + under.height) - height / 2 : 0
                width: list.width - Theme.spacing * 4
                height: 3
                radius: height / 2
                color: Theme.accent
            }

            // The song being dragged, beside the pointer.
            Rectangle {
                parent: list
                visible: reorder.active && QueueModel.dragRow >= 0
                z: 4
                x: Math.max(0, Math.min(list.width - width, list.pointer().x + Theme.spacing * 2))
                y: Math.max(0, Math.min(list.height - height, list.pointer().y - height / 2))
                width: Math.min(carried.implicitWidth, list.width / 2)
                height: Theme.baseSize * 2.4
                radius: Theme.radius
                color: Theme.surfaceRaised
                border.width: 1
                border.color: Theme.accent

                Label {
                    textFormat: Text.PlainText
                    id: carried

                    anchors.fill: parent
                    leftPadding: Theme.spacing * 1.5
                    rightPadding: Theme.spacing * 1.5
                    text: list.dragTitle
                    color: Theme.text
                    elide: Text.ElideRight
                    verticalAlignment: Text.AlignVCenter
                }
            }

            // Keep the track that is playing in view as the queue moves on.
            Connections {
                target: QueueModel

                function onCurrentRowChanged() {
                    list.showCurrent();
                }

                // The row menu's entries go by the row's number: it is put
                // away when the rows are no longer the ones it was opened
                // over. Songs added after its row change nothing.
                function onModelReset() {
                    rowMenu.close();
                }

                // The rows changed places under a drag: the gap the
                // pointer is over has another number now.
                function onRowsMoved() {
                    rowMenu.close();
                    Qt.callLater(list.aim);
                }

                function onRowsInserted(parent, first, last) {
                    if (first <= rowMenu.row)
                        rowMenu.close();
                    Qt.callLater(list.aim);
                }

                function onRowsRemoved() {
                    rowMenu.close();
                    Qt.callLater(list.aim);
                }
            }

            Label {
                textFormat: Text.PlainText
                anchors.centerIn: parent
                width: Math.min(parent.width - Theme.spacing * 6, 420)
                visible: QueueModel.length === 0
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.WordWrap
                color: Theme.textMuted
                text: qsTr("Nothing is queued. Search for a song and play it, or add songs from their menus.")
            }
        }
    }

    ThemedMenu {
        id: rowMenu

        // The row the menu was opened for.
        property int row: -1
        // The address of that row's song at its service, for sharing;
        // empty for a song that has none.
        property string shareLink: ""
        // The id of that row's song, how the song stands with being
        // saved to play offline, and whether its source can save it: all
        // as they were when the menu opened.
        property string trackId: ""
        property string saveWord: "no"
        property bool canSave: false

        // What puts the link on the clipboard: a property and not a
        // child, or the menu would list it as an entry.
        property LinkClipboard linkClipboard: LinkClipboard {
            id: clipboard
        }

        // The offline playlists the song can be added to: a property
        // for the same reason.
        property OfflinePlaylistMenu offlinePlaylistMenu: OfflinePlaylistMenu {
            id: offlinePlaylists

            onNewRequested: page.offlinePlaylistRequested("queue", rowMenu.row, rowMenu.trackId, "")
            onPicked: playlistId => QueueModel.addRowToOffline(rowMenu.row, rowMenu.trackId, playlistId)
        }

        onAboutToShow: {
            rowMenu.trackId = QueueModel.trackId(rowMenu.row);
            rowMenu.shareLink = Sources.trackLink(rowMenu.trackId);
            rowMenu.saveWord = Offline.available ? Offline.stateOf(rowMenu.trackId) : "no";
            rowMenu.canSave = Offline.available && Sources.canSave(rowMenu.trackId);
        }

        Action {
            text: qsTr("Play now")
            onTriggered: QueueModel.play(rowMenu.row)
        }

        Action {
            text: qsTr("Play next")
            // Behind the song that is playing, wherever this one is now.
            enabled: rowMenu.row !== QueueModel.currentRow && rowMenu.row !== QueueModel.currentRow + 1
            onTriggered: QueueModel.moveRow(rowMenu.row, rowMenu.row > QueueModel.currentRow ? QueueModel.currentRow + 1 : QueueModel.currentRow)
        }

        // These two are also Alt+Up and Alt+Down on the row.
        Action {
            text: qsTr("Move up")
            enabled: rowMenu.row > 0
            onTriggered: QueueModel.moveRow(rowMenu.row, rowMenu.row - 1)
        }

        Action {
            text: qsTr("Move down")
            enabled: rowMenu.row >= 0 && rowMenu.row < QueueModel.length - 1
            onTriggered: QueueModel.moveRow(rowMenu.row, rowMenu.row + 1)
        }

        Action {
            text: qsTr("Share: copy link")
            enabled: rowMenu.shareLink.length > 0
            onTriggered: clipboard.share(rowMenu.shareLink)
        }

        // Saving, as in every other song's menu. An entry that is not
        // shown is switched off as well, so the arrow keys pass it.
        ThemedMenuItem {
            readonly property bool offered: rowMenu.canSave && (rowMenu.saveWord === "no" || rowMenu.saveWord === "failed")

            visible: offered
            enabled: offered
            text: rowMenu.saveWord === "failed" ? qsTr("Try saving for offline again") : qsTr("Save for offline")
            onTriggered: QueueModel.saveRow(rowMenu.row)
        }

        ThemedMenuItem {
            readonly property bool offered: rowMenu.saveWord === "saved" || rowMenu.saveWord === "waiting" || rowMenu.saveWord === "saving" || (rowMenu.saveWord === "failed" && !rowMenu.canSave)

            visible: offered
            enabled: offered
            text: rowMenu.saveWord === "saved" ? qsTr("Remove saved copy") : rowMenu.saveWord === "failed" ? qsTr("Forget the failed save") : qsTr("Do not save for offline")
            onTriggered: Offline.removeSaved(rowMenu.trackId)
        }

        ThemedMenuItem {
            visible: Offline.available
            enabled: Offline.available
            text: qsTr("Add to offline playlist...")
            onTriggered: offlinePlaylists.follow(rowMenu)
        }

        Action {
            text: qsTr("Remove from queue")
            onTriggered: QueueModel.remove(rowMenu.row)
        }
    }
}
