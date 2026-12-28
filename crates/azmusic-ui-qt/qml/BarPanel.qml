// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// A small panel over the player bar, for what its menu opens in place and
// what the bar has no room for: the volume, the sleep timer, the controls
// of a plugin. Put it in the button it belongs to: it opens above that
// button, in line with its right edge.
import QtQuick
import QtQuick.Controls.Basic
import io.github.azalea224.azmusic

Popup {
    id: panel

    // Whether it was asked for with the keyboard, which then goes to the
    // first thing in it, and is shown to be back on the button after.
    property bool byKey: false

    function openFor(byKey) {
        panel.byKey = byKey;
        panel.open();
    }

    x: panel.parent ? panel.parent.width - panel.width : 0
    y: -panel.height - Theme.spacing / 2
    margins: Theme.spacing
    padding: Theme.spacing * 1.5
    focus: true
    closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutside

    onOpened: {
        const first = panel.contentItem.nextItemInFocusChain(true);
        if (panel.byKey && first)
            first.forceActiveFocus(Qt.TabFocusReason);
    }
    onClosed: {
        if (panel.byKey && panel.parent.activeFocus)
            panel.parent.focusReason = Qt.TabFocusReason;
    }

    background: Rectangle {
        radius: Theme.radius
        color: Theme.surfaceRaised
        border.width: 1
        border.color: Theme.border
    }
}
