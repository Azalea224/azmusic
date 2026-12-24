// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The lyrics layer while it has no lyrics to show, because the plugin
// they come from is not running.
//
// The plugins that ship with azmusic are off until the user switches them
// on, since switching one on is agreeing to what it asks for. So this
// says where the lyrics come from, lists what that plugin asks to be
// allowed, and has the one button that agrees to the list. A plugin that
// is on and still not running gets its reason said here, with the way to
// the settings, so that nobody is left pressing a button that does
// nothing.

import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

Rectangle {
    id: layer

    // The plugin on offer, from the `Plugins` singleton's JSON, or null
    // when there is nothing to offer.
    readonly property var offer: {
        try {
            return Plugins.lyricsOffer.length > 0 ? JSON.parse(Plugins.lyricsOffer) : null;
        } catch (error) {
            return null;
        }
    }
    readonly property bool offered: layer.offer !== null

    // What to say: "off" (never switched on), "approval" (on, but it has
    // come to ask for more than was agreed), "failed" (on and stopped, or
    // never started), "starting", or nothing with no offer.
    readonly property string stage: !layer.offered ? "" : !layer.offer.enabled ? "off" : layer.offer.needsApproval ? "approval" : layer.offer.error.length > 0 ? "failed" : "starting"

    readonly property string pluginName: layer.offered ? layer.offer.name : ""

    // Gives the keyboard to the first button, for whoever opened the
    // offer with a key: the switch that opened it comes long after these
    // buttons in the order Tab goes through.
    function takeFocus() {
        layer.nextItemInFocusChain(true).forceActiveFocus(Qt.TabFocusReason);
    }

    // Whether "Switch on" was pressed and the answer is still on its way.
    property bool asked: false

    onOfferChanged: layer.asked = false

    // Sent when the user wants the layer out of the way.
    signal closeRequested
    // Sent when the user asks for the settings, where every plugin is.
    signal settingsRequested

    color: Theme.background

    ColumnLayout {
        anchors.centerIn: parent
        width: Math.min(parent.width - Theme.spacing * 6, Theme.baseSize * 36)
        spacing: Theme.spacing * 1.5

        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            text: qsTr("Lyrics")
            color: Theme.text
            font.pixelSize: Theme.baseSize * 1.7
            font.weight: Font.DemiBold
            horizontalAlignment: Text.AlignHCenter
            Accessible.role: Accessible.Heading
        }

        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            text: layer.stage === "off" ? qsTr("Lyrics come from %1, a plugin that ships with azmusic. It is off until you switch it on.").arg(layer.pluginName) : layer.stage === "approval" ? qsTr("%1 has come to ask for more than you agreed to, so it is not running.").arg(layer.pluginName) : layer.stage === "failed" ? qsTr("%1 is switched on, but it is not running.").arg(layer.pluginName) : qsTr("Starting %1…").arg(layer.pluginName)
            color: Theme.text
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.WordWrap
        }

        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            visible: layer.stage === "failed"
            text: layer.offered ? layer.offer.error : ""
            color: Theme.danger
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.WordWrap
        }

        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            visible: layer.stage === "failed"
            text: qsTr("Switching it off and on again in the settings tries once more.")
            color: Theme.textMuted
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.WordWrap
        }

        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            visible: layer.stage === "off" && text.length > 0
            text: layer.offered ? layer.offer.description : ""
            color: Theme.textMuted
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.WordWrap
        }

        // What pressing the button agrees to, in the words the settings
        // use, and above the button.
        PluginAsks {
            Layout.fillWidth: true
            Layout.topMargin: Theme.spacing
            visible: layer.stage === "off" || layer.stage === "approval"
            asks: layer.offered ? layer.offer.asks : []
            color: Theme.text
            font.weight: Font.DemiBold
            horizontalAlignment: Text.AlignHCenter
        }

        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            visible: layer.stage === "off" || layer.stage === "approval"
            text: qsTr("A plugin runs shut in: it cannot read your files, and can do only what is listed here. Switching it on agrees to that list.")
            color: Theme.textMuted
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.WordWrap
        }

        RowLayout {
            Layout.alignment: Qt.AlignHCenter
            Layout.topMargin: Theme.spacing
            visible: layer.stage !== "starting"
            spacing: Theme.spacing

            PageButton {
                visible: layer.stage === "off" || layer.stage === "approval"
                primary: true
                enabled: !layer.asked
                text: qsTr("Switch on")
                Accessible.description: qsTr("Switches %1 on, which agrees to what it asks for").arg(layer.pluginName)
                onClicked: {
                    layer.asked = true;
                    Plugins.acceptOffer(layer.offer.id);
                }
            }

            PageButton {
                visible: layer.stage !== "off"
                text: qsTr("Open the settings")
                onClicked: layer.settingsRequested()
            }

            PageButton {
                text: qsTr("Not now")
                onClicked: layer.closeRequested()
            }

            PageButton {
                visible: layer.stage === "off"
                text: qsTr("Don't show this again")
                onClicked: Plugins.declineOffer(layer.offer.role)
            }
        }

        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            visible: layer.stage === "off"
            text: qsTr("%1 stays in the settings either way, to be switched on or off there.").arg(layer.pluginName)
            color: Theme.textMuted
            font.pixelSize: Theme.baseSize * 0.85
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.WordWrap
        }
    }
}
