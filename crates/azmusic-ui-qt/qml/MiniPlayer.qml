// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The mini player: a small window that asks to stay above the others,
// with what is playing, the three buttons that matter and a slider for
// where in the track it is, and beside the title the line being sung,
// where the user wants that over the other pages too. What goes wrong is
// said here as well, since the main window is hidden while this one is
// open.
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

    readonly property bool failed: Player.error.length > 0

    // Sent when the user wants the main window back: from the button, the
    // shortcut, or by closing this window.
    signal restoreRequested
    // Sent when the user asks to quit, with Ctrl+Q.
    signal quitRequested

    width: Theme.baseSize * 27
    height: Theme.baseSize * 8.5
    minimumWidth: Theme.baseSize * 20
    minimumHeight: Theme.baseSize * 8.5
    // A desktop that tiles its windows makes it as large as it likes: see
    // `block`.
    maximumHeight: Theme.baseSize * 14
    visible: false
    flags: Qt.Window | Qt.WindowStaysOnTopHint
    // Not a dialog of the main window, which is hidden meanwhile.
    transientParent: null
    title: Player.hasTrack ? qsTr("%1 - %2").arg(Player.title).arg(App.name) : App.name
    color: Theme.surface
    font.pixelSize: Theme.baseSize
    // As in the main window: for the words a button shows.
    palette.toolTipBase: Theme.surfaceRaised
    palette.toolTipText: Theme.text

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

    // Everything but the slider, which is right under it. Together they
    // fill a window of the size it is made for, and stay in the middle of
    // one that is far larger.
    RowLayout {
        id: block

        readonly property real roomHigh: mini.height - seek.height
        readonly property bool loose: block.roomHigh > Theme.baseSize * 14 || mini.width > Theme.baseSize * 56

        x: Math.round((mini.width - block.width) / 2)
        y: Math.round((block.roomHigh - block.height) / 2)
        width: Math.min(mini.width, Theme.baseSize * 56)
        height: Math.min(block.roomHigh, Theme.baseSize * 14)
        spacing: 0

        CoverArt {
            // As high as the block, and no wider than leaves the buttons
            // their room: a window can be narrow and high.
            Layout.fillHeight: true
            Layout.maximumHeight: block.width - controls.least - Theme.spacing * 1.75
            Layout.alignment: Qt.AlignTop
            Layout.preferredWidth: height
            // In a narrow window it gives way to words that matter more.
            visible: !mini.failed || block.width >= Theme.baseSize * 34
            radius: block.loose ? Theme.radius : 0
            // Read at another size than the player bar's, it is a request
            // of its own: only while there is somebody to see it.
            source: mini.visible ? Player.art : ""
            // As large as the block lets it get, or it would be asked for
            // again for every pixel the window is drawn wider.
            read: Math.ceil(Theme.baseSize * 14 * Math.max(1, Screen.devicePixelRatio))
            glyph: "music"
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
            // is wide enough for both. What went wrong takes the place of
            // the lyrics, and of the names too where there is no more room.
            RowLayout {
                id: above

                // Whether the lyrics have their place: they are on, and
                // the title keeps a readable width beside them.
                readonly property bool shared: (mini.lyricsOn || mini.failed) && Player.hasTrack && above.width >= Theme.baseSize * (mini.failed ? 30 : 16)

                Layout.fillWidth: true
                Layout.fillHeight: true
                spacing: Theme.spacing * 1.5

                ColumnLayout {
                    id: names

                    visible: !mini.failed || above.shared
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
                        font.pixelSize: Sizes.small
                    }

                    Item {
                        Layout.fillHeight: true
                    }
                }

                MiniLyrics {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    visible: above.shared && !mini.failed
                    words: mini.words
                    highlighted: mini.highlighted
                    note: mini.note
                    scrolling: Theme.floatingLyrics === "scroll"
                }

                RowLayout {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    visible: mini.failed
                    spacing: Theme.spacing / 2

                    Label {
                        id: trouble

                        textFormat: Text.PlainText
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        text: Player.error
                        color: Theme.danger
                        font.pixelSize: Sizes.small
                        verticalAlignment: Text.AlignVCenter
                        wrapMode: Text.WordWrap
                        elide: Text.ElideRight
                        Accessible.role: Accessible.AlertMessage
                        Accessible.name: Player.error

                        // The whole of it, where it is cut short.
                        ToolTip.visible: trouble.truncated && whole.hovered
                        ToolTip.delay: 600
                        ToolTip.text: Player.error

                        HoverHandler {
                            id: whole
                        }
                    }

                    IconButton {
                        id: dismiss

                        glyph: "remove"
                        subtle: true
                        // The button goes with what it dismisses, and the
                        // keyboard would be left with it out of sight.
                        onClicked: {
                            if (dismiss.activeFocus)
                                back.forceActiveFocus(dismiss.focusReason);
                            Player.dismissError();
                        }
                        says: qsTr("Dismiss")
                    }
                }
            }

            RowLayout {
                id: controls

                // What the four buttons need.
                readonly property real least: Sizes.control * 3 + Theme.baseSize * 3 + controls.spacing * 4

                Layout.fillWidth: true
                spacing: Theme.spacing / 2

                IconButton {
                    glyph: "previous"
                    enabled: Player.hasTrack
                    onClicked: Player.previous()
                    says: qsTr("Previous")
                }

                IconButton {
                    glyph: Player.status === "playing" || Player.status === "loading" ? "pause" : "play"
                    primary: true
                    enabled: Player.hasTrack
                    onClicked: Player.toggle()
                    says: glyph === "pause" ? qsTr("Pause") : qsTr("Play")
                }

                IconButton {
                    glyph: "next"
                    enabled: Player.hasTrack
                    onClicked: Player.next()
                    says: qsTr("Next")
                }

                Label {
                    id: time

                    // Beside the four buttons, where there is room for it.
                    readonly property bool there: Player.hasTrack && (Player.duration > 0 || Player.live) && controls.width >= time.implicitWidth + controls.least

                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    horizontalAlignment: Text.AlignRight
                    visible: time.there
                    // A broadcast has no length to set beside the time.
                    text: Player.live ? qsTr("Live") : qsTr("%1 / %2").arg(Player.positionText).arg(Player.durationText)
                    color: Theme.textMuted
                    font.pixelSize: Theme.baseSize * 0.85
                }

                Item {
                    Layout.fillWidth: true
                    visible: !time.there
                }

                IconButton {
                    id: back

                    glyph: "window"
                    subtle: true
                    onClicked: mini.restoreRequested()
                    says: qsTr("Back to the full window")
                    tip: qsTr("Back to the full window (Ctrl+M)")
                }
            }
        }
    }

    // Where in the track it is, along the foot: a thin line, and all the
    // height of this to press.
    ThemedSlider {
        id: seek

        x: block.x
        y: block.y + block.height
        width: block.width
        height: Math.round(Theme.baseSize * 1.4)
        leftPadding: Theme.spacing
        rightPadding: Theme.spacing
        topPadding: 0
        bottomPadding: 0
        enabled: Player.hasTrack && Player.duration > 0
        from: 0
        to: Math.max(Player.duration, 1)
        // What Left and Right move it by, in seconds, as in the player bar.
        stepSize: 5
        Accessible.name: qsTr("Position")

        // Follows playback, except while it is held.
        Binding {
            seek.value: Player.live ? 0 : Player.position
            when: !seek.pressed
            restoreMode: Binding.RestoreNone
        }

        // The track it was taken hold of in: see the player bar's.
        property string heldIn: ""

        onPressedChanged: {
            if (seek.pressed)
                seek.heldIn = Player.trackId;
            else if (seek.heldIn === Player.trackId)
                Player.seek(seek.value);
        }
    }
}
