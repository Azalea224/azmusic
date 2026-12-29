// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// A picture of an album, an artist or a playlist, fetched from the address
// the music service gave. While it loads a plain tile stands in its place,
// and where there is none, or it cannot be had, one with an icon on it if
// `glyph` names one.
import QtQuick
import io.github.azalea224.azmusic

Rectangle {
    id: cover

    // The picture's address. Empty for no picture.
    property string source: ""

    // What the picture would be of: a name from `Icons`.
    property string glyph: ""

    // How many pixels across to read the picture. Left at nothing it is as
    // many as it is drawn with, and it is read again when that changes.
    property int read: 0

    // How many pixels of the screen there are to one of the window.
    readonly property real dense: Math.max(1, Screen.devicePixelRatio)

    // The colour behind the cover. Given one, the corners of the picture
    // are rounded by `radius`: with nothing but plain rectangles, which
    // the software renderer draws too, that takes painting over them.
    property color ground: "transparent"

    // Whether the picture is there to see, for whoever puts something in
    // its place until then.
    readonly property bool loaded: picture.status === Image.Ready

    radius: Theme.radius / 2
    color: Theme.surfaceRaised
    clip: true

    Image {
        id: picture

        // Whether `sourceSize` is set. Kept apart from it, since a picture
        // that is at hand says it anew as its source is set.
        property bool sized: false

        anchors.fill: parent
        visible: status === Image.Ready
        // Not before it has a size: a picture is asked for again whenever
        // the size it is read at changes.
        source: picture.sized ? cover.source : ""
        asynchronous: true
        cache: true
        fillMode: Image.PreserveAspectCrop
        // Decode at the size shown: the service's pictures can be far
        // larger than a row.
        sourceSize: cover.read > 0 ? Qt.size(cover.read, cover.read) : Qt.size(Math.ceil(cover.width * cover.dense), Math.ceil(cover.height * cover.dense))
        onSourceSizeChanged: picture.sized = picture.sourceSize.width > 0 && picture.sourceSize.height > 0
    }

    Loader {
        anchors.centerIn: parent
        active: cover.glyph.length > 0 && (cover.source.length === 0 || picture.status === Image.Error)

        sourceComponent: Icon {
            id: mark

            // As large as suits a cover, from the size of one in a row
            // to that at the top of a page.
            readonly property real times: Math.max(1, cover.width / 5 / Sizes.icon)

            glyph: cover.glyph
            ink: Theme.textMuted
            side: Math.round(Sizes.icon * mark.times)
            weight: 1.75 * Math.sqrt(mark.times)
        }
    }

    // A frame around the cover, wide enough to hide a square corner,
    // whose inner edge is the rounded one.
    Rectangle {
        readonly property real frame: Math.ceil(cover.radius * 0.42) + 1

        anchors.fill: parent
        anchors.margins: -frame
        visible: cover.ground.a > 0 && cover.radius > 0 && picture.visible
        radius: cover.radius + frame
        color: "transparent"
        border.width: frame
        border.color: cover.ground
    }
}
