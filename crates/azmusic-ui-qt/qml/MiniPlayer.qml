// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The mini player: a small window that asks to stay above the others,
// with what is playing, the three buttons that matter and how far the
// track has got. The main window is hidden while this one is open.
//
// Staying on top is asked of the desktop. X11 window managers do it;
// under Wayland it is the compositor's to decide, and most do not.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

ApplicationWindow {
    id: mini

    // Set once the application has been asked to quit: that close is a
    // close, not a wish for the main window.
    property bool quitting: false

    // Sent when the user wants the main window back: from the button, the
    // shortcut, or by closing this window.
    signal restoreRequested
    // Sent when the user asks to quit, with Ctrl+Q.
    signal quitRequested

    width: Theme.baseSize * 27
    height: Theme.baseSize * 7.5
    minimumWidth: Theme.baseSize * 20
    minimumHeight: Theme.baseSize * 7.5
    maximumHeight: Theme.baseSize * 12
    visible: false
    flags: Qt.Window | Qt.WindowStaysOnTopHint
    // Not a dialog of the main window, which is hidden meanwhile.
    transientParent: null
    title: Player.hasTrack ? qsTr("%1 - %2").arg(Player.title).arg(App.name) : App.name
    color: Theme.surface
    font.pixelSize: Theme.baseSize

    // An empty family in the theme means "keep the system font".
    Binding {
        mini.font.family: Theme.fontFamily
        when: Theme.fontFamily.length > 0
    }

    onClosing: close => {
        if (!mini.quitting && !App.quitAfterStart) {
            close.accepted = false;
            mini.restoreRequested();
        }
    }

    // The player's keys, as in the main window. The key that opens the
    // mini player leaves it.
    Shortcuts {
        pages: false
        onMiniRequested: mini.restoreRequested()
        onQuitRequested: mini.quitRequested()
    }

    RowLayout {
        anchors.fill: parent
        anchors.bottomMargin: progress.height
        spacing: 0

        CoverArt {
            Layout.fillHeight: true
            Layout.preferredWidth: height
            radius: 0
            source: Player.art
        }

        ColumnLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.leftMargin: Theme.spacing * 1.5
            Layout.rightMargin: Theme.spacing
            Layout.topMargin: Theme.spacing
            Layout.bottomMargin: Theme.spacing / 2
            spacing: Theme.spacing / 4

            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                text: Player.hasTrack ? Player.title : qsTr("Nothing playing")
                color: Player.hasTrack ? Theme.text : Theme.textMuted
                elide: Text.ElideRight
                font.weight: Font.DemiBold
            }

            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                text: !Player.hasTrack ? "" : Player.status === "loading" ? qsTr("Loading...") : Player.artists
                color: Theme.textMuted
                elide: Text.ElideRight
                font.pixelSize: Theme.baseSize * 0.9
            }

            Item {
                Layout.fillHeight: true
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Theme.spacing / 2

                TransportButton {
                    glyph: "previous"
                    enabled: Player.hasTrack
                    onClicked: Player.previous()
                    Accessible.name: qsTr("Previous")
                }

                TransportButton {
                    glyph: Player.status === "playing" || Player.status === "loading" ? "pause" : "play"
                    primary: true
                    enabled: Player.hasTrack
                    onClicked: Player.toggle()
                    Accessible.name: glyph === "pause" ? qsTr("Pause") : qsTr("Play")
                }

                TransportButton {
                    glyph: "next"
                    enabled: Player.hasTrack
                    onClicked: Player.next()
                    Accessible.name: qsTr("Next")
                }

                Label {
                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    horizontalAlignment: Text.AlignRight
                    visible: Player.hasTrack && Player.duration > 0
                    text: qsTr("%1 / %2").arg(Player.positionText).arg(Player.durationText)
                    color: Theme.textMuted
                    elide: Text.ElideLeft
                    font.pixelSize: Theme.baseSize * 0.85
                }

                Item {
                    Layout.fillWidth: true
                    visible: !(Player.hasTrack && Player.duration > 0)
                }

                TransportButton {
                    glyph: "window"
                    subtle: true
                    onClicked: mini.restoreRequested()
                    Accessible.name: qsTr("Back to the full window")
                    ToolTip.visible: hovered
                    ToolTip.delay: 600
                    ToolTip.text: qsTr("Back to the full window (Ctrl+M)")
                }
            }
        }
    }

    // How far the track has got, along the bottom edge.
    Rectangle {
        id: progress

        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        height: Math.max(3, Theme.spacing / 2)
        color: Theme.border

        Rectangle {
            width: Player.duration > 0 ? parent.width * Math.min(1, Player.position / Player.duration) : 0
            height: parent.height
            color: Theme.accent
        }
    }
}
