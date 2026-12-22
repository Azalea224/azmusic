// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// An album, an artist or a playlist: what it is at the top, then what it
// holds. The page itself is the `PageModel` singleton; this draws it.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

Item {
    id: page

    // Sent when the user asks to go back.
    signal backRequested

    // An album's tracks are numbered; everything else leads with a picture.
    readonly property bool numbered: PageModel.kind === "album"

    // The "back" button some mice have.
    TapHandler {
        acceptedButtons: Qt.BackButton
        onTapped: page.backRequested()
    }

    ListView {
        id: rows

        anchors.fill: parent
        clip: true
        model: PageModel
        reuseItems: true
        boundsBehavior: Flickable.StopAtBounds
        // How soon a glide after a touchpad swipe comes to rest.
        flickDeceleration: 3500
        Accessible.role: Accessible.List
        Accessible.name: PageModel.title

        header: ColumnLayout {
            width: rows.width
            spacing: 0

            TransportButton {
                Layout.topMargin: Theme.spacing * 2
                Layout.leftMargin: Theme.spacing * 2
                glyph: "back"
                subtle: true
                onClicked: page.backRequested()
                Accessible.name: qsTr("Back")
                ToolTip.visible: hovered
                ToolTip.delay: 600
                ToolTip.text: qsTr("Back")
            }

            RowLayout {
                Layout.fillWidth: true
                Layout.margins: Theme.spacing * 3
                Layout.topMargin: Theme.spacing
                spacing: Theme.spacing * 3

                CoverArt {
                    Layout.preferredWidth: Theme.baseSize * 11
                    Layout.preferredHeight: Theme.baseSize * 11
                    radius: Theme.radius
                    source: PageModel.art
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    Layout.alignment: Qt.AlignBottom
                    spacing: Theme.spacing

                    Label {
                        Layout.fillWidth: true
                        text: PageModel.title
                        color: Theme.text
                        wrapMode: Text.WordWrap
                        maximumLineCount: 3
                        elide: Text.ElideRight
                        font.pixelSize: Theme.baseSize * 2
                        font.weight: Font.Bold
                        Accessible.role: Accessible.Heading
                    }

                    Label {
                        Layout.fillWidth: true
                        visible: text.length > 0
                        text: PageModel.subtitle
                        color: Theme.textMuted
                        wrapMode: Text.WordWrap
                    }

                    RowLayout {
                        Layout.topMargin: Theme.spacing
                        visible: PageModel.playable
                        spacing: Theme.spacing

                        PageButton {
                            text: qsTr("Play")
                            primary: true
                            onClicked: PageModel.playAll(false)
                        }

                        PageButton {
                            text: qsTr("Shuffle")
                            onClicked: PageModel.playAll(true)
                        }

                        PageButton {
                            text: qsTr("Add to queue")
                            onClicked: PageModel.enqueueAll()
                        }
                    }
                }
            }

            Label {
                Layout.fillWidth: true
                Layout.leftMargin: Theme.spacing * 3
                Layout.rightMargin: Theme.spacing * 3
                Layout.bottomMargin: Theme.spacing * 2
                visible: text.length > 0
                wrapMode: Text.WordWrap
                color: PageModel.error.length > 0 ? Theme.danger : Theme.textMuted
                text: {
                    if (PageModel.error.length > 0)
                        return qsTr("This page could not be opened: %1").arg(PageModel.error);
                    if (PageModel.busy)
                        return qsTr("Loading...");
                    if (rows.count === 0 && PageModel.kind.length > 0)
                        return qsTr("There is nothing here.");
                    return "";
                }
            }

            PageButton {
                Layout.leftMargin: Theme.spacing * 3
                Layout.bottomMargin: Theme.spacing * 2
                visible: PageModel.error.length > 0
                text: qsTr("Try again")
                onClicked: PageModel.reload()
            }
        }

        section.property: "section"
        section.delegate: SectionHeading {}

        delegate: ItemRow {
            width: ListView.view.width
            showArt: !page.numbered
            current: kind === "track" && Player.hasTrack && Player.trackId === trackId
            onActivated: {
                if (kind === "track")
                    PageModel.play(index);
                else
                    PageModel.open(kind, pageId);
            }
            onMenuRequested: {
                rowMenu.row = index;
                rowMenu.artistId = artistId;
                rowMenu.albumId = albumId;
                rowMenu.popup();
            }
        }

        ScrollBar.vertical: ScrollBar {
            policy: ScrollBar.AsNeeded
        }

        WheelScroll {
            view: rows
        }
    }

    ThemedMenu {
        id: rowMenu

        // The row the menu was opened for, and the pages its track leads
        // to.
        property int row: -1
        property string artistId: ""
        property string albumId: ""

        Action {
            text: qsTr("Play next")
            onTriggered: PageModel.playNext(rowMenu.row)
        }

        Action {
            text: qsTr("Add to queue")
            onTriggered: PageModel.enqueue(rowMenu.row)
        }

        Action {
            text: qsTr("Start radio")
            onTriggered: PageModel.startRadio(rowMenu.row)
        }

        Action {
            text: qsTr("Go to artist")
            enabled: rowMenu.artistId.length > 0
            onTriggered: PageModel.open("artist", rowMenu.artistId)
        }

        Action {
            text: qsTr("Go to album")
            enabled: rowMenu.albumId.length > 0
            onTriggered: PageModel.open("album", rowMenu.albumId)
        }
    }
}
