// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// A slider in the theme's colours: a thin track filled with the accent up
// to the handle, which shows while the slider is in use.
import QtQuick
import QtQuick.Controls.Basic
import io.github.azalea224.azmusic

Slider {
    id: slider

    background: Rectangle {
        x: slider.leftPadding
        y: slider.topPadding + slider.availableHeight / 2 - height / 2
        width: slider.availableWidth
        height: Theme.spacing / 2
        radius: height / 2
        color: Theme.border

        Rectangle {
            width: slider.visualPosition * parent.width
            height: parent.height
            radius: parent.radius
            color: Theme.accent
        }
    }

    handle: Rectangle {
        x: slider.leftPadding + slider.visualPosition * (slider.availableWidth - width)
        y: slider.topPadding + slider.availableHeight / 2 - height / 2
        width: Theme.spacing * 1.5
        height: width
        radius: width / 2
        color: Theme.text
        visible: slider.enabled && (slider.hovered || slider.pressed || slider.visualFocus)

        // A ring round the handle while the keyboard is on the slider.
        Rectangle {
            anchors.centerIn: parent
            visible: slider.visualFocus
            width: parent.width + Theme.spacing
            height: width
            radius: width / 2
            color: "transparent"
            border.width: 2
            border.color: Theme.text
        }
    }
}
