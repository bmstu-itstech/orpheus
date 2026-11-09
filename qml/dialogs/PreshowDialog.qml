import QtQuick
import QtQuick.Layouts
import org.orpheus.ui

// Pre-show checklist (§14.8): green / yellow / red lines with a "how to fix" hint.
Sheet {
    id: d
    title: qsTr("Pre-show check")
    width: 680
    height: 560
    property var items: []
    property bool busy: false
    function run() {
        busy = true
        const displays = Qt.application.screens.map(s => ({ name: s.name, width: s.width, height: s.height }))
        Backend.request("preshow", JSON.stringify(displays))
    }
    onOpened: run()
    Connections {
        target: Backend
        function onReply(kind, json) { if (kind === "preshow") { d.items = JSON.parse(json) || []; d.busy = false } }
    }
    ListView {
        anchors.fill: parent
        clip: true
        spacing: Theme.sp.sm
        model: d.items
        delegate: Rectangle {
            id: it
            required property var modelData
            width: ListView.view.width
            height: col.implicitHeight + 16
            radius: Theme.r.md
            color: Theme.c.panelAlt
            readonly property color tone: modelData.status === "ok" ? Theme.c.ok : modelData.status === "warning" ? Theme.c.warning : Theme.c.error
            Rectangle { width: 4; height: parent.height - 8; x: 4; anchors.verticalCenter: parent.verticalCenter; radius: 2; color: it.tone }
            RowLayout {
                anchors.fill: parent
                anchors.margins: 8
                anchors.leftMargin: 16
                spacing: Theme.sp.sm
                Label { text: it.modelData.status === "ok" ? "✓" : "⚠"; color: it.tone; font.pixelSize: Theme.f.lg; Layout.alignment: Qt.AlignTop }
                ColumnLayout {
                    id: col
                    Layout.fillWidth: true
                    spacing: 2
                    Label { Layout.fillWidth: true; text: it.modelData.title; font.weight: Font.Medium; wrapMode: Text.WordWrap; elide: Text.ElideNone }
                    Label { Layout.fillWidth: true; visible: it.modelData.detail !== ""; text: it.modelData.detail; dim: true; font.pixelSize: Theme.f.sm; wrapMode: Text.WordWrap; elide: Text.ElideNone }
                    Label { Layout.fillWidth: true; visible: !!it.modelData.fix; text: qsTr("How to fix: %1").arg(it.modelData.fix || ""); color: Theme.c.accent; font.pixelSize: Theme.f.sm; wrapMode: Text.WordWrap; elide: Text.ElideNone }
                }
                Label { text: it.modelData.id; faint: true; font.pixelSize: Theme.f.xs; Layout.alignment: Qt.AlignTop }
            }
        }
        Label { anchors.centerIn: parent; visible: d.busy; text: qsTr("Checking…"); dim: true }
    }
    footer: [
        Btn { text: qsTr("Check again"); onClicked: d.run() },
        Btn { text: qsTr("Close"); kind: "primary"; onClicked: d.close() }
    ]
}
