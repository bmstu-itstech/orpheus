import QtQuick
import QtQuick.Window
import org.orpheus.ui

// Separate Presenter View window (DOC-20) — movable to another monitor. Keys use the
// `presenter` mapping context (Space = next slide, Esc = stop).
Window {
    id: pw
    property var st: ({})
    title: qsTr("Presenter View — Orpheus")
    width: 1280
    height: 800
    color: Theme.c.bg
    property alias panel: panel
    PresenterPanel {
        id: panel
        anchors.fill: parent
        st: pw.st
        focus: true
        Keys.onPressed: (e) => {
            if (e.isAutoRepeat) return
            const r = Backend.keyPressed(e.key, e.modifiers, "presenter")
            if (r !== "") e.accepted = true
        }
    }
}
