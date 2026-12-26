import QtQuick
import QtQuick.Controls.Basic as C
import QtQuick.Layouts
import org.orpheus.ui
import "../menu"

// Cue List (CUE-11..15): columns, standby pointer, selection; click = select + standby,
// double-click = start; drag rows to reorder (cue.move); drop assets/files to add cues (CUE-12).
// Tabs on top switch between the project's cue lists (CueListTabs): this view and GO always
// show / act on the active one; new cues go there.
Rectangle {
    id: view
    property DragGhost ghost
    property bool editable: true
    property string selectedId: ""
    color: Theme.c.panel
    readonly property var columns: ({ state: 92, number: 52, color: 14, kind: 86, target: 170, time: 64, dur: 72, cont: 34 })

    function send(o) { Backend.send(JSON.stringify(o)) }
    function select(uid) { Backend.setView("selectedCue", uid) }
    function rowAt(y) { return list.indexAt(10, y + list.contentY) }
    function beforeIdAt(y) {
        const i = rowAt(y)
        if (i < 0) return ""
        const r = cues.get(i)
        return r ? r.uid : ""
    }

    Rows { id: cues; source: "cues" }

    // Diagnostics (ORPHEUS_UI_TEST=cuelists): create a second cue list with two cues, so a
    // screenshot shows the tabs (`--screenshot-view main`).
    Timer {
        id: uiTest
        property int step: 0
        interval: 250
        repeat: true
        running: Backend.option("uiTest") === "cuelists"
        onTriggered: {
            if (step === 0) tabs.edit("new", { name: "Encore" })
            else if (step === 1) Backend.addCue("memo", "Bis — thank you", "")
            else if (step === 2) Backend.addCue("wait", "Wait", "")
            else { running = false; Backend.log("uiTest: cue lists " + Backend.rowsOf("cueLists")) }
            step++
        }
    }

    AppMenu {
        id: ctx
        property string uid: ""
        AppMenuItem { text: qsTr("Start"); onTriggered: view.send({ kind: "cue.start", cue: { id: ctx.uid } }) }
        AppMenuItem { text: qsTr("Stop"); onTriggered: view.send({ kind: "cue.stop", cue: { id: ctx.uid }, fade_us: null }) }
        AppMenuItem { text: qsTr("Set as next"); onTriggered: view.send({ kind: "transport.standby", sequence: null, cue: { id: ctx.uid } }) }
        AppMenuSeparator { }
        AppMenuItem { text: qsTr("Duplicate"); enabled: view.editable; onTriggered: Backend.duplicateCue(ctx.uid) }
        AppMenuItem { text: qsTr("Copy"); onTriggered: Backend.copyCue(ctx.uid) }
        AppMenuItem { text: qsTr("Paste"); enabled: view.editable && Backend.hasCueClipboard(); onTriggered: Backend.pasteCue(ctx.uid) }
        AppMenuSeparator { }
        AppMenuItem { text: qsTr("Delete"); enabled: view.editable; onTriggered: Backend.removeCue(ctx.uid) }
    }
    AppMenu {
        id: addMenu
        Repeater {
            model: [
                // "" = named by the backend (a document cue takes its file's name)
                { kind: "document", text: qsTr("Presentation (Document)"), name: "" },
                { kind: "quiz_timer", text: qsTr("Quiz timer"), name: qsTr("Quiz timer") },
                { kind: "memo", text: qsTr("Memo") },
                { kind: "wait", text: qsTr("Wait") },
                { kind: "group", text: qsTr("Group") },
                { kind: "player", text: qsTr("Player") },
                { kind: "fade", text: qsTr("Fade") },
                { kind: "screen", text: qsTr("Screen") },
                { kind: "transport", text: qsTr("Transport") }
            ]
            delegate: AppMenuItem {
                required property var modelData
                text: modelData.text
                onTriggered: Backend.addCue(modelData.kind, modelData.name !== undefined ? modelData.name : modelData.text, "")
            }
        }
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        CueListTabs {
            id: tabs
            Layout.fillWidth: true
            editable: view.editable
            onSwitched: view.select("")
        }
        // toolbar
        RowLayout {
            Layout.fillWidth: true
            Layout.preferredHeight: 40
            Layout.leftMargin: Theme.sp.md
            Layout.rightMargin: Theme.sp.md
            spacing: Theme.sp.sm
            Label { text: qsTr("%1 cues").arg(cues.count); dim: true; font.pixelSize: Theme.f.sm }
            Item { Layout.fillWidth: true }
            Btn { text: qsTr("Cue"); icon: "+"; enabled: view.editable; onClicked: addMenu.popup() }
            Btn {
                icon: "⌫"
                tip: qsTr("Delete the selected cue (Delete)")
                enabled: view.editable && view.selectedId !== ""
                onClicked: Backend.removeCue(view.selectedId)
            }
        }
        // header
        Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: 28
            color: Theme.c.panelAlt
            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: Theme.sp.sm
                spacing: 0
                component H: Label {
                    font.pixelSize: Theme.f.xs
                    font.weight: Font.DemiBold
                    font.letterSpacing: 0.5
                    faint: true
                }
                H { Layout.preferredWidth: view.columns.state; text: qsTr("STATUS") }
                H { Layout.preferredWidth: view.columns.number; text: "№" }
                H { Layout.preferredWidth: view.columns.color; text: "" }
                H { Layout.fillWidth: true; text: qsTr("NAME") }
                H { Layout.preferredWidth: view.columns.kind; text: qsTr("KIND") }
                H { Layout.preferredWidth: view.columns.target; text: qsTr("TARGET") }
                H { Layout.preferredWidth: view.columns.time; text: qsTr("PRE"); horizontalAlignment: Text.AlignRight }
                H { Layout.preferredWidth: view.columns.dur; text: qsTr("DURATION"); horizontalAlignment: Text.AlignRight }
                H { Layout.preferredWidth: view.columns.time; text: qsTr("POST"); horizontalAlignment: Text.AlignRight }
                H { Layout.preferredWidth: view.columns.cont; text: "↓"; horizontalAlignment: Text.AlignHCenter }
            }
        }
        ListView {
            id: list
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            model: cues.model
            boundsBehavior: Flickable.StopAtBounds
            C.ScrollBar.vertical: C.ScrollBar { }
            delegate: CueRow {
                id: r
                width: ListView.view.width
                columns: view.columns
                onClicked: (m) => {
                    view.select(r.uid)
                    if (m.button === Qt.RightButton) { ctx.uid = r.uid; ctx.popup() }
                    else view.send({ kind: "transport.standby", sequence: null, cue: { id: r.uid } })
                }
                onDoubleClicked: view.send({ kind: "cue.start", cue: { id: r.uid } })
                onDragStarted: (x, y) => { if (view.editable && view.ghost) view.ghost.start(r, x, y, "cue", r.uid, r.number + "  " + r.name) }
                onDragMoved: (x, y) => {
                    if (!view.ghost || !view.ghost.dragging) return
                    const p = r.mapToItem(view.ghost.parent, x, y)
                    view.ghost.x = p.x - 10; view.ghost.y = p.y - 14
                }
                onDragEnded: if (view.ghost) view.ghost.finish()
            }
            Label {
                anchors.centerIn: parent
                visible: list.count === 0
                text: qsTr("The Cue List is empty. Drag media from the library here or press “+ Cue”.")
                faint: true
            }
        }
    }
    DropArea {
        id: drop
        anchors.fill: parent
        anchors.topMargin: 68 + tabs.height
        keys: ["asset", "mediaFile", "cue", "text/uri-list"]
        onDropped: (d) => {
            const before = view.beforeIdAt(d.y)
            if (d.hasUrls) Backend.importUrls(JSON.stringify(d.urls.map(u => u.toString())), "cues:" + before)
            else if (d.keys.indexOf("mediaFile") >= 0) Backend.importUrls(JSON.stringify([d.source.payload]), "cues:" + before)
            else if (d.keys.indexOf("asset") >= 0) Backend.dropAssetOnCues(d.source.payload, before)
            else if (d.keys.indexOf("cue") >= 0) Backend.moveCue(d.source.payload, before)
            d.accept()
        }
        Rectangle {   // insertion line
            visible: drop.containsDrag
            width: parent.width
            height: 2
            color: Theme.c.accent
            y: {
                const i = view.rowAt(drop.drag.y)
                const h = Theme.s.row + 4
                return i < 0 ? Math.min(list.contentHeight - list.contentY, drop.height - 2) : i * h - list.contentY
            }
        }
    }
}
