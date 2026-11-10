import QtQuick
import org.orpheus.ui

// Vertical fader, position 0..1 (the dB law lives in Rust: fader.rs). Double-click → 0 dB.
// `moved` fires continuously while dragging (live gain); `committed` once the gesture ends
// (release, double-click, end of wheel scrolling) — that value is saved in the project.
Item {
    id: f
    property real pos: 0.75
    property bool dragging: ma.pressed
    signal moved(real pos)
    signal committed(real pos)
    property real lastPos: pos
    implicitWidth: 28
    Rectangle {
        width: 4
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.top: parent.top
        anchors.bottom: parent.bottom
        radius: 2
        color: Theme.c.bg
        border.color: Theme.c.border
    }
    // 0 dB tick
    Rectangle {
        width: 14; height: 1
        anchors.horizontalCenter: parent.horizontalCenter
        y: (f.height - knob.height) * (1 - 0.75) + knob.height / 2
        color: Theme.c.textFaint
    }
    Rectangle {
        id: knob
        width: 26; height: 14
        radius: 3
        anchors.horizontalCenter: parent.horizontalCenter
        y: (f.height - height) * (1 - f.pos)
        color: ma.pressed ? Theme.c.text : Theme.c.textDim
        Rectangle { width: parent.width - 6; height: 1; anchors.centerIn: parent; color: Theme.c.bg }
    }
    MouseArea {
        id: ma
        anchors.fill: parent
        cursorShape: Qt.SizeVerCursor
        preventStealing: true
        function setFrom(y) {
            const p = 1 - Math.max(0, Math.min(1, (y - knob.height / 2) / (f.height - knob.height)))
            f.lastPos = p
            f.moved(p)
        }
        onPressed: (e) => setFrom(e.y)
        onPositionChanged: (e) => { if (pressed) setFrom(e.y) }
        onReleased: f.committed(f.lastPos)
        onDoubleClicked: { f.lastPos = 0.75; f.moved(0.75); f.committed(0.75) }
    }
    WheelHandler {
        onWheel: (e) => {
            f.lastPos = Math.max(0, Math.min(1, f.pos + (e.angleDelta.y > 0 ? 0.01 : -0.01)))
            f.moved(f.lastPos)
            wheelDone.restart()
        }
    }
    Timer { id: wheelDone; interval: 400; onTriggered: f.committed(f.lastPos) }
}
