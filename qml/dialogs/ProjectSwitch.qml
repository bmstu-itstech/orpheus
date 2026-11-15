import QtQuick
import QtQuick.Controls.Basic as C
import QtQuick.Dialogs
import QtQuick.Layouts
import org.orpheus.ui

// File → New / Open / Demo / Recent from the main window. With unsaved changes it asks first
// (Save / Don't save / Cancel). The project is opened by sd-app after this window's phase
// ends ("projectChosen" → Qt.exit(0) in Main.qml).
Item {
    id: ps
    property bool dirty: false
    property string folder: ""
    property var pending: null     // function(saveFirst)

    function guard(f) {
        if (ps.dirty) { ps.pending = f; ask.open() }
        else f(false)
    }
    function newProject() { saveDialog.open() }
    function openProject() { openDialog.open() }
    function openDemo() { ps.guard(s => Backend.openDemo(s)) }
    function openRecent(path) { ps.guard(s => Backend.openProject(path, s)) }
    function createAt(url) { ps.guard(s => Backend.createProject(url, s)) }
    function openAt(url) { ps.guard(s => Backend.openProject(url, s)) }

    Component.onCompleted: {
        Backend.shellRequest("projectsFolder", "")
        // Diagnostics (ORPHEUS_UI_TEST): drive New/Open exactly as the dialogs' onAccepted do.
        const t = Backend.option("uiTest")
        const here = Backend.option("project")
        if (t !== "" && here.indexOf(t.substring(t.indexOf(":") + 1)) === 0) { Backend.log("uiTest: now on " + here); return }
        if (t.indexOf("new:") === 0) Qt.callLater(() => ps.createAt("file://" + encodeURI(t.substring(4))))
        else if (t.indexOf("open:") === 0) Qt.callLater(() => ps.openAt("file://" + encodeURI(t.substring(5))))
    }
    Connections {
        target: Backend
        function onReply(kind, json) { if (kind === "projectsFolder") ps.folder = JSON.parse(json) || "" }
    }

    FileDialog {
        id: saveDialog
        title: qsTr("New project")
        fileMode: FileDialog.SaveFile
        currentFolder: ps.folder !== "" ? "file://" + ps.folder : ""
        onAccepted: ps.createAt(selectedFile.toString())
    }
    FolderDialog {
        id: openDialog
        title: qsTr("Open project (the .orpheus / .sdshow folder)")
        currentFolder: ps.folder !== "" ? "file://" + ps.folder : ""
        onAccepted: ps.openAt(selectedFolder.toString())
    }
    Sheet {
        id: ask
        parent: C.Overlay.overlay
        title: qsTr("Save changes?")
        width: 520
        height: 220
        Label {
            width: parent.width
            text: qsTr("The current project has unsaved changes. Save them before opening another project?")
            wrapMode: Text.WordWrap
            elide: Text.ElideNone
        }
        footer: [
            Btn { text: qsTr("Cancel"); onClicked: { ps.pending = null; ask.close() } },
            Btn { text: qsTr("Don't save"); tip: qsTr("The changes stay in the journal and are offered for recovery next time"); onClicked: { const f = ps.pending; ask.close(); if (f) f(false) } },
            Btn { text: qsTr("Save"); kind: "primary"; onClicked: { const f = ps.pending; ask.close(); if (f) f(true) } }
        ]
    }
}
