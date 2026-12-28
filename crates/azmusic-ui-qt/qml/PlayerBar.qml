// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The bar along the bottom, in three parts: what is playing, the transport
// buttons over the position slider, and the ways to the lyrics, the queue,
// the volume and, by a menu, everything else.
//
// The middle part stays in the middle of the window, and the other two
// have the same room on either side of it. What is shown there is worked
// out from that room, in multiples of the text size, so that nothing is
// ever laid over anything else and the song keeps its name. What there is
// no room for is in the menu.

import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

Rectangle {
    id: bar

    // Whether the queue page is on show, which the queue button reflects,
    // whether the Lyrics page is, and whether the comments are.
    property bool queueOpen: false
    property bool lyricsOpen: false
    property bool commentsOpen: false

    // Sent when the user presses the button of the queue, of the lyrics,
    // and the menu's entry for the comments.
    signal queueToggled
    signal lyricsToggled
    signal commentsToggled

    // Sent when the user asks for the mini player.
    signal miniRequested

    // Sent when the user asks for the album or the artist of what is
    // playing: `kind` and `id` are what `PageModel.open` takes.
    signal pageRequested(string kind, string id)

    // Whether the track that is playing can be liked and disliked: that
    // is its own source's to offer, whichever source is on show.
    readonly property bool canRate: Player.hasTrack && Sources.ratable.indexOf(Player.trackId.split(":")[0]) >= 0

    readonly property bool speedChanged: Math.abs(Player.speed - 1) > 0.001
    // The service's own player knows no other speed, and a broadcast
    // cannot be played faster than it is sent.
    readonly property bool speedFixed: Player.ownPlayer || Player.live

    // The room there is. The middle grows with the window once either side
    // has all it wants, and is never narrower than its buttons.
    readonly property real inset: bar.width < Theme.baseSize * 50 ? Theme.spacing * 1.5 : Theme.spacing * 2.5
    readonly property real gap: Theme.spacing * 1.5
    readonly property real tight: Theme.spacing / 4
    readonly property real middleWidth: Math.round(Math.max(transport.implicitWidth, Math.min(Theme.baseSize * 30, bar.width - Theme.baseSize * 52)))
    readonly property real sideWidth: Math.floor((bar.width - bar.middleWidth) / 2 - bar.inset - bar.gap)

    // On the left the name comes first, then the heart, then the cover.
    readonly property real coverSide: Theme.baseSize * 3
    readonly property bool coverShown: Player.hasTrack && Player.art.length > 0 && bar.sideWidth - (bar.canRate ? Sizes.control + bar.tight : 0) - bar.coverSide - bar.gap >= Theme.baseSize * 8

    // On the right the buttons come first. What is left of the room goes
    // to what is not as it usually is, and then to the volume.
    readonly property bool lyricsThere: Plugins.lyrics.length > 0
    readonly property real button: Sizes.control + bar.tight
    readonly property bool volumeShown: bar.sideWidth >= bar.button * (bar.lyricsThere ? 4 : 3)
    readonly property real afterButtons: bar.sideWidth - bar.button * ((bar.lyricsThere ? 3 : 2) + (bar.volumeShown ? 1 : 0))
    readonly property bool speedShown: bar.speedChanged && bar.afterButtons >= speed.implicitWidth + Theme.spacing
    readonly property real afterSpeed: bar.afterButtons - (bar.speedShown ? speed.implicitWidth + Theme.spacing : 0)
    readonly property bool timerShown: !timer.empty && bar.afterSpeed >= timer.implicitWidth + Theme.spacing
    readonly property real afterTimer: bar.afterSpeed - (bar.timerShown ? timer.implicitWidth + Theme.spacing : 0)
    readonly property bool guestsShown: !guests.empty && bar.afterTimer >= guests.implicitWidth + Theme.spacing
    readonly property real afterGuests: bar.afterTimer - (bar.guestsShown ? guests.implicitWidth + Theme.spacing : 0)
    readonly property bool levelShown: bar.volumeShown && bar.afterGuests >= volume.levelWidth + Theme.spacing
    readonly property real sliderWidth: Math.min(Theme.baseSize * 7, bar.afterGuests - volume.levelWidth - Theme.spacing * 2)
    readonly property bool sliderShown: bar.levelShown && bar.sliderWidth >= Theme.baseSize * 4.5

    // What plugins show in the bar, from the `Plugins` singleton's JSON: a
    // sleep timer that is running, and any other. The first has its panel
    // in the menu; the second go there when the bar is too narrow for them.
    readonly property var drawn: bar.read(Plugins.playerBar)
    readonly property string drawnByTimer: JSON.stringify(bar.drawn.filter(entry => bar.isTimer(entry)))
    readonly property string drawnByGuests: JSON.stringify(bar.drawn.filter(entry => !bar.isTimer(entry)))
    readonly property var timers: bar.read(Plugins.sleepTimer)
    // How the timer stands: the second thing its panel says, the first
    // being what it is.
    readonly property string timerNote: (bar.timers[0]?.widgets ?? []).filter(widget => widget.kind === "text")[1]?.text ?? ""

    function isTimer(entry) {
        return bar.timers.length > 0 && (entry.provides ?? []).indexOf("sleep-timer") >= 0;
    }

    function read(json) {
        try {
            const entries = JSON.parse(json);
            return Array.isArray(entries) ? entries : [];
        } catch (error) {
            return [];
        }
    }

    implicitHeight: content.implicitHeight + Theme.spacing * 2
    color: Theme.surface

    ColumnLayout {
        id: content

        anchors.fill: parent
        anchors.leftMargin: bar.inset
        anchors.rightMargin: bar.inset
        anchors.topMargin: Theme.spacing
        anchors.bottomMargin: Theme.spacing
        spacing: Theme.spacing

        // Shown when the core reports a problem, such as a track that
        // cannot be played.
        RowLayout {
            Layout.fillWidth: true
            visible: Player.error.length > 0
            spacing: Theme.spacing * 2

            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                text: Player.error
                color: Theme.danger
                wrapMode: Text.WordWrap
            }

            PageButton {
                text: qsTr("Dismiss")
                onClicked: Player.dismissError()
            }
        }

        Item {
            Layout.fillWidth: true
            Layout.fillHeight: true
            implicitHeight: middle.implicitHeight

            // What is playing.
            RowLayout {
                anchors.left: parent.left
                anchors.verticalCenter: parent.verticalCenter
                width: bar.sideWidth
                spacing: bar.gap

                CoverArt {
                    visible: bar.coverShown
                    Layout.preferredWidth: bar.coverSide
                    Layout.preferredHeight: bar.coverSide
                    source: Player.art
                }

                RowLayout {
                    Layout.fillWidth: true
                    spacing: bar.tight

                    // As wide as the names are, so the heart is beside
                    // them, and no wider than there is room.
                    ColumnLayout {
                        id: names

                        Layout.fillWidth: true
                        Layout.maximumWidth: Math.ceil(names.implicitWidth) + 1
                        spacing: Theme.spacing / 4

                        // The title leads to the album, the line under it to
                        // the artist, when the track says where they are:
                        // with a click, or with Tab and then Enter.
                        Label {
                            textFormat: Text.PlainText
                            id: titleLink

                            Layout.fillWidth: true
                            text: Player.hasTrack ? Player.title : qsTr("Nothing playing")
                            color: Player.hasTrack ? Theme.text : Theme.textMuted
                            elide: Text.ElideRight
                            font.weight: Font.DemiBold
                            font.underline: (titleArea.containsMouse || titleLink.activeFocus) && titleArea.enabled
                            activeFocusOnTab: titleArea.enabled
                            Accessible.role: titleArea.enabled ? Accessible.Link : Accessible.StaticText
                            Accessible.name: titleArea.enabled ? qsTr("%1: go to the album").arg(titleLink.text) : titleLink.text
                            Keys.onReturnPressed: titleArea.clicked(null)
                            Keys.onEnterPressed: titleArea.clicked(null)

                            background: Rectangle {
                                color: "transparent"
                                radius: Theme.radius / 2
                                border.width: titleLink.activeFocus ? 2 : 0
                                border.color: Theme.text
                            }

                            MouseArea {
                                id: titleArea

                                anchors.fill: parent
                                enabled: Player.hasTrack && Player.albumId.length > 0
                                hoverEnabled: true
                                cursorShape: enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
                                onClicked: bar.pageRequested("album", Player.albumId)
                            }
                        }

                        Label {
                            textFormat: Text.PlainText
                            id: artistLink

                            Layout.fillWidth: true
                            visible: Player.hasTrack
                            text: Player.status === "loading" ? qsTr("Loading...") : Player.artists
                            color: Theme.textMuted
                            elide: Text.ElideRight
                            font.pixelSize: Sizes.small
                            font.underline: (artistArea.containsMouse || artistLink.activeFocus) && artistArea.enabled
                            activeFocusOnTab: artistArea.enabled
                            Accessible.role: artistArea.enabled ? Accessible.Link : Accessible.StaticText
                            Accessible.name: artistArea.enabled ? qsTr("%1: go to the artist").arg(artistLink.text) : artistLink.text
                            Keys.onReturnPressed: artistArea.clicked(null)
                            Keys.onEnterPressed: artistArea.clicked(null)

                            background: Rectangle {
                                color: "transparent"
                                radius: Theme.radius / 2
                                border.width: artistLink.activeFocus ? 2 : 0
                                border.color: Theme.text
                            }

                            MouseArea {
                                id: artistArea

                                anchors.fill: parent
                                enabled: Player.hasTrack && Player.artistId.length > 0 && Player.status !== "loading"
                                hoverEnabled: true
                                cursorShape: enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
                                onClicked: bar.pageRequested("artist", Player.artistId)
                            }
                        }
                    }

                    IconButton {
                        visible: bar.canRate
                        glyph: Player.liked ? "heart-filled" : "heart"
                        subtle: !Player.liked
                        onClicked: Account.rate(Player.trackId, !Player.liked)
                        says: Player.liked ? qsTr("Remove from liked songs") : qsTr("Like")
                    }

                    Item {
                        Layout.fillWidth: true
                    }
                }
            }

            // The transport, and where in the track it is.
            ColumnLayout {
                id: middle

                anchors.centerIn: parent
                width: bar.middleWidth
                spacing: 0

                RowLayout {
                    id: transport

                    Layout.alignment: Qt.AlignHCenter
                    spacing: bar.width >= Theme.baseSize * 60 ? Theme.spacing : bar.tight

                    IconButton {
                        glyph: "shuffle"
                        toggle: true
                        active: Player.shuffle
                        onClicked: Player.toggleShuffle()
                        says: Player.shuffle ? qsTr("Shuffle: on") : qsTr("Shuffle: off")
                    }

                    IconButton {
                        glyph: "previous"
                        enabled: Player.hasTrack
                        onClicked: Player.previous()
                        says: qsTr("Previous")
                    }

                    IconButton {
                        glyph: Player.status === "playing" || Player.status === "loading" ? "pause" : "play"
                        primary: true
                        enabled: Player.hasTrack
                        onClicked: Player.toggle()
                        says: glyph === "pause" ? qsTr("Pause") : qsTr("Play")
                    }

                    IconButton {
                        glyph: "next"
                        enabled: Player.hasTrack
                        onClicked: Player.next()
                        says: qsTr("Next")
                    }

                    IconButton {
                        glyph: Player.repeat === "one" ? "repeat-one" : "repeat"
                        toggle: true
                        active: Player.repeat !== "off"
                        onClicked: Player.cycleRepeat()
                        says: {
                            if (Player.repeat === "all")
                                return qsTr("Repeat: the whole queue");
                            if (Player.repeat === "one")
                                return qsTr("Repeat: this song");
                            return qsTr("Repeat: off");
                        }
                    }
                }

                RowLayout {
                    Layout.fillWidth: true
                    spacing: Theme.spacing

                    Label {
                        textFormat: Text.PlainText
                        id: reached

                        // Room for the length, so that the slider stays
                        // where it is as the time gets longer.
                        Layout.minimumWidth: length.implicitWidth
                        horizontalAlignment: Text.AlignRight
                        text: Player.positionText
                        color: Theme.textMuted
                        font.pixelSize: Theme.baseSize * 0.85
                    }

                    ThemedSlider {
                        id: seek

                        Layout.fillWidth: true
                        enabled: Player.hasTrack && Player.duration > 0
                        from: 0
                        to: Math.max(Player.duration, 1)
                        // What Left and Right move it by, in seconds; the
                        // mouse is not held to it.
                        stepSize: 5
                        Accessible.name: qsTr("Position")

                        // Follow playback, except while the user is
                        // dragging. An arrow key is a press too: the slider
                        // is then left where it is, not put back at the
                        // start. A broadcast has got nowhere along anything.
                        Binding {
                            seek.value: Player.live ? 0 : Player.position
                            when: !seek.pressed
                            restoreMode: Binding.RestoreNone
                        }

                        // The track it was taken hold of in. Let go of
                        // after that one has ended, it leaves the next one
                        // where it is.
                        property string heldIn: ""

                        onPressedChanged: {
                            if (seek.pressed)
                                seek.heldIn = Player.trackId;
                            else if (seek.heldIn === Player.trackId)
                                Player.seek(seek.value);
                        }
                    }

                    // A broadcast has no length: the bar is off, and this
                    // says why.
                    Label {
                        id: length

                        textFormat: Text.PlainText
                        // As much room as on the other side, so that the
                        // slider is under the buttons with nothing playing
                        // too.
                        Layout.minimumWidth: reached.implicitWidth
                        text: Player.live ? qsTr("Live") : Player.durationText
                        color: Theme.textMuted
                        font.pixelSize: Theme.baseSize * 0.85
                    }
                }
            }

            // The ways to the rest.
            RowLayout {
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                spacing: bar.tight

                // What any other plugin shows in the player bar.
                Item {
                    visible: bar.guestsShown
                    implicitWidth: guests.implicitWidth
                    implicitHeight: guests.implicitHeight
                    Layout.rightMargin: Theme.spacing - bar.tight

                    PluginWidgets {
                        id: guests

                        json: bar.drawnByGuests
                        inRow: true
                    }
                }

                // A sleep timer that is running.
                Item {
                    visible: bar.timerShown
                    implicitWidth: timer.implicitWidth
                    implicitHeight: timer.implicitHeight
                    Layout.rightMargin: Theme.spacing - bar.tight

                    PluginWidgets {
                        id: timer

                        json: bar.drawnByTimer
                        inRow: true
                    }
                }

                // The speed, while it is not the normal one.
                Button {
                    id: speed

                    visible: bar.speedShown
                    Layout.rightMargin: Theme.spacing - bar.tight
                    implicitHeight: Sizes.compact
                    implicitWidth: Math.ceil(Math.max(implicitContentWidth + leftPadding + rightPadding, Theme.baseSize * 2.6))
                    leftPadding: Theme.spacing
                    rightPadding: Theme.spacing
                    enabled: !bar.speedFixed
                    text: speedMenu.written(Player.speed)
                    Accessible.name: qsTr("Playback speed: %1").arg(speed.text)
                    ToolTip.visible: hovered && !speedMenu.visible
                    ToolTip.delay: 600
                    ToolTip.text: qsTr("Playback speed")
                    onClicked: speedMenu.openFor(speed.visualFocus)
                    Keys.onReturnPressed: speed.click()
                    Keys.onEnterPressed: speed.click()
                    // It goes when the speed is back to normal, and what
                    // it did is in the menu.
                    onVisibleChanged: {
                        if (!speed.visible && speed.activeFocus)
                            more.forceActiveFocus(speed.focusReason);
                    }

                    contentItem: Label {
                        textFormat: Text.PlainText
                        text: speed.text
                        color: Theme.accent
                        font.pixelSize: Sizes.small
                        font.weight: Font.DemiBold
                        horizontalAlignment: Text.AlignHCenter
                        verticalAlignment: Text.AlignVCenter
                    }

                    background: Rectangle {
                        radius: Theme.radius
                        color: speed.down || speed.hovered || speedMenu.visible ? Theme.surfaceRaised : "transparent"
                        border.width: speed.visualFocus ? 2 : 1
                        border.color: speed.visualFocus ? Theme.text : Theme.border
                    }
                }

                // Opens the page of the song's lyrics, and closes it. Not
                // there when nothing gives lyrics and the user does not
                // want to be told of what would.
                IconButton {
                    visible: bar.lyricsThere
                    glyph: "lyrics"
                    toggle: true
                    active: bar.lyricsOpen
                    onClicked: bar.lyricsToggled()
                    says: bar.lyricsOpen ? qsTr("Hide the lyrics") : qsTr("Show the lyrics")
                    tip: qsTr("Lyrics (Ctrl+L)")
                }

                IconButton {
                    glyph: "queue"
                    toggle: true
                    active: bar.queueOpen
                    onClicked: bar.queueToggled()
                    says: bar.queueOpen ? qsTr("Hide the queue") : qsTr("Show the queue")
                    tip: qsTr("Queue")
                }

                VolumeControl {
                    id: volume

                    visible: bar.volumeShown
                    showSlider: bar.sliderShown
                    showLevel: bar.levelShown
                    sliderWidth: bar.sliderWidth
                }

                // Everything else. The dot under it says that something in
                // there is not as it usually is and has no room out here.
                IconButton {
                    id: more

                    glyph: "more"
                    toggle: true
                    active: (bar.speedChanged && !bar.speedShown) || (!timer.empty && !bar.timerShown) || (!guests.empty && !bar.guestsShown)
                    says: qsTr("More")
                    onClicked: more.menuMade?.visible ? more.menuMade.close() : more.menu().openFor(more.visualFocus)

                    // Made the first time it is opened, since it is half
                    // a megabyte.
                    property PlayerMenu menuMade: null

                    function menu() {
                        if (!more.menuMade)
                            more.menuMade = menuComponent.createObject(more);
                        return more.menuMade;
                    }

                    Component {
                        id: menuComponent

                        PlayerMenu {
                            id: menu

                            // Above the button: the bar is at the bottom.
                            x: more.width - menu.width
                            y: -menu.height - Theme.spacing / 2
                            speed: speedMenu.written(Player.speed)
                            speedFixed: bar.speedFixed
                            commentsOpen: bar.commentsOpen
                            timerThere: bar.timers.length > 0
                            timerNote: bar.timerNote
                            guestsThere: guestPanel.there
                            volumeThere: !bar.levelShown
                            canRate: bar.canRate
                            onSpeedRequested: speedMenu.openFor(menu.byKey)
                            onCommentsRequested: bar.commentsToggled()
                            onMiniRequested: bar.miniRequested()
                            onTimerRequested: timerPanel.openFor(menu.byKey)
                            onGuestsRequested: guestPanel.openFor(menu.byKey)
                            onVolumeRequested: volumePanel.openFor(menu.byKey)
                            onClosed: {
                                if (menu.byKey && more.activeFocus)
                                    more.focusReason = Qt.TabFocusReason;
                            }
                        }
                    }

                    SpeedMenu {
                        id: speedMenu

                        x: more.width - speedMenu.width
                        y: -speedMenu.height - Theme.spacing / 2
                        onClosed: {
                            const back = speed.activeFocus ? speed : more;
                            if (speedMenu.byKey && back.activeFocus)
                                back.focusReason = Qt.TabFocusReason;
                        }
                    }

                    BarPanel {
                        id: volumePanel

                        contentItem: VolumeControl {
                            sliderWidth: Theme.baseSize * 9
                        }
                    }

                    // What a sleep timer shows. It is there for as long as
                    // the plugin runs.
                    BarPanel {
                        id: timerPanel

                        readonly property bool there: bar.timers.length > 0

                        width: Theme.baseSize * 16
                        onThereChanged: {
                            if (!timerPanel.there)
                                timerPanel.close();
                        }

                        contentItem: PluginWidgets {
                            json: Plugins.sleepTimer
                            // One is as a rule the only one, and says by
                            // itself what it is.
                            named: bar.timers.length > 1
                        }
                    }

                    // What the bar is too narrow for.
                    BarPanel {
                        id: guestPanel

                        readonly property bool there: !guests.empty && !bar.guestsShown

                        width: Theme.baseSize * 20
                        onThereChanged: {
                            if (!guestPanel.there)
                                guestPanel.close();
                        }

                        contentItem: PluginWidgets {
                            json: bar.drawnByGuests
                            named: true
                        }
                    }
                }
            }
        }
    }
}
