import QtQuick
import QtQuick.Layouts
import org.orpheus.ui

// One Cue List row (CUE-11). Pure presentation; gestures are reported upwards.
Rectangle {
    id: row
    required property int index
    required property string uid
    required property string number
    required property string cueColor
    required property string name
    required property string kind
    required property string target
    required property string preWait
    required property string duration
    required property string postWait
    required property string cont
    required property string cueState
    required property string symbol
    required property bool standby
    required property bool selected
    required property int depth
    required property bool isEnabled
    required property bool isGroup
    property var columns
    signal clicked(var mouse)
    signal doubleClicked()
    signal dragStarted(real x, real y)
    signal dragMoved(real x, real y)
    signal dragEnded()

    height: Theme.s.row + 4
    color: selected ? Theme.c.selection
         : standby ? Theme.c.standby
         : (index % 2 ? Theme.c.panelAlt : "transparent")
    opacity: isEnabled ? 1 : 0.5

    Rectangle {   // standby pointer (QLab-style)
        width: 4
        height: parent.height
        color: Theme.c.accent
        visible: row.standby
    }
    RowLayout {
        anchors.fill: parent
        anchors.leftMargin: Theme.sp.sm
        spacing: 0
        Item {
            Layout.preferredWidth: row.columns.state
            Layout.fillHeight: true
            Row {
                anchors.verticalCenter: parent.verticalCenter
                spacing: Theme.sp.xs
                Label {
                    text: row.standby && row.cueState === "idle" ? "▸" : row.symbol
                    color: row.standby && row.cueState === "idle" ? Theme.c.accent : Theme.stateColor(row.cueState)
                    font.pixelSize: Theme.f.md
                    width: 14
                    horizontalAlignment: Text.AlignHCenter
                }
                Label {
                    text: Labels.state(row.cueState)
                    font.pixelSize: Theme.f.xs
                    color: Theme.stateColor(row.cueState)
                    visible: row.cueState !== "idle"
                }
            }
        }
        Label {
            Layout.preferredWidth: row.columns.number
            text: row.number
            font.family: Theme.f.mono
            font.weight: Font.Medium
        }
        Item {
            Layout.preferredWidth: row.columns.color
            Layout.fillHeight: true
            Rectangle {
                anchors.centerIn: parent
                width: 4; height: parent.height - 10; radius: 2
                color: row.cueColor !== "" ? row.cueColor : "transparent"
            }
        }
        Label {
            Layout.fillWidth: true
            leftPadding: row.depth * 18
            text: (row.isGroup ? "▾ " : "") + row.name
            font.weight: row.standby ? Font.DemiBold : Font.Normal
        }
        Label { Layout.preferredWidth: row.columns.kind; text: Labels.kind(row.kind); dim: true; font.pixelSize: Theme.f.sm }
        Label { Layout.preferredWidth: row.columns.target; text: row.target; dim: true; font.pixelSize: Theme.f.sm }
        Label { Layout.preferredWidth: row.columns.time; text: row.preWait; dim: true; font.family: Theme.f.mono; font.pixelSize: Theme.f.sm; horizontalAlignment: Text.AlignRight }
        Label { Layout.preferredWidth: row.columns.dur; text: row.duration; font.family: Theme.f.mono; font.pixelSize: Theme.f.sm; horizontalAlignment: Text.AlignRight }
        Label { Layout.preferredWidth: row.columns.time; text: row.postWait; dim: true; font.family: Theme.f.mono; font.pixelSize: Theme.f.sm; horizontalAlignment: Text.AlignRight }
        Label { Layout.preferredWidth: row.columns.cont; text: row.cont; dim: true; horizontalAlignment: Text.AlignHCenter }
    }
    MouseArea {
        anchors.fill: parent
        acceptedButtons: Qt.LeftButton | Qt.RightButton
        preventStealing: true
        property bool started: false
        property real px: 0
        property real py: 0
        onPressed: (e) => { started = false; px = e.x; py = e.y }
        onPositionChanged: (e) => {
            if (!pressed || e.buttons !== Qt.LeftButton) return
            if (!started && Math.abs(e.y - py) > 8) { started = true; row.dragStarted(e.x, e.y) }
            if (started) row.dragMoved(e.x, e.y)
        }
        onReleased: if (started) row.dragEnded()
        onClicked: (e) => { if (!started) row.clicked(e) }
        onDoubleClicked: row.doubleClicked()
    }
}
