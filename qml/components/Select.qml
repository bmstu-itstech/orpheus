import QtQuick
import QtQuick.Controls.Basic as C
import org.orpheus.ui

// Styled combo box. `model` is a list of {value, text}.
C.ComboBox {
    id: cb
    property string value
    // Tiny, frequently used menus can keep their delegates ready between clicks.
    property bool warmPopup: false
    signal picked(string value)
    textRole: "text"
    valueRole: "value"
    focusPolicy: Qt.TabFocus
    implicitHeight: Theme.s.control
    font.pixelSize: Theme.f.md
    currentIndex: {
        for (let i = 0; i < count; ++i)
            if (model[i] && model[i].value === value) return i
        return -1
    }
    onActivated: (i) => cb.picked(model[i].value)
    contentItem: Label {
        leftPadding: Theme.sp.sm
        text: cb.displayText
    }
    background: Rectangle {
        radius: Theme.r.md
        color: cb.hovered ? Theme.c.hover : Theme.c.raised
        border.color: Theme.c.border
    }
    indicator: Label {
        x: cb.width - width - Theme.sp.sm
        anchors.verticalCenter: parent.verticalCenter
        text: "▾"
        dim: true
    }
    popup: C.Popup {
        y: cb.height + 2
        width: Math.max(cb.width, 180)
        padding: 4
        implicitHeight: Math.min(contentItem.implicitHeight + 8, 360)
        contentItem: ListView {
            clip: true
            implicitHeight: contentHeight
            model: cb.warmPopup || cb.popup.visible ? cb.delegateModel : null
            currentIndex: cb.highlightedIndex
        }
        background: Rectangle { color: Theme.c.raised; border.color: Theme.c.borderStrong; radius: Theme.r.md }
    }
    delegate: C.ItemDelegate {
        id: d
        required property var modelData
        required property int index
        width: ListView.view ? ListView.view.width : 180
        height: Theme.s.row
        contentItem: Label { text: d.modelData.text; leftPadding: Theme.sp.xs }
        background: Rectangle { color: d.hovered ? Theme.c.hover : "transparent"; radius: Theme.r.sm }
    }
}
