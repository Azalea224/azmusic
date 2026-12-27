// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The mini player: a small window that asks to stay above the others,
// with what is playing, the three buttons that matter and how far the
// track has got, and beside the title the line being sung while lyrics
// are on. The main window is hidden while this one is open.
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

    // The lyrics a plugin shows, as the main window has them: the lines,
    // which is being sung, and what the plugin says in words when none
    // is. `lyricsOn` is whether any of it is to be shown here.
    property var words: []
    property int highlighted: -1
    property string note: ""
    property bool lyricsOn: false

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

            // What is playing, and beside it the lyrics where the window
            // is wide enough for both.
            RowLayout {
                id: above

                // Whether the lyrics have their place: they are on, and
                // the title keeps a readable width beside them.
                readonly property bool shared: mini.lyricsOn && Player.hasTrack && above.width >= Theme.baseSize * 16

                Layout.fillWidth: true
                Layout.fillHeight: true
                spacing: Theme.spacing * 1.5

                ColumnLayout {
                    id: names

                    Layout.fillWidth: !above.shared
                    Layout.fillHeight: true
                    // Beside lyrics the names take what they need, and
                    // no more than a little under half.
                    Layout.preferredWidth: above.shared ? Math.min(Math.max(title.implicitWidth, artists.implicitWidth), above.width * 0.45) : -1
                    spacing: Theme.spacing / 4

                    Label {
                        id: title

                        textFormat: Text.PlainText
                        Layout.fillWidth: true
                        text: Player.hasTrack ? Player.title : qsTr("Nothing playing")
                        color: Player.hasTrack ? Theme.text : Theme.textMuted
                        elide: Text.ElideRight
                        font.weight: Font.DemiBold
                    }

                    Label {
                        id: artists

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
                }

                MiniLyrics {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    visible: above.shared
                    words: mini.words
                    highlighted: mini.highlighted
                    note: mini.note
                    scrolling: Theme.floatingLyrics === "scroll"
                }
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
                    visible: Player.hasTrack && (Player.duration > 0 || Player.live)
                    // A broadcast has no length to set beside the time.
                    text: Player.live ? qsTr("Live") : qsTr("%1 / %2").arg(Player.positionText).arg(Player.durationText)
                    color: Theme.textMuted
                    elide: Text.ElideLeft
                    font.pixelSize: Theme.baseSize * 0.85
                }

                Item {
                    Layout.fillWidth: true
                    visible: !(Player.hasTrack && (Player.duration > 0 || Player.live))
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
