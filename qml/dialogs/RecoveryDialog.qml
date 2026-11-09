import QtQuick
import QtQuick.Controls.Basic as C
import QtQuick.Layouts
import org.orpheus.ui

// NFR-06: offer unsaved work from a previous session.
Sheet {
    id: d
    title: qsTr("Restore unsaved changes?")
    width: 520
    height: 250
    closePolicy: C.Popup.NoAutoClose
    ColumnLayout {
        anchors.fill: parent
        spacing: Theme.sp.md
        Label {
            Layout.fillWidth: true
            text: qsTr("Orpheus was closed without saving last time. The changes were kept in the journal and can be restored now.")
            wrapMode: Text.WordWrap
            elide: Text.ElideNone
        }
        Label {
            Layout.fillWidth: true
            text: qsTr("If you choose “Open saved version”, the unsaved changes will be offered again next time.")
            dim: true
            font.pixelSize: Theme.f.sm
            wrapMode: Text.WordWrap
            elide: Text.ElideNone
        }
    }
    footer: [
        Btn { text: qsTr("Open saved version"); onClicked: d.close() },
        Btn { text: qsTr("Restore"); kind: "primary"; onClicked: { Backend.recover(); d.close() } }
    ]
}
