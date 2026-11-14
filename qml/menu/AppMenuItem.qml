import QtQuick
import QtQuick.Controls.Basic as C
import org.orpheus.ui

// Menu row: check mark | text | shortcut | submenu arrow. `shortcut` is a portable spec
// ("Ctrl+S") shown as ⌘S on macOS and Ctrl+S elsewhere. It is display only: the keys
// themselves are handled once, by Main.qml → Backend.keyPressed (keys.rs), so a menu item never
// double-fires an action.
C.MenuItem {
    id: it
    property string shortcut: ""
    // check mark for toggles/radio choices; bound to state (not `checkable`, which would
    // flip itself on click and break the binding)
    property bool mark: false
    readonly property string shortcutText: Labels.shortcut(it.shortcut)
    implicitHeight: Theme.s.row
    leftPadding: Theme.sp.sm
    rightPadding: Theme.sp.md
    font.pixelSize: Theme.f.md
    indicator: null
    arrow: null
    implicitWidth: leftPadding + rightPadding + check.width + title.implicitWidth + Theme.sp.md
                   + (it.shortcutText !== "" ? Theme.sp.lg + keys.implicitWidth : 0)
                   + (it.subMenu ? arrowLabel.implicitWidth + Theme.sp.sm : 0)
    contentItem: Item {
        Label {
            id: check
            width: 20
            anchors.verticalCenter: parent.verticalCenter
            text: it.mark ? "✓" : ""
            color: it.enabled ? Theme.c.accent : Theme.c.textFaint
        }
        Label {
            id: title
            anchors.left: check.right
            anchors.right: keys.left
            anchors.rightMargin: Theme.sp.md
            anchors.verticalCenter: parent.verticalCenter
            text: it.text
            color: it.enabled ? Theme.c.text : Theme.c.textFaint
        }
        Label {
            id: keys
            anchors.right: arrowLabel.visible ? arrowLabel.left : parent.right
            anchors.verticalCenter: parent.verticalCenter
            text: it.shortcutText
            color: Theme.c.textFaint
            font.pixelSize: Theme.f.sm
        }
        Label {
            id: arrowLabel
            visible: !!it.subMenu
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            text: "›"
            font.pixelSize: Theme.f.lg
            color: it.enabled ? Theme.c.textDim : Theme.c.textFaint
        }
    }
    background: Rectangle {
        radius: Theme.r.sm
        anchors.fill: parent
        anchors.margins: 2
        color: it.highlighted && it.enabled ? Theme.c.accentDim : "transparent"
        border.color: it.highlighted && it.enabled ? Qt.rgba(Theme.c.accent.r, Theme.c.accent.g, Theme.c.accent.b, 0.35) : "transparent"
        border.width: 1
    }
}
