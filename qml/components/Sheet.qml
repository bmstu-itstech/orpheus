import QtQuick
import QtQuick.Controls.Basic as C
import QtQuick.Layouts
import org.orpheus.ui

// Modal dialog frame: title, content, footer buttons.
C.Popup {
    id: sheet
    property string title
    default property alias content: body.data
    property alias footer: foot.data
    modal: true
    focus: true
    anchors.centerIn: C.Overlay.overlay
    width: Math.min(parent ? parent.width - 80 : 640, 640)
    height: Math.min(parent ? parent.height - 80 : 560, implicitHeight)
    padding: 0
    closePolicy: C.Popup.CloseOnEscape | C.Popup.CloseOnPressOutside
    C.Overlay.modal: Rectangle { color: "#99000000" }
    background: Rectangle {
        color: Theme.c.panel
        radius: Theme.r.lg
        border.color: Theme.c.borderStrong
    }
    contentItem: ColumnLayout {
        spacing: 0
        Item {
            Layout.fillWidth: true
            implicitHeight: 52
            Label {
                anchors.left: parent.left
                anchors.leftMargin: Theme.sp.lg
                anchors.verticalCenter: parent.verticalCenter
                text: sheet.title
                font.pixelSize: Theme.f.xl
                font.weight: Font.DemiBold
            }
            Btn {
                anchors.right: parent.right
                anchors.rightMargin: Theme.sp.sm
                anchors.verticalCenter: parent.verticalCenter
                kind: "ghost"
                icon: "✕"
                onClicked: sheet.close()
            }
        }
        Divider { Layout.fillWidth: true }
        Item {
            id: body
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.margins: Theme.sp.lg
            implicitHeight: childrenRect.height
        }
        Divider { Layout.fillWidth: true; visible: foot.children.length > 0 }
        Row {
            id: foot
            Layout.alignment: Qt.AlignRight
            Layout.margins: Theme.sp.md
            spacing: Theme.sp.sm
            visible: children.length > 0
        }
    }
}
