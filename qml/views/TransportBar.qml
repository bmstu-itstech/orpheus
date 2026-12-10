import QtQuick
import QtQuick.Layouts
import org.orpheus.ui

// Top bar (§17.2): GO, Pause/Resume, Stop (Esc), PANIC (hold), next cue, clock, run mode,
// Edit | SHOW (SAFE-01). The menu bar and toolbar live above it (qml/menu/).
Rectangle {
    id: bar
    property var st: ({})
    property string elapsed: "00:00:00"
    property string clock: ""
    signal alertsRequested()
    signal modePicked(string mode)
    implicitHeight: Theme.s.toolbar + 8
    color: Theme.c.panel

    function send(o) { Backend.send(JSON.stringify(o)) }

    RowLayout {
        anchors.fill: parent
        anchors.leftMargin: Theme.sp.md
        anchors.rightMargin: Theme.sp.md
        spacing: Theme.sp.sm

        GoButton { sub: qsTr("Space") }
        Btn {
            Layout.preferredHeight: 52
            Layout.preferredWidth: 92
            text: bar.st.paused ? qsTr("Resume") : qsTr("Pause")
            icon: bar.st.paused ? "▶" : "⏸"
            checked: !!bar.st.paused
            onClicked: bar.send({ kind: bar.st.paused ? "transport.resume" : "transport.pause" })
        }
        Btn {
            Layout.preferredHeight: 52
            Layout.preferredWidth: 92
            text: qsTr("Stop")
            icon: "■"
            tip: qsTr("Stop all cues with the default fade (Esc)")
            onClicked: bar.send({ kind: "transport.stop", fade_us: null })
        }
        PanicButton { }

        Divider { vertical: true; Layout.preferredHeight: 40; Layout.leftMargin: Theme.sp.sm; Layout.rightMargin: Theme.sp.sm }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 2
            Label {
                // with several cue lists: which one GO acts on
                text: qsTr("NEXT") + (bar.st.cueList && bar.st.cueList.count > 1 ? "  ·  " + bar.st.cueList.name : "")
                font.pixelSize: Theme.f.xs
                font.weight: Font.DemiBold
                font.letterSpacing: 1
                faint: true
            }
            Label {
                Layout.fillWidth: true
                text: bar.st.next ? (bar.st.next.number ? bar.st.next.number + "  " : "") + "«" + bar.st.next.name + "»"
                                  : qsTr("— end of list —")
                font.pixelSize: Theme.f.xl
                font.weight: Font.Medium
                color: bar.st.next ? Theme.c.text : Theme.c.textFaint
            }
        }

        Item {
            Layout.alignment: Qt.AlignRight
            implicitWidth: timeCol.implicitWidth
            implicitHeight: timeCol.implicitHeight

            ColumnLayout {
                id: timeCol
                anchors.right: parent.right
                spacing: 0
                Label {
                    Layout.alignment: Qt.AlignRight
                    text: bar.clock
                    font.pixelSize: Theme.f.xl
                    font.family: Theme.f.mono
                }
                RowLayout {
                    Layout.alignment: Qt.AlignRight
                    spacing: 4
                    Label {
                        text: qsTr("show %1").arg(bar.elapsed)
                        font.pixelSize: Theme.f.xs
                        font.family: Theme.f.mono
                        color: win.showRunning ? Theme.c.running : Theme.c.textDim
                        font.weight: win.showRunning ? Font.DemiBold : Font.Normal
                    }
                    Label {
                        text: "⟲"
                        font.pixelSize: Theme.f.xs
                        color: Theme.c.accent
                        visible: timeMa.containsMouse || (win.showDuration > 0 && !win.showRunning)
                    }
                }
            }

            MouseArea {
                id: timeMa
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.PointingHandCursor
                onClicked: win.resetShowTimer()
                ToolTipLite {
                    text: qsTr("Show elapsed timer. Click to reset to 00:00:00.")
                    shown: timeMa.containsMouse && !timeMa.pressed
                }
            }
        }

        Divider { vertical: true; Layout.preferredHeight: 40; Layout.leftMargin: Theme.sp.sm; Layout.rightMargin: Theme.sp.sm }

        Segmented {
            value: bar.st.runMode || "semi_auto"
            model: [
                { value: "manual", text: qsTr("Manual") },
                { value: "semi_auto", text: qsTr("Semi-auto") },
                { value: "auto", text: qsTr("Auto") }
            ]
            onPicked: (v) => bar.modePicked(v)
        }
        Segmented {
            value: bar.st.appMode || "edit"
            fontSize: Theme.f.md
            segHeight: 34
            model: [
                { value: "edit", text: qsTr("Edit") },
                { value: "show", text: qsTr("SHOW"), danger: true }
            ]
            onPicked: (v) => bar.send({ kind: "app.mode", mode: v })
        }
    }
    Divider { anchors.bottom: parent.bottom; width: parent.width }
}
