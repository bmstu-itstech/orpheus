pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import org.orpheus.ui

// Layers of the selected screen, top layer first (as in Millumin) — VID-10/15/16.
// Rows: drop an asset → play on that layer; drag a row by its handle → reorder. Below: the
// inspector of the selected layer (name, opacity live + persisted on release, blend, fit,
// position / scale / rotation, independent, order, remove).
ColumnLayout {
    id: lp
    property var screen: null
    property Rows layers
    property DragGhost ghost
    property string selected: ""
    property var status: ({})
    signal select(string id)
    signal edit(string op, var args)
    signal persist(string op, var args)
    signal live(var command)
    signal play(string layerId, string assetId)
    spacing: 0

    function layerArgs(extra) { return Object.assign({ screen: lp.screen ? lp.screen.uid : "", layer: lp.selected }, extra) }
    readonly property var cur: {
        if (!lp.layers) return null
        lp.layers.count; lp.selected
        for (let i = 0; i < lp.layers.count; ++i) if (lp.layers.get(i).uid === lp.selected) return lp.layers.get(i)
        return null
    }

    SectionHeader {
        title: qsTr("Layers")
        Btn {
            kind: "ghost"; icon: "+"; width: 26; height: 26
            tip: qsTr("Add layer (on top)")
            enabled: !!lp.screen
            onClicked: lp.edit("layer.add", { screen: lp.screen.uid })
        }
    }
    ListView {
        id: list
        Layout.fillWidth: true
        Layout.fillHeight: true
        Layout.minimumHeight: 120
        model: lp.layers ? lp.layers.model : null
        clip: true
        delegate: Rectangle {
            id: l
            required property string uid
            required property int index
            required property int number
            required property string name
            required property real level
            required property string blend
            readonly property var st: lp.status[l.uid] || ({})
            readonly property bool sel: l.uid === lp.selected
            width: ListView.view.width
            height: 52
            color: drop.containsDrag ? Theme.c.accentDim : (l.sel ? Theme.c.selection : (lma.containsMouse ? Theme.c.hover : "transparent"))
            Rectangle {   // insertion line for reorder
                visible: drop.containsDrag && !!drop.drag.source && drop.drag.source.kindKey === "layer"
                width: parent.width; height: 2
                color: Theme.c.accent
            }
            MouseArea {
                id: lma
                anchors.fill: parent
                hoverEnabled: true
                onClicked: lp.select(l.uid)
            }
            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: Theme.sp.xs
                anchors.rightMargin: Theme.sp.sm
                spacing: Theme.sp.sm
                Label {   // drag handle
                    text: "⠿"
                    dim: true
                    Layout.preferredWidth: 16
                    horizontalAlignment: Text.AlignHCenter
                    MouseArea {
                        anchors.fill: parent
                        anchors.margins: -4
                        cursorShape: Qt.OpenHandCursor
                        property bool started: false
                        onPressed: started = false
                        onPositionChanged: (e) => {
                            if (!pressed || !lp.ghost) return
                            if (!started) { started = true; lp.ghost.start(this, e.x, e.y, "layer", l.uid, l.name) }
                            const p = mapToItem(lp.ghost.parent, e.x, e.y)
                            lp.ghost.x = p.x - 10
                            lp.ghost.y = p.y - 14
                        }
                        onReleased: if (started && lp.ghost) lp.ghost.finish()
                    }
                }
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 1
                    RowLayout {
                        Layout.fillWidth: true
                        Label { text: l.number + ". " + l.name; font.weight: Font.Medium; Layout.fillWidth: true }
                        Label { text: Math.round(l.level * 100) + "%"; font.pixelSize: Theme.f.sm; dim: true }
                    }
                    Label {
                        Layout.fillWidth: true
                        text: l.st.asset ? (l.st.kind === "video" ? (l.st.paused ? "⏸ " : "▶ ") : "▣ ") + l.st.name : qsTr("empty")
                        faint: !l.st.asset
                        font.pixelSize: Theme.f.sm
                    }
                    Rectangle {   // progress
                        Layout.fillWidth: true
                        Layout.preferredHeight: 2
                        color: Theme.c.bg
                        visible: !!l.st.duration_us && l.st.kind === "video"
                        Rectangle {
                            height: parent.height
                            width: parent.width * Math.min(1, (l.st.position_us || 0) / Math.max(1, l.st.duration_us || 1))
                            color: l.st.paused ? Theme.c.warning : Theme.c.running
                        }
                    }
                }
            }
            DropArea {
                id: drop
                anchors.fill: parent
                keys: ["asset", "layer"]
                onDropped: (d) => {
                    if (d.keys.indexOf("asset") >= 0) lp.play(l.uid, d.source.payload)
                    else if (d.keys.indexOf("layer") >= 0 && d.source.payload !== l.uid && lp.screen)
                        lp.edit("layer.move", { screen: lp.screen.uid, layer: d.source.payload, index: l.index })
                    d.accept()
                }
            }
        }
        Label {
            anchors.centerIn: parent
            visible: list.count === 0
            text: lp.screen ? qsTr("No layers — press +") : ""
            faint: true
        }
    }
    Divider { Layout.fillWidth: true }

    // ── inspector of the selected layer ──
    ColumnLayout {
        Layout.fillWidth: true
        Layout.margins: Theme.sp.md
        spacing: Theme.sp.xs
        visible: !!lp.cur
        Label { text: qsTr("Layer"); font.weight: Font.DemiBold; font.pixelSize: Theme.f.sm }
        FormRow {
            label: qsTr("Name"); labelWidth: 70
            Field {
                width: parent.width
                text: lp.cur ? lp.cur.name : ""
                onEditingFinished: if (lp.cur && text !== lp.cur.name) lp.edit("layer.set", lp.layerArgs({ name: text }))
            }
        }
        FormRow {
            label: qsTr("Opacity"); labelWidth: 70
            RowLayout {
                width: parent.width
                HSlider {
                    Layout.fillWidth: true
                    value: lp.cur ? lp.cur.level : 1
                    onMoved: (v) => lp.live({ kind: "layer.opacity", screen: lp.screen.uid, layer: lp.selected, value: v, fade_us: null })
                    onCommitted: (v) => {
                        lp.live({ kind: "layer.opacity", screen: lp.screen.uid, layer: lp.selected, value: v, fade_us: null })
                        lp.persist("layer.set", lp.layerArgs({ opacity: v }))
                    }
                }
                Label { text: lp.cur ? Math.round(lp.cur.level * 100) + "%" : ""; font.pixelSize: Theme.f.sm; dim: true; Layout.preferredWidth: 36 }
            }
        }
        FormRow {
            label: qsTr("Blend"); labelWidth: 70
            Select {
                width: parent.width
                value: lp.cur ? lp.cur.blend : "normal"
                model: [
                    { value: "normal", text: qsTr("Normal") },
                    { value: "add", text: qsTr("Add") },
                    { value: "multiply", text: qsTr("Multiply") },
                    { value: "screen", text: qsTr("Screen", "blend mode") }
                ]
                onPicked: (v) => lp.edit("layer.set", lp.layerArgs({ blend: v }))
            }
        }
        FormRow {
            label: qsTr("Fit"); labelWidth: 70
            Select {
                width: parent.width
                value: lp.cur ? lp.cur.fit : "fit"
                model: [
                    { value: "fit", text: qsTr("Fit (letterbox)") },
                    { value: "fill", text: qsTr("Fill (crop)") },
                    { value: "stretch", text: qsTr("Stretch") },
                    { value: "original", text: qsTr("Original size") }
                ]
                onPicked: (v) => lp.edit("layer.set", lp.layerArgs({ fit: v }))
            }
        }
        FormRow {
            label: qsTr("Position"); labelWidth: 70
            RowLayout {
                width: parent.width
                spacing: Theme.sp.xs
                Field {
                    Layout.fillWidth: true
                    text: lp.cur ? String(lp.cur.x) : ""
                    onEditingFinished: lp.edit("layer.set", lp.layerArgs({ x: text }))
                }
                Field {
                    Layout.fillWidth: true
                    text: lp.cur ? String(lp.cur.y) : ""
                    onEditingFinished: lp.edit("layer.set", lp.layerArgs({ y: text }))
                }
            }
        }
        FormRow {
            label: qsTr("Scale"); labelWidth: 70
            RowLayout {
                width: parent.width
                spacing: Theme.sp.xs
                Field {
                    Layout.fillWidth: true
                    text: lp.cur ? String(lp.cur.scaleX) : ""
                    onEditingFinished: lp.edit("layer.set", lp.layerArgs({ scaleX: text }))
                }
                Field {
                    Layout.fillWidth: true
                    text: lp.cur ? String(lp.cur.scaleY) : ""
                    onEditingFinished: lp.edit("layer.set", lp.layerArgs({ scaleY: text }))
                }
            }
        }
        FormRow {
            label: qsTr("Rotation"); labelWidth: 70
            Field {
                width: parent.width
                text: lp.cur ? String(lp.cur.rotation) : ""
                onEditingFinished: lp.edit("layer.set", lp.layerArgs({ rotation: text }))
            }
        }
        Toggle {
            text: qsTr("Independent layer")
            checked: lp.cur ? lp.cur.independent : false
            onToggled: (v) => lp.edit("layer.set", lp.layerArgs({ independent: v }))
        }
        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.sp.xs
            Btn {
                icon: "↑"; tip: qsTr("Move up")
                enabled: !!lp.cur && lp.layers && lp.cur.index < lp.layers.count - 1
                onClicked: lp.edit("layer.move", lp.layerArgs({ index: lp.cur.index + 1 }))
            }
            Btn {
                icon: "↓"; tip: qsTr("Move down")
                enabled: !!lp.cur && lp.cur.index > 0
                onClicked: lp.edit("layer.move", lp.layerArgs({ index: lp.cur.index - 1 }))
            }
            Btn {
                icon: "⟲"; tip: qsTr("Reset position, scale and rotation")
                onClicked: lp.edit("layer.set", lp.layerArgs({ x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 }))
            }
            Item { Layout.fillWidth: true }
            Btn {
                kind: "danger"; icon: "✕"; fontSize: Theme.f.sm
                text: qsTr("Remove")
                onClicked: lp.edit("layer.remove", lp.layerArgs({}))
            }
        }
    }
}
