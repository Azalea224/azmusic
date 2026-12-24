// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Puts a link on the desktop's clipboard and says so in passing. Qt Quick
// has no clipboard of its own to call; a text field that is never shown
// has one.
import QtQuick
import io.github.azalea224.azmusic

TextEdit {
    id: holder

    // Copies `link` and tells the user, with the link itself, so that
    // what was copied can be seen.
    function share(link) {
        if (link.length === 0)
            return;
        holder.text = link;
        holder.selectAll();
        holder.copy();
        holder.deselect();
        holder.text = "";
        App.say(qsTr("Link copied: %1").arg(link));
    }

    visible: false
    textFormat: TextEdit.PlainText
}
