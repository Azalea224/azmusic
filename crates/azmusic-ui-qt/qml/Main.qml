// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The main window.
//
// This is the milestone 0 placeholder: it proves that Rust and QML are wired
// together and that every colour and size comes from the `Theme` singleton. The
// real interface (search, library, player bar) replaces the body of this
// file in milestone 1.

import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

ApplicationWindow {
    id: window

    width: 1200
    height: 800
    minimumWidth: 400
    minimumHeight: 300
    visible: true
    title: App.name
    color: Theme.background

    // Start-up check for CI: see QUIT_AFTER_START_ENV in the Rust crate.
    Timer {
        interval: 250
        running: App.quitAfterStart
        onTriggered: Qt.quit()
    }

    font.pixelSize: Theme.baseSize

    // An empty family in the theme means "keep the system font".
    Binding {
        window.font.family: Theme.fontFamily
        when: Theme.fontFamily.length > 0
    }

    RowLayout {
        anchors.fill: parent
        spacing: 0

        // Sidebar placeholder.
        Rectangle {
            Layout.fillHeight: true
            Layout.preferredWidth: 220
            color: Theme.surface

            ColumnLayout {
                anchors.fill: parent
                anchors.margins: Theme.spacing * 2
                spacing: Theme.spacing

                Label {
                    text: App.name
                    color: Theme.text
                    font.pixelSize: Theme.baseSize * 1.6
                    font.weight: Font.DemiBold
                }

                Label {
                    text: qsTr("Version %1").arg(App.version)
                    color: Theme.textMuted
                }

                Item {
                    Layout.fillHeight: true
                }

                Button {
                    id: schemeButton

                    Layout.fillWidth: true
                    implicitHeight: Theme.baseSize * 2.6
                    text: Theme.dark ? qsTr("Use light theme") : qsTr("Use dark theme")
                    onClicked: Theme.useScheme(!Theme.dark)

                    contentItem: Label {
                        text: schemeButton.text
                        color: Theme.accentText
                        horizontalAlignment: Text.AlignHCenter
                        verticalAlignment: Text.AlignVCenter
                    }

                    background: Rectangle {
                        radius: Theme.radius
                        color: Theme.accent
                        opacity: schemeButton.down ? 0.8 : 1
                    }
                }
            }
        }

        Rectangle {
            Layout.fillHeight: true
            Layout.preferredWidth: 1
            color: Theme.border
        }

        // Main area placeholder.
        Item {
            Layout.fillWidth: true
            Layout.fillHeight: true

            ColumnLayout {
                anchors.centerIn: parent
                width: Math.min(parent.width - Theme.spacing * 6, 520)
                spacing: Theme.spacing * 2

                Label {
                    Layout.fillWidth: true
                    text: qsTr("The native rewrite has started")
                    color: Theme.text
                    font.pixelSize: Theme.baseSize * 2
                    font.weight: Font.DemiBold
                    wrapMode: Text.WordWrap
                }

                Label {
                    Layout.fillWidth: true
                    text: qsTr("This window is the foundation: a Rust core, a Qt Quick interface, and a theme that drives every colour you see. Search and playback arrive in the next milestone.")
                    color: Theme.textMuted
                    wrapMode: Text.WordWrap
                    lineHeight: 1.3
                }
            }
        }
    }
}
