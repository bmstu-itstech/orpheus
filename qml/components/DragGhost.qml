import QtQuick
import org.orpheus.ui

// Floating label that follows an internal drag (asset → cue list / playlist, cue reorder).
Rectangle {
    id: g
    property string payload: ""     // asset id or cue id
    property string label: ""
    property string kindKey: "asset" // "asset" | "cue"
    property bool dragging: false
    visible: dragging
    z: 1000
    width: Math.min(260, lbl.implicitWidth + 2 * Theme.sp.md)
    height: 28
    radius: Theme.r.md
    color: Theme.c.accentDim
    border.color: Theme.c.accent
    opacity: 0.92
    Drag.active: dragging
    Drag.keys: [kindKey]
    Drag.hotSpot.x: 10
    Drag.hotSpot.y: 14
    Label {
        id: lbl
        anchors.centerIn: parent
        width: Math.min(implicitWidth, 240)
        text: g.label
    }
    function start(item, mx, my, key, payload, label) {
        if(g.dragging){g.Drag.cancel();g.dragging=false}
        const p = item.mapToItem(g.parent, mx, my)
        g.x = p.x - 10
        g.y = p.y - 14
        g.kindKey = key
        g.payload = payload
        g.label = label
        g.dragging = true
    }
    function finish() {
        try { if (g.dragging) g.Drag.drop() }
        finally { g.dragging = false }
    }
    function assetId() { return kindKey === "mediaFile" ? Backend.importFileNow(payload) : payload }
}
