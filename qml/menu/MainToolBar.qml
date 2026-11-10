pragma ComponentBehavior: Bound
import QtQuick
import org.orpheus.ui

// Toolbar under the menu bar: the most used actions as icon + text buttons with tooltips.
// Narrow window: text is dropped first (icons only), then the tail moves into a "»" menu.
// Buttons only emit `command(id)` (same ids as the menu bar / command palette).
Rectangle {
    id: tb
    property var st: ({})
    property bool editable: true
    property bool presenterOpen: false
    property bool identifying: false
    signal command(string id)
    signal closed()

    implicitHeight: Theme.s.control + 2 * Theme.sp.xs
    color: Theme.c.panel

    // "|" is a group separator
    readonly property var items: [
        { id: "new", icon: "new", text: qsTr("New"), tip: qsTr("New project…") },
        { id: "open", icon: "open", text: qsTr("Open"), tip: qsTr("Open project…") },
        { id: "save", icon: "save", text: qsTr("Save"), tip: qsTr("Save the project"), keys: "Ctrl+S" },
        { id: "|" },
        { id: "undo", icon: "undo", text: qsTr("Undo"), tip: qsTr("Undo the last change"), keys: "Ctrl+Z" },
        { id: "redo", icon: "redo", text: qsTr("Redo"), tip: qsTr("Redo"), keys: "Ctrl+Shift+Z" },
        { id: "|" },
        { id: "preshow", icon: "preshow", text: qsTr("Pre-show check"), tip: qsTr("Check outputs, devices and media before the show") },
        { id: "presenter", icon: "presenter", text: qsTr("Presenter"), tip: qsTr("Open Presenter View in a separate window") },
        { id: "monitors", icon: "monitors", text: qsTr("Monitors"), tip: qsTr("Show monitor numbers on every display") },
        { id: "|" },
        { id: "settings", icon: "settings", text: qsTr("Settings"), tip: qsTr("Settings…") },
        { id: "palette", icon: "palette", text: qsTr("Commands"), tip: qsTr("Command palette — find and run any command"), keys: "Ctrl+K" }
    ]
    function isEnabled(id) {
        switch (id) {
        case "new": case "open": case "settings": return tb.editable
        case "undo": return tb.editable && !!tb.st.canUndo
        case "redo": return tb.editable && !!tb.st.canRedo
        default: return true
        }
    }
    function tipOf(it) {
        const t = it.tip + (it.id === "undo" && tb.st.undoLabel ? ": " + tb.st.undoLabel : "")
        return it.keys ? t + "  (" + Labels.shortcut(it.keys) + ")" : t
    }

    function openOverflow() { if (moreBtn.visible) overflow.popup(moreBtn, 0, moreBtn.height) }
    // diagnostics (--screenshot-view overflow): open once the squeezed layout has settled
    Timer { id: overflowLater; interval: 200; onTriggered: tb.openOverflow() }
    function openOverflowSoon() { overflowLater.restart() }

    readonly property real sepWidth: 1 + 2 * Theme.sp.sm
    readonly property real gap: 2
    readonly property real avail: width - 2 * Theme.sp.sm
    FontMetrics { id: fm; font.pixelSize: Theme.f.sm; font.weight: Font.Medium }
    // widths come from the model (not from the delegates), so there is no layout feedback loop
    function widthOf(it, compact) {
        if (it.id === "|") return tb.sepWidth
        return compact ? Theme.s.control : Theme.sp.sm * 2 + 18 + Theme.sp.xs + Math.ceil(fm.advanceWidth(it.text))
    }
    function total(compact) {
        let s = 0
        for (const it of tb.items) s += tb.widthOf(it, compact) + tb.gap
        return s
    }
    readonly property bool compact: total(false) > avail
    // entries that fit; the rest go to the overflow menu
    readonly property int fitCount: {
        if (total(true) <= avail) return tb.items.length
        const room = avail - Theme.s.control - tb.gap
        let s = 0
        for (let i = 0; i < tb.items.length; ++i) {
            s += tb.widthOf(tb.items[i], true) + tb.gap
            if (s > room) return i
        }
        return tb.items.length
    }

    Row {
        id: row
        anchors.left: parent.left
        anchors.leftMargin: Theme.sp.sm
        anchors.verticalCenter: parent.verticalCenter
        spacing: tb.gap
        Repeater {
            model: tb.items
            delegate: Item {
                id: cell
                required property var modelData
                required property int index
                readonly property bool sep: modelData.id === "|"
                visible: index < tb.fitCount
                width: sep ? tb.sepWidth : btn.width
                height: Theme.s.control
                Divider {
                    visible: cell.sep
                    vertical: true
                    anchors.centerIn: parent
                    height: 20
                }
                ToolBtn {
                    id: btn
                    visible: !cell.sep
                    icon: cell.modelData.icon || ""
                    text: cell.modelData.text || ""
                    tip: cell.sep ? "" : tb.tipOf(cell.modelData)
                    compact: tb.compact
                    enabled: !cell.sep && tb.isEnabled(cell.modelData.id)
                    checked: (cell.modelData.id === "presenter" && tb.presenterOpen)
                             || (cell.modelData.id === "monitors" && tb.identifying)
                    onClicked: tb.command(cell.modelData.id)
                }
            }
        }
        ToolBtn {
            id: moreBtn
            visible: tb.fitCount < tb.items.length
            icon: "more"
            compact: true
            tip: qsTr("More")
            onClicked: overflow.popup(moreBtn, 0, moreBtn.height)
        }
    }

    AppMenu {
        id: overflow
        onAboutToHide: tb.closed()
        Instantiator {
            model: tb.items.slice(tb.fitCount).filter(it => it.id !== "|")
            delegate: AppMenuItem {
                required property var modelData
                text: modelData.tip
                shortcut: modelData.keys || ""
                enabled: tb.isEnabled(modelData.id)
                onTriggered: tb.command(modelData.id)
            }
            onObjectAdded: (i, o) => overflow.insertItem(i, o)
            onObjectRemoved: (i, o) => overflow.removeItem(o)
        }
    }
    Divider { anchors.bottom: parent.bottom; width: parent.width }
}
