// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The settings' Desktop tab: how azmusic lives with the desktop around it,
// which is its tray, its login and its graphics card, and Discord.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

SettingsTab {
    SettingSwitch {
        text: qsTr("Keep playing in the tray when the window is closed")
        hint: App.trayPresent ? "" : qsTr("This desktop shows no tray now, so the window always opens and closing it quits.")
        on: Preferences.closeToTray
        onToggled: Preferences.chooseCloseToTray(checked)
    }

    SettingSwitch {
        text: qsTr("Start hidden in the tray")
        on: Preferences.startMinimized
        onToggled: Preferences.chooseStartMinimized(checked)
    }

    SettingSwitch {
        text: qsTr("Launch at login")
        hint: Preferences.loginNeedsHelper ? qsTr("If nothing happens at login, this desktop needs a helper for autostart entries, such as uwsm or dex.") : ""
        // It goes back by itself when the desktop's autostart entry
        // could not be written or removed.
        on: Preferences.launchAtLogin
        onToggled: Preferences.chooseLaunchAtLogin(checked)
    }

    SettingSwitch {
        // What this run draws with, which is what was chosen when it
        // started.
        readonly property bool drawnBySoftware: GraphicsInfo.api === GraphicsInfo.Software

        text: qsTr("Draw the window without the graphics card")
        hint: Preferences.softwareRendering === drawnBySoftware ? qsTr("Takes less memory, and gives the processor more to do.") : qsTr("This takes effect the next time azmusic starts.")
        on: Preferences.softwareRendering
        onToggled: Preferences.chooseSoftwareRendering(checked)
    }

    // Showing the song on Discord. The switches go to the core by way of
    // `Preferences`, and the last line is how the part of azmusic that
    // talks to Discord says it stands.
    SettingHeading {
        text: qsTr("Discord")
    }

    SettingHint {
        visible: Preferences.discordState === "unavailable"
        text: Preferences.discordNote.length > 0 ? Preferences.discordNote : qsTr("This azmusic cannot show what plays on Discord.")
    }

    SettingSwitch {
        visible: Preferences.discordState !== "unavailable"
        text: qsTr("Show what I am listening to")
        hint: qsTr("Your profile shows the song's title, artists, album and cover, and how far through it is. Nothing of your account.")
        more: qsTr("Works with Discord's own app, Vesktop and arRPC.")
        on: Preferences.discordEnabled
        onToggled: Preferences.chooseDiscordEnabled(checked)
    }

    SettingSwitch {
        visible: Preferences.discordState !== "unavailable"
        enabled: Preferences.discordEnabled
        text: qsTr("Add a link to the song")
        on: Preferences.discordLink
        onToggled: Preferences.chooseDiscordLink(checked)
    }

    SettingSwitch {
        visible: Preferences.discordState !== "unavailable"
        enabled: Preferences.discordEnabled
        text: qsTr("Hide it for now")
        on: Preferences.discordHidden
        onToggled: Preferences.chooseDiscordHidden(checked)
    }

    SettingHint {
        visible: Preferences.discordState !== "unavailable"
        trouble: Preferences.discordState === "failed"
        text: {
            switch (Preferences.discordState) {
            case "waiting":
                return Preferences.discordHidden ? qsTr("Hidden: nothing is shown on Discord.") : qsTr("Discord is told once something plays.");
            case "searching":
                return qsTr("Looking for a running Discord…");
            case "connected":
                return Preferences.discordHidden ? qsTr("Connected to Discord, and showing nothing while hidden.") : qsTr("Connected to Discord.");
            case "failed":
                return Preferences.discordNote;
            default:
                return qsTr("Nothing is shown on Discord.");
            }
        }
    }
}
