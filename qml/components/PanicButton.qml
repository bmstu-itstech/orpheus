import QtQuick
import org.orpheus.ui

// PANIC: fires only after holding ≥ panic_hold (0.5 s default) or on a double click
// (SAFE-02). The gesture logic is in Rust (panic_gesture.rs); this draws the progress ring.
Rectangle {
    id: p
    property real progress: 0
    property bool compact: false
    implicitWidth: compact ? 96 : 116
    implicitHeight: 52
    radius: Theme.r.lg
    color: ma.pressed ? Theme.c.panicHover : (ma.containsMouse ? Qt.lighter(Theme.c.panic, 1.08) : Theme.c.panic)
    border.width: 1
    border.color: Qt.lighter(Theme.c.panic, 1.3)

    Canvas {
        id: ring
        width: 30; height: 30
        anchors.left: parent.left
        anchors.leftMargin: Theme.sp.sm
        anchors.verticalCenter: parent.verticalCenter
        onPaint: {
            const ctx = getContext("2d")
            ctx.reset()
            ctx.lineWidth = 3
            ctx.strokeStyle = Qt.rgba(1, 1, 1, 0.25)
            ctx.beginPath(); ctx.arc(15, 15, 12, 0, 2 * Math.PI); ctx.stroke()
            if (p.progress > 0) {
                ctx.strokeStyle = "#ffffff"
                ctx.beginPath()
                ctx.arc(15, 15, 12, -Math.PI / 2, -Math.PI / 2 + 2 * Math.PI * p.progress)
                ctx.stroke()
            }
        }
        Connections { target: p; function onProgressChanged() { ring.requestPaint() } }
    }
    Column {
        anchors.left: ring.right
        anchors.leftMargin: Theme.sp.xs
        anchors.right: parent.right
        anchors.verticalCenter: parent.verticalCenter
        Label { text: qsTr("PANIC"); font.pixelSize: Theme.f.lg; font.weight: Font.Bold; color: "white" }
        Label { text: qsTr("hold"); font.pixelSize: Theme.f.xs; color: Qt.rgba(1, 1, 1, 0.7) }
    }
    Timer {
        id: poll
        interval: 33
        repeat: true
        onTriggered: p.progress = Backend.panicPoll()
    }
    MouseArea {
        id: ma
        anchors.fill: parent
        hoverEnabled: true
        cursorShape: Qt.PointingHandCursor
        onPressed: { Backend.panicPress(); poll.start() }
        onReleased: { Backend.panicRelease(); poll.stop(); p.progress = 0 }
        onCanceled: { Backend.panicRelease(); poll.stop(); p.progress = 0 }
    }
    ToolTipLite {
        text: qsTr("Hold for half a second or double-click. Esc stops cues without panic.")
        shown: ma.containsMouse && !ma.pressed
    }
}
