import QtQuick
import org.orpheus.ui

// Status by colour AND symbol + label (UI-03).
Rectangle {
    id: p
    property string symbol: "●"
    property string text: ""
    property color tone: Theme.c.ok
    implicitHeight: 22
    implicitWidth: row.implicitWidth + 2 * Theme.sp.sm
    radius: height / 2
    color: Qt.rgba(tone.r, tone.g, tone.b, 0.14)
    Row {
        id: row
        anchors.centerIn: parent
        spacing: Theme.sp.xs
        Label { text: p.symbol; color: p.tone; font.pixelSize: Theme.f.sm }
        Label { text: p.text; font.pixelSize: Theme.f.sm; visible: p.text !== "" }
    }
}
