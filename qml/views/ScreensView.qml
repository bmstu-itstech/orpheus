import QtQuick
import QtQuick.Controls.Basic as C
import QtQuick.Layouts
import org.orpheus.ui

// Screens (§12, §17.3): screen list, live preview (VID-06, ≥ 15 fps), Blackout / Freeze /
// Test pattern (VID-05), layers, outputs with status and "show monitor numbers" (VID-02).
Rectangle {
    id: sv
    property var st: ({})
    signal identifyRequested()
    color: Theme.c.panel
    readonly property string screenId: st.screenId || ""

    function send(o) { Backend.send(JSON.stringify(o)) }

    Rows { id: screens; source: "screens" }
    Rows { id: layers; source: "layers" }
    Rows { id: outputs; source: "outputs" }

    function current() {
        for (let i = 0; i < screens.count; ++i) {
            const s = screens.get(i)
            if (s.uid === sv.screenId) return s
        }
        return screens.count > 0 ? screens.get(0) : null
    }
    readonly property var cur: { screens.count; sv.screenId; return current() }

    RowLayout {
        anchors.fill: parent
        spacing: 0
        // screens
        ColumnLayout {
            Layout.preferredWidth: 210
            Layout.fillHeight: true
            spacing: 0
            SectionHeader { title: qsTr("Screens") }
            ListView {
                Layout.fillWidth: true
                Layout.fillHeight: true
                model: screens.model
                clip: true
                delegate: Rectangle {
                    id: s
                    required property string uid
                    required property int number
                    required property string name
                    required property string resolution
                    required property int fps
                    required property bool blackout
                    required property bool freeze
                    required property bool testPattern
                    width: ListView.view.width
                    height: 48
                    color: s.uid === sv.screenId ? Theme.c.selection : (sma.containsMouse ? Theme.c.hover : "transparent")
                    ColumnLayout {
                        anchors.fill: parent
                        anchors.leftMargin: Theme.sp.md
                        anchors.rightMargin: Theme.sp.md
                        spacing: 0
                        Label { text: s.number + ". " + s.name; font.weight: Font.Medium; Layout.fillWidth: true }
                        Label {
                            text: s.resolution + " @ " + s.fps + (s.blackout ? "  ■ " + qsTr("black") : "") + (s.freeze ? "  ❄" : "")
                            font.pixelSize: Theme.f.sm
                            dim: true
                        }
                    }
                    MouseArea { id: sma; anchors.fill: parent; hoverEnabled: true; onClicked: Backend.setView("screen", s.uid) }
                }
            }
        }
        Divider { vertical: true; Layout.fillHeight: true }
        // preview + controls
        ColumnLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.margins: Theme.sp.md
            spacing: Theme.sp.md
            RowLayout {
                Layout.fillWidth: true
                spacing: Theme.sp.sm
                Label {
                    text: sv.cur ? sv.cur.name : qsTr("No screens")
                    font.pixelSize: Theme.f.lg
                    font.weight: Font.DemiBold
                }
                Label {
                    text: preview.hasFrame ? qsTr("preview %1 fps").arg(preview.displayFps.toFixed(0)) : ""
                    faint: true
                    font.pixelSize: Theme.f.sm
                }
                Item { Layout.fillWidth: true }
                Btn {
                    text: qsTr("Blackout"); icon: "■"
                    checked: sv.cur ? sv.cur.blackout : false
                    enabled: !!sv.cur
                    onClicked: sv.send({ kind: "screen.blackout", target: sv.cur.uid, on: !sv.cur.blackout, fade_us: 500000 })
                }
                Btn {
                    text: qsTr("Freeze"); icon: "❄"
                    checked: sv.cur ? sv.cur.freeze : false
                    enabled: !!sv.cur
                    onClicked: sv.send({ kind: "screen.freeze", target: sv.cur.uid, on: !sv.cur.freeze })
                }
                Btn {
                    text: qsTr("Test pattern"); icon: "▦"
                    checked: sv.cur ? sv.cur.testPattern : false
                    enabled: !!sv.cur
                    onClicked: sv.send({ kind: "screen.test_pattern", target: sv.cur.uid, on: !sv.cur.testPattern })
                }
            }
            Rectangle {
                Layout.fillWidth: true
                Layout.fillHeight: true
                color: Theme.c.bg
                radius: Theme.r.md
                border.color: Theme.c.border
                Item {
                    id: frameBox
                    anchors.fill: parent
                    anchors.margins: Theme.sp.md
                    readonly property real aspect: sv.cur ? sv.cur.aspect : 16 / 9
                    Rectangle {
                        anchors.centerIn: parent
                        width: Math.min(parent.width, parent.height * frameBox.aspect)
                        height: width / frameBox.aspect
                        color: "black"
                        FrameItem {
                            id: preview
                            anchors.fill: parent
                            source: sv.cur ? "preview:" + sv.cur.uid : ""
                            pollInterval: 30
                        }
                        Label {
                            anchors.centerIn: parent
                            visible: !preview.hasFrame
                            text: qsTr("No preview (the screen renders when the video engine is running)")
                            faint: true
                        }
                    }
                }
            }
            // outputs
            SectionHeader {
                title: qsTr("Outputs")
                Layout.fillWidth: true
                Btn { text: qsTr("Show monitor numbers"); icon: "⧉"; fontSize: Theme.f.sm; height: 26; onClicked: sv.identifyRequested() }
            }
            Flow {
                Layout.fillWidth: true
                spacing: Theme.sp.sm
                Repeater {
                    model: outputs.model
                    delegate: StatusPill {
                        required property string name
                        required property string kind
                        required property string status
                        required property string screen
                        symbol: status === "ok" ? "✓" : (status === "missing" || status === "error" ? "⚠" : "○")
                        tone: status === "ok" ? Theme.c.ok : (status === "missing" || status === "error" ? Theme.c.warning : Theme.c.idle)
                        text: (kind === "display" ? "▭ " : "♪ ") + name + (screen !== "" ? " ← " + screen : "") + " · " + Labels.outputStatus(status)
                    }
                }
                Label { visible: outputs.count === 0; text: qsTr("No outputs configured"); faint: true; font.pixelSize: Theme.f.sm }
            }
        }
        Divider { vertical: true; Layout.fillHeight: true }
        // layers
        ColumnLayout {
            Layout.preferredWidth: 220
            Layout.fillHeight: true
            spacing: 0
            SectionHeader { title: qsTr("Layers") }
            ListView {
                Layout.fillWidth: true
                Layout.fillHeight: true
                model: layers.model
                clip: true
                delegate: Rectangle {
                    id: l
                    required property int index
                    required property string name
                    required property real level
                    required property string blend
                    width: ListView.view.width
                    height: 40
                    color: index % 2 ? Theme.c.panelAlt : "transparent"
                    ColumnLayout {
                        anchors.fill: parent
                        anchors.leftMargin: Theme.sp.md
                        spacing: 0
                        Label { text: l.name }
                        Label { text: Math.round(l.level * 100) + "% · " + l.blend; font.pixelSize: Theme.f.sm; dim: true }
                    }
                }
            }
        }
    }
}
