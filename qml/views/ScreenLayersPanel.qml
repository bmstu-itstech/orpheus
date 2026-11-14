pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import org.orpheus.ui
import "../menu"

// Layers of the selected screen, top layer first (as in Millumin) — VID-10/15/16.
// Rows: drop an asset → play on that layer; drag a row by its handle → reorder. Below: the
// inspector of the selected layer (name, opacity live + persisted on release, blend, fit,
// position / scale / rotation / anchor, independent, order, remove). Position, scale and
// rotation are also edited with the mouse over the preview (TransformCanvas); the fields
// follow live.
ColumnLayout {
    id: lp
    property var screen: null
    property Rows layers
    property DragGhost ghost
    property string selected: ""
    property var status: ({})
    // Anchor of the selected layer (0…1 of its content) and whether it shows something
    // (from the transform editor).
    property real anchorX: 0.5
    property real anchorY: 0.5
    property bool hasContent: false
    signal select(string id)
    signal anchorPicked(real ax, real ay)
    signal edit(string op, var args)
    signal persist(string op, var args)
    signal live(var command)
    signal play(string layerId, string assetId)
    spacing: 0

    // Compact number for the transform fields (drags produce fractional values).
    function num(v, digits) { return String(Number(Number(v).toFixed(digits))) }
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
                acceptedButtons: Qt.LeftButton | Qt.RightButton
                onClicked: (mouse) => {
                    lp.select(l.uid)
                    if (mouse.button === Qt.RightButton) {
                        layerMenu.layerId = l.uid
                        layerMenu.layerName = l.name
                        layerMenu.layerIndex = l.index
                        layerMenu.popup()
                    }
                }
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
                RowLayout {
                    spacing: 2
                    visible: lma.containsMouse || l.sel
                    Btn {
                        kind: "ghost"
                        icon: "▲"
                        implicitWidth: 20
                        implicitHeight: 20
                        tip: qsTr("Move up")
                        enabled: l.index < (lp.layers ? lp.layers.count - 1 : 0)
                        onClicked: if (lp.screen) lp.edit("layer.move", { screen: lp.screen.uid, layer: l.uid, index: l.index + 1 })
                    }
                    Btn {
                        kind: "ghost"
                        icon: "▼"
                        implicitWidth: 20
                        implicitHeight: 20
                        tip: qsTr("Move down")
                        enabled: l.index > 0
                        onClicked: if (lp.screen) lp.edit("layer.move", { screen: lp.screen.uid, layer: l.uid, index: l.index - 1 })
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

    AppMenu {
        id: layerMenu
        property string layerId: ""
        property string layerName: ""
        property int layerIndex: 0

        AppMenuItem {
            text: qsTr("Move up")
            enabled: layerMenu.layerIndex < (lp.layers ? lp.layers.count - 1 : 0)
            onTriggered: if (lp.screen) lp.edit("layer.move", { screen: lp.screen.uid, layer: layerMenu.layerId, index: layerMenu.layerIndex + 1 })
        }
        AppMenuItem {
            text: qsTr("Move down")
            enabled: layerMenu.layerIndex > 0
            onTriggered: if (lp.screen) lp.edit("layer.move", { screen: lp.screen.uid, layer: layerMenu.layerId, index: layerMenu.layerIndex - 1 })
        }
        AppMenuItem {
            text: qsTr("Move to top")
            enabled: layerMenu.layerIndex < (lp.layers ? lp.layers.count - 1 : 0)
            onTriggered: if (lp.screen && lp.layers) lp.edit("layer.move", { screen: lp.screen.uid, layer: layerMenu.layerId, index: lp.layers.count - 1 })
        }
        AppMenuItem {
            text: qsTr("Move to bottom")
            enabled: layerMenu.layerIndex > 0
            onTriggered: if (lp.screen) lp.edit("layer.move", { screen: lp.screen.uid, layer: layerMenu.layerId, index: 0 })
        }
        AppMenuSeparator { }
        AppMenuItem {
            text: qsTr("Duplicate layer")
            onTriggered: if (lp.screen) lp.edit("layer.duplicate", { screen: lp.screen.uid, layer: layerMenu.layerId })
        }
        AppMenuItem {
            text: qsTr("Remove layer")
            enabled: lp.layers && lp.layers.count > 1
            onTriggered: if (lp.screen) lp.edit("layer.remove", { screen: lp.screen.uid, layer: layerMenu.layerId })
        }
    }
    Divider { Layout.fillWidth: true }

    // ── inspector of the selected layer (scrolls when the window is short) ──
    Flickable {
        id: insp
        Layout.fillWidth: true
        Layout.preferredHeight: Math.min(contentHeight, Math.max(120, lp.height - 200))
        visible: !!lp.cur
        contentHeight: inspCol.implicitHeight + 2 * Theme.sp.md
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        ColumnLayout {
            id: inspCol
            x: Theme.sp.md
            y: Theme.sp.md
            width: insp.width - 2 * Theme.sp.md
            spacing: Theme.sp.xs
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
                        text: lp.cur ? lp.num(lp.cur.x, 1) : ""
                        onEditingFinished: if (lp.cur && text !== lp.num(lp.cur.x, 1)) lp.edit("layer.set", lp.layerArgs({ x: text }))
                    }
                    Field {
                        Layout.fillWidth: true
                        text: lp.cur ? lp.num(lp.cur.y, 1) : ""
                        onEditingFinished: if (lp.cur && text !== lp.num(lp.cur.y, 1)) lp.edit("layer.set", lp.layerArgs({ y: text }))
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
                        text: lp.cur ? lp.num(lp.cur.scaleX, 3) : ""
                        onEditingFinished: if (lp.cur && text !== lp.num(lp.cur.scaleX, 3)) lp.edit("layer.set", lp.layerArgs({ scaleX: text }))
                    }
                    Field {
                        Layout.fillWidth: true
                        text: lp.cur ? lp.num(lp.cur.scaleY, 3) : ""
                        onEditingFinished: if (lp.cur && text !== lp.num(lp.cur.scaleY, 3)) lp.edit("layer.set", lp.layerArgs({ scaleY: text }))
                    }
                }
            }
            FormRow {
                label: qsTr("Rotation"); labelWidth: 70
                Field {
                    width: parent.width
                    text: lp.cur ? lp.num(lp.cur.rotation, 1) : ""
                    onEditingFinished: if (lp.cur && text !== lp.num(lp.cur.rotation, 1)) lp.edit("layer.set", lp.layerArgs({ rotation: text }))
                }
            }
            FormRow {
                label: qsTr("Anchor"); labelWidth: 70
                Row {
                    spacing: Theme.sp.sm
                    Grid {   // 3×3 picker: the pivot of scale and rotation
                        columns: 3
                        spacing: 2
                        Repeater {
                            model: 9
                            delegate: Rectangle {
                                id: ac
                                required property int index
                                readonly property real ax: (index % 3) / 2
                                readonly property real ay: Math.floor(index / 3) / 2
                                readonly property bool on: Math.abs(lp.anchorX - ax) < 0.01 && Math.abs(lp.anchorY - ay) < 0.01
                                width: 14; height: 14
                                radius: 2
                                color: on ? Theme.c.accent : (am.containsMouse ? Theme.c.hover : Theme.c.raised)
                                border.color: Theme.c.border
                                opacity: lp.hasContent ? 1 : 0.4
                                MouseArea {
                                    id: am
                                    anchors.fill: parent
                                    hoverEnabled: true
                                    enabled: lp.hasContent
                                    onClicked: lp.anchorPicked(ac.ax, ac.ay)
                                }
                            }
                        }
                    }
                    Label {
                        anchors.verticalCenter: parent.verticalCenter
                        text: Math.round(lp.anchorX * 100) + "% · " + Math.round(lp.anchorY * 100) + "%"
                        font.pixelSize: Theme.f.sm
                        dim: true
                    }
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
                    onClicked: lp.edit("layer.resetTransform", lp.layerArgs({}))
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
}
