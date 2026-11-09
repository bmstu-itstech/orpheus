import QtQuick
import org.orpheus.ui

// Text tabs with an underline. `model` = list of strings.
Row {
    id: tabs
    property var model: []
    property int current: 0
    property int fontSize: Theme.f.md
    signal picked(int index)
    spacing: Theme.sp.xs
    Repeater {
        model: tabs.model
        delegate: Item {
            id: tab
            required property string modelData
            required property int index
            width: lbl.implicitWidth + 2 * Theme.sp.md
            height: 36
            Label {
                id: lbl
                anchors.centerIn: parent
                text: tab.modelData
                font.pixelSize: tabs.fontSize
                font.weight: tab.index === tabs.current ? Font.DemiBold : Font.Normal
                color: tab.index === tabs.current ? Theme.c.text : (ma.containsMouse ? Theme.c.text : Theme.c.textDim)
            }
            Rectangle {
                anchors.bottom: parent.bottom
                anchors.horizontalCenter: parent.horizontalCenter
                width: parent.width - Theme.sp.md
                height: 2
                radius: 1
                color: Theme.c.accent
                visible: tab.index === tabs.current
            }
            MouseArea {
                id: ma
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.PointingHandCursor
                onClicked: { tabs.current = tab.index; tabs.picked(tab.index) }
            }
        }
    }
}
