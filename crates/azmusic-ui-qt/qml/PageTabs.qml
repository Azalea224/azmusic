// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The parts of a page that a source is asked for: those of a library, or
// the kinds of thing to search for.
//
// Left and Right go from part to part, and each is a question to the
// source. So with keys a part is opened once the user has stopped at it,
// and not each one passed on the way; a click opens it at once.
import QtQuick
import io.github.azalea224.azmusic

SegmentedChoice {
    id: row

    // The name of the part on show.
    property string current: ""

    // Sent when the user picks another part.
    signal opened(string name)

    // The part the keyboard is on that is not open yet.
    property string next: ""

    tabs: true
    chosen: row.next.length > 0 ? row.next : row.current
    onPicked: name => {
        row.next = name;
        if (row.Window.activeFocusItem?.visualFocus === true)
            settled.restart();
        else
            row.open();
    }

    function open() {
        settled.stop();
        const name = row.next;
        if (name.length > 0 && name !== row.current)
            row.opened(name);
        row.next = "";
    }

    // Gone to another page meanwhile, the user does not want the part any
    // more: opened now it would take them back.
    onVisibleChanged: row.forget()
    onCurrentChanged: row.forget()

    function forget() {
        settled.stop();
        row.next = "";
    }

    Timer {
        id: settled

        interval: 300
        onTriggered: row.open()
    }
}
