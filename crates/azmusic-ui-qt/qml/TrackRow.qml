// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// One track in a list. The properties marked `required` are filled in from
// the model's roles of the same names.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

ItemDelegate {
    id: row

    required property int index
    required property string title
    required property string artists
    required property string duration
    required property bool explicit

    // Whether this is the track that is playing.
    property bool current: false

    // Whether the row leads with a picture instead of its place in the
    // list, and the picture's address.
    property bool showArt: false
    property string artSource: ""

    // Whether there is a menu of things to do with the row.
    property bool hasMenu: true

    // Whether the row has buttons for liking and disliking its track,
    // and whether the track is liked or disliked. It is never both.
    property bool canLike: false
    property bool isLiked: false
    property bool isDisliked: false

    // Sent when the user picks this track, by mouse or keyboard.
    signal activated
    // Sent when the user asks what else can be done with this track: the
    // button at the end of the row, a right click or the Menu key.
    signal menuRequested
    // Sent when the user presses the like button.
    signal likeToggled
    // Sent when the user presses the dislike button.
    signal dislikeToggled

    implicitHeight: Theme.baseSize * 4
    leftPadding: Theme.spacing * 3
    rightPadding: Theme.spacing * 2
    Accessible.name: row.current ? qsTr("%1 by %2, playing").arg(row.title).arg(row.artists) : qsTr("%1 by %2").arg(row.title).arg(row.artists)

    onClicked: row.activated()
    Keys.onMenuPressed: {
        if (row.hasMenu)
            row.menuRequested();
    }

    TapHandler {
        acceptedButtons: Qt.RightButton
        enabled: row.hasMenu
        onTapped: row.menuRequested()
    }

    background: Rectangle {
        color: row.down || row.hovered || row.visualFocus ? Theme.surfaceRaised : row.current ? Theme.surface : "transparent"
    }

    contentItem: RowLayout {
        spacing: Theme.spacing * 2

        CoverArt {
            visible: row.showArt
            Layout.preferredWidth: Theme.baseSize * 2.9
            Layout.preferredHeight: Theme.baseSize * 2.9
            source: row.showArt ? row.artSource : ""

            // The play mark goes over the picture of the track that is
            // playing.
            Rectangle {
                anchors.fill: parent
                visible: row.current
                color: Theme.background
                opacity: 0.6
            }

            TransportIcon {
                anchors.centerIn: parent
                visible: row.current
                width: Theme.baseSize * 1.3
                height: width
                glyph: "play"
                ink: Theme.accent
            }
        }

        // The position in the list, or a play mark on the track that is
        // playing.
        Item {
            visible: !row.showArt
            Layout.preferredWidth: Theme.baseSize * 3.5
            Layout.fillHeight: true

            Label {
                anchors.fill: parent
                visible: !row.current
                text: row.index + 1
                color: Theme.textMuted
                horizontalAlignment: Text.AlignRight
                verticalAlignment: Text.AlignVCenter
                font.pixelSize: Theme.baseSize * 0.9
            }

            TransportIcon {
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                visible: row.current
                width: Theme.baseSize * 1.6
                height: width
                glyph: "play"
                ink: Theme.accent
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: Theme.spacing / 4

            Label {
                Layout.fillWidth: true
                text: row.title
                color: Theme.text
                font.weight: row.current ? Font.DemiBold : Font.Normal
                elide: Text.ElideRight
                // A title in a right-to-left script stays in the column.
                horizontalAlignment: Text.AlignLeft
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Theme.spacing

                Label {
                    visible: row.explicit
                    leftPadding: Theme.spacing / 2
                    rightPadding: Theme.spacing / 2
                    text: qsTr("E")
                    color: Theme.textMuted
                    font.pixelSize: Theme.baseSize * 0.7
                    font.weight: Font.DemiBold
                    Accessible.name: qsTr("Explicit")

                    background: Rectangle {
                        radius: Theme.radius / 3
                        color: Theme.border
                    }
                }

                Label {
                    Layout.fillWidth: true
                    text: row.artists
                    color: Theme.textMuted
                    elide: Text.ElideRight
                    font.pixelSize: Theme.baseSize * 0.9
                }
            }
        }

        TransportButton {
            visible: row.canLike
            glyph: row.isLiked ? "heart-filled" : "heart"
            subtle: !row.isLiked
            implicitWidth: Theme.baseSize * 2.2
            onClicked: row.likeToggled()
            Accessible.name: row.isLiked ? qsTr("Remove %1 from liked songs").arg(row.title) : qsTr("Like %1").arg(row.title)
        }

        // Kept out of sight until the row is pointed at or the keyboard
        // reaches it, so a list is not a column of thumbs; a dislike that
        // is set always shows, since it is the way to take it back.
        TransportButton {
            id: dislike

            visible: row.canLike
            glyph: row.isDisliked ? "thumb-down-filled" : "thumb-down"
            subtle: !row.isDisliked
            implicitWidth: Theme.baseSize * 2.2
            opacity: row.isDisliked || row.hovered || dislike.hovered || dislike.visualFocus ? 1 : 0
            onClicked: row.dislikeToggled()
            Accessible.name: row.isDisliked ? qsTr("Remove dislike from %1").arg(row.title) : qsTr("Dislike %1").arg(row.title)
        }

        Label {
            text: row.duration
            color: Theme.textMuted
            font.pixelSize: Theme.baseSize * 0.9
        }

        TransportButton {
            glyph: "more"
            subtle: true
            implicitWidth: Theme.baseSize * 2.2
            // Kept in the layout when hidden, so lengths stay in a column.
            opacity: row.hasMenu ? 1 : 0
            enabled: row.hasMenu
            onClicked: row.menuRequested()
            Accessible.name: qsTr("More actions for %1").arg(row.title)
        }
    }
}
