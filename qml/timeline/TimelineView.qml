import QtQuick
import QtQuick.Controls.Basic as C
import QtQuick.Layouts
import org.orpheus.ui

// Timeline tab (§14.5, TL-01..07). Layout and input only: the editor state, hit testing,
// snapping and every edit live in Rust (TimelineBackend / sd_ui::timeline_view); the tracks are
// painted by one TimelineCanvas from a viewport-culled draw list (TL-07).
FocusScope {
    id: root
    property DragGhost ghost
    property bool editable: true

    // Viewport (owned here, mirrored to Rust on every change).
    property real originUs: 0
    property real pxPerSec: 40
    property real scrollY: 0
    property real trackH: 44
    property var info: ({})
    property var status: ({ state: "stopped", position: "00:00.000", position_us: 0 })
    property string note: ""
    property string noteLevel: "info"
    property string timeMode: "clock"
    property bool snapOn: true
    readonly property bool hasTimeline: (info.id || "") !== ""
    readonly property var tracks: info.tracks || []
    readonly property real lengthUs: info.length_us || 0
    readonly property real topH: info.top || 48

    function pushViewport() {
        TimelineBackend.setViewport(root.originUs, root.pxPerSec, root.scrollY, root.trackH,
                                    canvas.width, canvas.height)
    }
    property string fittedId: ""
    function reload() {
        root.info = JSON.parse(TimelineBackend.info())
        // A freshly opened timeline starts zoomed to fit.
        if (root.hasTimeline && root.info.id !== root.fittedId && canvas.width > 100) {
            root.fittedId = root.info.id
            root.zoomFit()
        }
    }
    function act(name, arg) { TimelineBackend.action(name, arg === undefined ? "" : String(arg)) }
    function clampScroll() {
        const maxY = Math.max(0, root.tracks.length * root.trackH - (canvas.height - root.topH) + 20)
        root.scrollY = Math.max(0, Math.min(root.scrollY, maxY))
        root.originUs = Math.max(0, root.originUs)
    }
    function zoomAt(x, factor) {
        const t = root.originUs + x / root.pxPerSec * 1e6
        root.pxPerSec = Math.max(0.02, Math.min(4000, root.pxPerSec * factor))
        root.originUs = Math.max(0, t - x / root.pxPerSec * 1e6)
    }
    function zoomFit() {
        const len = Math.max(root.lengthUs, 10e6) / 1e6
        root.pxPerSec = Math.max(0.02, (canvas.width - 40) / len)
        root.originUs = 0
    }
    function say(level, text) {
        root.noteLevel = level
        root.note = text
        noteTimer.restart()
    }
    function messageText(text) {
        if (text.indexOf("copied:") === 0) return qsTr("Copied %1 clip(s)").arg(text.substring(7))
        if (text === "cueAdded") return qsTr("Timeline cue added to the Cue List")
        return text
    }

    onOriginUsChanged: pushViewport()
    onPxPerSecChanged: pushViewport()
    onScrollYChanged: pushViewport()
    onTrackHChanged: pushViewport()

    Connections {
        target: TimelineBackend
        function onRevisionChanged() { canvas.update() }
        function onDocChanged() { root.reload() }
        function onMessage(level, text) { root.say(level, root.messageText(text)) }
    }
    Timer { id: noteTimer; interval: 4000; onTriggered: root.note = "" }
    // Playhead from telemetry (≈ 30 Hz) while the tab is visible.
    Timer {
        interval: 33
        repeat: true
        running: root.visible && root.hasTimeline
        onTriggered: {
            root.status = JSON.parse(TimelineBackend.poll())
            if (root.status.state === "playing") {
                const x = (root.status.position_us - root.originUs) / 1e6 * root.pxPerSec
                if (x > canvas.width * 0.92 || x < 0)
                    root.originUs = Math.max(0, root.status.position_us - canvas.width * 0.1 / root.pxPerSec * 1e6)
            }
        }
    }
    Component.onCompleted: { reload(); pushViewport() }

    // Keys that only make sense here; everything else bubbles up to the main window (GO…).
    Keys.onPressed: (e) => {
        const cmd = (e.modifiers & (Qt.ControlModifier | Qt.MetaModifier)) !== 0
        if (!root.editable || !root.hasTimeline) return
        if (e.key === Qt.Key_S && !cmd) { root.act("split"); e.accepted = true }
        else if (e.key === Qt.Key_Delete || e.key === Qt.Key_Backspace) {
            root.act((e.modifiers & Qt.ShiftModifier) ? "rippleDelete" : "delete"); e.accepted = true
        }
        else if (e.key === Qt.Key_C && cmd) { root.act("copy"); e.accepted = true }
        else if (e.key === Qt.Key_V && cmd) { root.act("paste"); e.accepted = true }
        else if (e.key === Qt.Key_A && cmd) { root.act("selectAll"); e.accepted = true }
        else if (e.key === Qt.Key_M && !cmd) { root.act("addMarker"); e.accepted = true }
        else if (e.key === Qt.Key_Home) { root.act("toStart"); root.originUs = 0; e.accepted = true }
        else if (e.key === Qt.Key_Escape && !cmd) { root.act("deselect"); e.accepted = false }
    }

    Rectangle { anchors.fill: parent; color: Theme.c.panel }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        TimelineToolbar {
            Layout.fillWidth: true
            view: root
        }
        Divider { Layout.fillWidth: true }

        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 0
            visible: root.hasTimeline

            TrackHeaders {
                Layout.preferredWidth: 184
                Layout.fillHeight: true
                view: root
            }
            Divider { vertical: true; Layout.fillHeight: true }

            Item {
                id: area
                Layout.fillWidth: true
                Layout.fillHeight: true
                clip: true

                TimelineCanvas {
                    id: canvas
                    anchors.fill: parent
                    onWidthChanged: { root.pushViewport(); if (root.fittedId === "") root.reload() }
                    onHeightChanged: root.pushViewport()
                }

                MouseArea {
                    id: mouse
                    anchors.fill: parent
                    hoverEnabled: true
                    acceptedButtons: Qt.LeftButton | Qt.RightButton
                    property string hoverKind: ""
                    cursorShape: hoverKind === "trim" ? Qt.SizeHorCursor
                               : hoverKind === "move" ? Qt.OpenHandCursor
                               : hoverKind === "marker" || hoverKind === "key" ? Qt.PointingHandCursor
                               : hoverKind === "scrub" ? Qt.IBeamCursor : Qt.ArrowCursor
                    onPressed: (m) => {
                        root.forceActiveFocus()
                        if (m.button === Qt.RightButton) {
                            TimelineBackend.press(m.x, m.y, m.modifiers)
                            TimelineBackend.release()
                            ctxMenu.popup()
                            return
                        }
                        if (!root.editable && m.y > 26) return
                        TimelineBackend.press(m.x, m.y, m.modifiers)
                    }
                    onPositionChanged: (m) => {
                        if (pressed) TimelineBackend.drag(m.x, m.y)
                        else hoverKind = TimelineBackend.hover(m.x, m.y)
                    }
                    onReleased: TimelineBackend.release()
                    onDoubleClicked: (m) => { if (root.editable) TimelineBackend.doubleClick(m.x, m.y) }
                    onWheel: (w) => {
                        const zoom = (w.modifiers & (Qt.ControlModifier | Qt.MetaModifier)) !== 0
                        if (zoom) {
                            root.zoomAt(w.x, w.angleDelta.y > 0 ? 1.15 : 1 / 1.15)
                        } else if ((w.modifiers & Qt.ShiftModifier) !== 0) {
                            root.originUs -= w.angleDelta.y / root.pxPerSec * 1e4
                        } else {
                            root.originUs -= w.angleDelta.x / root.pxPerSec * 1e4
                            root.scrollY -= w.angleDelta.y / 3
                        }
                        root.clampScroll()
                    }
                }

                DropArea {
                    anchors.fill: parent
                    keys: ["asset","mediaFile"]
                    onDropped: (d) => {
                        if (root.editable) {
                            const asset=(d.source as DragGhost).assetId()
                            if(asset) root.act("dropAsset", JSON.stringify({ asset:asset, x: d.x, y: d.y }))
                        }
                        d.accept()
                    }
                }

                // Horizontal position bar.
                Rectangle {
                    id: hbar
                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.bottom: parent.bottom
                    height: 8
                    color: "transparent"
                    readonly property real total: Math.max(root.lengthUs * 1.1, root.originUs + canvas.width / root.pxPerSec * 1e6, 1)
                    Rectangle {
                        x: root.originUs / hbar.total * hbar.width
                        width: Math.max(24, canvas.width / root.pxPerSec * 1e6 / hbar.total * hbar.width)
                        height: 6
                        y: 1
                        radius: 3
                        color: hma.containsMouse || hma.pressed ? Theme.c.borderStrong : Theme.c.border
                    }
                    MouseArea {
                        id: hma
                        anchors.fill: parent
                        hoverEnabled: true
                        onPositionChanged: (m) => {
                            if (pressed) root.originUs = Math.max(0, m.x / hbar.width * hbar.total - canvas.width / root.pxPerSec * 5e5)
                        }
                        onPressed: (m) => { root.originUs = Math.max(0, m.x / hbar.width * hbar.total - canvas.width / root.pxPerSec * 5e5) }
                    }
                }
            }
        }

        TimelineInspector {
            Layout.fillWidth: true
            Layout.preferredHeight: 40
            visible: root.hasTimeline
            view: root
        }

        // Empty state.
        Item {
            Layout.fillWidth: true
            Layout.fillHeight: true
            visible: !root.hasTimeline
            ColumnLayout {
                anchors.centerIn: parent
                spacing: Theme.sp.md
                Label {
                    Layout.alignment: Qt.AlignHCenter
                    text: qsTr("No timelines in this project yet")
                    font.pixelSize: Theme.f.lg
                }
                Label {
                    Layout.alignment: Qt.AlignHCenter
                    text: qsTr("A timeline plays video, music, slides and control messages on one clock.")
                    dim: true
                }
                Btn {
                    Layout.alignment: Qt.AlignHCenter
                    kind: "primary"
                    text: qsTr("Create timeline")
                    enabled: root.editable
                    onClicked: root.act("new", qsTr("Timeline 1"))
                }
            }
        }
    }

    C.Menu {
        id: ctxMenu
        C.MenuItem { text: qsTr("Split at playhead") + "\tS"; enabled: root.editable; onTriggered: root.act("split") }
        C.MenuItem { text: qsTr("Copy") + "\t⌘C"; onTriggered: root.act("copy") }
        C.MenuItem { text: qsTr("Paste at playhead") + "\t⌘V"; enabled: root.editable; onTriggered: root.act("paste") }
        C.MenuItem { text: qsTr("Delete") + "\t⌫"; enabled: root.editable; onTriggered: root.act("delete") }
        C.MenuItem { text: qsTr("Ripple delete") + "\t⇧⌫"; enabled: root.editable; onTriggered: root.act("rippleDelete") }
        C.MenuSeparator { }
        C.MenuItem { text: qsTr("Add marker at playhead") + "\tM"; enabled: root.editable; onTriggered: root.act("addMarker") }
        C.MenuItem { text: qsTr("Insert 1 s at playhead"); enabled: root.editable; onTriggered: root.act("insertTime") }
    }

    // TL-07 measurement (`--screenshot-view timelineperf`): scroll and zoom for 8 s and log
    // paints per second and paint time of the canvas.
    property int perfFrame: 0
    property int perfPaints: 0
    property real perfWorst: 0
    function runPerf() { root.zoomFit(); perfTimer.start(); perfLog.start() }
    Timer {
        id: perfTimer
        interval: 16
        repeat: true
        onTriggered: {
            root.perfFrame++
            if (root.perfFrame < 240) {
                root.originUs += 4e6 / 60 * Math.max(1, 200 / root.pxPerSec)
                root.scrollY = (root.perfFrame * 7) % Math.max(1, root.tracks.length * root.trackH - canvas.height)
                if (root.perfFrame === 1) root.pxPerSec = 60
            } else {
                root.zoomAt(canvas.width / 2, root.perfFrame < 360 ? 0.97 : 1.03)
            }
            root.perfWorst = Math.max(root.perfWorst, canvas.lastPaintMs)
        }
    }
    Timer {
        id: perfLog
        interval: 1000
        repeat: true
        onTriggered: {
            const n = canvas.paintCount - root.perfPaints
            root.perfPaints = canvas.paintCount
            Backend.log("timeline perf: " + n + " paints/s, last paint " + canvas.lastPaintMs.toFixed(2)
                        + " ms, worst " + root.perfWorst.toFixed(2) + " ms, items " + canvas.itemCount
                        + ", clips " + (root.info.clipCount || 0) + ", tracks " + root.tracks.length)
            root.perfWorst = 0
        }
    }
}
