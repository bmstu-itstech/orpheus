import QtQuick
import QtQuick.Layouts
import org.orpheus.ui

// Label on the left (fixed column), editor filling the rest. Plain anchors: editors get an
// exact width whatever their implicit size.
Item {
    id: fr
    property string label
    property int labelWidth: 104
    default property alias editor: holder.data
    Layout.fillWidth: true
    implicitWidth: labelWidth + 160
    implicitHeight: Math.max(Theme.s.control, holder.childrenRect.height)
    Label {
        id: lbl
        width: fr.labelWidth
        height: Theme.s.control
        text: fr.label
        dim: true
        font.pixelSize: Theme.f.sm
    }
    Item {
        id: holder
        x: fr.labelWidth + Theme.sp.sm
        width: fr.width - x
        height: fr.height
    }
}
