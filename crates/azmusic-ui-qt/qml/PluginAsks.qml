// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// What a plugin asks to be allowed, in a sentence.
//
// The settings and an offer to switch a plugin on both show this, so the
// list the user agrees to reads the same wherever they agree to it. The
// words for each permission come from `Plugins` (`asks`).
import QtQuick
import QtQuick.Controls.Basic
import io.github.azalea224.azmusic

Label {
    textFormat: Text.PlainText
    id: sentence

    // What the plugin asks for, each in words.
    property var asks: []

    // Whether the user has agreed to all of it.
    property bool agreed: false

    text: sentence.asks.length === 0 ? qsTr("Asks for nothing beyond showing its own controls.") : (sentence.agreed ? qsTr("Allowed to: %1") : qsTr("Asks to: %1")).arg(sentence.asks.join("; "))
    color: Theme.textMuted
    wrapMode: Text.WordWrap
}
