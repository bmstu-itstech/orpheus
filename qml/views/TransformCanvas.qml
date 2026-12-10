pragma ComponentBehavior: Bound
import QtQuick
import org.orpheus.ui

// Millumin-style transform editor over the screen preview (VID-10). Covers the whole preview
// box (the canvas is letterboxed inside, handles may go past its edges).
// * click content → selects the topmost layer with content under the cursor;
// * drag inside → move (Shift = one axis; snaps to canvas edges / centre, Ctrl/⌘ = no snap);
// * corner / edge handles → scale (Shift = keep aspect, Alt = from the anchor);
// * round handle above, or just outside a corner → rotate about the anchor (Shift = 15°);
// * double-click → reset position / scale / rotation; arrows nudge 1 px (Shift = 10 px);
//   Esc while dragging → cancel.
// The output follows live; the whole gesture is one undo step. The geometry (the compositor's
// own math) comes from ScreenTransform (Rust).
Item {
    id: tc
    property string screenUid: ""
    property string layerId: ""
    // Margin between this overlay and the box the preview frame is fitted in.
    property real inset: 0
    signal selectLayer(string id)
    signal edit(string op, var args)

    // Outline of the selected layer in view pixels (ScreenTransform.geometry).
    property var g: ({ ok: false })
    property var guides: []
    property string readout: ""
    property point readoutAt: Qt.point(0, 0)
    property string hover: ""
    property string note: ""
    property bool dragging: false

    function refresh() { tc.g = JSON.parse(tool.geometry(tc.layerId)) }
    function pushView() { tool.setView(tc.screenUid, tc.width, tc.height, tc.inset); tc.refresh() }
    onScreenUidChanged: pushView()
    onWidthChanged: pushView()
    onHeightChanged: pushView()
    onInsetChanged: pushView()
    onLayerIdChanged: refresh()
    Component.onCompleted: pushView()

    ScreenTransform {
        id: tool
        onMessage: (level, code) => {
            tc.note = code === "show-mode" ? qsTr("Layers cannot be moved in Show mode") : code
            noteTimer.restart()
        }
    }
    Timer { id: noteTimer; interval: 3000; onTriggered: tc.note = "" }
    // Content appears / changes size after a drop, other edits arrive from the panel, undo…
    Timer {
        interval: 120
        repeat: true
        running: tc.visible && !tc.dragging
        onTriggered: tc.refresh()
    }

    // Resize cursor that follows the rotation: direction from the pivot to the handle.
    function cursorFor(h) {
        if (h === "") return Qt.ArrowCursor
        if (h === "move") return tc.dragging ? Qt.ClosedHandCursor : Qt.SizeAllCursor
        if (h === "rotate") return Qt.CrossCursor
        if (!tc.g.ok) return Qt.ArrowCursor
        const i = parseInt(h.substring(1))
        const p = h[0] === "c" ? tc.g.corners[i] : tc.g.edges[i]
        const c = tc.g.pivot
        let a = Math.atan2(p[1] - c[1], p[0] - c[0]) * 180 / Math.PI
        a = ((a % 180) + 180) % 180
        if (a < 22.5 || a >= 157.5) return Qt.SizeHorCursor
        if (a < 67.5) return Qt.SizeFDiagCursor
        if (a < 112.5) return Qt.SizeVerCursor
        return Qt.SizeBDiagCursor
    }
    function fmtReadout(h, t) {
        if (!t) return ""
        if (h === "move") return "X " + t.x.toFixed(0) + "   Y " + t.y.toFixed(0)
        if (h === "rotate") return t.rotation.toFixed(1) + "°"
        return (t.scaleX * 100).toFixed(1) + "% × " + (t.scaleY * 100).toFixed(1) + "%"
    }
    // Anchor (pivot) in 0…1 of the content; the picture does not move.
    function setAnchor(ax, ay) {
        if (tc.layerId !== "") { tool.setAnchor(tc.layerId, ax, ay); tc.refresh() }
    }
    // Scripted gesture for the diagnostics run (ORPHEUS_UI_TEST=screens-transform): the same
    // calls as the mouse handlers, from view point (x0, y0) to (x1, y1); `finish` = release.
    function scriptGesture(h, x0, y0, x1, y1, finish) {
        if (!tool.begin(tc.layerId, h, x0, y0)) return false
        tc.dragging = true
        ma.grabbed = h
        for (let i = 1; i <= 8; ++i) {
            const x = x0 + (x1 - x0) * i / 8, y = y0 + (y1 - y0) * i / 8
            const r = JSON.parse(tool.drag(x, y, false, false, true))
            tc.guides = r.guides || []
            tc.readout = tc.fmtReadout(h, r.t)
            tc.readoutAt = Qt.point(x, y)
            if (r.geom && r.geom.ok) tc.g = r.geom
        }
        if (finish) {
            tool.end()
            tc.dragging = false
            ma.grabbed = ""
            tc.guides = []
            tc.readout = ""
        }
        tc.refresh()
        return true
    }
    function nudge(dx, dy) {
        if (tc.layerId === "") return
        tc.edit("layer.nudge", { screen: tc.screenUid, layer: tc.layerId, dx: dx, dy: dy })
    }

    focus: true
    Keys.onPressed: (e) => {
        const step = (e.modifiers & Qt.ShiftModifier) ? 10 : 1
        if (e.key === Qt.Key_Escape && tc.dragging) { tool.cancel(); tc.dragging = false; tc.guides = []; tc.readout = ""; e.accepted = true }
        else if (e.key === Qt.Key_Left) { tc.nudge(-step, 0); e.accepted = true }
        else if (e.key === Qt.Key_Right) { tc.nudge(step, 0); e.accepted = true }
        else if (e.key === Qt.Key_Up) { tc.nudge(0, -step); e.accepted = true }
        else if (e.key === Qt.Key_Down) { tc.nudge(0, step); e.accepted = true }
    }

    // ── canvas frame and snapping guides ──
    Rectangle {
        visible: tc.g.ok && tc.dragging
        x: tc.g.canvas ? tc.g.canvas.x : 0
        y: tc.g.canvas ? tc.g.canvas.y : 0
        width: tc.g.canvas ? tc.g.canvas.w : 0
        height: tc.g.canvas ? tc.g.canvas.h : 0
        color: "transparent"
        border.color: Qt.alpha(Theme.c.text, 0.25)
        border.width: 1
    }
    Repeater {
        model: tc.guides
        delegate: Rectangle {
            required property var modelData
            readonly property bool vert: modelData.v !== undefined
            color: Theme.c.info
            x: vert ? modelData.v - 0.5 : (tc.g.canvas ? tc.g.canvas.x : 0)
            y: vert ? (tc.g.canvas ? tc.g.canvas.y : 0) : modelData.h - 0.5
            width: vert ? 1 : (tc.g.canvas ? tc.g.canvas.w : 0)
            height: vert ? (tc.g.canvas ? tc.g.canvas.h : 0) : 1
        }
    }

    // ── outline of the selected layer (a rotated rectangle) ──
    Item {
        id: outline
        visible: tc.g.ok === true
        anchors.fill: parent
        readonly property var c: tc.g.ok ? tc.g.corners : [[0, 0], [0, 0], [0, 0], [0, 0]]
        readonly property real w: Math.hypot(c[1][0] - c[0][0], c[1][1] - c[0][1])
        readonly property real h: Math.hypot(c[3][0] - c[0][0], c[3][1] - c[0][1])
        readonly property real cx: (c[0][0] + c[2][0]) / 2
        readonly property real cy: (c[0][1] + c[2][1]) / 2
        readonly property real angle: Math.atan2(c[1][1] - c[0][1], c[1][0] - c[0][0]) * 180 / Math.PI

        Rectangle {   // dark halo keeps the outline visible on bright content
            x: outline.cx - width / 2
            y: outline.cy - height / 2
            width: outline.w + 2
            height: outline.h + 2
            rotation: outline.angle
            color: "transparent"
            border.color: Qt.alpha("black", 0.55)
            border.width: 3
            antialiasing: true
        }
        Rectangle {
            x: outline.cx - width / 2
            y: outline.cy - height / 2
            width: outline.w
            height: outline.h
            rotation: outline.angle
            color: tc.hover === "move" && !tc.dragging ? Qt.alpha(Theme.c.accent, 0.08) : "transparent"
            border.color: Theme.c.accent
            border.width: 1
            antialiasing: true
        }
        // stem to the rotation handle
        Rectangle {
            readonly property var a: tc.g.ok ? tc.g.top : [0, 0]
            readonly property var b: tc.g.ok ? tc.g.rotate : [0, 0]
            x: (a[0] + b[0]) / 2 - width / 2
            y: (a[1] + b[1]) / 2 - height / 2
            width: 1
            height: Math.hypot(b[0] - a[0], b[1] - a[1])
            rotation: Math.atan2(b[1] - a[1], b[0] - a[0]) * 180 / Math.PI - 90
            color: Theme.c.accent
            antialiasing: true
        }
        // scale handles: corners then edge midpoints
        Repeater {
            model: tc.g.ok ? tc.g.corners.concat(tc.g.edges) : []
            delegate: Rectangle {
                id: hd
                required property var modelData
                required property int index
                readonly property string name: index < 4 ? "c" + index : "e" + (index - 4)
                readonly property bool hot: tc.hover === name
                width: hot ? 11 : 9
                height: width
                x: modelData[0] - width / 2
                y: modelData[1] - height / 2
                rotation: outline.angle
                color: hot ? Theme.c.accent : "white"
                border.color: hot ? "white" : Theme.c.accent
                border.width: 1
                antialiasing: true
            }
        }
        Rectangle {   // rotation handle
            readonly property bool hot: tc.hover === "rotate"
            width: hot ? 13 : 11
            height: width
            radius: width / 2
            x: (tc.g.ok ? tc.g.rotate[0] : 0) - width / 2
            y: (tc.g.ok ? tc.g.rotate[1] : 0) - height / 2
            color: hot ? Theme.c.accent : "white"
            border.color: hot ? "white" : Theme.c.accent
            border.width: 1
        }
        Item {   // anchor (pivot of scale / rotation)
            x: tc.g.ok ? tc.g.pivot[0] : 0
            y: tc.g.ok ? tc.g.pivot[1] : 0
            Rectangle { x: -6; y: -0.5; width: 12; height: 1; color: Theme.c.accent }
            Rectangle { x: -0.5; y: -6; width: 1; height: 12; color: Theme.c.accent }
            Rectangle { x: -3; y: -3; width: 6; height: 6; radius: 3; color: "transparent"; border.color: "white"; border.width: 1 }
        }
    }

    // ── value while dragging ──
    Rectangle {
        visible: tc.readout !== ""
        x: Math.min(tc.width - width - 2, tc.readoutAt.x + 16)
        y: Math.min(tc.height - height - 2, tc.readoutAt.y + 18)
        width: readoutLbl.implicitWidth + 2 * Theme.sp.sm
        height: readoutLbl.implicitHeight + Theme.sp.xs * 2
        radius: Theme.r.sm
        color: Theme.c.overlay
        Label {
            id: readoutLbl
            anchors.centerIn: parent
            text: tc.readout
            font.pixelSize: Theme.f.sm
            font.family: Theme.f.mono
        }
    }
    Label {   // how-to, while hovering the selected content
        visible: tc.note === "" && !tc.dragging && tc.hover !== "" && tc.g.ok === true
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 2
        width: Math.min(implicitWidth, parent.width - 8)
        horizontalAlignment: Text.AlignHCenter
        text: qsTr("Drag: move · handles: scale (Shift keeps aspect, Alt from anchor) · round handle: rotate (Shift 15°) · double-click: reset · arrows: nudge")
        font.pixelSize: Theme.f.xs
        faint: true
    }
    Rectangle {
        visible: tc.note !== ""
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: Theme.sp.sm
        width: noteLbl.implicitWidth + 2 * Theme.sp.md
        height: 26
        radius: Theme.r.md
        color: Theme.c.overlay
        Label { id: noteLbl; anchors.centerIn: parent; text: tc.note; color: Theme.c.warning }
    }

    MouseArea {
        id: ma
        anchors.fill: parent
        hoverEnabled: true
        preventStealing: true
        property string grabbed: ""
        cursorShape: tc.cursorFor(ma.pressed ? ma.grabbed : tc.hover)
        onPositionChanged: (e) => {
            if (!ma.pressed) {
                tc.hover = tool.hit(tc.layerId, e.x, e.y)
                return
            }
            if (!tc.dragging) return
            const snap = (e.modifiers & (Qt.ControlModifier | Qt.MetaModifier)) === 0
            const r = JSON.parse(tool.drag(e.x, e.y, (e.modifiers & Qt.ShiftModifier) !== 0,
                                           (e.modifiers & Qt.AltModifier) !== 0, snap))
            tc.guides = r.guides || []
            tc.readout = tc.fmtReadout(ma.grabbed, r.t)
            tc.readoutAt = Qt.point(e.x, e.y)
            if (r.geom && r.geom.ok) {
                tc.g = r.geom
            }
        }
        onPressed: (e) => {
            tc.forceActiveFocus()
            let layer = tc.layerId
            let h = tool.hit(layer, e.x, e.y)
            if (h === "" || h === "move") {
                // Click selects the topmost layer with content under the cursor.
                const top = tool.pick(e.x, e.y)
                if (top !== "" && top !== layer) { layer = top; h = "move"; tc.selectLayer(top) }
            }
            ma.grabbed = h
            if (h !== "" && tool.begin(layer, h, e.x, e.y)) {
                tc.dragging = true
                tc.readout = tc.fmtReadout(h, tc.g.t)
                tc.readoutAt = Qt.point(e.x, e.y)
            }
        }
        onReleased: {
            tool.end()
            tc.dragging = false
            ma.grabbed = ""
            tc.guides = []
            tc.readout = ""
            tc.refresh()
        }
        onCanceled: {
            tool.end()
            tc.dragging = false
            ma.grabbed = ""
            tc.guides = []
            tc.readout = ""
        }
        onDoubleClicked: (e) => {
            const h = tool.hit(tc.layerId, e.x, e.y)
            if (h !== "" && tc.layerId !== "")
                tc.edit("layer.resetTransform", { screen: tc.screenUid, layer: tc.layerId })
        }
    }
}
