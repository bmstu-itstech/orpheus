pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic as C
import QtQuick.Layouts
import QtCore
import org.orpheus.ui

// Screens workspace (§12, §17.3) — "Millumin-lite":
// * left: screens (add / rename / resolution / fps / background / remove, VID-01);
// * centre: live preview (VID-06) with Blackout / Freeze / Test pattern (VID-05), media drop
//   target, Millumin-style transform editor over it (TransformCanvas: move / scale / rotate the
//   selected layer's content with the mouse, VID-10), transport of the selected layer (play/pause, seek, loop, clear, "create cue"),
//   outputs and screen → output mapping (VID-02/03/04);
// * right: layers (add / remove / rename / reorder / opacity / blend / fit / transform /
//   independent, VID-10/15/16) — ScreenLayersPanel.
// Media dropped from the Library plays at once through `layer.play` (same engine path as a
// `media` cue). Edits go through Backend.screenEdit (one undo step each). The three columns
// and the preview / transport split are resizable (SplitView, sizes persisted per machine).
Rectangle {
    id: sv
    property var st: ({})
    property DragGhost ghost
    signal identifyRequested()
    color: Theme.c.panel

    readonly property string screenId: cur ? cur.uid : ""
    property string selectedLayer: ""
    // Transition for play / clear from this workspace (µs; 0 = cut).
    property int fadeUs: 500000
    // Telemetry per layer id (polled while the view is visible).
    property var status: ({})

    function send(o) { Backend.send(JSON.stringify(o)) }
    function edit(op, args) { Backend.screenEdit(op, JSON.stringify(args)) }

    Rows { id: screens; source: "screens" }
    Rows { id: layers; source: "layers" }

    function current() {
        const want = sv.st.screenId || ""
        for (let i = 0; i < screens.count; ++i) {
            const s = screens.get(i)
            if (s.uid === want) return s
        }
        return screens.count > 0 ? screens.get(0) : null
    }
    readonly property var cur: { screens.count; sv.st.screenId; screens.model; return current() }

    function layerRow(id) {
        for (let i = 0; i < layers.count; ++i) if (layers.get(i).uid === id) return layers.get(i)
        return null
    }
    // Selected layer, else the top one.
    readonly property var curLayer: {
        layers.count; sv.selectedLayer
        return layerRow(sv.selectedLayer) || (layers.count > 0 ? layers.get(0) : null)
    }
    readonly property var curStatus: curLayer ? (sv.status[curLayer.uid] || ({})) : ({})

    function playOn(layerId, assetId) {
        if (!sv.cur || !layerId || !assetId) return
        sv.selectedLayer = layerId
        sv.send({ kind: "layer.play", screen: sv.cur.uid, layer: layerId, asset: assetId, loop: false, fade_us: sv.fadeUs })
    }
    function layerCmd(kind, extra) {
        if (!sv.cur || !sv.curLayer) return
        const o = Object.assign({ kind: kind, screen: sv.cur.uid, layer: sv.curLayer.uid }, extra || {})
        sv.send(o)
    }
    function fmt(us) {
        if (us === undefined || us === null || us < 0) return "--:--"
        const s = Math.floor(us / 1000000)
        return String(Math.floor(s / 60)).padStart(2, "0") + ":" + String(s % 60).padStart(2, "0")
    }

    Timer {
        interval: 100
        repeat: true
        running: sv.visible && layers.count > 0
        onTriggered: {
            const m = {}
            for (let i = 0; i < layers.count; ++i) {
                const id = layers.get(i).uid
                try { m[id] = JSON.parse(Backend.layerStatus(id)) } catch (e) { m[id] = {} }
            }
            sv.status = m
        }
    }

    // Resizable panes (same handles as the main window); sizes persist per machine
    // (QtCore Settings, not in screenshot mode).
    readonly property bool persistLayout: Backend.option("screenshot") === ""
    property bool layoutReady: false
    Settings {
        id: layoutStore
        category: "layout.screens"
        property var columns
        property var centre
    }
    function saveLayout() {
        if (!sv.persistLayout || !sv.layoutReady) return
        layoutStore.columns = split.saveState()
        layoutStore.centre = centreSplit.saveState()
    }
    Component.onCompleted: {
        if (sv.persistLayout) {
            if (layoutStore.columns) split.restoreState(layoutStore.columns)
            if (layoutStore.centre) centreSplit.restoreState(layoutStore.centre)
        }
        sv.layoutReady = true
    }

    Flickable {
        id: viewport
        anchors.fill: parent
        clip: true
        contentWidth: Math.max(width, 800)
        contentHeight: Math.max(height, 520)
        C.ScrollBar.horizontal: C.ScrollBar {}
        C.ScrollBar.vertical: C.ScrollBar {}
    C.SplitView {
        id: split
        width: viewport.contentWidth
        height: viewport.contentHeight
        orientation: Qt.Horizontal
        handle: SplitHandle { orientation: Qt.Horizontal }
        onResizingChanged: if (!resizing) sv.saveLayout()

        // ── screens ──
        ColumnLayout {
            C.SplitView.preferredWidth: 236
            C.SplitView.minimumWidth: 190
            C.SplitView.maximumWidth: 460
            spacing: 0
            SectionHeader {
                title: qsTr("Screens")
                Btn { kind: "ghost"; icon: "+"; width: 26; height: 26; tip: qsTr("Add screen"); onClicked: sv.edit("screen.add", {}) }
            }
            ListView {
                id: screenList
                Layout.fillWidth: true
                Layout.preferredHeight: Math.min(contentHeight, 220)
                model: screens.model
                clip: true
                delegate: Rectangle {
                    id: s
                    required property string uid
                    required property int number
                    required property string name
                    required property string resolution
                    required property int fps
                    required property bool blackout
                    required property bool freeze
                    required property int layers
                    width: ListView.view.width
                    height: 46
                    color: sv.cur && s.uid === sv.cur.uid ? Theme.c.selection : (sma.containsMouse ? Theme.c.hover : "transparent")
                    ColumnLayout {
                        anchors.fill: parent
                        anchors.leftMargin: Theme.sp.md
                        anchors.rightMargin: Theme.sp.md
                        spacing: 0
                        Label { text: s.number + ". " + s.name; font.weight: Font.Medium; Layout.fillWidth: true }
                        Label {
                            Layout.fillWidth: true
                            text: s.resolution + " @ " + s.fps + " · " + qsTr("%n layer(s)", "", s.layers)
                                  + (s.blackout ? "  ■ " + qsTr("black") : "") + (s.freeze ? "  ❄" : "")
                            font.pixelSize: Theme.f.sm
                            dim: true
                        }
                    }
                    MouseArea { id: sma; anchors.fill: parent; hoverEnabled: true; onClicked: { Backend.setView("screen", s.uid); sv.selectedLayer = "" } }
                }
            }
            Divider { Layout.fillWidth: true }
            ScreenSettings {
                Layout.fillWidth: true
                Layout.margins: Theme.sp.md
                screen: sv.cur
                onEdit: (op, args) => sv.edit(op, args)
            }
            Item { Layout.fillHeight: true }
        }

        // ── preview (with the transform editor) | transport, outputs ──
        C.SplitView {
            id: centreSplit
            C.SplitView.fillWidth: true
            C.SplitView.minimumWidth: 320
            orientation: Qt.Vertical
            handle: SplitHandle { orientation: Qt.Vertical }
            onResizingChanged: if (!resizing) sv.saveLayout()

            Item {
                id: previewPane
                C.SplitView.fillHeight: true
                C.SplitView.minimumHeight: 200
                clip: true
                // Narrow centre column: the screen buttons keep only their icons (+ tooltips).
                readonly property bool narrow: width < 560
                ColumnLayout {
                    anchors.fill: parent
                    anchors.margins: Theme.sp.md
                    anchors.bottomMargin: Theme.sp.sm
                    spacing: Theme.sp.sm
                    RowLayout {
                        Layout.fillWidth: true
                        spacing: Theme.sp.sm
                        Label {
                            text: sv.cur ? sv.cur.name : qsTr("No screens")
                            font.pixelSize: Theme.f.lg
                            font.weight: Font.DemiBold
                        }
                        Label {
                            Layout.fillWidth: true
                            Layout.minimumWidth: 0
                            Layout.preferredWidth: 10
                            text: preview.hasFrame ? qsTr("preview %1 fps").arg(preview.displayFps.toFixed(0)) : ""
                            faint: true
                            font.pixelSize: Theme.f.sm
                        }
                        Btn {
                            text: previewPane.narrow ? "" : qsTr("Blackout"); icon: "■"
                            tip: qsTr("Blackout")
                            checked: sv.cur ? sv.cur.blackout : false
                            enabled: !!sv.cur
                            onClicked: sv.send({ kind: "screen.blackout", target: sv.cur.uid, on: !sv.cur.blackout, fade_us: 500000 })
                        }
                        Btn {
                            text: previewPane.narrow ? "" : qsTr("Freeze"); icon: "❄"
                            tip: qsTr("Freeze")
                            checked: sv.cur ? sv.cur.freeze : false
                            enabled: !!sv.cur
                            onClicked: sv.send({ kind: "screen.freeze", target: sv.cur.uid, on: !sv.cur.freeze })
                        }
                        Btn {
                            text: previewPane.narrow ? "" : qsTr("Test pattern"); icon: "▦"
                            tip: qsTr("Test pattern")
                            checked: sv.cur ? sv.cur.testPattern : false
                            enabled: !!sv.cur
                            onClicked: sv.send({ kind: "screen.test_pattern", target: sv.cur.uid, on: !sv.cur.testPattern })
                        }
                    }
                    Rectangle {
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        Layout.minimumHeight: 140
                        color: Theme.c.bg
                        radius: Theme.r.md
                        clip: true
                        border.color: previewDrop.containsDrag ? Theme.c.accent : Theme.c.border
                        border.width: previewDrop.containsDrag ? 2 : 1
                        Item {
                            id: frameBox
                            anchors.fill: parent
                            anchors.margins: Theme.sp.xl
                            readonly property real aspect: sv.cur ? sv.cur.aspect : 16 / 9
                            Rectangle {
                                anchors.centerIn: parent
                                width: Math.min(parent.width, parent.height * frameBox.aspect)
                                height: width / frameBox.aspect
                                color: "black"
                                FrameItem {
                                    id: preview
                                    anchors.fill: parent
                                    source: sv.cur ? "preview:" + sv.cur.uid : ""
                                    pollInterval: 30
                                }
                                Label {
                                    anchors.centerIn: parent
                                    width: parent.width - 2 * Theme.sp.lg
                                    horizontalAlignment: Text.AlignHCenter
                                    wrapMode: Text.WordWrap
                                    visible: !preview.hasFrame
                                    text: qsTr("No preview (the screen renders when the video engine is running)")
                                    faint: true
                                }
                            }
                        }
                        // Transform editor: covers the margin around the canvas too, so handles
                        // of content moved past the canvas edges stay reachable.
                        TransformCanvas {
                            id: transformCanvas
                            anchors.fill: frameBox
                            anchors.margins: -Theme.sp.xl + 2
                            inset: Theme.sp.xl - 2
                            visible: !!sv.cur
                            screenUid: sv.screenId
                            layerId: sv.curLayer ? sv.curLayer.uid : ""
                            onSelectLayer: (id) => sv.selectedLayer = id
                            onEdit: (op, args) => sv.edit(op, args)
                        }
                        Rectangle {
                            visible: previewDrop.containsDrag
                            anchors.centerIn: parent
                            width: dropLbl.implicitWidth + 2 * Theme.sp.lg
                            height: 34
                            radius: Theme.r.md
                            color: Theme.c.overlay
                            Label {
                                id: dropLbl
                                anchors.centerIn: parent
                                text: sv.curLayer ? qsTr("Play on «%1»").arg(sv.curLayer.name) : qsTr("Add a layer first")
                            }
                        }
                        DropArea {
                            id: previewDrop
                            anchors.fill: parent
                            keys: ["asset","mediaFile"]
                            onDropped: (d) => {
                                if (sv.curLayer) { const asset=d.source.assetId(); if(asset) sv.playOn(sv.curLayer.uid,asset) }
                                d.accept()
                            }
                        }
                    }
                }
            }
            Flickable {
                C.SplitView.preferredHeight: bottomCol.implicitHeight + Theme.sp.md + Theme.sp.sm
                C.SplitView.minimumHeight: 60
                contentHeight: bottomCol.implicitHeight + Theme.sp.md + Theme.sp.sm
                clip: true
                boundsBehavior: Flickable.StopAtBounds
                ColumnLayout {
                    id: bottomCol
                    x: Theme.sp.md
                    y: Theme.sp.sm
                    width: parent.width - 2 * Theme.sp.md
                    spacing: Theme.sp.sm
                    LayerTransport {
                        Layout.fillWidth: true
                        layerRow: sv.curLayer
                        status: sv.curStatus
                        fadeUs: sv.fadeUs
                        onFadeChosen: (us) => sv.fadeUs = us
                        onCommand: (kind, extra) => sv.layerCmd(kind, extra)
                        onCreateCue: {
                            if (!sv.cur || !sv.curLayer || !sv.curStatus.asset) return
                            sv.edit("cue.fromLayer", { screen: sv.cur.uid, layer: sv.curLayer.uid, asset: sv.curStatus.asset,
                                                       loop: !!sv.curStatus.loop, fadeUs: sv.fadeUs })
                        }
                    }
                    ScreenOutputsPanel {
                        Layout.fillWidth: true
                        screens: screens
                        onIdentifyRequested: sv.identifyRequested()
                        onEdit: (op, args) => sv.edit(op, args)
                    }
                }
            }
        }

        // ── layers ──
        ScreenLayersPanel {
            C.SplitView.preferredWidth: 290
            C.SplitView.minimumWidth: 250
            C.SplitView.maximumWidth: 560
            screen: sv.cur
            layers: layers
            ghost: sv.ghost
            selected: sv.curLayer ? sv.curLayer.uid : ""
            status: sv.status
            anchorX: transformCanvas.g.t ? transformCanvas.g.t.anchorX : 0.5
            anchorY: transformCanvas.g.t ? transformCanvas.g.t.anchorY : 0.5
            hasContent: transformCanvas.g.ok === true
            onSelect: (id) => sv.selectedLayer = id
            onEdit: (op, args) => sv.edit(op, args)
            onPersist: (op, args) => Backend.screenEditPersist(op, JSON.stringify(args))
            onLive: (o) => sv.send(o)
            onPlay: (layerId, assetId) => sv.playOn(layerId, assetId)
            onAnchorPicked: (ax, ay) => transformCanvas.setAnchor(ax, ay)
        }
    }

    }
    // Scripted end-to-end check (ORPHEUS_UI_TEST=screens-play): drop the first video of the
    // library on the top layer like the operator would, then log whether the preview shows
    // non-black frames (mean luma / share of lit pixels from the engine preview).
    Timer {
        id: uiTest
        property int step: 0
        interval: 700
        repeat: true
        running: sv.visible && Backend.option("uiTest").indexOf("screens-play") === 0
        onTriggered: {
            step += 1
            if (step === 1) {
                const before = JSON.parse(Backend.previewInfo(sv.cur ? sv.cur.uid : ""))
                Backend.log("ui-test screens-play: before drop mean=" + (before.mean !== undefined ? before.mean.toFixed(1) : "-")
                            + " lit=" + (before.lit !== undefined ? (before.lit * 100).toFixed(0) + "%" : "-"))
                const assets = JSON.parse(Backend.rowsOf("assets"))
                const v = assets.find(a => a.kind === "video") || assets.find(a => a.kind === "image")
                if (!v || !sv.curLayer) { Backend.log("ui-test screens-play: no video asset / layer"); running = false; return }
                Backend.log("ui-test screens-play: dropping «" + v.name + "» on layer «" + sv.curLayer.name + "»")
                sv.playOn(sv.curLayer.uid, v.id)
            } else if (step >= 3 && step <= 6) {
                const info = JSON.parse(Backend.previewInfo(sv.cur ? sv.cur.uid : ""))
                const st = sv.curStatus
                Backend.log("ui-test screens-play: preview " + (info.width || 0) + "x" + (info.height || 0)
                            + " mean=" + (info.mean !== undefined ? info.mean.toFixed(1) : "-")
                            + " lit=" + (info.lit !== undefined ? (info.lit * 100).toFixed(0) + "%" : "-")
                            + " layer=" + (st.name || "-") + " pos=" + sv.fmt(st.position_us)
                            + ((info.lit || 0) > 0.05 ? " NON-BLACK" : " BLACK"))
            } else if (step > 6) {
                running = false
            }
        }
    }

    // Scripted transform check (ORPHEUS_UI_TEST=screens-transform, with --screenshot-view
    // screens-media): play the first video on the top layer, then — through the same calls as
    // the mouse — scale it from the bottom-right corner, rotate it with the round handle, move
    // it, and finally drag it near the left canvas edge without releasing so the snapping guide
    // and the handles are in the screenshot. Logs the resulting transform, checks that one undo
// reverts exactly one gesture, and logs preview stats.
    Timer {
        id: transformTest
        property int step: 0
        property int phase: 0
        interval: 300
        repeat: true
        running: sv.visible && Backend.option("uiTest").indexOf("screens-transform") === 0
        function log(m) { Backend.log("ui-test screens-transform: " + m) }
        onTriggered: {
            step += 1
            const tc = transformCanvas
            if (step === 1) {
                const assets = JSON.parse(Backend.rowsOf("assets"))
                const v = assets.find(a => a.kind === "video") || assets.find(a => a.kind === "image")
                if (!v || !sv.curLayer) { log("no video asset / layer"); running = false; return }
                log("playing «" + v.name + "» on «" + sv.curLayer.name + "»")
                sv.playOn(sv.curLayer.uid, v.id)
                return
            }
            if (phase === 0) {
                if (!tc.g.ok) { if (step > 20) { log("no content geometry"); running = false } return }
                const p = tc.g.pivot, c = tc.g.corners[2]
                tc.scriptGesture("c2", c[0], c[1], p[0] + (c[0] - p[0]) * 0.55, p[1] + (c[1] - p[1]) * 0.55, true)
                log("scaled: " + JSON.stringify(tc.g.t))
            } else if (phase === 1) {
                const p = tc.g.pivot, r = tc.g.rotate
                const a = Math.atan2(r[1] - p[1], r[0] - p[0]) + 20 * Math.PI / 180
                const d = Math.hypot(r[0] - p[0], r[1] - p[1])
                tc.scriptGesture("rotate", r[0], r[1], p[0] + d * Math.cos(a), p[1] + d * Math.sin(a), true)
                log("rotated: " + JSON.stringify(tc.g.t))
            } else if (phase === 2) {
                const p = tc.g.pivot
                tc.scriptGesture("move", p[0], p[1], p[0] + 60, p[1] - 30, true)
                log("moved: " + JSON.stringify(tc.g.t))
            } else if (phase === 3) {
                // One undo step per gesture: undo must revert the move only.
                sv.send({ kind: "edit.undo" })
            } else if (phase === 4) {
                const l = sv.curLayer
                log("after undo: x=" + l.x + " y=" + l.y + " scale=" + l.scaleX + " rotation=" + l.rotation
                    + (l.x === -216 && l.rotation === 20 ? " (move undone, rotation kept: ONE STEP PER GESTURE)" : " (UNEXPECTED)"))
                sv.send({ kind: "edit.redo" })
            } else if (phase === 5) {
                const l = sv.curLayer
                log("layer row: x=" + l.x + " y=" + l.y + " scale=" + l.scaleX + "×" + l.scaleY + " rotation=" + l.rotation)
                const info = JSON.parse(Backend.previewInfo(sv.cur ? sv.cur.uid : ""))
                log("preview mean=" + (info.mean !== undefined ? info.mean.toFixed(1) : "-")
                    + " lit=" + (info.lit !== undefined ? (info.lit * 100).toFixed(0) + "%" : "-"))
                // Leave a move in progress next to the left edge: guide + readout visible.
                const p = tc.g.pivot
                const minX = Math.min(...tc.g.corners.map(q => q[0]))
                tc.scriptGesture("move", p[0], p[1], p[0] - (minX - tc.g.canvas.x) + 4, p[1], false)
                log("snapping guides: " + JSON.stringify(tc.guides))
                running = false
            }
            phase += 1
        }
    }
}
