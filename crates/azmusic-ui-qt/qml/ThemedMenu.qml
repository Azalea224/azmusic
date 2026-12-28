// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// A pop-up menu in the theme's colours. Give it `Action` children; each
// becomes an entry.
import QtQuick
import QtQuick.Controls.Basic
import io.github.azalea224.azmusic

Menu {
    id: menu

    // Whether the menu was last opened from the keyboard. A menu that is
    // opened by a button of its own, with `open`, is told so by it.
    property bool byKey: false

    // Opens the menu at the pointer or, given the item it was asked for
    // from the keyboard, under that item with its first entry marked.
    function popupFor(item) {
        menu.byKey = item !== null && item !== undefined;
        if (!menu.byKey) {
            menu.popup();
            return;
        }
        // Placed in the menu's own parent, not in the item: a row of a
        // list can go away while its menu is open.
        const at = item.mapToItem(menu.parent, Theme.spacing * 3, item.height);
        menu.popup(menu.parent, at.x, at.y);
        menu.markFirst();
    }

    // Marks the first entry that can be chosen, for who came with the
    // keyboard: one that is off is not on show, as a rule, and Enter on it
    // would do nothing.
    function markFirst() {
        let first = 0;
        while (first < menu.count - 1 && !menu.itemAt(first).enabled)
            first++;
        menu.currentIndex = first;
    }

    padding: Theme.spacing / 2

    background: Rectangle {
        implicitWidth: Theme.baseSize * 14
        radius: Theme.radius
        color: Theme.surfaceRaised
        border.width: 1
        border.color: Theme.border
    }

    // As the style's own, but for the bar: a menu with more entries than
    // a small window has room for shows that it goes on.
    contentItem: ListView {
        id: entries

        implicitHeight: entries.contentHeight
        model: menu.contentModel
        interactive: entries.contentHeight > entries.height + 1
        boundsBehavior: Flickable.StopAtBounds
        clip: true
        currentIndex: menu.currentIndex

        ScrollBar.vertical: ScrollBar {
            policy: entries.interactive ? ScrollBar.AlwaysOn : ScrollBar.AlwaysOff
        }
    }

    delegate: ThemedMenuItem {}
}
