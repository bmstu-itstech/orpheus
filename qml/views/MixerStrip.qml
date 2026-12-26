import QtQuick
import QtQuick.Layouts
import org.orpheus.ui
import "../menu"

// One bus strip (AUD-52): stereo peak/RMS meters with peak hold and clip LED, fader with log
// law (−∞…+12 dB), mute, solo. Changes apply live (bus.gain / bus.mute / bus.solo) and are
// saved in the project (bus.update: undo, unsaved-changes marker) when the gesture ends.
Rectangle {
    id: strip
    required property string uid
    required property string name
    required property real pos
    required property bool mute
    required property bool solo
    required property bool master
    required property var eq
    required property bool eqActive
    property var meter: null
    property real userPos: -1
    property bool userMute: mute
    property bool userSolo: solo
    property real livePos: pos
    readonly property real shownPos: userPos >= 0 ? userPos : livePos
    // The project (pos/mute/solo) wins again once it changes — e.g. after the commit or Undo.
    onPosChanged: if (!fader.dragging) userPos = -1
    onMuteChanged: userMute = mute
    onSoloChanged: userSolo = solo

    radius: Theme.r.md
    color: master ? Theme.c.raised : Theme.c.panelAlt
    border.color: Theme.c.border

    function send(o) { Backend.send(JSON.stringify(o)) }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: Theme.sp.xs + 2
        spacing: Theme.sp.xs
        RowLayout {
            Layout.fillWidth: true
            Label {
                Layout.fillWidth: true
                text: strip.name
                font.pixelSize: Theme.f.sm
                font.weight: strip.master ? Font.DemiBold : Font.Medium
                horizontalAlignment: Text.AlignHCenter
            }
        }
        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 3
            Item { Layout.fillWidth: true }
            Meter {
                Layout.fillHeight: true
                rms: strip.meter ? strip.meter.rmsL : 0
                peak: strip.meter ? strip.meter.peakL : 0
                hold: strip.meter ? strip.meter.holdL : 0
            }
            Meter {
                Layout.fillHeight: true
                rms: strip.meter ? strip.meter.rmsR : 0
                peak: strip.meter ? strip.meter.peakR : 0
                hold: strip.meter ? strip.meter.holdR : 0
            }
            Fader {
                id: fader
                Layout.fillHeight: true
                Layout.leftMargin: 4
                pos: strip.shownPos
                onMoved: (p) => { strip.userPos = p; Backend.setBusGain(strip.uid, p) }
                onCommitted: (p) => { Backend.commitBusGain(strip.uid, p); strip.userPos = -1 }
            }
            Item { Layout.fillWidth: true }
        }
        RowLayout {
            Layout.fillWidth: true
            spacing: 2
            Rectangle {   // clip LED
                implicitWidth: 8; implicitHeight: 8; radius: 4
                color: strip.meter && strip.meter.clip ? Theme.c.error : Theme.c.bg
                border.color: Theme.c.border
                ToolTipLite { text: qsTr("Clip"); shown: false }
            }
            Label {
                Layout.fillWidth: true
                text: Backend.faderLabel(strip.shownPos) + " dB"
                font.pixelSize: Theme.f.xs
                font.family: Theme.f.mono
                horizontalAlignment: Text.AlignHCenter
                dim: true
            }
        }
        RowLayout {
            Layout.fillWidth: true
            spacing: 2
            Btn {
                Layout.fillWidth: true
                implicitHeight: 22
                text: "M"
                fontSize: Theme.f.xs
                tint: strip.userMute ? Theme.c.error : Theme.c.raised
                tip: qsTr("Mute")
                onClicked: { strip.userMute = !strip.userMute; Backend.setBusFlag(strip.uid, "mute", strip.userMute) }
            }
            Btn {
                Layout.fillWidth: true
                implicitHeight: 22
                visible: !strip.master
                text: "S"
                fontSize: Theme.f.xs
                tint: strip.userSolo ? Theme.c.warning : Theme.c.raised
                tip: qsTr("Solo")
                onClicked: { strip.userSolo = !strip.userSolo; Backend.setBusFlag(strip.uid, "solo", strip.userSolo) }
            }
            Btn {
                Layout.fillWidth: true
                implicitHeight: 22
                text: "EQ"
                fontSize: Theme.f.xs
                tint: strip.eqActive ? Theme.c.accent : Theme.c.raised
                tip: qsTr("Equalizer")
                onClicked: win.openEqualizer(strip.uid, strip.name)
            }
        }
    }

    MouseArea {
        anchors.fill: parent
        acceptedButtons: Qt.RightButton
        onClicked: (mouse) => {
            if (mouse.button === Qt.RightButton) {
                stripMenu.popup()
            }
        }
    }

    AppMenu {
        id: stripMenu
        AppMenuItem {
            text: qsTr("Open Equalizer")
            onTriggered: win.openEqualizer(strip.uid, strip.name)
        }
        AppMenuItem {
            text: qsTr("Delete Bus")
            visible: !strip.master && strip.name !== "Music" && strip.name.toLowerCase() !== "presentation"
            enabled: !strip.master && strip.name !== "Music" && strip.name.toLowerCase() !== "presentation"
            onTriggered: Backend.removeBus(strip.uid)
        }
    }
}
