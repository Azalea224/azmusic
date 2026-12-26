// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The left column: the app's name, the music source on show where there
// is more than one, the way to each main page, who is signed in, and the
// settings.

import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

Rectangle {
    id: sidebar

    // The page on show: "home", "explore", "search", "library", "queue"
    // or "settings". The queue has no entry of its own here.
    property string page: "home"

    // What the page a plugin fills is called ("Lyrics", or the plugin's
    // name), or nothing when no plugin shows one. `page` is "overlay"
    // while it is on show.
    property string overlayName: ""

    // Sent when the user picks a page.
    signal pageRequested(string name)
    // Sent when the user asks to sign in.
    signal signInRequested

    // The music sources that are switched on, from the `Sources`
    // singleton's JSON.
    readonly property var sources: {
        try {
            return JSON.parse(Sources.rows).filter(source => source.on === true);
        } catch (error) {
            return [];
        }
    }

    // A button as wide as the sidebar, with a border.
    component WideButton: Button {
        id: wide

        Layout.fillWidth: true
        implicitHeight: Theme.baseSize * 2.6
        Keys.onReturnPressed: wide.click()
        Keys.onEnterPressed: wide.click()

        contentItem: Label {
            textFormat: Text.PlainText
            text: wide.text
            color: Theme.text
            horizontalAlignment: Text.AlignHCenter
            verticalAlignment: Text.AlignVCenter
            elide: Text.ElideRight
        }

        background: Rectangle {
            radius: Theme.radius
            color: wide.down || wide.hovered ? Theme.surfaceRaised : "transparent"
            border.width: wide.visualFocus ? 2 : 1
            border.color: wide.visualFocus ? Theme.text : Theme.border
        }
    }

    color: Theme.surface

    // One entry of the page list.
    component PageEntry: ItemDelegate {
        id: entry

        // The page this entry opens.
        required property string name

        Layout.fillWidth: true
        implicitHeight: Theme.baseSize * 2.6
        leftPadding: Theme.spacing * 1.5
        rightPadding: Theme.spacing * 1.5
        highlighted: sidebar.page === entry.name
        // A stop for Tab, which a list's row is not by itself.
        focusPolicy: Qt.TabFocus
        Accessible.role: Accessible.PageTab
        onClicked: sidebar.pageRequested(entry.name)
        Keys.onReturnPressed: entry.click()
        Keys.onEnterPressed: entry.click()

        contentItem: Label {
            textFormat: Text.PlainText
            text: entry.text
            color: entry.highlighted ? Theme.text : Theme.textMuted
            verticalAlignment: Text.AlignVCenter
            elide: Text.ElideRight
        }

        background: Rectangle {
            radius: Theme.radius
            color: entry.highlighted || entry.hovered || entry.down ? Theme.surfaceRaised : "transparent"
            border.width: entry.visualFocus ? 2 : 0
            border.color: Theme.text
        }
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: Theme.spacing * 2
        spacing: Theme.spacing

        Label {
            textFormat: Text.PlainText
            text: App.name
            color: Theme.text
            font.pixelSize: Theme.baseSize * 1.6
            font.weight: Font.DemiBold
        }

        Label {
            textFormat: Text.PlainText
            text: qsTr("Version %1").arg(App.version)
            color: Theme.textMuted
            font.pixelSize: Theme.baseSize * 0.85
        }

        Item {
            Layout.preferredHeight: Theme.spacing * 2
        }

        // Which source the pages below are of, and the way to another.
        // With one source switched on there is nothing to pick.
        WideButton {
            id: sourceButton

            visible: sidebar.sources.length > 1
            text: Sources.currentName
            Accessible.name: qsTr("Music source: %1").arg(Sources.currentName)
            Accessible.description: qsTr("Shows another music source")
            onClicked: sourceMenu.popupFor(sourceButton)

            contentItem: RowLayout {
                spacing: Theme.spacing

                Label {
                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    Layout.leftMargin: Theme.spacing
                    text: sourceButton.text
                    color: Theme.text
                    font.weight: Font.DemiBold
                    verticalAlignment: Text.AlignVCenter
                    elide: Text.ElideRight
                }

                // A mark that this opens a list.
                Label {
                    textFormat: Text.PlainText
                    Layout.rightMargin: Theme.spacing
                    text: "\u25be"
                    color: Theme.textMuted
                    verticalAlignment: Text.AlignVCenter
                    Accessible.ignored: true
                }
            }

            ThemedMenu {
                id: sourceMenu

                width: sourceButton.width

                Repeater {
                    model: sidebar.sources

                    delegate: MenuItem {
                        id: sourceEntry

                        required property var modelData

                        readonly property bool current: sourceEntry.modelData.id === Sources.current

                        implicitHeight: Theme.baseSize * 2.4
                        leftPadding: Theme.spacing * 1.5
                        rightPadding: Theme.spacing * 1.5
                        text: sourceEntry.modelData.name
                        checkable: true
                        checked: sourceEntry.current
                        Accessible.name: sourceEntry.text
                        onTriggered: Sources.show(sourceEntry.modelData.id)

                        // No tick box: the mark is drawn below.
                        indicator: null

                        contentItem: RowLayout {
                            spacing: Theme.spacing

                            // The source on show is marked with a dot and
                            // heavier text, not by colour alone.
                            Item {
                                Layout.preferredWidth: Theme.spacing
                                Layout.preferredHeight: Theme.spacing

                                Rectangle {
                                    anchors.centerIn: parent
                                    visible: sourceEntry.current
                                    width: Theme.spacing * 0.75
                                    height: width
                                    radius: width / 2
                                    color: Theme.accent
                                }
                            }

                            Label {
                                textFormat: Text.PlainText
                                Layout.fillWidth: true
                                text: sourceEntry.text
                                color: Theme.text
                                font.weight: sourceEntry.current ? Font.DemiBold : Font.Normal
                                verticalAlignment: Text.AlignVCenter
                                elide: Text.ElideRight
                            }
                        }

                        background: Rectangle {
                            radius: Theme.radius / 2
                            color: sourceEntry.highlighted ? Theme.border : "transparent"
                        }
                    }
                }
            }
        }

        // A page the source on show does not have is left out.
        PageEntry {
            name: "home"
            text: qsTr("Home")
            visible: Sources.hasHome
        }

        PageEntry {
            name: "explore"
            text: qsTr("Explore")
            visible: Sources.hasExplore
        }

        PageEntry {
            name: "search"
            text: qsTr("Search")
            visible: Sources.hasSearch
        }

        PageEntry {
            name: "library"
            text: qsTr("Library")
            visible: Sources.hasLibrary
        }

        // The queue has no entry here: its button is in the player bar,
        // beside what plays.

        // The page of what a plugin shows over the others, lyrics for
        // one, while it shows anything: the way to it from any page.
        PageEntry {
            name: "overlay"
            text: sidebar.overlayName
            visible: sidebar.overlayName.length > 0
        }

        // What plugins show here, each under its name, in the room left
        // between the pages and the account. It scrolls when plugins ask
        // for more than that, so the entries under it stay in reach.
        Flickable {
            id: pluginPanel

            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.topMargin: Theme.spacing
            contentWidth: width
            contentHeight: pluginWidgets.implicitHeight
            clip: true
            boundsBehavior: Flickable.StopAtBounds
            interactive: contentHeight > height

            ScrollBar.vertical: ScrollBar {
                policy: ScrollBar.AsNeeded
            }

            WheelScroll {
                view: pluginPanel
            }

            PluginWidgets {
                id: pluginWidgets

                width: pluginPanel.width
                json: Plugins.sidebar
                named: true
            }
        }

        // A newer azmusic is out, or in place and waiting for a restart.
        WideButton {
            visible: Updates.state === "available" || Updates.state === "ready"
            text: Updates.state === "ready" ? qsTr("Restart to update") : qsTr("Update to %1").arg(Updates.version)
            onClicked: sidebar.pageRequested("settings")
        }

        // How far the saving of songs to play offline is, while any are
        // being saved, with the way to give it up. It takes its room
        // from what plugins show above it, so nothing else moves.
        ColumnLayout {
            Layout.fillWidth: true
            visible: Offline.busy
            spacing: Theme.spacing / 2

            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                text: Offline.progress
                color: Theme.textMuted
                font.pixelSize: Theme.baseSize * 0.85
                wrapMode: Text.WordWrap
                maximumLineCount: 3
                elide: Text.ElideRight
                Accessible.name: Offline.progress
            }

            WideButton {
                text: qsTr("Cancel")
                Accessible.name: qsTr("Cancel saving songs")
                Accessible.description: qsTr("The songs saved so far stay saved")
                onClicked: Offline.cancel()
            }
        }

        // Who is signed in, and beside it the way out. Left out for a
        // service without accounts.
        RowLayout {
            Layout.fillWidth: true
            visible: Account.available && Account.state !== "out"
            spacing: Theme.spacing / 2

            ColumnLayout {
                Layout.fillWidth: true
                spacing: Theme.spacing / 2

                Label {
                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    text: Account.state === "expired" ? qsTr("Your sign-in is no longer accepted") : qsTr("Signed in as")
                    color: Account.state === "expired" ? Theme.danger : Theme.textMuted
                    font.pixelSize: Theme.baseSize * 0.85
                    wrapMode: Text.WordWrap
                }

                Label {
                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    visible: Account.state === "in"
                    text: Account.name
                    color: Theme.text
                    elide: Text.ElideRight
                }
            }

            TransportButton {
                id: signOut

                readonly property string says: Account.state === "expired" ? qsTr("Forget the sign-in") : qsTr("Sign out")

                Layout.alignment: Qt.AlignVCenter
                glyph: "sign-out"
                subtle: true
                Accessible.name: signOut.says
                ToolTip.visible: signOut.hovered || signOut.visualFocus
                ToolTip.delay: 600
                ToolTip.text: signOut.says
                onClicked: Account.signOut()
            }
        }

        WideButton {
            visible: Account.available && Account.state !== "in"
            text: Account.state === "expired" ? qsTr("Sign in again") : qsTr("Sign in")
            onClicked: sidebar.signInRequested()
        }

        PageEntry {
            name: "settings"
            text: qsTr("Settings")
        }
    }
}
