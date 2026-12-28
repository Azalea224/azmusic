// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The settings, in tabs: where music comes from, what plays and how, how
// azmusic looks, how it lives with the desktop, which plugins run, and what
// azmusic this is.
//
// Each tab is a file of its own, built the first time it is shown and kept
// from then on, where the user left it.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

Item {
    id: page

    // Asked for by "Log and diagnostics".
    signal diagnosticsRequested
    // Asked for by a music source's "Sign in": the source's id.
    signal signInRequested(string sourceId)
    // Sent when a music source is to be switched on that the user has yet
    // to agree to something for: the source's id, its name and its words.
    signal noticeRequested(string sourceId, string name, string words)

    // The tab on show, by its name in `tabs`.
    property string tab: "sources"

    readonly property var tabs: [
        {
            "name": "sources",
            "text": qsTr("Sources"),
            "glyph": "sources"
        },
        {
            "name": "playback",
            "text": qsTr("Playback"),
            "glyph": "playback"
        },
        {
            "name": "appearance",
            "text": qsTr("Appearance"),
            "glyph": "appearance"
        },
        {
            "name": "desktop",
            "text": qsTr("Desktop"),
            "glyph": "desktop"
        },
        {
            "name": "plugins",
            "text": qsTr("Plugins"),
            "glyph": "puzzle"
        },
        {
            "name": "about",
            "text": qsTr("About"),
            "glyph": "info"
        }
    ]

    // Whether the tabs fit on one line with their icons, which they go
    // without in a small window.
    readonly property bool roomy: page.width >= Theme.baseSize * 52

    // Shows a tab from its top, for a button elsewhere that leads to what
    // is on it.
    function showTab(name) {
        page.tab = name;
        const shown = page.current();
        if (shown)
            shown.contentY = 0;
    }

    // What is on show.
    function current() {
        return (parts.children[parts.currentIndex] as Loader)?.item as Flickable;
    }

    // From the row of tabs too, which is not in what scrolls.
    Keys.onPressed: event => (page.current() as SettingsTab)?.key(event)

    // One tab, built once it is shown.
    component Part: Loader {
        id: part

        property string name: ""
        readonly property bool shown: page.tab === part.name

        active: false
        onShownChanged: {
            if (part.shown)
                part.active = true;
        }
        Component.onCompleted: {
            if (part.shown)
                part.active = true;
        }
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            Layout.topMargin: Theme.spacing * 3
            Layout.leftMargin: Theme.spacing * 3
            Layout.rightMargin: Theme.spacing * 3
            text: qsTr("Settings")
            color: Theme.text
            font.pixelSize: Theme.baseSize * 1.8
            font.weight: Font.DemiBold
            Accessible.role: Accessible.Heading
        }

        SegmentedChoice {
            Layout.topMargin: Theme.spacing
            // Its first word stands under the title.
            Layout.leftMargin: Theme.spacing * 1.5
            Layout.rightMargin: Theme.spacing * 3
            tabs: true
            label: qsTr("Settings")
            options: page.roomy ? page.tabs : page.tabs.map(tab => ({
                        "name": tab.name,
                        "text": tab.text
                    }))
            chosen: page.tab
            onPicked: name => page.tab = name
        }

        Rectangle {
            Layout.fillWidth: true
            Layout.topMargin: Theme.spacing / 2
            Layout.leftMargin: Theme.spacing * 3
            Layout.rightMargin: Theme.spacing * 3
            Layout.preferredHeight: 1
            color: Theme.border
        }

        StackLayout {
            id: parts

            Layout.fillWidth: true
            Layout.fillHeight: true
            currentIndex: page.tabs.findIndex(tab => tab.name === page.tab)

            Part {
                name: "sources"
                sourceComponent: SettingsSources {
                    onSignInRequested: id => page.signInRequested(id)
                    onNoticeRequested: (id, name, words) => page.noticeRequested(id, name, words)
                }
            }

            Part {
                name: "playback"
                sourceComponent: SettingsPlayback {}
            }

            Part {
                name: "appearance"
                sourceComponent: SettingsAppearance {}
            }

            Part {
                name: "desktop"
                sourceComponent: SettingsDesktop {}
            }

            Part {
                name: "plugins"
                sourceComponent: SettingsPlugins {}
            }

            Part {
                name: "about"
                sourceComponent: SettingsAbout {
                    onDiagnosticsRequested: page.diagnosticsRequested()
                }
            }
        }
    }
}
