import QtQuick
import org.orpheus.ui

// One vertical meter bar (AUD-52): RMS body, peak line, peak hold tick. Values are 0..1 on a
// −60…+6 dBFS scale (computed in Rust).
Item {
    id: m
    property real rms: 0
    property real peak: 0
    property real hold: 0
    implicitWidth: 6
    Rectangle { anchors.fill: parent; color: Theme.c.bg; radius: 1 }
    Rectangle {
        anchors.bottom: parent.bottom
        width: parent.width
        height: parent.height * m.rms
        radius: 1
        gradient: Gradient {
            GradientStop { position: 0.0; color: Theme.c.meterHigh }
            GradientStop { position: 0.12; color: Theme.c.meterMid }
            GradientStop { position: 0.35; color: Theme.c.meterLow }
            GradientStop { position: 1.0; color: Theme.c.meterLow }
        }
    }
    Rectangle {
        width: parent.width; height: 1
        y: parent.height * (1 - m.peak)
        visible: m.peak > 0.01
        color: Theme.c.text
        opacity: 0.6
    }
    Rectangle {
        width: parent.width; height: 2
        y: parent.height * (1 - m.hold)
        visible: m.hold > 0.01
        color: m.hold > 0.9 ? Theme.c.meterHigh : Theme.c.meterMid
    }
}
