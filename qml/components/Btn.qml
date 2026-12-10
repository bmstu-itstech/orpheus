import QtQuick
import org.orpheus.ui

// Tab focuses the button, Enter activates it; Space remains available for GO.
Rectangle {
    id: b
    property string text: ""
    property string icon: ""
    property string tip: ""
    property string kind: "normal"   // normal | primary | danger | ghost | go
    property bool checked: false
    property int fontSize: Theme.f.md
    property color tint: kind === "primary" ? Theme.c.accent
                       : kind === "danger" ? Theme.c.panic
                       : kind === "go" ? Theme.c.go
                       : Theme.c.raised
    signal clicked()
    signal pressAndHold()
    activeFocusOnTab: enabled
    Accessible.role: Accessible.Button
    Accessible.name: text || tip || icon
    Accessible.onPressAction: clicked()
    Keys.onReturnPressed: (e) => { if (!e.isAutoRepeat) clicked(); e.accepted = true }
    Keys.onEnterPressed: (e) => { if (!e.isAutoRepeat) clicked(); e.accepted = true }

    implicitWidth: Math.max(height, row.implicitWidth + 2 * Theme.sp.md)
    implicitHeight: Theme.s.control
    radius: Theme.r.md
    opacity: enabled ? 1.0 : 0.4
    color: {
        if (kind === "ghost")
            return ma.pressed ? Theme.c.pressed : (ma.containsMouse || checked ? Theme.c.hover : "transparent")
        if (checked) return Theme.c.accentDim
        if (ma.pressed) return Qt.darker(tint, 1.25)
        if (ma.containsMouse) return Qt.lighter(tint, 1.12)
        return tint
    }
    border.width: activeFocus ? 2 : (checked ? 1 : 0)
    border.color: Theme.c.accent
    Behavior on color { ColorAnimation { duration: Theme.anim.fast } }

    Row {
        id: row
        anchors.centerIn: parent
        spacing: Theme.sp.xs
        Label {
            visible: b.icon !== ""
            text: b.icon
            font.pixelSize: b.fontSize + 1
            color: b.kind === "ghost" ? Theme.c.textDim : Theme.c.text
        }
        Label {
            visible: b.text !== ""
            text: b.text
            font.pixelSize: b.fontSize
            font.weight: b.kind === "go" || b.kind === "danger" ? Font.DemiBold : Font.Medium
            color: Theme.c.text
        }
    }
    MouseArea {
        id: ma
        anchors.fill: parent
        hoverEnabled: true
        cursorShape: Qt.PointingHandCursor
        onClicked: b.clicked()
        onPressAndHold: b.pressAndHold()
    }
    ToolTipLite { text: b.tip; shown: ma.containsMouse && b.tip !== "" }
}
