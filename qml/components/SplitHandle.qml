import QtQuick
import QtQuick.Controls.Basic as C
import org.orpheus.ui

// Thin themed drag handle for QtQuick.Controls SplitView (`handle: SplitHandle { }`).
// `orientation` is the orientation of the SplitView it belongs to: Qt.Horizontal (panes side
// by side, vertical bar) or Qt.Vertical (panes stacked, horizontal bar). Highlights on hover /
// drag and shows the resize cursor; pure QML, identical on every OS.
Item {
    id: h
    property int orientation: Qt.Horizontal
    readonly property bool active: C.SplitHandle.hovered || C.SplitHandle.pressed
    readonly property bool bar: orientation === Qt.Horizontal   // bar is vertical
    implicitWidth: bar ? 5 : 10
    implicitHeight: bar ? 10 : 5

    Rectangle {
        anchors.centerIn: parent
        width: h.bar ? (h.active ? 3 : 1) : parent.width
        height: h.bar ? parent.height : (h.active ? 3 : 1)
        color: C.SplitHandle.pressed ? Theme.c.accent
             : (h.active ? Qt.alpha(Theme.c.accent, 0.7) : Theme.c.border)
        Behavior on color { ColorAnimation { duration: Theme.anim.fast } }
    }
    HoverHandler {
        cursorShape: h.bar ? Qt.SplitHCursor : Qt.SplitVCursor
    }
}
