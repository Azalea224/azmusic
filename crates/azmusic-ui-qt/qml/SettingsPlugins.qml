// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The settings' Plugins tab: which plugins there are, what each asks to be
// allowed, and what they show here themselves.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

SettingsTab {
    id: page

    // The plugins there are, from the `Plugins` singleton's JSON.
    readonly property var plugins: {
        try {
            return JSON.parse(Plugins.list);
        } catch (error) {
            return [];
        }
    }

    // The plugin whose switch the keyboard is on, if it is on one.
    property string pluginKeyboard: ""

    SettingHint {
        text: page.plugins.length > 0 ? qsTr("A plugin cannot read your files and can do only what is listed under it. Switching one on agrees to that list.") : qsTr("No plugins are installed. A plugin is a folder placed in %1").arg(App.pluginsFolder)
    }

    Repeater {
        model: page.plugins

        ColumnLayout {
            id: plugin

            required property var modelData
            required property int index

            // The plugins that ship with azmusic are listed first; the
            // ones the user added get a heading of their own.
            readonly property bool shipped: plugin.modelData.firstParty === true
            readonly property bool startsGroup: {
                const before = plugin.index > 0 ? page.plugins[plugin.index - 1] : undefined;
                return before === undefined || (before.firstParty === true) !== plugin.shipped;
            }

            Layout.fillWidth: true
            Layout.topMargin: Theme.spacing / 2
            spacing: Theme.spacing / 4

            SettingHeading {
                Layout.topMargin: Theme.spacing
                Layout.bottomMargin: Theme.spacing / 2
                visible: plugin.startsGroup
                text: plugin.shipped ? qsTr("Comes with azmusic") : qsTr("Installed by you")
            }

            SettingSwitch {
                id: pluginSwitch

                text: qsTr("%1 %2").arg(plugin.modelData.name).arg(plugin.modelData.version)
                hint: plugin.modelData.description
                on: plugin.modelData.enabled === true && plugin.modelData.needsApproval !== true
                onToggled: Plugins.setEnabled(plugin.modelData.id, checked)
                // The list is built afresh when a plugin is switched:
                // the new switch takes the keyboard its forerunner had.
                // The keyboard going to another control is what ends
                // that, not its being lost. Only the keyboard Tab gave:
                // after a click the new switch must not come back with
                // a ring, or Space would flip it instead of pausing.
                function noteKeyboard() {
                    const now = pluginSwitch.Window.activeFocusItem;
                    if (pluginSwitch.visualFocus)
                        page.pluginKeyboard = plugin.modelData.id;
                    else if (now && now.parent && page.pluginKeyboard === plugin.modelData.id)
                        page.pluginKeyboard = "";
                }

                onActiveFocusChanged: pluginSwitch.noteKeyboard()
                onVisualFocusChanged: pluginSwitch.noteKeyboard()
                Component.onCompleted: {
                    if (page.pluginKeyboard === plugin.modelData.id)
                        pluginSwitch.forceActiveFocus(Qt.TabFocusReason);
                }
            }

            // The same sentence an offer to switch a plugin on shows
            // over its button.
            PluginAsks {
                Layout.fillWidth: true
                asks: plugin.modelData.asks
                agreed: plugin.modelData.enabled === true && plugin.modelData.needsApproval !== true
                font.pixelSize: Sizes.small
            }

            SettingHint {
                visible: plugin.modelData.needsApproval === true
                text: qsTr("You have not agreed to everything this plugin asks, so it is not running. Switch it on to agree to the list above.")
                color: Theme.text
            }

            SettingHint {
                visible: plugin.modelData.error.length > 0
                text: plugin.modelData.error
                trouble: true
            }
        }
    }

    // What plugins show in the settings, each under its name.
    PluginWidgets {
        Layout.fillWidth: true
        Layout.topMargin: Theme.spacing
        json: Plugins.settings
        named: true
    }

    SettingHint {
        visible: page.plugins.length > 0 && App.pluginsFolder.length > 0
        text: qsTr("More plugins go in %1").arg(App.pluginsFolder)
    }
}
