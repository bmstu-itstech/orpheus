import QtQuick
import org.orpheus.ui

// The big GO (Space). Sends `transport.go`.
Rectangle {
    id: go
    property string caption: qsTr("GO")
    property string sub: ""
    property int fontSize: Theme.f.xxl
    implicitWidth: Theme.s.goButton
    implicitHeight: 52
    radius: Theme.r.lg
    color: ma.pressed ? Qt.darker(Theme.c.go, 1.2) : (ma.containsMouse ? Theme.c.goHover : Theme.c.go)
    Behavior on color { ColorAnimation { duration: Theme.anim.fast } }
    Column {
        anchors.centerIn: parent
        spacing: 0
        Label {
            anchors.horizontalCenter: parent.horizontalCenter
            text: go.caption
            font.pixelSize: go.fontSize
            font.weight: Font.Bold
            font.letterSpacing: 2
            color: Theme.c.goText
        }
        Label {
            anchors.horizontalCenter: parent.horizontalCenter
            visible: go.sub !== ""
            text: go.sub
            font.pixelSize: Theme.f.xs
            color: Qt.rgba(1, 1, 1, 0.75)
        }
    }
    MouseArea {
        id: ma
        anchors.fill: parent
        hoverEnabled: true
        cursorShape: Qt.PointingHandCursor
        onClicked: Backend.send(JSON.stringify({ kind: "transport.go" }))
    }
}
