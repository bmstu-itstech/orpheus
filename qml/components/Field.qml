import QtQuick
import QtQuick.Controls.Basic as C
import org.orpheus.ui

// Single-line text input. Esc gives the keyboard back to the show controls.
C.TextField {
    id: f
    color: Theme.c.text
    placeholderTextColor: Theme.c.textFaint
    selectionColor: Theme.c.accentDim
    selectedTextColor: Theme.c.text
    font.pixelSize: Theme.f.md
    implicitHeight: Theme.s.control
    leftPadding: Theme.sp.sm
    rightPadding: Theme.sp.sm
    background: Rectangle {
        radius: Theme.r.md
        color: Theme.c.bg
        border.width: 1
        border.color: f.activeFocus ? Theme.c.accent : Theme.c.border
    }
    Keys.onEscapePressed: f.focus = false
}
