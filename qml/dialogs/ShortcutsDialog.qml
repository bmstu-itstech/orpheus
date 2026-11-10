import QtQuick
import QtQuick.Layouts
import org.orpheus.ui

// Keyboard help (UI-10). Mappings can be changed in the project's mappings (CTL-40).
Sheet {
    id: d
    title: qsTr("Keyboard shortcuts")
    width: 620
    height: 600
    readonly property var groups: [
        { title: qsTr("Show"), keys: [
            ["Space", qsTr("GO — start the next cue")],
            ["Esc", qsTr("Stop all cues (not Panic)")],
            ["↑ / ↓", qsTr("Move the “next” pointer")],
            [qsTr("PANIC button"), qsTr("Hold 0.5 s or double-click")]
        ] },
        { title: qsTr("Presentation"), keys: [
            ["PageDown, →, ↓, Enter", qsTr("Next slide")],
            ["PageUp, ←, ↑, Backspace", qsTr("Previous slide")],
            ["B  .", qsTr("Black screen")],
            ["W  ,", qsTr("White screen")]
        ] },
        { title: qsTr("Editing"), keys: [
            ["⌘/Ctrl+S", qsTr("Save")],
            ["⌘/Ctrl+Z", qsTr("Undo")],
            ["⌘/Ctrl+Shift+Z", qsTr("Redo")],
            ["Delete", qsTr("Delete the selected cue")],
            ["⌘/Ctrl+Shift+N", qsTr("New cue list")],
            ["⌘/Ctrl+K", qsTr("Command palette")],
            ["F1, ⌘/Ctrl+/", qsTr("This help")]
        ] }
    ]
    ListView {
        anchors.fill: parent
        clip: true
        model: d.groups
        spacing: Theme.sp.md
        delegate: ColumnLayout {
            id: g
            required property var modelData
            width: ListView.view.width
            spacing: 4
            Label { text: g.modelData.title; font.weight: Font.DemiBold; dim: true }
            Repeater {
                model: g.modelData.keys
                delegate: RowLayout {
                    required property var modelData
                    Layout.fillWidth: true
                    Rectangle {
                        Layout.preferredWidth: 210
                        implicitHeight: 26
                        radius: Theme.r.sm
                        color: Theme.c.raised
                        Label { anchors.centerIn: parent; text: parent.parent.modelData[0]; font.family: Theme.f.mono; font.pixelSize: Theme.f.sm }
                    }
                    Label { Layout.fillWidth: true; text: parent.modelData[1] }
                }
            }
        }
    }
    footer: [ Btn { text: qsTr("Close"); kind: "primary"; onClicked: d.close() } ]
}
