pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic as C
import QtQuick.Layouts
import org.orpheus.ui

// Command palette (§17.3, Ctrl/Cmd+K): fuzzy search (Rust: palette.rs) over the menu commands
// given in `commands`, ActionRegistry actions and the cues of the project. ↑/↓ choose,
// Enter runs, Esc closes. A cue is put on standby (the next GO) and selected.
C.Popup {
    id: pal
    // [{id, title, hint}] — handled by the owner through `triggered(id)`.
    property var commands: []
    property var actions: []
    property var hits: []
    property int current: 0
    signal triggered(string id)

    modal: true
    focus: true
    padding: 0
    width: Math.min(parent ? parent.width - 80 : 640, 640)
    height: Math.min(parent ? parent.height - 120 : 480, 480)
    x: parent ? (parent.width - width) / 2 : 0
    y: parent ? Math.max(40, parent.height * 0.12) : 40
    closePolicy: C.Popup.CloseOnEscape | C.Popup.CloseOnPressOutside
    C.Overlay.modal: Rectangle { color: "#66000000" }
    background: Rectangle { color: Theme.c.panel; radius: Theme.r.lg; border.color: Theme.c.borderStrong }

    function refresh() {
        const all = pal.commands.map(c => Object.assign({ kind: "command" }, c)).concat(pal.actions)
        pal.hits = JSON.parse(Backend.palette(query.text, JSON.stringify(all)) || "[]")
        pal.current = 0
    }
    function run(i) {
        const h = pal.hits[i]
        if (!h) return
        pal.close()
        if (h.kind === "cue") Backend.setView("selectedCue", h.id.substring(4))
        if (h.command) Backend.send(JSON.stringify(h.command))
        else pal.triggered(h.id)
    }
    onOpened: {
        query.text = ""
        Backend.request("actions", "")
        pal.refresh()
        query.forceActiveFocus()
    }
    Connections {
        target: Backend
        function onReply(kind, json) {
            if (kind !== "actions") return
            pal.actions = (JSON.parse(json) || []).map(a => ({ id: "action:" + a.id, title: a.title || a.id, hint: a.id, kind: "action",
                                                                command: { kind: "action", name: a.id, args: {} } }))
            if (pal.opened) pal.refresh()
        }
    }

    contentItem: ColumnLayout {
        spacing: 0
        Field {
            id: query
            Layout.fillWidth: true
            Layout.margins: Theme.sp.md
            implicitHeight: 40
            font.pixelSize: Theme.f.lg
            placeholderText: qsTr("Type a command or a cue…")
            onTextChanged: pal.refresh()
            Keys.onDownPressed: pal.current = Math.min(pal.current + 1, pal.hits.length - 1)
            Keys.onUpPressed: pal.current = Math.max(pal.current - 1, 0)
            Keys.onReturnPressed: pal.run(pal.current)
            Keys.onEnterPressed: pal.run(pal.current)
            Keys.onEscapePressed: pal.close()
        }
        Divider { Layout.fillWidth: true }
        ListView {
            id: list
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.margins: Theme.sp.xs
            clip: true
            model: pal.hits
            currentIndex: pal.current
            onCurrentIndexChanged: positionViewAtIndex(currentIndex, ListView.Contain)
            delegate: Rectangle {
                id: row
                required property var modelData
                required property int index
                width: ListView.view.width
                height: 36
                radius: Theme.r.sm
                color: row.index === pal.current ? Theme.c.selection : (rma.containsMouse ? Theme.c.hover : "transparent")
                RowLayout {
                    anchors.fill: parent
                    anchors.leftMargin: Theme.sp.md
                    anchors.rightMargin: Theme.sp.md
                    spacing: Theme.sp.sm
                    Label {
                        text: row.modelData.kind === "cue" ? "▶" : (row.modelData.kind === "action" ? "⚡" : "›")
                        color: row.modelData.kind === "cue" ? Theme.c.go : Theme.c.textDim
                        Layout.preferredWidth: 16
                    }
                    Label { text: row.modelData.title; Layout.fillWidth: true }
                    Label {
                        text: row.modelData.kind === "cue" ? qsTr("cue · %1").arg(row.modelData.hint) : row.modelData.hint
                        faint: true
                        font.pixelSize: Theme.f.sm
                    }
                }
                MouseArea {
                    id: rma
                    anchors.fill: parent
                    hoverEnabled: true
                    onClicked: pal.run(row.index)
                }
            }
            Label {
                anchors.centerIn: parent
                visible: list.count === 0
                text: qsTr("Nothing found")
                faint: true
            }
        }
        Label {
            Layout.fillWidth: true
            Layout.margins: Theme.sp.sm
            text: qsTr("↑↓ choose · Enter run · Esc close")
            faint: true
            font.pixelSize: Theme.f.xs
            horizontalAlignment: Text.AlignHCenter
        }
    }
}
