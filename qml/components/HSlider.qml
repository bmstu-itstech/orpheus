import QtQuick
import org.orpheus.ui

// Horizontal slider 0..1 without keyboard focus. `moved` fires continuously while dragging
// (live runtime value), `committed` once when the gesture ends (persisted, one undo step) —
// the same contract as Fader.qml. While dragging, `value` bindings from the model are ignored.
Item {
    id: s
    property real value: 0
    property real shown: ma.pressed ? dragValue : value
    property real dragValue: 0
    property color fill: Theme.c.accent
    property bool live: true
    signal moved(real value)
    signal committed(real value)
    implicitHeight: 20
    implicitWidth: 120
    opacity: enabled ? 1 : 0.4

    Rectangle {
        id: track
        anchors.verticalCenter: parent.verticalCenter
        width: parent.width
        height: 4
        radius: 2
        color: Theme.c.bg
        border.color: Theme.c.border
        Rectangle {
            width: Math.max(0, Math.min(1, s.shown)) * parent.width
            height: parent.height
            radius: 2
            color: s.fill
        }
    }
    Rectangle {
        width: 12; height: 12
        radius: 6
        anchors.verticalCenter: parent.verticalCenter
        x: Math.max(0, Math.min(1, s.shown)) * (s.width - width)
        color: ma.pressed ? Theme.c.text : Theme.c.textDim
    }
    MouseArea {
        id: ma
        anchors.fill: parent
        cursorShape: Qt.PointingHandCursor
        function at(x) { return Math.max(0, Math.min(1, x / Math.max(1, s.width))) }
        onPressed: (e) => { s.dragValue = at(e.x); if (s.live) s.moved(s.dragValue) }
        onPositionChanged: (e) => { if (pressed) { s.dragValue = at(e.x); if (s.live) s.moved(s.dragValue) } }
        onReleased: s.committed(s.dragValue)
    }
}
