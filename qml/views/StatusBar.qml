import QtQuick
import QtQuick.Layouts
import org.orpheus.ui

// Always-visible status (SAFE-03): mode, audio and video outputs, CPU load, background jobs,
// alerts, unsaved changes.
Rectangle {
    id: sb
    property var st: ({})
    property bool audioWarning: false
    property real cpu: -1
    signal alertsRequested()
    Timer {
        interval: 1000
        running: true
        repeat: true
        triggeredOnStart: true
        onTriggered: sb.cpu = Backend.cpuPercent()
    }
    implicitHeight: Theme.s.statusBar
    color: Theme.c.bg

    RowLayout {
        anchors.fill: parent
        anchors.leftMargin: Theme.sp.md
        anchors.rightMargin: Theme.sp.md
        spacing: Theme.sp.lg

        StatusPill {
            symbol: sb.st.appMode === "show" ? "●" : "✎"
            text: sb.st.appMode === "show" ? qsTr("SHOW") : qsTr("EDIT")
            tone: sb.st.appMode === "show" ? Theme.c.panic : Theme.c.info
        }
        StatusPill {
            readonly property bool bad: sb.audioWarning || (sb.st.audioProblems || 0) > 0
            symbol: bad ? "⚠" : "✓"
            text: qsTr("Audio: %1").arg(bad ? qsTr("check") : qsTr("OK"))
            tone: bad ? Theme.c.warning : Theme.c.ok
        }
        StatusPill {
            readonly property var v: sb.st.video || ({ outputs: 0, problems: 0 })
            symbol: v.outputs === 0 ? "○" : (v.problems > 0 ? "⚠" : "✓")
            text: v.outputs === 0 ? qsTr("Screens: no outputs")
                 : v.problems > 0 ? qsTr("Screens: %1 of %2 missing").arg(v.problems).arg(v.outputs)
                 : qsTr("Screens: %1 OK").arg(v.outputs)
            tone: v.outputs === 0 ? Theme.c.idle : (v.problems > 0 ? Theme.c.warning : Theme.c.ok)
        }
        StatusPill {
            id: cpuPill
            readonly property bool high: sb.cpu >= 80
            symbol: high ? "⚠" : "◔"
            text: sb.cpu < 0 ? qsTr("CPU —") : qsTr("CPU %1%").arg(Math.round(sb.cpu))
            tone: high ? Theme.c.warning : Theme.c.idle
            ToolTipLite { text: qsTr("CPU load of Orpheus, percent of all processor cores"); shown: cpuMa.containsMouse }
            MouseArea { id: cpuMa; anchors.fill: parent; hoverEnabled: true }
        }
        Repeater {
            model: sb.st.jobs || []
            delegate: Label {
                required property var modelData
                text: modelData.label + (modelData.progress >= 0 ? "  " + Math.round(modelData.progress * 100) + "%" : "  …")
                font.pixelSize: Theme.f.sm
                dim: true
            }
        }
        Item { Layout.fillWidth: true }
        Label {
            visible: !!sb.st.dirty
            text: "● " + qsTr("unsaved changes")
            font.pixelSize: Theme.f.sm
            color: Theme.c.warning
        }
        Label {
            text: sb.st.projectName || ""
            font.pixelSize: Theme.f.sm
            dim: true
        }
        Rectangle {
            id: alertsPill
            readonly property var a: sb.st.alerts || ({ total: 0, critical: 0, error: 0, warning: 0 })
            implicitWidth: alertRow.implicitWidth + 16
            implicitHeight: 20
            radius: 10
            color: a.critical + a.error > 0 ? Qt.rgba(0.93, 0.32, 0.34, 0.2) : (ma.containsMouse ? Theme.c.hover : "transparent")
            Row {
                id: alertRow
                anchors.centerIn: parent
                spacing: 4
                Label {
                    text: alertsPill.a.total > 0 ? "⚠" : "✓"
                    font.pixelSize: Theme.f.sm
                    color: alertsPill.a.critical + alertsPill.a.error > 0 ? Theme.c.error
                         : alertsPill.a.warning > 0 ? Theme.c.warning : Theme.c.textDim
                }
                Label { text: qsTr("%n alert(s)", "", alertsPill.a.total); font.pixelSize: Theme.f.sm; dim: true }
            }
            MouseArea { id: ma; anchors.fill: parent; hoverEnabled: true; cursorShape: Qt.PointingHandCursor; onClicked: sb.alertsRequested() }
        }
    }
    Divider { anchors.top: parent.top; width: parent.width }
}
