// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The left column: the app's name, the way to each main page, who is
// signed in, and the settings.

import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

Rectangle {
    id: sidebar

    // The page on show: "home", "explore", "search", "library", "queue"
    // or "settings".
    property string page: "home"

    // What the page a plugin fills is called ("Lyrics", or the plugin's
    // name), or nothing when no plugin shows one. `page` is "overlay"
    // while it is on show.
    property string overlayName: ""

    // Sent when the user picks a page.
    signal pageRequested(string name)
    // Sent when the user asks to sign in.
    signal signInRequested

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

        PageEntry {
            name: "home"
            text: qsTr("Home")
        }

        PageEntry {
            name: "explore"
            text: qsTr("Explore")
        }

        PageEntry {
            name: "search"
            text: qsTr("Search")
        }

        PageEntry {
            name: "library"
            text: qsTr("Library")
        }

        PageEntry {
            name: "queue"
            text: qsTr("Queue")
        }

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

        // Who is signed in. Left out for a service without accounts.
        ColumnLayout {
            Layout.fillWidth: true
            visible: Account.available
            spacing: Theme.spacing / 2

            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                visible: Account.state !== "out"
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

        WideButton {
            visible: Account.available && Account.state !== "in"
            text: Account.state === "expired" ? qsTr("Sign in again") : qsTr("Sign in")
            onClicked: sidebar.signInRequested()
        }

        WideButton {
            visible: Account.available && Account.state !== "out"
            text: Account.state === "expired" ? qsTr("Forget the sign-in") : qsTr("Sign out")
            onClicked: Account.signOut()
        }

        PageEntry {
            name: "settings"
            text: qsTr("Settings")
        }
    }
}
