pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic as C
import org.orpheus.ui

// Track header column: name, kind, mute / lock; scrolls with the canvas (view.scrollY).
Rectangle {
    id: hdr
    required property var view
    color: Theme.c.panel
    clip: true

    function kindColor(k) {
        switch (k) {
        case "audio": return "#2f7d5b"
        case "media": return "#3b5fa8"
        case "document": return "#8a5bb5"
        case "control": return "#b07a2a"
        default: return Theme.c.accent
        }
    }
    function kindText(k) {
        switch (k) {
        case "audio": return qsTr("Audio")
        case "media": return qsTr("Video")
        case "document": return qsTr("Slides")
        case "control": return qsTr("Control")
        default: return qsTr("Automation")
        }
    }

    // Ruler + marker lane spacer.
    Rectangle {
        id: top
        width: parent.width
        height: hdr.view.topH
        color: Theme.c.panel
        z: 2
        Label {
            anchors.left: parent.left
            anchors.leftMargin: Theme.sp.md
            anchors.bottom: parent.bottom
            height: 22
            text: qsTr("Markers")
            dim: true
            font.pixelSize: Theme.f.sm
        }
        Divider { anchors.bottom: parent.bottom; width: parent.width }
    }

    ListView {
        id: list
        anchors.top: top.bottom
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        interactive: false
        model: hdr.view.tracks
        contentY: hdr.view.scrollY
        cacheBuffer: 0
        delegate: Rectangle {
            id: row
            required property var modelData
            required property int index
            width: ListView.view.width
            height: hdr.view.trackH
            color: row.modelData.selected ? Theme.c.selection : (row.index % 2 === 1 ? "#16191f" : Theme.c.bg)
            Rectangle { width: 4; height: parent.height; color: hdr.kindColor(row.modelData.kind) }
            Column {
                anchors.left: parent.left
                anchors.leftMargin: Theme.sp.md
                anchors.right: buttons.left
                anchors.verticalCenter: parent.verticalCenter
                Label {
                    width: parent.width
                    text: row.modelData.name
                    font.pixelSize: Theme.f.sm
                    font.weight: Font.Medium
                    color: row.modelData.mute ? Theme.c.textFaint : Theme.c.text
                }
                Label {
                    width: parent.width
                    text: hdr.kindText(row.modelData.kind) + (row.modelData.clips > 0 ? " · " + row.modelData.clips : "")
                    font.pixelSize: Theme.f.xs
                    faint: true
                    visible: hdr.view.trackH >= 36
                }
            }
            MouseArea {
                anchors.fill: parent
                acceptedButtons: Qt.LeftButton | Qt.RightButton
                onClicked: (m) => {
                    hdr.view.act("selectTrack", row.index)
                    if (m.button === Qt.RightButton) menu.popup()
                }
            }
            Row {
                id: buttons
                anchors.right: parent.right
                anchors.rightMargin: Theme.sp.xs
                anchors.verticalCenter: parent.verticalCenter
                spacing: 2
                Btn {
                    width: 24; height: 22
                    text: "M"
                    fontSize: Theme.f.xs
                    kind: "ghost"
                    checked: row.modelData.mute
                    tip: qsTr("Mute track (skipped during playback)")
                    enabled: hdr.view.editable
                    onClicked: hdr.view.act("toggleMute", row.index)
                }
                Btn {
                    width: 24; height: 22
                    icon: row.modelData.locked ? "🔒" : "🔓"
                    fontSize: Theme.f.xs
                    kind: "ghost"
                    checked: row.modelData.locked
                    tip: qsTr("Lock track against edits")
                    enabled: hdr.view.editable
                    onClicked: hdr.view.act("toggleLock", row.index)
                }
            }
            Rectangle { anchors.bottom: parent.bottom; width: parent.width; height: 1; color: Theme.c.border }
            C.Menu {
                id: menu
                C.MenuItem {
                    text: qsTr("Remove track")
                    enabled: hdr.view.editable && !row.modelData.locked
                    onTriggered: hdr.view.act("removeTrack", row.index)
                }
            }
        }
    }
}
