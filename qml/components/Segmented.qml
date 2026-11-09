import QtQuick
import org.orpheus.ui

// Segmented switch. `model` = [{value, text}], `accent` per option via `danger` flag.
Rectangle {
    id: seg
    property var model: []
    property string value
    property int fontSize: Theme.f.sm
    property int segHeight: 28
    signal picked(string value)
    implicitWidth: row.implicitWidth + 4
    implicitHeight: segHeight + 4
    radius: Theme.r.md
    color: Theme.c.bg
    border.color: Theme.c.border
    Row {
        id: row
        anchors.centerIn: parent
        Repeater {
            model: seg.model
            delegate: Rectangle {
                id: opt
                required property var modelData
                readonly property bool on: modelData.value === seg.value
                width: lbl.implicitWidth + 2 * Theme.sp.md
                height: seg.segHeight
                radius: Theme.r.sm
                color: on ? (modelData.danger ? Theme.c.panic : Theme.c.raised) : (ma.containsMouse ? Theme.c.panelAlt : "transparent")
                Label {
                    id: lbl
                    anchors.centerIn: parent
                    text: opt.modelData.text
                    font.pixelSize: seg.fontSize
                    font.weight: opt.on ? Font.DemiBold : Font.Normal
                    color: opt.on ? Theme.c.text : Theme.c.textDim
                }
                MouseArea {
                    id: ma
                    anchors.fill: parent
                    hoverEnabled: true
                    cursorShape: Qt.PointingHandCursor
                    onClicked: seg.picked(opt.modelData.value)
                }
            }
        }
    }
}
