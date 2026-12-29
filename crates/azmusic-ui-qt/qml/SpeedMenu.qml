// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The menu of playback speeds, with the one in use marked. A speed other
// than normal keeps the pitch.
import QtQuick
import QtQuick.Controls.Basic
import io.github.azalea224.azmusic

ThemedMenu {
    id: menu

    // The speeds on offer, where 1 is normal.
    readonly property var presets: [0.5, 0.75, 1, 1.25, 1.5, 1.75, 2]

    // A speed as it is written: the multiplication sign, as in "1.25 times".
    function written(speed) {
        return qsTr("%L1\u00d7").arg(speed);
    }

    // Opens it, on the speed in use when it was asked for with the
    // keyboard.
    function openFor(byKey) {
        menu.made = true;
        menu.byKey = byKey;
        menu.open();
        if (byKey)
            menu.currentIndex = Math.max(0, menu.presets.findIndex(preset => Math.abs(Player.speed - preset) < 0.001));
    }

    width: Theme.baseSize * 10

    // The entries are made the first time it is opened. Most sessions never
    // do, and they are close to half a megabyte.
    property bool made: false

    Repeater {
        model: menu.made ? menu.presets : []

        delegate: ThemedMenuItem {
            id: entry

            required property var modelData

            chosen: Math.abs(Player.speed - entry.modelData) < 0.001
            text: entry.modelData === 1 ? qsTr("%1 (normal)").arg(menu.written(1)) : menu.written(entry.modelData)
            Accessible.name: entry.text
            Accessible.checkable: true
            Accessible.checked: entry.chosen
            onTriggered: Player.changeSpeed(entry.modelData)
        }
    }
}
