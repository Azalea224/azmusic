// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The name of a group of settings on a tab that has more than one.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

Label {
    textFormat: Text.PlainText
    Layout.fillWidth: true
    Layout.topMargin: Theme.spacing * 2
    color: Theme.text
    font.pixelSize: Sizes.heading
    font.weight: Font.DemiBold
    Accessible.role: Accessible.Heading
}
