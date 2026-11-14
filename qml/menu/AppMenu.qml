import QtQuick
import QtQuick.Controls.Basic as C
import org.orpheus.ui

// Dark themed menu drawn by Qt Quick itself (popupType Item): never a native/global menu, so
// it looks and behaves the same on Windows, macOS and Linux. Items: AppMenuItem,
// AppMenuSeparator, nested AppMenu (submenu).
C.Menu {
    id: m
    popupType: C.Popup.Item
    padding: Theme.sp.xs
    overlap: Theme.sp.xs
    delegate: AppMenuItem { }
    // as wide as the widest item (Russian labels + shortcut column)
    implicitWidth: {
        let w = 200
        for (let i = 0; i < m.count; ++i) {
            const it = m.itemAt(i)
            if (it && it.implicitWidth > w) w = it.implicitWidth
        }
        return w + m.leftPadding + m.rightPadding
    }
    background: Rectangle {
        implicitWidth: 200
        color: Theme.c.raised
        border.color: Theme.c.borderStrong
        border.width: 1
        radius: Theme.r.md

        Rectangle {
            anchors.fill: parent
            anchors.margins: -1
            z: -1
            radius: Theme.r.md + 1
            color: "transparent"
            border.color: Qt.rgba(0, 0, 0, 0.45)
            border.width: 2
        }
    }
    enter: Transition { NumberAnimation { property: "opacity"; from: 0; to: 1; duration: Theme.anim.fast } }
    exit: Transition { NumberAnimation { property: "opacity"; from: 1; to: 0; duration: Theme.anim.fast } }
}
