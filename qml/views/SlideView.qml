import QtQuick
import org.orpheus.ui

// A rendered document page (rendered off the UI thread in Rust, cached).
Rectangle {
    id: sl
    property string asset: ""
    property int page: 0
    property int px: 1280
    property string caption: ""
    property bool black: false
    color: Theme.c.bg
    radius: Theme.r.md
    border.color: Theme.c.border
    FrameItem {
        id: img
        anchors.fill: parent
        anchors.margins: 6
        source: sl.asset !== "" && sl.page > 0 ? "page:" + sl.asset + ":" + sl.page + ":" + sl.px : ""
        pollInterval: 50
        opacity: sl.black ? 0.25 : 1
    }
    Label {
        anchors.centerIn: parent
        visible: !img.hasFrame
        text: sl.asset === "" ? qsTr("No document") : (sl.page > 0 ? qsTr("Rendering…") : qsTr("End of document"))
        faint: true
    }
    Rectangle {
        visible: sl.caption !== ""
        anchors.left: parent.left
        anchors.top: parent.top
        anchors.margins: 10
        width: cap.implicitWidth + 12
        height: 20
        radius: 4
        color: "#aa000000"
        Label { id: cap; anchors.centerIn: parent; text: sl.caption; font.pixelSize: Theme.f.xs; font.weight: Font.DemiBold }
    }
}
