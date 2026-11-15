pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Dialogs
import QtQuick.Layouts
import org.orpheus.ui

// Open or create a project (welcome screen, last wizard step, File menu). The choice goes to
// Rust (Backend.openProject / createProject / openDemo); once it is valid Backend replies
// "projectChosen" and the window ends the current UI phase — sd-app then opens the project.
ColumnLayout {
    id: pc
    // Save the open project first (File menu with unsaved changes).
    property bool saveFirst: false
    property bool showRecent: true
    property var recent: []
    property string folder: ""
    spacing: Theme.sp.md

    function newProject() { saveDialog.open() }
    function openProject() { openDialog.open() }
    function refresh() { Backend.shellRequest("recent", ""); Backend.shellRequest("projectsFolder", "") }
    Component.onCompleted: refresh()

    Connections {
        target: Backend
        function onReply(kind, json) {
            if (kind === "recent") pc.recent = (JSON.parse(json) || []).filter(r => r.exists)
            else if (kind === "projectsFolder") pc.folder = JSON.parse(json) || ""
        }
    }

    FileDialog {
        id: saveDialog
        title: qsTr("New project")
        fileMode: FileDialog.SaveFile
        currentFolder: pc.folder !== "" ? "file://" + pc.folder : ""
        onAccepted: Backend.createProject(selectedFile.toString(), pc.saveFirst)
    }
    FolderDialog {
        id: openDialog
        title: qsTr("Open project (the .orpheus / .sdshow folder)")
        currentFolder: pc.folder !== "" ? "file://" + pc.folder : ""
        onAccepted: Backend.openProject(selectedFolder.toString(), pc.saveFirst)
    }

    RowLayout {
        Layout.fillWidth: true
        spacing: Theme.sp.sm
        Btn { Layout.fillWidth: true; Layout.preferredWidth: 1; implicitHeight: 44; kind: "primary"; icon: "＋"; text: qsTr("New project…"); onClicked: pc.newProject() }
        Btn { Layout.fillWidth: true; Layout.preferredWidth: 1; implicitHeight: 44; icon: "▤"; text: qsTr("Open…"); onClicked: pc.openProject() }
        Btn { Layout.fillWidth: true; Layout.preferredWidth: 1; implicitHeight: 44; icon: "▶"; text: qsTr("Demo project"); tip: qsTr("A ready-made show with music, a fade, a jingle and a Cue List"); onClicked: Backend.openDemo(pc.saveFirst) }
    }
    Label {
        visible: pc.showRecent
        text: qsTr("Recent projects")
        dim: true
        font.pixelSize: Theme.f.sm
        Layout.topMargin: Theme.sp.sm
    }
    Rectangle {
        visible: pc.showRecent
        Layout.fillWidth: true
        Layout.fillHeight: true
        Layout.minimumHeight: 80
        radius: Theme.r.md
        color: Theme.c.bg
        border.color: Theme.c.border
        ListView {
            id: list
            anchors.fill: parent
            anchors.margins: 4
            clip: true
            model: pc.recent
            delegate: Rectangle {
                id: row
                required property var modelData
                width: ListView.view.width
                height: 44
                radius: Theme.r.sm
                color: rma.containsMouse ? Theme.c.hover : "transparent"
                Column {
                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.leftMargin: Theme.sp.md
                    anchors.rightMargin: Theme.sp.md
                    anchors.verticalCenter: parent.verticalCenter
                    Label { width: parent.width; text: row.modelData.name; font.weight: Font.Medium }
                    Label { width: parent.width; text: row.modelData.path; faint: true; font.pixelSize: Theme.f.xs; elide: Text.ElideMiddle }
                }
                MouseArea {
                    id: rma
                    anchors.fill: parent
                    hoverEnabled: true
                    cursorShape: Qt.PointingHandCursor
                    onClicked: Backend.openProject(row.modelData.path, pc.saveFirst)
                }
            }
            Label {
                anchors.centerIn: parent
                visible: list.count === 0
                text: qsTr("No recent projects yet")
                faint: true
            }
        }
    }
}
