import QtQuick
import QtQuick.Layouts
import org.orpheus.ui

// Show mode (§17.3, SAFE-01, UI-04): huge GO, current and next cue, presentation controls,
// output status, PANIC by hold. Editing is hidden here (and blocked by the core).
Rectangle {
    id: sm
    property var st: ({})
    property string clock: ""
    property string elapsed: ""
    signal alertsRequested()
    color: Theme.c.bg
    // Short windows (laptop at 1024×640…): smaller blocks so Pause / Stop / PANIC stay on screen.
    readonly property bool compact: height < 760

    function send(o) { Backend.send(JSON.stringify(o)) }

    Rows { id: lists; source: "cueLists" }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: sm.compact ? Theme.sp.md : Theme.sp.xl
        spacing: sm.compact ? Theme.sp.sm : Theme.sp.lg

        // top line
        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.sp.md
            StatusPill { symbol: "●"; text: qsTr("SHOW MODE"); tone: Theme.c.panic; implicitHeight: 28 }
            Label { text: sm.st.projectName || ""; font.pixelSize: Theme.f.lg; dim: true }
            Item { Layout.fillWidth: true }
            StatusPill {
                readonly property var v: sm.st.video || ({ outputs: 0, problems: 0 })
                implicitHeight: 28
                symbol: v.outputs === 0 ? "○" : (v.problems > 0 ? "⚠" : "✓")
                tone: v.outputs === 0 ? Theme.c.idle : (v.problems > 0 ? Theme.c.warning : Theme.c.ok)
                text: v.outputs === 0 ? qsTr("No screen outputs") : (v.problems > 0 ? qsTr("Screen output missing") : qsTr("Screens OK"))
            }
            StatusPill {
                readonly property var a: sm.st.alerts || ({ total: 0, critical: 0, error: 0 })
                implicitHeight: 28
                visible: a.total > 0
                symbol: "⚠"
                tone: a.critical + a.error > 0 ? Theme.c.error : Theme.c.warning
                text: qsTr("%n alert(s)", "", a.total)
                MouseArea { anchors.fill: parent; onClicked: sm.alertsRequested() }
            }
            Label { text: sm.clock; font.pixelSize: Theme.f.xxl; font.family: Theme.f.mono }
            Btn {
                text: qsTr("Back to Edit")
                implicitHeight: Theme.s.showTarget - 16
                onClicked: sm.send({ kind: "app.mode", mode: "edit" })
            }
        }

        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: Theme.sp.xl

            // cues
            ColumnLayout {
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.preferredWidth: 60
                spacing: Theme.sp.md
                Label { text: qsTr("NOW PLAYING"); font.pixelSize: Theme.f.sm; font.weight: Font.DemiBold; font.letterSpacing: 1; faint: true }
                Rectangle {
                    Layout.fillWidth: true
                    Layout.preferredHeight: sm.compact ? 64 : 150
                    radius: Theme.r.lg
                    color: Theme.c.panel
                    border.color: Theme.c.border
                    Column {
                        anchors.fill: parent
                        anchors.margins: sm.compact ? Theme.sp.sm : Theme.sp.lg
                        spacing: Theme.sp.sm
                        clip: true
                        Repeater {
                            model: (sm.st.active || []).slice(0, sm.compact ? 1 : 3)
                            delegate: Row {
                                required property var modelData
                                spacing: Theme.sp.md
                                Label { text: modelData.symbol; color: Theme.stateColor(modelData.state); font.pixelSize: Theme.f.xxl }
                                Label { text: modelData.number; font.pixelSize: Theme.f.xxl; font.family: Theme.f.mono; dim: true }
                                Label { text: modelData.name; font.pixelSize: Theme.f.xxl; width: 520 }
                            }
                        }
                        Label {
                            visible: (sm.st.active || []).length === 0
                            text: qsTr("Nothing is running")
                            font.pixelSize: Theme.f.xl
                            faint: true
                        }
                    }
                }
                // GO acts on the active cue list; with several lists the operator switches here
                // (runtime `transport.list`, allowed in Show mode).
                RowLayout {
                    Layout.fillWidth: true
                    spacing: Theme.sp.sm
                    Label { text: qsTr("NEXT"); font.pixelSize: Theme.f.sm; font.weight: Font.DemiBold; font.letterSpacing: 1; faint: true }
                    Item { Layout.fillWidth: true }
                    Repeater {
                        model: lists.count > 1 ? lists.model : null
                        delegate: Btn {
                            required property string uid
                            required property string name
                            required property bool current
                            text: name
                            checked: current
                            implicitHeight: 44
                            onClicked: if (!current) sm.send({ kind: "transport.list", sequence: uid })
                        }
                    }
                }
                Label {
                    Layout.fillWidth: true
                    text: sm.st.next ? sm.st.next.number + "   «" + sm.st.next.name + "»" : qsTr("— end of list —")
                    font.pixelSize: sm.compact ? Theme.f.xxl : Theme.f.display
                    font.weight: Font.DemiBold
                    color: sm.st.next ? Theme.c.text : Theme.c.textFaint
                }
                RowLayout {
                    Layout.fillWidth: true
                    spacing: Theme.sp.md
                    Btn { icon: "▲"; text: qsTr("Previous"); implicitHeight: sm.compact ? 40 : Theme.s.showTarget; fontSize: Theme.f.lg; onClicked: sm.send({ kind: "transport.prev" }) }
                    Btn { icon: "▼"; text: qsTr("Skip"); implicitHeight: sm.compact ? 40 : Theme.s.showTarget; fontSize: Theme.f.lg; onClicked: sm.send({ kind: "transport.next" }) }
                }
                GoButton {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    Layout.minimumHeight: sm.compact ? 72 : 120
                    fontSize: Theme.f.huge
                    sub: qsTr("Space")
                }
                RowLayout {
                    Layout.fillWidth: true
                    spacing: Theme.sp.md
                    Btn {
                        Layout.fillWidth: true
                        Layout.preferredWidth: 100
                        implicitHeight: Theme.s.showTarget
                        fontSize: Theme.f.xl
                        icon: sm.st.paused ? "▶" : "⏸"
                        text: sm.st.paused ? qsTr("Resume") : qsTr("Pause")
                        checked: !!sm.st.paused
                        onClicked: sm.send({ kind: sm.st.paused ? "transport.resume" : "transport.pause" })
                    }
                    Btn {
                        Layout.fillWidth: true
                        Layout.preferredWidth: 100
                        implicitHeight: Theme.s.showTarget
                        fontSize: Theme.f.xl
                        icon: "■"
                        text: qsTr("Stop all (Esc)")
                        onClicked: sm.send({ kind: "transport.stop", fade_us: null })
                    }
                    PanicButton { implicitHeight: Theme.s.showTarget; implicitWidth: 180 }
                }
            }

            // presentation
            ColumnLayout {
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.preferredWidth: 40
                spacing: Theme.sp.md
                Label { text: qsTr("PRESENTATION"); font.pixelSize: Theme.f.sm; font.weight: Font.DemiBold; font.letterSpacing: 1; faint: true }
                PresenterPanel {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    st: sm.st
                    compact: true
                    radius: Theme.r.lg
                    border.color: Theme.c.border
                }
            }
        }
    }
}
