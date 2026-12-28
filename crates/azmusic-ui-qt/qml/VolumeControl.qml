// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The volume: a button that silences the player and brings it back, a
// slider, and the same as a percentage that can be typed.
//
// The percentage is the finer of the two. A wheel notch anywhere over the
// control is two of them, or one with Shift held; the arrow keys move the
// slider by one; and typing a number sets it outright.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

RowLayout {
    id: control

    // Whether there is room for the slider, and for the percentage.
    property bool showSlider: true
    property bool showLevel: true

    // How wide the slider is, and how much room the percentage takes.
    property real sliderWidth: Theme.baseSize * 6
    readonly property real levelWidth: Math.ceil(widest.advanceWidth + Theme.spacing)

    // Gives the keyboard to the slider, or to nothing when it is hidden.
    function leaveField() {
        if (slider.visible)
            slider.forceActiveFocus();
        else
            field.focus = false;
    }

    // How far one notch of a mouse wheel moves the volume, in percent,
    // and how far with Shift held.
    property real notch: 2
    property real fineNotch: 1

    // How far the fingers travel on a touchpad for one percent.
    property real touchpadTravel: 12

    // Movement that has not yet added up to a whole percent: a wheel that
    // reports parts of a notch, or fingers on a touchpad.
    property real pending: 0

    // Moves the volume by a number of percent, which need not be whole.
    function turn(percent) {
        control.pending += percent;
        const whole = control.pending > 0 ? Math.floor(control.pending) : Math.ceil(control.pending);
        if (whole === 0)
            return;
        control.pending -= whole;
        Player.changeVolumePercent(Player.volumePercent + whole);
    }

    spacing: Theme.spacing

    // A wheel is told from a touchpad by the scroll phase, as in
    // WheelScroll: under Wayland a wheel notch carries a distance in
    // pixels too.
    WheelHandler {
        target: null
        orientation: Qt.Vertical
        acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad

        onWheel: event => {
            const fine = (event.modifiers & Qt.ShiftModifier) !== 0;
            switch (event.phase) {
            case Qt.NoScrollPhase:
                control.turn(event.angleDelta.y / 120 * (fine ? control.fineNotch : control.notch));
                break;
            case Qt.ScrollBegin:
            case Qt.ScrollEnd:
                control.pending = 0;
                break;
            default:
                // An update. A touchpad that gives no distance in pixels
                // gives an angle, eight to the pixel.
                const travel = event.pixelDelta.y !== 0 ? event.pixelDelta.y : event.angleDelta.y / 8;
                control.turn(travel / control.touchpadTravel / (fine ? 2 : 1));
            }
        }
    }

    IconButton {
        readonly property bool silent: Player.volumePercent === 0

        glyph: silent ? "volume-off" : "volume"
        subtle: !silent
        says: silent ? qsTr("Unmute") : qsTr("Mute")
        onClicked: Player.toggleMute()
    }

    ThemedSlider {
        id: slider

        Layout.preferredWidth: control.sliderWidth
        visible: control.showSlider
        from: 0
        to: 1
        // Left and Right move it by one percent; so do Up and Down,
        // which a slider lying flat does not take by itself.
        stepSize: 0.01
        Keys.onUpPressed: Player.changeVolumePercent(Player.volumePercent + 1)
        Keys.onDownPressed: Player.changeVolumePercent(Player.volumePercent - 1)
        // The wheel is handled above, for the whole control.
        wheelEnabled: false
        Accessible.name: qsTr("Volume")
        onMoved: Player.changeVolumePercent(slider.value * 100)

        // Follow the player, except while the user is dragging. An
        // arrow key counts as a press too, and the slider must then be
        // left where it is, not put back where it was before this took
        // hold of it, which is at nothing.
        Binding {
            slider.value: Player.volumePercent / 100
            when: !slider.pressed
            restoreMode: Binding.RestoreNone
        }
    }

    // The percentage. Pressing it selects the number, to type another.
    TextInput {
        id: field

        // Set when Escape leaves the field, so that what was typed is
        // dropped rather than used.
        property bool dropped: false

        function use() {
            const digits = field.text.replace(/[^0-9]/g, "");
            if (!field.dropped && digits.length > 0)
                Player.changeVolumePercent(parseInt(digits, 10));
            field.dropped = false;
        }

        Layout.preferredWidth: control.levelWidth
        visible: control.showLevel
        horizontalAlignment: Text.AlignRight
        color: field.activeFocus ? Theme.text : Theme.textMuted
        font.pixelSize: Sizes.small
        selectByMouse: true
        selectionColor: Theme.accent
        selectedTextColor: Theme.accentText
        inputMethodHints: Qt.ImhDigitsOnly
        maximumLength: 4
        activeFocusOnTab: true
        Accessible.role: Accessible.EditableText
        Accessible.name: qsTr("Volume, as a percentage")

        // Follow the player, except while the user is typing.
        Binding {
            field.text: qsTr("%1%").arg(Player.volumePercent)
            when: !field.activeFocus
            restoreMode: Binding.RestoreNone
        }

        onActiveFocusChanged: {
            if (field.activeFocus)
                field.selectAll();
        }
        onEditingFinished: field.use()
        // Leaving the field is what uses the number, or drops it.
        onAccepted: control.leaveField()
        Keys.onEscapePressed: {
            field.dropped = true;
            control.leaveField();
        }

        TextMetrics {
            id: widest

            font: field.font
            text: qsTr("%1%").arg(100)
        }

        HoverHandler {
            cursorShape: Qt.IBeamCursor
        }

        Rectangle {
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.bottom
            height: 1
            visible: field.activeFocus
            color: Theme.accent
        }
    }
}
