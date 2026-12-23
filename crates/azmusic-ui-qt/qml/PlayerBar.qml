// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The bar along the bottom: what is playing, the transport buttons, the
// position slider, the speed, the volume, and the ways to the mini player
// and the queue.

import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

Rectangle {
    id: bar

    // Whether the queue page is on show, which the queue button reflects.
    property bool queueOpen: false

    // Sent when the user presses the queue button.
    signal queueToggled

    // Sent when the user asks for the mini player.
    signal miniRequested

    // Whether the comments are on show, which their button reflects.
    property bool commentsOpen: false

    // Sent when the user presses the comments button.
    signal commentsToggled

    // Whether the lyrics layer is open with its offer of the lyrics
    // plugin, which the switch standing in for that plugin's own reflects.
    property bool offerOpen: false

    // Sent when the user flips that switch.
    signal offerToggled

    // Sent when the user asks for the album or the artist of what is
    // playing: `kind` and `id` are what `PageModel.open` takes.
    signal pageRequested(string kind, string id)

    implicitHeight: content.implicitHeight + Theme.spacing * 3
    color: Theme.surface

    ColumnLayout {
        id: content

        anchors.fill: parent
        anchors.leftMargin: Theme.spacing * 3
        anchors.rightMargin: Theme.spacing * 3
        anchors.topMargin: Theme.spacing * 1.5
        anchors.bottomMargin: Theme.spacing * 1.5
        spacing: Theme.spacing

        // Shown when the core reports a problem, such as a track that
        // cannot be played.
        RowLayout {
            Layout.fillWidth: true
            visible: Player.error.length > 0
            spacing: Theme.spacing * 2

            Label {
                Layout.fillWidth: true
                text: Player.error
                color: Theme.danger
                wrapMode: Text.WordWrap
            }

            Button {
                id: dismiss

                text: qsTr("Dismiss")
                onClicked: Player.dismissError()

                contentItem: Label {
                    text: dismiss.text
                    color: Theme.text
                    horizontalAlignment: Text.AlignHCenter
                    verticalAlignment: Text.AlignVCenter
                }

                background: Rectangle {
                    radius: Theme.radius
                    color: dismiss.down || dismiss.hovered ? Theme.surfaceRaised : "transparent"
                    border.width: 1
                    border.color: Theme.border
                }
            }
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.spacing * 3

            // What is playing.
            RowLayout {
                Layout.fillWidth: true
                Layout.preferredWidth: 1
                spacing: Theme.spacing * 1.5

                CoverArt {
                    visible: Player.hasTrack && Player.art.length > 0
                    Layout.preferredWidth: Theme.baseSize * 3
                    Layout.preferredHeight: Theme.baseSize * 3
                    source: Player.art
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: Theme.spacing / 4

                    // The title leads to the album, the line under it to
                    // the artist, when the track says where they are.
                    Label {
                        Layout.fillWidth: true
                        text: Player.hasTrack ? Player.title : qsTr("Nothing playing")
                        color: Player.hasTrack ? Theme.text : Theme.textMuted
                        elide: Text.ElideRight
                        font.weight: Font.DemiBold
                        font.underline: titleArea.containsMouse && titleArea.enabled

                        MouseArea {
                            id: titleArea

                            anchors.fill: parent
                            enabled: Player.hasTrack && Player.albumId.length > 0
                            hoverEnabled: true
                            cursorShape: enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
                            onClicked: bar.pageRequested("album", Player.albumId)
                        }
                    }

                    Label {
                        Layout.fillWidth: true
                        visible: Player.hasTrack
                        text: Player.status === "loading" ? qsTr("Loading...") : Player.artists
                        color: Theme.textMuted
                        elide: Text.ElideRight
                        font.pixelSize: Theme.baseSize * 0.9
                        font.underline: artistArea.containsMouse && artistArea.enabled

                        MouseArea {
                            id: artistArea

                            anchors.fill: parent
                            enabled: Player.hasTrack && Player.artistId.length > 0 && Player.status !== "loading"
                            hoverEnabled: true
                            cursorShape: enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
                            onClicked: bar.pageRequested("artist", Player.artistId)
                        }
                    }
                }

                TransportButton {
                    visible: Account.state === "in" && Player.hasTrack
                    glyph: Player.liked ? "heart-filled" : "heart"
                    subtle: !Player.liked
                    onClicked: Account.rate(Player.trackId, !Player.liked)
                    Accessible.name: Player.liked ? qsTr("Remove from liked songs") : qsTr("Like")
                    ToolTip.visible: hovered
                    ToolTip.delay: 600
                    ToolTip.text: Accessible.name
                }
            }

            // Transport.
            RowLayout {
                spacing: Theme.spacing


                TransportButton {
                    glyph: "shuffle"
                    toggle: true
                    active: Player.shuffle
                    onClicked: Player.toggleShuffle()
                    Accessible.name: Player.shuffle ? qsTr("Shuffle: on") : qsTr("Shuffle: off")
                }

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

                TransportButton {
                    glyph: Player.repeat === "one" ? "repeat-one" : "repeat"
                    toggle: true
                    active: Player.repeat !== "off"
                    onClicked: Player.cycleRepeat()
                    Accessible.name: {
                        if (Player.repeat === "all")
                            return qsTr("Repeat: the whole queue");
                        if (Player.repeat === "one")
                            return qsTr("Repeat: this song");
                        return qsTr("Repeat: off");
                    }
                }
            }

            // Position.
            RowLayout {
                Layout.fillWidth: true
                Layout.preferredWidth: 1
                spacing: Theme.spacing * 1.5

                Label {
                    text: Player.positionText
                    color: Theme.textMuted
                    font.pixelSize: Theme.baseSize * 0.85
                }

                ThemedSlider {
                    id: seek

                    Layout.fillWidth: true
                    enabled: Player.hasTrack && Player.duration > 0
                    from: 0
                    to: Math.max(Player.duration, 1)
                    Accessible.name: qsTr("Position")

                    // Follow playback, except while the user is dragging.
                    Binding {
                        seek.value: Player.position
                        when: !seek.pressed
                    }

                    onPressedChanged: {
                        if (!pressed)
                            Player.seek(value);
                    }
                }

                Label {
                    text: Player.durationText
                    color: Theme.textMuted
                    font.pixelSize: Theme.baseSize * 0.85
                }
            }

            // Where the lyrics plugin puts its "Lyrics" switch once it
            // runs. Until then this one stands there, and opens the
            // lyrics layer with the offer to switch the plugin on. It
            // goes when the plugin runs or the offer is turned down.
            ThemedSwitch {
                id: lyricsOffer

                visible: Plugins.lyricsOffer.length > 0
                text: qsTr("Lyrics")
                Accessible.description: qsTr("Lyrics come from a plugin that is not switched on")
                onToggled: bar.offerToggled()

                Binding {
                    lyricsOffer.checked: bar.offerOpen
                }
            }

            // What plugins show in the player bar: a switch for the
            // lyrics, a sleep timer that is running.
            PluginWidgets {
                json: Plugins.playerBar
                inRow: true
            }

            // Speed, volume, the mini player and the queue.
            RowLayout {
                spacing: Theme.spacing

                Button {
                    id: speed

                    readonly property bool changed: Math.abs(Player.speed - 1) > 0.001

                    implicitHeight: Theme.baseSize * 2
                    implicitWidth: Math.max(implicitContentWidth + leftPadding + rightPadding, Theme.baseSize * 2.6)
                    leftPadding: Theme.spacing
                    rightPadding: Theme.spacing
                    text: speedMenu.written(Player.speed)
                    Accessible.name: qsTr("Playback speed: %1").arg(speed.text)
                    ToolTip.visible: hovered && !speedMenu.visible
                    ToolTip.delay: 600
                    ToolTip.text: qsTr("Playback speed")
                    onClicked: {
                        if (speedMenu.visible)
                            speedMenu.close();
                        else
                            speedMenu.open();
                    }

                    // Drawn in the accent colour, and heavier, while the
                    // speed is not the normal one.
                    contentItem: Label {
                        text: speed.text
                        color: speed.changed ? Theme.accent : Theme.textMuted
                        font.pixelSize: Theme.baseSize * 0.85
                        font.weight: speed.changed ? Font.DemiBold : Font.Normal
                        horizontalAlignment: Text.AlignHCenter
                        verticalAlignment: Text.AlignVCenter
                    }

                    background: Rectangle {
                        radius: Theme.radius
                        color: speed.down || speed.hovered || speedMenu.visible ? Theme.surfaceRaised : "transparent"
                        border.width: speed.visualFocus ? 2 : 1
                        border.color: speed.visualFocus ? Theme.text : Theme.border
                    }

                    // Opens upwards: the bar is at the bottom of the window.
                    SpeedMenu {
                        id: speedMenu

                        x: speed.width - width
                        y: -height - Theme.spacing / 2
                    }
                }

                // In a narrow window the slider goes first, then the
                // loudspeaker: the percentage does everything they do.
                VolumeControl {
                    showSlider: bar.width >= Theme.baseSize * 66
                    showIcon: bar.width >= Theme.baseSize * 54
                }

                TransportButton {
                    glyph: "mini"
                    subtle: true
                    onClicked: bar.miniRequested()
                    Accessible.name: qsTr("Mini player")
                    ToolTip.visible: hovered
                    ToolTip.delay: 600
                    ToolTip.text: qsTr("Mini player (Ctrl+M)")
                }

                // What listeners wrote under the track that is playing.
                // Not there for a service that has no comments.
                TransportButton {
                    visible: CommentsModel.available && (Player.hasTrack || bar.commentsOpen)
                    glyph: "comments"
                    toggle: true
                    active: bar.commentsOpen
                    onClicked: bar.commentsToggled()
                    Accessible.name: bar.commentsOpen ? qsTr("Hide the comments") : qsTr("Show the comments")
                    ToolTip.visible: hovered
                    ToolTip.delay: 600
                    ToolTip.text: qsTr("Comments")
                }

                TransportButton {
                    glyph: "queue"
                    toggle: true
                    active: bar.queueOpen
                    onClicked: bar.queueToggled()
                    Accessible.name: bar.queueOpen ? qsTr("Hide the queue") : qsTr("Show the queue")
                }
            }
        }
    }
}
