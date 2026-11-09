import QtQuick
import QtQuick.Layouts
import org.orpheus.ui

// Top bar (§17.2): GO, Pause/Resume, Stop (Esc), PANIC (hold), next cue, clock, run mode,
// Edit | SHOW (SAFE-01), main menu.
Rectangle {
    id: bar
    property var st: ({})
    property string elapsed: "00:00:00"
    property string clock: ""
    signal menuRequested(Item anchor)
    signal alertsRequested()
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
                text: qsTr("NEXT")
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

        ColumnLayout {
            spacing: 0
            Label {
                Layout.alignment: Qt.AlignRight
                text: bar.clock
                font.pixelSize: Theme.f.xl
                font.family: Theme.f.mono
            }
            Label {
                Layout.alignment: Qt.AlignRight
                text: qsTr("show %1").arg(bar.elapsed)
                font.pixelSize: Theme.f.xs
                font.family: Theme.f.mono
                faint: true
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
            onPicked: (v) => bar.send({ kind: "show.mode", mode: v })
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
        Btn {
            id: menuBtn
            kind: "ghost"
            icon: "☰"
            fontSize: Theme.f.lg
            Layout.preferredHeight: 40
            Layout.preferredWidth: 40
            tip: qsTr("Menu")
            onClicked: bar.menuRequested(menuBtn)
        }
    }
    Divider { anchors.bottom: parent.bottom; width: parent.width }
}
