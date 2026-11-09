import QtQuick
import QtQuick.Controls.Basic as C
import QtQuick.Dialogs
import QtQuick.Layouts
import org.orpheus.ui

// Library (§17.2): assets grouped Audio / Video / Images / Documents, live search, import by
// drag & drop from the file manager or the "+" button (UI-11); drag an asset onto the cue list
// or a playlist (CUE-12).
Rectangle {
    id: lib
    property DragGhost ghost
    property bool editable: true
    color: Theme.c.panel

    function groupTitle(g) {
        switch (g) {
        case "audio": return qsTr("Audio")
        case "video": return qsTr("Video")
        case "image": return qsTr("Images")
        case "document": return qsTr("Documents")
        default: return qsTr("Other")
        }
    }
    function kindIcon(k) {
        switch (k) {
        case "audio": return "♪"
        case "video": return "▶"
        case "image": return "▣"
        case "pdf": case "pptx": return "▤"
        default: return "•"
        }
    }

    Rows { id: assets; source: "assets" }
    FileDialog {
        id: picker
        title: qsTr("Import media")
        fileMode: FileDialog.OpenFiles
        onAccepted: Backend.importUrls(JSON.stringify(selectedFiles.map(u => u.toString())), "library")
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        SectionHeader {
            title: qsTr("Library")
            Btn {
                kind: "ghost"; icon: "+"; width: 26; height: 26
                enabled: lib.editable
                tip: qsTr("Import media files…")
                onClicked: picker.open()
            }
        }
        SearchField {
            Layout.fillWidth: true
            Layout.leftMargin: Theme.sp.sm
            Layout.rightMargin: Theme.sp.sm
            Layout.bottomMargin: Theme.sp.sm
            placeholderText: qsTr("Search")
            onTextChanged: Backend.setView("libraryFilter", text)
        }
        ListView {
            id: list
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            model: assets.model
            boundsBehavior: Flickable.StopAtBounds
            C.ScrollBar.vertical: C.ScrollBar { }
            section.property: "group"
            section.delegate: Item {
                id: sec
                required property string section
                width: ListView.view.width
                height: 30
                Label {
                    anchors.left: parent.left
                    anchors.leftMargin: Theme.sp.md
                    anchors.bottom: parent.bottom
                    anchors.bottomMargin: 4
                    text: "▾  " + lib.groupTitle(sec.section)
                    font.pixelSize: Theme.f.sm
                    font.weight: Font.DemiBold
                    dim: true
                }
            }
            delegate: Rectangle {
                id: row
                required property string uid
                required property string name
                required property string kind
                required property string info
                required property string path
                width: ListView.view.width
                height: 30
                color: ma.containsMouse ? Theme.c.hover : "transparent"
                RowLayout {
                    anchors.fill: parent
                    anchors.leftMargin: Theme.sp.lg
                    anchors.rightMargin: Theme.sp.md
                    spacing: Theme.sp.sm
                    Label { text: lib.kindIcon(row.kind); dim: true; Layout.preferredWidth: 14 }
                    Label { text: row.name; Layout.fillWidth: true }
                    Label { text: row.info; faint: true; font.pixelSize: Theme.f.sm; font.family: Theme.f.mono }
                }
                MouseArea {
                    id: ma
                    anchors.fill: parent
                    hoverEnabled: true
                    preventStealing: true
                    property bool started: false
                    property real px: 0
                    property real py: 0
                    onPressed: (e) => { started = false; px = e.x; py = e.y }
                    onPositionChanged: (e) => {
                        if (!pressed || !lib.ghost) return
                        if (!started && Math.abs(e.x - px) + Math.abs(e.y - py) > 6) {
                            started = true
                            lib.ghost.start(row, e.x, e.y, "asset", row.uid, row.name)
                        }
                        if (started) {
                            const p = row.mapToItem(lib.ghost.parent, e.x, e.y)
                            lib.ghost.x = p.x - 10
                            lib.ghost.y = p.y - 14
                        }
                    }
                    onReleased: if (started && lib.ghost) lib.ghost.finish()
                    ToolTipLite { text: row.path; shown: ma.containsMouse && !ma.pressed }
                }
            }
            Label {
                anchors.centerIn: parent
                width: parent.width - 2 * Theme.sp.xl
                visible: list.count === 0
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.WordWrap
                elide: Text.ElideNone
                text: qsTr("Drop audio, video, images, PDF or PPTX files here")
                faint: true
            }
        }
    }
    DropArea {
        anchors.fill: parent
        keys: ["text/uri-list"]
        onDropped: (drop) => {
            if (drop.hasUrls && lib.editable)
                Backend.importUrls(JSON.stringify(drop.urls.map(u => u.toString())), "library")
        }
        Rectangle {
            anchors.fill: parent
            visible: parent.containsDrag
            color: "transparent"
            border.color: Theme.c.accent
            border.width: 2
            radius: Theme.r.md
        }
    }
    Divider { vertical: true; anchors.right: parent.right; height: parent.height }
}
