// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The Lyrics page while it has no lyrics to show, because the plugin they
// come from is not running.
//
// The plugins that ship with azmusic are off until the user switches them
// on, since switching one on is agreeing to what it asks for. So this says
// where the lyrics come from, lists what that plugin asks to be allowed,
// and has the one button that agrees to the list; the lyrics then take its
// place. A plugin that is on and still not running gets its reason said
// here, with the way to the settings, so that nobody is left pressing a
// button that does nothing.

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
    // offer with a key: what opened it comes long after these buttons in
    // the order Tab goes through. While the plugin is starting there is
    // none, and the layer keeps the keyboard until there is, or until the
    // lyrics are there to take it.
    function takeFocus() {
        const first = layer.stage === "starting" ? layer : layer.nextItemInFocusChain(true);
        first.forceActiveFocus(Qt.TabFocusReason);
    }

    // For the window: only a key leads the keyboard here.
    readonly property bool keyboardLed: true

    onStageChanged: {
        if (layer.activeFocus && layer.stage.length > 0)
            Qt.callLater(layer.takeFocus);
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
            font.pixelSize: Sizes.title
            font.weight: Font.DemiBold
            horizontalAlignment: Text.AlignHCenter
            Accessible.role: Accessible.Heading
        }

        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            text: layer.stage === "off" ? qsTr("They come from %1, a plugin that ships with azmusic.").arg(layer.pluginName) : layer.stage === "approval" ? qsTr("%1 has come to ask for more than you agreed to, so it is not running.").arg(layer.pluginName) : layer.stage === "failed" ? qsTr("%1 is switched on, but it is not running.").arg(layer.pluginName) : qsTr("Starting %1\u2026").arg(layer.pluginName)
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
            text: qsTr("Switching it on agrees to that list.")
            color: Theme.textMuted
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.WordWrap
        }

        // Under one another where three do not fit side by side.
        Flow {
            id: answers

            readonly property real natural: {
                let width = 0;
                for (const answer of [yes, settings, later, never])
                    width += answer.visible ? answer.implicitWidth + answers.spacing : 0;
                return Math.ceil(width) - answers.spacing;
            }

            Layout.fillWidth: true
            Layout.maximumWidth: answers.natural
            Layout.alignment: Qt.AlignHCenter
            Layout.topMargin: Theme.spacing
            visible: layer.stage !== "starting"
            spacing: Theme.spacing

            PageButton {
                id: yes

                visible: layer.stage === "off" || layer.stage === "approval"
                primary: true
                text: qsTr("Switch on")
                Accessible.description: qsTr("Switches %1 on, which agrees to what it asks for").arg(layer.pluginName)
                onClicked: {
                    if (layer.asked)
                        return;
                    layer.asked = true;
                    if (yes.visualFocus)
                        layer.forceActiveFocus(Qt.TabFocusReason);
                    Plugins.setEnabled(layer.offer.id, true);
                }
            }

            PageButton {
                id: settings

                visible: layer.stage !== "off"
                text: qsTr("Open the settings")
                onClicked: layer.settingsRequested()
            }

            PageButton {
                id: later

                text: qsTr("Not now")
                onClicked: layer.closeRequested()
            }

            PageButton {
                id: never

                visible: layer.stage === "off"
                text: qsTr("Don't show this again")
                onClicked: Plugins.declineOffer(layer.offer.role)
            }
        }
    }
}
