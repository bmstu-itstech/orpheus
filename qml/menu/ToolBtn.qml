import QtQuick
import org.orpheus.ui

// Toolbar button: line icon + optional text, flat, without keyboard focus (Space must always
// reach GO, CUE-15). `compact` hides the text (narrow windows); the tooltip stays.
Rectangle {
    id: b
    property string icon: ""
    property string text: ""
    property string tip: ""
    property bool compact: false
    property bool checked: false
    readonly property real fullWidth: Theme.sp.sm * 2 + 18 + Theme.sp.xs + metrics.advanceWidth
    readonly property real compactWidth: Theme.s.control
    signal clicked()

    implicitWidth: compact ? compactWidth : fullWidth
    implicitHeight: Theme.s.control
    radius: Theme.r.md
    opacity: enabled ? 1.0 : 0.35
    color: ma.pressed ? Theme.c.pressed : (ma.containsMouse || checked ? Theme.c.hover : "transparent")
    Behavior on color { ColorAnimation { duration: Theme.anim.fast } }

    TextMetrics { id: metrics; text: b.text; font.pixelSize: Theme.f.sm; font.weight: Font.Medium }

    Row {
        anchors.centerIn: parent
        spacing: Theme.sp.xs
        Icon {
            anchors.verticalCenter: parent.verticalCenter
            name: b.icon
            size: 18
            color: b.checked ? Theme.c.accent : Theme.c.textDim
        }
        Label {
            visible: !b.compact
            anchors.verticalCenter: parent.verticalCenter
            text: b.text
            font.pixelSize: Theme.f.sm
            font.weight: Font.Medium
            color: Theme.c.text
            elide: Text.ElideNone
        }
    }
    MouseArea {
        id: ma
        anchors.fill: parent
        hoverEnabled: true
        cursorShape: Qt.PointingHandCursor
        onClicked: b.clicked()
    }
    ToolTipLite { text: b.tip; shown: ma.containsMouse && b.tip !== "" }
}
