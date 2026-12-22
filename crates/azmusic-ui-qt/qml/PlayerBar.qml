// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The bar along the bottom: what is playing, the transport buttons and the
// position slider.

import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

Rectangle {
    id: bar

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
            ColumnLayout {
                Layout.fillWidth: true
                Layout.preferredWidth: 1
                spacing: Theme.spacing / 4

                Label {
                    Layout.fillWidth: true
                    text: Player.hasTrack ? Player.title : qsTr("Nothing playing")
                    color: Player.hasTrack ? Theme.text : Theme.textMuted
                    elide: Text.ElideRight
                    font.weight: Font.DemiBold
                }

                Label {
                    Layout.fillWidth: true
                    visible: Player.hasTrack
                    text: Player.status === "loading" ? qsTr("Loading...") : Player.artists
                    color: Theme.textMuted
                    elide: Text.ElideRight
                    font.pixelSize: Theme.baseSize * 0.9
                }
            }

            // Transport.
            RowLayout {
                spacing: Theme.spacing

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

                Slider {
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

                    background: Rectangle {
                        x: seek.leftPadding
                        y: seek.topPadding + seek.availableHeight / 2 - height / 2
                        width: seek.availableWidth
                        height: Theme.spacing / 2
                        radius: height / 2
                        color: Theme.border

                        Rectangle {
                            width: seek.visualPosition * parent.width
                            height: parent.height
                            radius: parent.radius
                            color: Theme.accent
                        }
                    }

                    handle: Rectangle {
                        x: seek.leftPadding + seek.visualPosition * (seek.availableWidth - width)
                        y: seek.topPadding + seek.availableHeight / 2 - height / 2
                        width: Theme.spacing * 1.5
                        height: width
                        radius: width / 2
                        color: Theme.text
                        visible: seek.enabled && (seek.hovered || seek.pressed || seek.visualFocus)
                    }
                }

                Label {
                    text: Player.durationText
                    color: Theme.textMuted
                    font.pixelSize: Theme.baseSize * 0.85
                }
            }
        }
    }
}
