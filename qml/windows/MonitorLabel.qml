import QtQuick
import QtQuick.Window
import org.orpheus.ui

// "Show monitor numbers" (VID-02): a big label on every monitor for a few seconds.
Window {
    id: ml
    property var target
    property int number: 1
    flags: Qt.Window | Qt.FramelessWindowHint | Qt.WindowStaysOnTopHint | Qt.WindowDoesNotAcceptFocus
    color: "transparent"
    screen: target
    width: 420
    height: 260
    x: target ? target.virtualX + (target.width - width) / 2 : 0
    y: target ? target.virtualY + (target.height - height) / 2 : 0
    visible: true
    function raiseLabel() {
        if (Qt.platform.os === "osx" && visible && target)
            AudienceWindow.configure(ml, Qt.rect(target.virtualX, target.virtualY, target.width, target.height), true)
    }
    onVisibleChanged: Qt.callLater(raiseLabel)
    Component.onCompleted: Qt.callLater(raiseLabel)
    Rectangle {
        anchors.fill: parent
        radius: 24
        color: "#e6121419"
        border.color: Theme.c.accent
        border.width: 3
        Column {
            anchors.centerIn: parent
            spacing: 8
            Text { anchors.horizontalCenter: parent.horizontalCenter; text: ml.number; color: Theme.c.text; font.pixelSize: 120; font.bold: true }
            Text { anchors.horizontalCenter: parent.horizontalCenter; text: ml.target ? ml.target.name + "  " + ml.target.width + "×" + ml.target.height : ""; color: Theme.c.textDim; font.pixelSize: 18 }
        }
    }
}
