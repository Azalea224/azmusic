// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The settings' About tab: which azmusic this is and whether there is a
// newer one, the keys, the way to the log, the settings of the app before
// it, and the licence.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

SettingsTab {
    id: page

    // Asked for by "Log and diagnostics".
    signal diagnosticsRequested

    // Whether the user is being asked if the old app's settings are to
    // take the place of theirs.
    property bool asking: false

    readonly property bool updates: Updates.state !== "unsupported"

    SettingRow {
        text: qsTr("%1 %2").arg(App.name).arg(App.version)
        trouble: Updates.state === "failed"
        hint: {
            switch (Updates.state) {
            case "unsupported":
                return qsTr("Updated the way it was installed. Only the AppImage updates itself.");
            case "checking":
                return qsTr("Looking for a newer version…");
            case "available":
                return qsTr("azmusic %1 is out.").arg(Updates.version);
            case "downloading":
                return qsTr("Fetching azmusic %1: %2%").arg(Updates.version).arg(Math.round(Updates.progress * 100));
            case "ready":
                return qsTr("azmusic %1 is in place and runs from the next start.").arg(Updates.version);
            case "failed":
                return Updates.problem;
            default:
                return Updates.checked ? qsTr("This is the newest version.") : qsTr("Not looked for a newer version yet.");
            }
        }

        PageButton {
            visible: Updates.state === "idle" || Updates.state === "failed" || Updates.state === "available"
            text: qsTr("Check now")
            Accessible.description: qsTr("Looks for a newer version")
            onClicked: Updates.check()
        }

        PageButton {
            visible: Updates.state === "available"
            primary: true
            text: qsTr("Update")
            onClicked: Updates.install()
        }

        PageButton {
            visible: Updates.state === "ready"
            primary: true
            text: qsTr("Restart now")
            onClicked: Updates.restart()
        }
    }

    SettingHint {
        visible: Updates.state === "available" && Updates.notes.length > 0
        text: qsTr("What changed: %1").arg(Updates.notes)
    }

    SettingSwitch {
        visible: page.updates
        text: qsTr("Look for a newer version when azmusic starts")
        on: Updates.automatic
        onToggled: Updates.chooseAutomatic(checked)
    }

    SettingRow {
        text: qsTr("Keyboard shortcuts")
        hint: qsTr("For azmusic's own window, and not while you type in a field.")

        PageButton {
            text: keys.visible ? qsTr("Hide") : qsTr("Show")
            Accessible.name: keys.visible ? qsTr("Hide the keyboard shortcuts") : qsTr("Show the keyboard shortcuts")
            onClicked: keys.visible = !keys.visible
        }
    }

    ShortcutList {
        id: keys

        Layout.fillWidth: true
        Layout.bottomMargin: Theme.spacing
        visible: false
    }

    SettingRow {
        text: qsTr("Log and diagnostics")
        hint: qsTr("For a bug report. Ctrl+Shift+D opens it from anywhere.")

        PageButton {
            text: qsTr("Open")
            Accessible.name: qsTr("Open the log and diagnostics")
            onClicked: page.diagnosticsRequested()
        }
    }

    // What the application this one replaces left behind. It asks first:
    // one press would otherwise put away settings there is no way back to.
    SettingRow {
        visible: Preferences.oldSettingsFound
        text: qsTr("Settings from the Electron app")
        hint: Preferences.importError.length > 0 ? Preferences.importError : !Preferences.imported ? qsTr("YouTube Music Desktop Client was used on this computer.") : Preferences.importNotes.length > 0 ? qsTr("Imported. What did not carry over:\n%1").arg(Preferences.importNotes.join("\n")) : qsTr("Imported. Everything carried over.")
        trouble: Preferences.importError.length > 0

        PageButton {
            id: importing

            text: Preferences.imported ? qsTr("Import again...") : qsTr("Import...")
            onClicked: {
                page.asking = true;
                if (importing.visualFocus)
                    Qt.callLater(() => keep.forceActiveFocus(Qt.TabFocusReason));
            }
        }
    }

    ColumnLayout {
        id: question

        // Gives the keyboard back to where it was asked from.
        function answered(button) {
            if (button.visualFocus)
                importing.forceActiveFocus(Qt.TabFocusReason);
            page.asking = false;
        }

        Layout.fillWidth: true
        visible: page.asking
        spacing: Theme.spacing

        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            text: qsTr("Replace everything under Appearance and Desktop with the old app's settings? That includes showing songs on Discord, which was on there unless you switched it off. What you have set now is not kept.")
            color: Theme.text
            wrapMode: Text.WordWrap
        }

        RowLayout {
            spacing: Theme.spacing

            PageButton {
                id: keep

                text: qsTr("Cancel")
                onClicked: question.answered(keep)
            }

            PageButton {
                id: replace

                primary: true
                text: qsTr("Replace")
                onClicked: {
                    Preferences.importOldSettings();
                    question.answered(replace);
                }
            }
        }
    }

    SettingHint {
        Layout.topMargin: Theme.spacing
        visible: Preferences.settingsFile.length > 0
        text: qsTr("Settings are kept in %1").arg(Preferences.settingsFile)
    }

    // The licence is stated where the version is: the GPL for azmusic, and
    // the permission that lets a plugin carry any licence
    // (LICENSE-PLUGINS.md). Not affiliated with the service it plays from.
    SettingHint {
        text: qsTr("Free software under the GNU General Public License, version 3 or later, with no warranty. Plugins that use only the plugin API may be under any licence. azmusic is not affiliated with YouTube or Google.")
    }
}
