import QtQuick
import QtQuick.Layouts
import org.orpheus.ui

// Small uppercase panel title with optional right-side content.
Item {
    id: h
    property string title
    default property alias actions: tools.data
    implicitHeight: 34
    Layout.fillWidth: true
    Label {
        anchors.left: parent.left
        anchors.leftMargin: Theme.sp.md
        anchors.verticalCenter: parent.verticalCenter
        text: h.title.toUpperCase()
        font.pixelSize: Theme.f.xs
        font.weight: Font.DemiBold
        font.letterSpacing: 1.0
        dim: true
    }
    Row {
        id: tools
        anchors.right: parent.right
        anchors.rightMargin: Theme.sp.sm
        anchors.verticalCenter: parent.verticalCenter
        spacing: Theme.sp.xs
    }
}
