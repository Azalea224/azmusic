// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The left column: the app's name, the music source on show and the way to
// another, the way to each main page, and at the foot who is signed in,
// the settings and the way out.

import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

Rectangle {
    id: sidebar

    // The page on show: "home", "explore", "search", "library",
    // "settings", "queue" or "lyrics". The last two have no entry of
    // their own here.
    property string page: "home"

    // The name of the plugin that fills a page of its own, or nothing
    // when none does. `page` is "overlay" while that is on show.
    property string overlayName: ""

    // Sent when the user picks a page.
    signal pageRequested(string name)
    // Sent when the user asks to sign in.
    signal signInRequested
    // Sent by what leads to one tab of the settings, with its name.
    signal settingsRequested(string tab)

    // The music sources that are switched on, from the `Sources`
    // singleton's JSON.
    readonly property var sources: {
        try {
            return JSON.parse(Sources.rows).filter(source => source.on === true);
        } catch (error) {
            return [];
        }
    }

    // Their ids, as text that only changes when a source comes or goes:
    // the menu is then built once, and stays as it is under the pointer
    // while what a source says of itself changes.
    readonly property string sourceIdText: sidebar.sources.map(source => source.id).join(" ")
    readonly property var sourceIds: sidebar.sourceIdText.length > 0 ? sidebar.sourceIdText.split(" ") : []

    // The one on show, or nothing much where there is none.
    readonly property var source: sidebar.sources.find(source => source.id === Sources.current) ?? ({})

    color: Theme.surface

    // One entry of the page list.
    component PageEntry: ItemDelegate {
        id: entry

        // The page this entry opens.
        required property string name
        // Its icon: a name from `Icons`.
        required property string glyph

        Layout.fillWidth: true
        implicitHeight: Sizes.control
        verticalPadding: 0
        leftPadding: Theme.spacing * 1.5
        rightPadding: Theme.spacing * 1.5
        highlighted: sidebar.page === entry.name
        // A stop for Tab, which a list's row is not by itself.
        focusPolicy: Qt.TabFocus
        Accessible.role: Accessible.PageTab
        onClicked: sidebar.pageRequested(entry.name)
        Keys.onReturnPressed: entry.click()
        Keys.onEnterPressed: entry.click()

        contentItem: RowLayout {
            spacing: Theme.spacing * 1.5

            Icon {
                glyph: entry.glyph
                ink: entry.highlighted ? Theme.text : Theme.textMuted
            }

            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                text: entry.text
                color: entry.highlighted ? Theme.text : Theme.textMuted
                verticalAlignment: Text.AlignVCenter
                elide: Text.ElideRight
            }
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

        // Which source the pages below are of, and the way to another.
        // It is there with one source too: it says where the music is
        // from, and leads to the others.
        AbstractButton {
            id: sourceButton

            Layout.fillWidth: true
            Layout.topMargin: Theme.spacing
            implicitHeight: Sizes.control
            leftPadding: Theme.spacing * 1.5
            rightPadding: Theme.spacing * 1.5
            text: Sources.currentName
            Accessible.name: qsTr("Music source: %1").arg(Sources.currentName)
            Accessible.description: qsTr("Shows another music source")
            onClicked: {
                sourceMenu.byKey = sourceButton.visualFocus;
                sourceMenu.visible ? sourceMenu.close() : sourceMenu.open();
            }
            Keys.onReturnPressed: sourceButton.click()
            Keys.onEnterPressed: sourceButton.click()

            contentItem: RowLayout {
                spacing: Theme.spacing * 1.5

                Icon {
                    glyph: Icons.ofSource(sidebar.source.kind)
                }

                Label {
                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    text: sourceButton.text
                    color: Theme.text
                    font.weight: Font.DemiBold
                    verticalAlignment: Text.AlignVCenter
                    elide: Text.ElideRight
                }

                Icon {
                    small: true
                    glyph: "chevron-down"
                    ink: Theme.textMuted
                }
            }

            background: Rectangle {
                radius: Theme.radius
                color: sourceButton.down || sourceButton.hovered || sourceMenu.visible ? Theme.border : Theme.surfaceRaised
                border.width: sourceButton.visualFocus ? 2 : 0
                border.color: Theme.text
            }

            ThemedMenu {
                id: sourceMenu

                // Under the button and in line with it. It is wider than
                // the sidebar, for a name with something the matter.
                y: sourceButton.height + Theme.spacing / 2
                width: Math.max(sourceButton.width, Theme.baseSize * 18)
                // A press on the button is the button's to answer.
                closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutsideParent
                onOpened: {
                    // On the source in use, for the arrow keys.
                    if (sourceMenu.byKey)
                        sourceMenu.currentIndex = Math.max(0, sidebar.sourceIds.indexOf(Sources.current));
                }
                onClosed: {
                    if (sourceMenu.byKey && sourceButton.activeFocus)
                        sourceButton.focusReason = Qt.TabFocusReason;
                }

                // Put in by number: what a `Repeater` makes afresh, when
                // a source is switched on or off, goes to the end of a
                // menu, after what stands below it here.
                Instantiator {
                    model: sidebar.sourceIds
                    onObjectAdded: (index, entry) => sourceMenu.insertItem(index, entry)
                    onObjectRemoved: (index, entry) => sourceMenu.removeItem(entry)

                    delegate: ThemedMenuItem {
                        id: sourceEntry

                        required property string modelData

                        // How this source stands now.
                        readonly property var row: sidebar.sources.find(source => source.id === sourceEntry.modelData) ?? ({})

                        text: sourceEntry.row.name ?? ""
                        glyph: Icons.ofSource(sourceEntry.row.kind)
                        chosen: sourceEntry.modelData === Sources.current
                        trouble: sourceEntry.row.state === "expired" ? qsTr("Sign in again") : ""
                        Accessible.name: sourceEntry.trouble.length > 0 ? qsTr("%1: %2").arg(sourceEntry.text).arg(sourceEntry.trouble) : sourceEntry.text
                        Accessible.checkable: true
                        Accessible.checked: sourceEntry.chosen
                        onTriggered: Sources.show(sourceEntry.modelData)
                    }
                }

                MenuSeparator {
                    padding: Theme.spacing / 2

                    contentItem: Rectangle {
                        implicitHeight: 1
                        color: Theme.border
                    }
                }

                ThemedMenuItem {
                    glyph: "settings"
                    text: qsTr("Manage sources\u2026")
                    Accessible.description: qsTr("Opens the settings, to switch sources on and off")
                    onTriggered: sidebar.settingsRequested("sources")
                }
            }
        }

        // The pages, and under them what plugins show here, each under its
        // name, in the room left above the account. It scrolls where there
        // is more than that, in a low window or with large text, so the
        // entries under it stay in reach. A sleep timer is not among what
        // plugins show: it is in the player bar's menu.
        Flickable {
            id: pagePanel

            Layout.fillWidth: true
            Layout.fillHeight: true
            contentWidth: width
            contentHeight: pages.y + pages.implicitHeight
            clip: true
            boundsBehavior: Flickable.StopAtBounds
            interactive: contentHeight > height

            ScrollBar.vertical: ScrollBar {
                // In sight for as long as something is not: nothing else
                // says that there is another page.
                policy: pagePanel.interactive ? ScrollBar.AlwaysOn : ScrollBar.AsNeeded
            }

            WheelScroll {
                view: pagePanel
            }

            ColumnLayout {
                id: pages

                y: Theme.spacing
                width: pagePanel.width
                spacing: Theme.spacing

                // A page the source on show does not have is left out.
                PageEntry {
                    name: "home"
                    glyph: "home"
                    text: qsTr("Home")
                    visible: Sources.hasHome
                }

                PageEntry {
                    name: "explore"
                    glyph: "explore"
                    text: qsTr("Explore")
                    visible: Sources.hasExplore
                }

                PageEntry {
                    name: "search"
                    glyph: "search"
                    text: qsTr("Search")
                    visible: Sources.hasSearch
                }

                PageEntry {
                    name: "library"
                    glyph: "library"
                    text: qsTr("Library")
                    visible: Sources.hasLibrary
                }

                // The queue and the lyrics have no entry here: their
                // buttons are in the player bar, beside what plays.

                // The page of what any other plugin shows over the
                // others, while it shows anything: the way to it from
                // any page.
                PageEntry {
                    name: "overlay"
                    glyph: "puzzle"
                    text: sidebar.overlayName
                    visible: sidebar.overlayName.length > 0
                }

                PluginWidgets {
                    Layout.fillWidth: true
                    Layout.topMargin: implicitHeight > 0 ? Theme.spacing : 0
                    json: Plugins.sidebar
                    named: true
                }
            }
        }

        // A newer azmusic is out, or in place and waiting for a restart.
        PageButton {
            Layout.fillWidth: true
            visible: Updates.state === "available" || Updates.state === "ready"
            text: Updates.state === "ready" ? qsTr("Restart to update") : qsTr("Update to %1").arg(Updates.version)
            onClicked: sidebar.settingsRequested("about")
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
                font.pixelSize: Sizes.small
                wrapMode: Text.WordWrap
                maximumLineCount: 3
                elide: Text.ElideRight
                Accessible.name: Offline.progress
            }

            PageButton {
                Layout.fillWidth: true
                text: qsTr("Cancel")
                Accessible.name: qsTr("Cancel saving songs")
                Accessible.description: qsTr("The songs saved so far stay saved")
                onClicked: Offline.cancel()
            }
        }

        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            visible: Account.available && Account.state === "expired"
            text: qsTr("Your sign-in is no longer accepted")
            color: Theme.danger
            font.pixelSize: Sizes.small
            wrapMode: Text.WordWrap
        }

        // The foot: who is signed in, or the way in, then the settings,
        // which are always there, and the way out.
        RowLayout {
            id: foot

            // Whether the source on show has an account to sign out of,
            // or a sign-in that is to be forgotten.
            readonly property bool canLeave: Account.available && Account.state !== "out"

            Layout.fillWidth: true
            spacing: Theme.spacing / 4

            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                Layout.leftMargin: Theme.spacing * 1.5
                visible: Account.available && Account.state === "in"
                text: Account.name
                color: Theme.text
                elide: Text.ElideRight
                Accessible.name: qsTr("Signed in as %1").arg(Account.name)
            }

            PageButton {
                Layout.fillWidth: true
                Layout.rightMargin: Theme.spacing / 2
                visible: Account.available && Account.state !== "in"
                // There is no room beside both icons for "again", and the
                // line above says what happened.
                text: qsTr("Sign in")
                onClicked: sidebar.signInRequested()
            }

            // A source without accounts leaves the room to the gear.
            Item {
                Layout.fillWidth: true
                visible: !Account.available
            }

            IconButton {
                glyph: "settings"
                says: qsTr("Settings")
                toggle: true
                active: sidebar.page === "settings"
                onClicked: sidebar.pageRequested("settings")
            }

            IconButton {
                id: signOut

                visible: foot.canLeave
                glyph: "sign-out"
                subtle: true
                says: Account.state === "expired" ? qsTr("Forget the sign-in") : qsTr("Sign out")
                // It asks first: beside the gear it is easily pressed by
                // mistake, more so as the gear stands here for a source
                // with nobody to sign out, and a sign-in can take a while
                // to make again.
                onClicked: {
                    leaving.byKey = signOut.visualFocus;
                    leaving.open();
                }

                // Asks whether to sign out, over the foot.
                Popup {
                    id: leaving

                    // It is about the source and the sign-in it was
                    // opened for, either of which can change meanwhile.
                    readonly property string about: Sources.current + Account.state

                    // Whether it was asked for with the keyboard, whose
                    // place is then shown.
                    property bool byKey: false

                    onAboutChanged: leaving.close()

                    x: signOut.width - leaving.width
                    y: -leaving.height - Theme.spacing
                    width: Theme.baseSize * 17
                    margins: Theme.spacing
                    padding: Theme.spacing * 1.5
                    focus: true
                    onOpened: stay.forceActiveFocus(leaving.byKey ? Qt.TabFocusReason : Qt.PopupFocusReason)
                    onClosed: {
                        if (leaving.byKey && signOut.activeFocus)
                            signOut.focusReason = Qt.TabFocusReason;
                    }

                    background: Rectangle {
                        radius: Theme.radius
                        color: Theme.surfaceRaised
                        border.width: 1
                        border.color: Theme.border
                    }

                    contentItem: ColumnLayout {
                        spacing: Theme.spacing * 1.5

                        Label {
                            textFormat: Text.PlainText
                            Layout.fillWidth: true
                            text: (Account.state === "expired" ? qsTr("Forget the sign-in to %1?") : qsTr("Sign out of %1?")).arg(Sources.currentName)
                            color: Theme.text
                            font.weight: Font.DemiBold
                            wrapMode: Text.WordWrap
                        }

                        RowLayout {
                            Layout.fillWidth: true
                            spacing: Theme.spacing

                            PageButton {
                                id: stay

                                Layout.fillWidth: true
                                text: qsTr("Cancel")
                                onClicked: leaving.close()
                            }

                            PageButton {
                                Layout.fillWidth: true
                                primary: true
                                text: Account.state === "expired" ? qsTr("Forget") : qsTr("Sign out")
                                onClicked: {
                                    leaving.close();
                                    Account.signOut();
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
