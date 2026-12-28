// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The settings' Appearance tab: the theme and its accent colour, the size
// of text, and lyrics over the page.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

SettingsTab {
    SettingWords {
        Layout.fillWidth: true
        Layout.bottomMargin: Theme.spacing / 2
        text: qsTr("Theme")
        hint: qsTr("System follows your desktop's colours, and Portal its light or dark setting.")
    }

    Flow {
        Layout.fillWidth: true
        spacing: Theme.spacing

        Repeater {
            model: Theme.themeIds

            // One theme, drawn in its own colours.
            AbstractButton {
                id: card

                required property int index
                required property string modelData

                readonly property string name: Theme.themeNames[card.index] ?? ""
                // Background, panel, accent and text; empty for
                // a file that cannot be used.
                readonly property var look: (Theme.themeLooks[card.index] ?? "").split(" ")
                readonly property bool usable: card.look.length === 4
                readonly property bool chosen: Theme.themeId === card.modelData

                width: Theme.baseSize * 12
                height: Theme.baseSize * 4.4
                text: card.name
                Accessible.role: Accessible.RadioButton
                Accessible.checked: card.chosen
                onClicked: Theme.chooseTheme(card.modelData)
                Keys.onReturnPressed: card.click()
                Keys.onEnterPressed: card.click()

                background: Rectangle {
                    radius: Theme.radius
                    color: card.usable ? card.look[0] : Theme.surface
                    border.width: card.chosen ? 3 : 1
                    border.color: card.chosen ? Theme.accent : Theme.border

                    // A ring outside the card while the keyboard
                    // is on it, so it shows on the chosen one too.
                    Rectangle {
                        anchors.fill: parent
                        anchors.margins: -3
                        visible: card.visualFocus
                        radius: parent.radius + 3
                        color: "transparent"
                        border.width: 2
                        border.color: Theme.text
                    }
                }

                contentItem: Item {
                    // The theme's panel colour, as the sidebar
                    // would show it.
                    Rectangle {
                        x: 4
                        y: 4
                        width: parent.width * 0.22
                        height: parent.height - 8
                        radius: Math.max(0, Theme.radius - 3)
                        visible: card.usable
                        color: card.usable ? card.look[1] : "transparent"
                    }

                    Label {
                        textFormat: Text.PlainText
                        anchors.left: parent.left
                        anchors.right: dot.left
                        anchors.verticalCenter: parent.verticalCenter
                        anchors.leftMargin: parent.width * 0.22 + Theme.spacing * 1.5
                        anchors.rightMargin: Theme.spacing / 2
                        text: card.name
                        color: card.usable ? card.look[3] : Theme.danger
                        elide: Text.ElideRight
                        maximumLineCount: 2
                        wrapMode: Text.WordWrap
                        font.pixelSize: Sizes.small
                    }

                    Rectangle {
                        id: dot

                        anchors.right: parent.right
                        anchors.verticalCenter: parent.verticalCenter
                        anchors.rightMargin: Theme.spacing * 1.25
                        width: Theme.baseSize
                        height: width
                        radius: width / 2
                        visible: card.usable
                        color: card.usable ? card.look[2] : "transparent"
                    }
                }
            }
        }
    }

    SettingHint {
        visible: Theme.problem.length > 0
        text: qsTr("This theme cannot be used, so the dark theme is shown: %1").arg(Theme.problem)
        trouble: true
    }

    SettingHint {
        visible: Theme.themesFolder.length > 0
        text: qsTr("Your own themes and .colors schemes go in %1").arg(Theme.themesFolder)
    }

    SettingRow {
        text: qsTr("Accent colour")

        SegmentedChoice {
            label: qsTr("Accent colour")
            // The desktop's own only where it has one.
            options: [
                {
                    "name": "theme",
                    "text": qsTr("The theme's")
                },
                {
                    "name": "custom",
                    "text": qsTr("Custom")
                },
                ...(Theme.kdeAccent.length > 0 ? [
                        {
                            "name": "kde",
                            "text": qsTr("KDE Plasma's")
                        }
                    ] : []),
                ...(Theme.portalAccent.length > 0 ? [
                        {
                            "name": "portal",
                            "text": qsTr("The desktop's")
                        }
                    ] : [])
            ]
            chosen: Theme.accentSource
            onPicked: name => Theme.chooseAccent(name, name === "custom" ? Theme.customAccent : "")
        }
    }

    // The accents the theme suggests, and one of the user's own.
    Flow {
        Layout.fillWidth: true
        spacing: Theme.spacing

        Repeater {
            model: Theme.accentColors

            AbstractButton {
                id: swatch

                required property int index
                required property string modelData

                readonly property bool chosen: Theme.accentSource === "custom" && Theme.customAccent === swatch.modelData

                width: Theme.baseSize * 2.2
                height: width
                text: Theme.accentNames[swatch.index] ?? ""
                Accessible.role: Accessible.RadioButton
                Accessible.checked: swatch.chosen
                ToolTip.visible: swatch.hovered
                ToolTip.delay: 600
                ToolTip.text: swatch.text
                onClicked: Theme.chooseAccent("custom", swatch.modelData)
                Keys.onReturnPressed: swatch.click()
                Keys.onEnterPressed: swatch.click()

                contentItem: Item {}

                background: Rectangle {
                    radius: width / 2
                    color: swatch.modelData
                    border.width: swatch.chosen ? 3 : 0
                    border.color: Theme.text

                    // As on a theme's card.
                    Rectangle {
                        anchors.fill: parent
                        anchors.margins: -3
                        visible: swatch.visualFocus
                        radius: width / 2
                        color: "transparent"
                        border.width: 2
                        border.color: Theme.text
                    }
                }
            }
        }

        TextField {
            id: hex

            // Set when what was typed is not a colour.
            property bool refused: false

            visible: Theme.accentSource === "custom"
            implicitWidth: Theme.baseSize * 8
            implicitHeight: Sizes.compact
            leftPadding: Theme.spacing * 1.5
            rightPadding: Theme.spacing * 1.5
            color: Theme.text
            selectionColor: Theme.accent
            selectedTextColor: Theme.accentText
            placeholderText: qsTr("#rrggbb")
            placeholderTextColor: Theme.textMuted
            maximumLength: 7
            Accessible.name: qsTr("Custom accent colour")
            onEditingFinished: hex.refused = !Theme.chooseAccent("custom", hex.text)
            onTextEdited: hex.refused = false

            // Follow the setting, which the edit above changes by
            // way of the core.
            Binding {
                hex.text: Theme.customAccent
                when: !hex.activeFocus
            }

            background: Rectangle {
                radius: Theme.radius
                color: Theme.surface
                border.width: hex.activeFocus ? 2 : 1
                border.color: hex.refused ? Theme.danger : hex.activeFocus ? Theme.accent : Theme.border
            }
        }
    }

    SettingRow {
        text: qsTr("Text size")

        SegmentedChoice {
            label: qsTr("Text size")
            options: [
                {
                    "name": "small",
                    "text": qsTr("Small")
                },
                {
                    "name": "medium",
                    "text": qsTr("Medium")
                },
                {
                    "name": "large",
                    "text": qsTr("Large")
                }
            ]
            chosen: Theme.fontSize
            onPicked: name => Theme.chooseFontSize(name)
        }
    }

    // Whether the line is shown at all is what the switch on the Lyrics
    // page says too (`Plugins.lyricsOver`); how it is shown is the
    // setting's alone. With nothing to float there is nothing to choose.
    SettingRow {
        id: floating

        readonly property bool there: Plugins.lyrics === "running" || Plugins.overlay !== "[]"
        // With lyrics it takes the user's own word; what another plugin
        // floats goes by the setting.
        readonly property bool on: Plugins.lyrics === "running" ? Plugins.lyricsOver : floating.there && Theme.floatingLyrics !== "off"

        text: qsTr("Floating lyrics")
        hint: floating.there ? qsTr("Over every page and in the mini player. Looks up every song you play.") : qsTr("Needs the lyrics plugin, which is not running.")

        SegmentedChoice {
            enabled: floating.there
            opacity: enabled ? 1 : 0.5
            label: qsTr("Floating lyrics")
            options: [
                {
                    "name": "line",
                    "text": qsTr("One line")
                },
                {
                    "name": "scroll",
                    "text": qsTr("Scrolling")
                },
                {
                    "name": "off",
                    "text": qsTr("Off")
                }
            ]
            chosen: floating.on ? Theme.floatingLyrics : "off"
            onPicked: name => {
                Theme.chooseFloatingLyrics(name);
                Plugins.floatLyrics(name !== "off");
            }
        }
    }

    // The line it switches on floats over the foot of this page, where this
    // row is: room to scroll the row clear of it.
    Item {
        implicitHeight: Theme.baseSize * 9
        visible: floating.on
    }
}
