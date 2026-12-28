// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// A sentence in the settings, about what stands above it.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

Label {
    id: hint

    // Whether it says that something is wrong.
    property bool trouble: false

    textFormat: Text.PlainText
    Layout.fillWidth: true
    color: hint.trouble ? Theme.danger : Theme.textMuted
    font.pixelSize: Sizes.small
    wrapMode: Text.WordWrap
}
