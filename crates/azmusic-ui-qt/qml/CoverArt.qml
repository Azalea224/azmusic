// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// A picture of an album, an artist or a playlist, fetched from the address
// the music service gave. While it loads, and when there is none, a plain
// tile stands in its place.
import QtQuick
import io.github.azalea224.azmusic

Rectangle {
    id: cover

    // The picture's address. Empty for no picture.
    property string source: ""

    // Whether the picture is there to see, for whoever puts something in
    // its place until then.
    readonly property bool loaded: picture.status === Image.Ready

    radius: Theme.radius / 2
    color: Theme.surfaceRaised
    clip: true

    Image {
        id: picture

        anchors.fill: parent
        visible: status === Image.Ready
        source: cover.source
        asynchronous: true
        cache: true
        fillMode: Image.PreserveAspectCrop
        // Decode at the size shown: the service's pictures can be far
        // larger than a row.
        sourceSize.width: Math.max(1, Math.ceil(cover.width * 2))
        sourceSize.height: Math.max(1, Math.ceil(cover.height * 2))
    }
}
