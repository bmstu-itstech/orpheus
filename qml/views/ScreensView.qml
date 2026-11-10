pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import org.orpheus.ui

// Screens workspace (§12, §17.3) — "Millumin-lite":
// * left: screens (add / rename / resolution / fps / background / remove, VID-01);
// * centre: live preview (VID-06) with Blackout / Freeze / Test pattern (VID-05), media drop
//   target, transport of the selected layer (play/pause, seek, loop, clear, "create cue"),
//   outputs and screen → output mapping (VID-02/03/04);
// * right: layers (add / remove / rename / reorder / opacity / blend / fit / transform /
//   independent, VID-10/15/16) — ScreenLayersPanel.
// Media dropped from the Library plays at once through `layer.play` (same engine path as a
// `media` cue). Edits go through Backend.screenEdit (one undo step each).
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

    RowLayout {
        anchors.fill: parent
        spacing: 0

        // ── screens ──
        ColumnLayout {
            Layout.preferredWidth: 236
            Layout.minimumWidth: 236
            Layout.maximumWidth: 236
            Layout.fillHeight: true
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
        Divider { vertical: true; Layout.fillHeight: true }

        // ── preview, transport, outputs ──
        ColumnLayout {
            Layout.fillWidth: true
            // take what the side columns leave (children's implicit widths must not push
            // the layers column out of the window)
            Layout.preferredWidth: 100
            Layout.minimumWidth: 300
            Layout.fillHeight: true
            Layout.margins: Theme.sp.md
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
                    text: qsTr("Blackout"); icon: "■"
                    checked: sv.cur ? sv.cur.blackout : false
                    enabled: !!sv.cur
                    onClicked: sv.send({ kind: "screen.blackout", target: sv.cur.uid, on: !sv.cur.blackout, fade_us: 500000 })
                }
                Btn {
                    text: qsTr("Freeze"); icon: "❄"
                    checked: sv.cur ? sv.cur.freeze : false
                    enabled: !!sv.cur
                    onClicked: sv.send({ kind: "screen.freeze", target: sv.cur.uid, on: !sv.cur.freeze })
                }
                Btn {
                    text: qsTr("Test pattern"); icon: "▦"
                    checked: sv.cur ? sv.cur.testPattern : false
                    enabled: !!sv.cur
                    onClicked: sv.send({ kind: "screen.test_pattern", target: sv.cur.uid, on: !sv.cur.testPattern })
                }
            }
            Rectangle {
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.minimumHeight: 160
                color: Theme.c.bg
                radius: Theme.r.md
                border.color: previewDrop.containsDrag ? Theme.c.accent : Theme.c.border
                border.width: previewDrop.containsDrag ? 2 : 1
                Item {
                    id: frameBox
                    anchors.fill: parent
                    anchors.margins: Theme.sp.md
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
                    keys: ["asset"]
                    onDropped: (d) => {
                        if (sv.curLayer) sv.playOn(sv.curLayer.uid, d.source.payload)
                        d.accept()
                    }
                }
            }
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
        Divider { vertical: true; Layout.fillHeight: true }

        // ── layers ──
        ScreenLayersPanel {
            Layout.preferredWidth: 290
            Layout.minimumWidth: 270
            Layout.maximumWidth: 290
            Layout.fillHeight: true
            screen: sv.cur
            layers: layers
            ghost: sv.ghost
            selected: sv.curLayer ? sv.curLayer.uid : ""
            status: sv.status
            onSelect: (id) => sv.selectedLayer = id
            onEdit: (op, args) => sv.edit(op, args)
            onPersist: (op, args) => Backend.screenEditPersist(op, JSON.stringify(args))
            onLive: (o) => sv.send(o)
            onPlay: (layerId, assetId) => sv.playOn(layerId, assetId)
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
}
