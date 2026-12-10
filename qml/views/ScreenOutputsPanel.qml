pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import org.orpheus.ui

// Display outputs (VID-02/03/04): add / remove, target monitor (Qt screen name; "auto" =
// display output N → monitor N), screen → output mapping (P0: one screen per output, Fit),
// enable / disable, live status from the output windows / engine, "show monitor numbers".
ColumnLayout {
    id: op
    property Rows screens
    signal edit(string op, var args)
    signal identifyRequested()
    spacing: Theme.sp.xs

    Rows { id: outputs; source: "outputs" }

    readonly property var monitorModel: {
        const m = [{ value: "", text: qsTr("Auto (by number)") }]
        const list = Qt.application.screens
        for (let i = 0; i < list.length; ++i)
            m.push({ value: list[i].name, text: (i + 1) + ". " + list[i].name + "  " + list[i].width + "×" + list[i].height })
        return m
    }
    readonly property var screenModel: {
        const m = [{ value: "", text: qsTr("— not mapped —") }]
        if (op.screens) {
            op.screens.count
            for (let i = 0; i < op.screens.count; ++i) {
                const s = op.screens.get(i)
                m.push({ value: s.uid, text: s.number + ". " + s.name })
            }
        }
        return m
    }
    readonly property int displayCount: {
        outputs.count
        let n = 0
        for (let i = 0; i < outputs.count; ++i) if (outputs.get(i).kind === "display") n++
        return n
    }

    SectionHeader {
        title: qsTr("Outputs")
        Layout.fillWidth: true
        // Narrow column: icon-only buttons (tooltips keep the meaning).
        Btn { text: op.width < 560 ? "" : qsTr("Display output"); tip: qsTr("Display output"); icon: "+"; fontSize: Theme.f.sm; height: 26; onClicked: op.edit("output.add", {}) }
        Btn { text: op.width < 560 ? "" : qsTr("Show monitor numbers"); tip: qsTr("Show monitor numbers"); icon: "⧉"; fontSize: Theme.f.sm; height: 26; onClicked: op.identifyRequested() }
    }
    ListView {
        id: list
        Layout.fillWidth: true
        Layout.preferredHeight: Math.min(contentHeight, 3 * 38 + 4)
        clip: true
        model: outputs.model
        spacing: 2
        delegate: Rectangle {
            id: o
            required property string uid
            required property string name
            required property string kind
            required property string deviceId
            required property var model
            required property int displayIndex
            required property string status
            required property string screenId
            width: ListView.view.width
            height: kind === "display" ? 36 : 0
            visible: kind === "display"
            radius: Theme.r.sm
            color: Theme.c.panelAlt
            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: Theme.sp.sm
                anchors.rightMargin: Theme.sp.xs
                spacing: Theme.sp.sm
                Label {
                    text: o.status === "ok" ? "●" : (o.status === "missing" || o.status === "error" ? "⚠" : "○")
                    color: o.status === "ok" ? Theme.c.ok : (o.status === "missing" || o.status === "error" ? Theme.c.warning : Theme.c.idle)
                    ToolTipLite { text: Labels.outputStatus(o.status); shown: sh.containsMouse }
                    MouseArea { id: sh; anchors.fill: parent; hoverEnabled: true }
                }
                Field {
                    Layout.preferredWidth: 100
                    text: o.name
                    onEditingFinished: if (text !== o.name) op.edit("output.set", { output: o.uid, name: text })
                }
                Label { text: "←"; dim: true }
                Select {
                    Layout.preferredWidth: 120
                    model: op.screenModel
                    value: o.screenId
                    onPicked: (v) => op.edit("output.map", { output: o.uid, screen: v })
                }
                Label { text: "→ ▭"; dim: true }
                Select {
                    Layout.fillWidth: true
                    Layout.minimumWidth: 90
                    model: op.monitorModel
                    value: o.deviceId
                    onPicked: (v) => op.edit("output.set", { output: o.uid, deviceId: v })
                }
                Toggle {
                    checked: !!o.model.enabled
                    onToggled: (v) => op.edit("output.set", { output: o.uid, enabled: v })
                }
                Btn {
                    kind: "ghost"; icon: "✕"; Layout.preferredWidth: 26; Layout.preferredHeight: 26
                    tip: qsTr("Remove output")
                    onClicked: op.edit("output.remove", { output: o.uid })
                }
            }
        }
    }
    Label {
        visible: op.displayCount === 0
        text: qsTr("No display outputs — add one to show a screen on a monitor or projector")
        faint: true
        font.pixelSize: Theme.f.sm
    }
}
