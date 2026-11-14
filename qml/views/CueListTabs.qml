pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic as C
import QtQuick.Layouts
import org.orpheus.ui
import "../menu"

// Cue List tabs (several cue lists per project). Click = make the list active: the Cue List
// shows it and GO / ↑↓ act on it (`transport.list`, allowed in Show mode); every list keeps its
// own "next" cue and cues of other lists keep playing. Double-click = rename, right-click = menu
// (rename, duplicate, move, delete with confirmation), "+" = new list (⌘/Ctrl+Shift+N).
Rectangle {
    id: tabs
    property bool editable: true
    property string renaming: ""
    signal switched()
    implicitHeight: 34
    color: Theme.c.bg

    Rows { id: lists; source: "cueLists" }

    function activate(uid) {
        Backend.send(JSON.stringify({ kind: "transport.list", sequence: uid }))
        tabs.switched()
    }
    function edit(op, args) { Backend.cueListEdit(op, JSON.stringify(args)) }
    function newList() { if (tabs.editable) tabs.edit("new", { name: qsTr("Cue List", "new list name") }) }

    ListView {
        id: strip
        anchors.left: parent.left
        anchors.right: addBtn.left
        anchors.top: parent.top
        anchors.bottom: parent.bottom
        anchors.leftMargin: Theme.sp.xs
        orientation: ListView.Horizontal
        spacing: 2
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        model: lists.model
        delegate: Item {
            id: tab
            required property string uid
            required property string name
            required property int count
            required property bool current
            required property int index
            required property bool last
            readonly property bool editing: tabs.renaming === uid
            width: Math.min(240, Math.max(72, label.implicitWidth + badge.implicitWidth + 3 * Theme.sp.md))
            height: strip.height
            Rectangle {
                anchors.fill: parent
                anchors.topMargin: 4
                radius: Theme.r.md
                color: tab.current ? Theme.c.panel : (ma.containsMouse ? Theme.c.hover : "transparent")
                // square bottom corners: the active tab merges into the list below
                Rectangle {
                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.bottom: parent.bottom
                    height: Theme.r.md
                    color: parent.color
                }
            }
            Rectangle {
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.top: parent.top
                anchors.topMargin: 4
                anchors.leftMargin: Theme.r.md
                anchors.rightMargin: Theme.r.md
                height: 2
                color: Theme.c.accent
                visible: tab.current
            }
            RowLayout {
                anchors.fill: parent
                anchors.topMargin: 4
                anchors.leftMargin: Theme.sp.md
                anchors.rightMargin: Theme.sp.md
                spacing: Theme.sp.xs
                visible: !tab.editing
                Label {
                    id: label
                    Layout.fillWidth: true
                    text: tab.name
                    font.pixelSize: Theme.f.md
                    font.weight: tab.current ? Font.DemiBold : Font.Normal
                    color: tab.current || ma.containsMouse ? Theme.c.text : Theme.c.textDim
                }
                Label {
                    id: badge
                    text: tab.count
                    font.pixelSize: Theme.f.xs
                    faint: true
                }
            }
            MouseArea {
                id: ma
                anchors.fill: parent
                hoverEnabled: true
                acceptedButtons: Qt.LeftButton | Qt.RightButton
                cursorShape: Qt.PointingHandCursor
                onClicked: (m) => {
                    if (m.button === Qt.RightButton) {
                        ctx.uid = tab.uid; ctx.name = tab.name; ctx.cues = tab.count
                        ctx.first = tab.index === 0; ctx.last = tab.last
                        ctx.popup()
                    } else if (!tab.current) {
                        tabs.activate(tab.uid)
                    }
                }
                onDoubleClicked: if (tabs.editable) tabs.renaming = tab.uid
            }
            Field {
                id: field
                visible: tab.editing
                anchors.fill: parent
                anchors.topMargin: 5
                anchors.bottomMargin: 1
                text: tab.name
                onVisibleChanged: if (visible) { text = tab.name; forceActiveFocus(); selectAll() }
                onAccepted: {
                    if (text.trim() !== "" && text.trim() !== tab.name) tabs.edit("rename", { id: tab.uid, name: text })
                    tabs.renaming = ""
                }
                onActiveFocusChanged: if (!activeFocus && tab.editing) tabs.renaming = ""
                Keys.onEscapePressed: tabs.renaming = ""
            }
        }
    }
    Btn {
        id: addBtn
        anchors.right: parent.right
        anchors.rightMargin: Theme.sp.sm
        anchors.verticalCenter: parent.verticalCenter
        anchors.verticalCenterOffset: 2
        height: 26
        kind: "ghost"
        icon: "+"
        tip: qsTr("New cue list (%1)").arg(Labels.shortcut("Ctrl+Shift+N"))
        enabled: tabs.editable
        onClicked: tabs.newList()
    }
    Divider { anchors.bottom: parent.bottom; width: parent.width }

    AppMenu {
        id: ctx
        property string uid: ""
        property string name: ""
        property int cues: 0
        property bool first: false
        property bool last: false
        AppMenuItem { text: qsTr("Rename"); enabled: tabs.editable; onTriggered: tabs.renaming = ctx.uid }
        AppMenuItem {
            text: qsTr("Duplicate")
            enabled: tabs.editable
            onTriggered: tabs.edit("duplicate", { id: ctx.uid, name: qsTr("%1 (copy)").arg(ctx.name) })
        }
        AppMenuItem { text: qsTr("Move left"); enabled: tabs.editable && !ctx.first; onTriggered: tabs.edit("move", { id: ctx.uid, delta: -1 }) }
        AppMenuItem { text: qsTr("Move right"); enabled: tabs.editable && !ctx.last; onTriggered: tabs.edit("move", { id: ctx.uid, delta: 1 }) }
        AppMenuSeparator { }
        AppMenuItem { text: qsTr("New cue list"); enabled: tabs.editable; onTriggered: tabs.newList() }
        AppMenuItem {
            text: qsTr("Delete…")
            enabled: tabs.editable && lists.count > 1
            onTriggered: { confirm.uid = ctx.uid; confirm.name = ctx.name; confirm.cues = ctx.cues; confirm.open() }
        }
    }

    Sheet {
        id: confirm
        property string uid: ""
        property string name: ""
        property int cues: 0
        title: qsTr("Delete the cue list?")
        width: 440
        Label {
            width: parent.width
            wrapMode: Text.WordWrap
            elide: Text.ElideNone
            text: qsTr("“%1” will be deleted together with its cues (%2). Running cues keep playing. This can be undone (⌘/Ctrl+Z).")
                      .arg(confirm.name).arg(confirm.cues)
        }
        footer: [
            Btn { text: qsTr("Cancel"); onClicked: confirm.close() },
            Btn {
                text: qsTr("Delete")
                kind: "danger"
                onClicked: { tabs.edit("remove", { id: confirm.uid }); confirm.close() }
            }
        ]
    }
}
