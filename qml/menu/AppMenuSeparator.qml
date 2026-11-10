import QtQuick
import QtQuick.Controls.Basic as C
import org.orpheus.ui

C.MenuSeparator {
    topPadding: Theme.sp.xs
    bottomPadding: Theme.sp.xs
    leftPadding: Theme.sp.sm
    rightPadding: Theme.sp.sm
    contentItem: Rectangle { implicitWidth: 160; implicitHeight: 1; color: Theme.c.border }
}
