// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// One tab of the settings: rows one under another, which scroll.
//
// Nothing on any of the tabs keeps a setting. Each control shows what
// `Sources`, `Theme` or `Preferences` says and asks them for a change,
// which goes to the core and comes back to every part of the interface.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

Flickable {
    id: tab

    default property alias rows: content.data

    // Page Up, Page Down, Home and End.
    function key(event) {
        paging.key(event);
    }

    contentWidth: width
    contentHeight: content.implicitHeight + Theme.spacing * 5
    clip: true
    boundsBehavior: Flickable.StopAtBounds

    ScrollBar.vertical: ScrollBar {
        policy: ScrollBar.AsNeeded
    }

    WheelScroll {
        id: paging

        view: tab
    }

    ColumnLayout {
        id: content

        x: Theme.spacing * 3
        y: Theme.spacing * 2
        // No wider, or what changes a setting is far from its name.
        width: Math.min(tab.width - Theme.spacing * 6, Theme.baseSize * 54)
        spacing: Theme.spacing
    }
}
