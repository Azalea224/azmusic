// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The settings' Playback tab: what plays when the queue ends, how good it
// sounds, who is told of it, and the songs that are saved.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

SettingsTab {
    SettingSwitch {
        text: qsTr("Carry on with similar music when the queue ends")
        on: Preferences.autoplay
        onToggled: Preferences.chooseAutoplay(checked)
    }

    // A wish the service follows as far as it will.
    SettingRow {
        text: qsTr("Audio quality")
        hint: qsTr("The source gives the nearest it has. Holds from the next song.")
        more: qsTr("From YouTube Music, Low is about 50 kbit/s, Normal about 130 and High up to 256. High is better than Normal only with a paid membership and \"Fetch audio with my sign-in\", which is under YouTube Music in Sources.")

        SegmentedChoice {
            label: qsTr("Audio quality")
            options: [
                {
                    "name": "low",
                    "text": qsTr("Low")
                },
                {
                    "name": "normal",
                    "text": qsTr("Normal")
                },
                {
                    "name": "high",
                    "text": qsTr("High")
                }
            ]
            chosen: Preferences.audioQuality
            onPicked: name => Preferences.chooseAudioQuality(name)
        }
    }

    // The core tells only a source that takes this and is signed in to,
    // or that has no sign-in at all.
    SettingSwitch {
        text: qsTr("Add what I play to my history")
        hint: qsTr("Tells each song's source that you play it, once you are signed in there. The directory of radio stations is told too.")
        more: qsTr("The song then shows in your history there and counts towards what is suggested to you. The directory counts how often a station is started. Switched off, no source is told what you play.")
        on: Preferences.reportPlays
        onToggled: Preferences.chooseReportPlays(checked)
    }

    // Songs saved to play offline. Not there at all in an azmusic that
    // has nowhere to keep them.
    SettingHeading {
        visible: Offline.available
        text: qsTr("Saved songs")
    }

    SettingRow {
        visible: Offline.available
        text: qsTr("Quality of saved songs")
        hint: qsTr("Holds from the next song you save.")

        SegmentedChoice {
            label: qsTr("Quality of saved songs")
            options: [
                {
                    "name": "low",
                    "text": qsTr("Low")
                },
                {
                    "name": "normal",
                    "text": qsTr("Normal")
                },
                {
                    "name": "high",
                    "text": qsTr("High")
                }
            ]
            chosen: Offline.quality
            onPicked: name => Offline.chooseQuality(name)
        }
    }

    SettingWords {
        Layout.fillWidth: true
        Layout.topMargin: Theme.spacing / 2
        visible: Offline.available
        text: qsTr("On this computer")
        hint: Offline.songs === 0 ? qsTr("No songs yet. Save one from its menu, to play it with no network. They are kept in %1").arg(Offline.folder) : (Offline.songs === 1 ? qsTr("1 song, %1, in %2") : qsTr("%L1 songs, %2, in %3").arg(Offline.songs)).arg(Offline.size).arg(Offline.folder)
    }
}
