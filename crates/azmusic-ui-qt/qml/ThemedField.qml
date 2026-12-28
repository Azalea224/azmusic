// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// A field of one line in a dialog, in the theme's colours. What it holds
// as a placeholder is azmusic's own words and nobody else's: a field
// cannot be told to draw those as plain text.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

TextField {
    id: field

    Layout.fillWidth: true
    implicitHeight: Sizes.control
    leftPadding: Theme.spacing * 1.5
    rightPadding: Theme.spacing * 1.5
    color: Theme.text
    placeholderTextColor: Theme.textMuted
    selectionColor: Theme.accent
    selectedTextColor: Theme.accentText

    background: Rectangle {
        radius: Theme.radius
        color: Theme.background
        border.width: field.activeFocus ? 2 : 1
        border.color: field.activeFocus ? Theme.accent : Theme.border
    }
}
