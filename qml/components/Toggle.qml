import QtQuick
import org.orpheus.ui

// Checkbox-like toggle without keyboard focus.
Item {
    id: t
    property bool checked: false
    property string text: ""
    signal toggled(bool value)
    implicitHeight: Theme.s.control
    implicitWidth: box.width + (lbl.visible ? lbl.implicitWidth + Theme.sp.sm : 0)
    Rectangle {
        id: box
        width: 18; height: 18
        anchors.verticalCenter: parent.verticalCenter
        radius: Theme.r.sm
        color: t.checked ? Theme.c.accent : Theme.c.bg
        border.color: t.checked ? Theme.c.accent : Theme.c.borderStrong
        Label { anchors.centerIn: parent; text: "✓"; visible: t.checked; font.pixelSize: 12; font.bold: true }
    }
    Label {
        id: lbl
        visible: t.text !== ""
        anchors.left: box.right
        anchors.leftMargin: Theme.sp.sm
        anchors.verticalCenter: parent.verticalCenter
        text: t.text
    }
    MouseArea {
        anchors.fill: parent
        cursorShape: Qt.PointingHandCursor
        onClicked: t.toggled(!t.checked)
    }
}
