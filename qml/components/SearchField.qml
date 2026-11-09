import QtQuick
import org.orpheus.ui

Field {
    leftPadding: 26
    Label {
        x: 8
        anchors.verticalCenter: parent.verticalCenter
        text: "⌕"
        faint: true
        font.pixelSize: Theme.f.lg
    }
}
