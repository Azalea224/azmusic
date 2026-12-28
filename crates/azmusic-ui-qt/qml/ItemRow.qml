// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// A row of a list that mixes kinds: a track, an album, an artist, a
// playlist or a podcast, as the search results and the catalogue pages
// hold them. It is a track row that also takes the roles those lists have.
// An episode of a podcast is a track here, with a line more.
import QtQuick
import io.github.azalea224.azmusic

TrackRow {
    id: row

    // "track", "album", "artist", "playlist", "podcast" or "category".
    required property string kind
    // The address of the row's picture.
    required property string art
    // The row's number among everything its list holds, which is what the
    // models go by. It is not `index` on a page where some lines are
    // cards.
    required property int place
    // The heading the row is listed under.
    required property string section
    // What to open for a row that is not a track.
    required property string pageId
    // The pages a track or an album leads to; empty when there is none.
    required property string artistId
    required property string albumId
    // A track's own id; empty for anything else.
    required property string trackId
    // Whether the signed-in user has liked the track, or disliked it.
    required property bool liked
    required property bool disliked
    // What an episode of a podcast is about; empty for anything else.
    required property string detail
    // How a track stands with being saved to play offline; empty for
    // anything else.
    required property string saved

    detailLine: row.detail
    savedMark: row.saved
    savedWhy: row.saved === "failed" ? Offline.failureOf(row.trackId) : ""

    artSource: row.art
    artGlyph: Icons.ofItem(row.kind)
    // Only a track has things to do besides opening it.
    hasMenu: row.kind === "track"
    // A track is liked at its own source, whichever one is on show.
    canLike: row.kind === "track" && Sources.ratable.indexOf(row.trackId.split(":")[0]) >= 0
    isLiked: row.liked
    onLikeToggled: Account.rate(row.trackId, !row.liked)
    isDisliked: row.disliked
    onDislikeToggled: Account.dislike(row.trackId, !row.disliked)
    Accessible.name: row.kind === "track" ? qsTr("%1 by %2").arg(row.title).arg(row.artists) : qsTr("%1, %2").arg(row.title).arg(row.artists)
}
