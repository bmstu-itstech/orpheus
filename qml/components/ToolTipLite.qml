import QtQuick
import QtQuick.Controls.Basic as C
import org.orpheus.ui

C.ToolTip {
    id: tt
    property bool shown: false
    visible: shown && text !== ""
    delay: 600
    contentItem: Label { text: tt.text; font.pixelSize: Theme.f.sm }
    background: Rectangle { color: Theme.c.raised; border.color: Theme.c.borderStrong; radius: Theme.r.sm }
}
