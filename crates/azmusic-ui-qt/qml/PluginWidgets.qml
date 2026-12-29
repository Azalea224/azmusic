// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// What plugins asked to have drawn in one place, in the user's theme.
//
// A plugin never draws. It describes widgets (text, a button, a switch, a
// slider, lines of text) and they are drawn here; using one sends its id
// back to the plugin through `Plugins.act`. `json` is one of the `Plugins`
// singleton's properties: a list of plugins, each with its widgets.

import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

GridLayout {
    id: root

    // The widgets to draw, as JSON text.
    property string json: "[]"

    // Side by side, for the player bar; one under another otherwise.
    property bool inRow: false

    // Whether each plugin's widgets go under its name.
    property bool named: false

    // Text in the middle, for what is shown over the page.
    property bool centred: false

    // Leaves out lines of text, for a place that draws those itself.
    property bool withoutLines: false

    // What is drawn: `json`, but never changed under a control the user
    // is pressing. Every change builds the controls afresh, and a button
    // taken away between the press and the release never says it was
    // clicked; a plugin that counts down renders every second.
    property string shown: "[]"

    // How many controls are being pressed.
    property int held: 0

    // The control the keyboard is on, as its plugin and its own id, and
    // whether the controls are being built afresh at this moment. A
    // plugin that counts down renders again and again, and the keyboard
    // would otherwise be on nothing a moment after Tab reached a button:
    // the control built in the place of the one that had the keyboard
    // takes it. Where the plugin has no such control any more, as when
    // "15 minutes" gives way to "Cancel", its first control does.
    property string keyboardOn: ""
    property bool building: false
    property bool taken: false
    property Item standIn: null

    function catchUp() {
        if (root.held === 0 && root.shown !== root.json) {
            root.building = true;
            root.taken = false;
            root.standIn = null;
            root.shown = root.json;
            root.building = false;
            if (root.keyboardOn !== "" && !root.taken) {
                if (root.standIn)
                    root.standIn.forceActiveFocus(Qt.TabFocusReason);
                else
                    root.keyboardOn = "";
            }
            root.standIn = null;
        }
    }

    // Called by each control as it is built.
    function built(key, control) {
        if (root.keyboardOn === "")
            return;
        if (key === root.keyboardOn) {
            root.taken = true;
            control.forceActiveFocus(Qt.TabFocusReason);
        } else if (!root.standIn && key.split("\n")[0] === root.keyboardOn.split("\n")[0]) {
            root.standIn = control;
        }
    }

    // Called by each control as the keyboard comes to it and leaves it.
    // `has` is whether it has the keyboard the way Tab gives it: a click
    // leaves the keyboard on a button too, and a control built afresh
    // after one must not come back with a ring that the click never
    // drew, or Space would press it instead of pausing.
    function noteFocus(key, has) {
        if (has)
            root.keyboardOn = key;
        else if (!root.building && root.keyboardOn === key)
            root.keyboardOn = "";
    }

    onJsonChanged: root.catchUp()
    // After the release has been dealt with, not in the middle of it.
    onHeldChanged: Qt.callLater(root.catchUp)
    Component.onCompleted: root.catchUp()

    readonly property var entries: root.parse(root.shown)
    readonly property bool empty: root.entries.length === 0

    function parse(text) {
        try {
            const entries = JSON.parse(text);
            return Array.isArray(entries) ? entries : [];
        } catch (error) {
            return [];
        }
    }

    columns: root.inRow ? Math.max(1, root.entries.length) : 1
    columnSpacing: Theme.spacing
    rowSpacing: Theme.spacing
    visible: !root.empty

    Repeater {
        model: root.entries

        GridLayout {
            id: entry

            required property var modelData

            readonly property string plugin: entry.modelData.plugin ?? ""
            readonly property var widgets: entry.modelData.widgets ?? []

            Layout.fillWidth: !root.inRow
            columns: root.inRow ? Math.max(1, entry.widgets.length) : 1
            columnSpacing: Theme.spacing
            rowSpacing: Theme.spacing / 2

            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                Layout.columnSpan: entry.columns
                visible: root.named
                text: entry.modelData.name ?? ""
                color: Theme.text
                font.weight: Font.DemiBold
                elide: Text.ElideRight
            }

            Repeater {
                model: entry.widgets

                Loader {
                    id: slot

                    required property var modelData

                    readonly property string kind: slot.modelData.kind ?? ""

                    // What `keyboardOn` knows this widget by.
                    readonly property string key: entry.plugin + "\n" + (slot.modelData.id ?? "")

                    Layout.fillWidth: !root.inRow
                    visible: slot.status === Loader.Ready
                    sourceComponent: slot.kind === "text" ? words : slot.kind === "button" ? push : slot.kind === "toggle" ? flip : slot.kind === "slider" ? slide : slot.kind === "lines" && !root.withoutLines ? lines : null

                    Component {
                        id: words

                        Label {
                            textFormat: Text.PlainText
                            text: slot.modelData.text ?? ""
                            color: Theme.textMuted
                            wrapMode: root.inRow ? Text.NoWrap : Text.WordWrap
                            horizontalAlignment: root.centred ? Text.AlignHCenter : Text.AlignLeft
                            verticalAlignment: Text.AlignVCenter
                        }
                    }

                    Component {
                        id: push

                        PageButton {
                            id: pushed

                            words: slot.modelData.label ?? ""
                            onClicked: Plugins.act(entry.plugin, slot.modelData.id ?? "", "")
                            onPressedChanged: root.held += pressed ? 1 : -1
                            onActiveFocusChanged: root.noteFocus(slot.key, visualFocus)
                            onVisualFocusChanged: root.noteFocus(slot.key, visualFocus)
                            Component.onCompleted: root.built(slot.key, pushed)
                            Component.onDestruction: {
                                if (pressed)
                                    root.held -= 1;
                            }
                        }
                    }

                    Component {
                        id: flip

                        ThemedSwitch {
                            id: flipped

                            leftPadding: 0
                            text: slot.modelData.label ?? ""
                            checked: slot.modelData.on === true
                            onToggled: Plugins.act(entry.plugin, slot.modelData.id ?? "", checked ? "true" : "false")
                            onPressedChanged: root.held += pressed ? 1 : -1
                            onActiveFocusChanged: root.noteFocus(slot.key, visualFocus)
                            onVisualFocusChanged: root.noteFocus(slot.key, visualFocus)
                            Component.onCompleted: root.built(slot.key, flipped)
                            Component.onDestruction: {
                                if (pressed)
                                    root.held -= 1;
                            }
                        }
                    }

                    Component {
                        id: slide

                        ColumnLayout {
                            spacing: Theme.spacing / 2

                            Label {
                                textFormat: Text.PlainText
                                Layout.fillWidth: true
                                text: slot.modelData.label ?? ""
                                color: Theme.text
                                wrapMode: Text.WordWrap
                            }

                            ThemedSlider {
                                id: slid

                                Layout.fillWidth: true
                                Layout.preferredWidth: Theme.baseSize * 10
                                from: slot.modelData.min ?? 0
                                to: slot.modelData.max ?? 1
                                value: slot.modelData.value ?? 0
                                Accessible.name: slot.modelData.label ?? ""
                                onActiveFocusChanged: root.noteFocus(slot.key, visualFocus)
                                onVisualFocusChanged: root.noteFocus(slot.key, visualFocus)
                                Component.onCompleted: root.built(slot.key, slid)
                                // One answer when the user lets go, not
                                // one for every step on the way.
                                onPressedChanged: {
                                    root.held += pressed ? 1 : -1;
                                    if (!pressed)
                                        Plugins.act(entry.plugin, slot.modelData.id ?? "", String(value));
                                }
                                Component.onDestruction: {
                                    if (pressed)
                                        root.held -= 1;
                                }
                            }
                        }
                    }

                    Component {
                        id: lines

                        ColumnLayout {
                            spacing: Theme.spacing / 2

                            Repeater {
                                model: slot.modelData.items ?? []

                                Label {
                                    textFormat: Text.PlainText
                                    required property int index
                                    required property string modelData

                                    Layout.fillWidth: true
                                    text: modelData
                                    color: index === (slot.modelData.highlighted ?? -1) ? Theme.text : Theme.textMuted
                                    font.weight: index === (slot.modelData.highlighted ?? -1) ? Font.DemiBold : Font.Normal
                                    wrapMode: Text.WordWrap
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
