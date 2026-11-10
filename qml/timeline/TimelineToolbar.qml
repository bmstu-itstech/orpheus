import QtQuick
import QtQuick.Controls.Basic as C
import QtQuick.Layouts
import org.orpheus.ui

// Timeline toolbar: timeline picker, transport (TL-05), position, ruler format (TL-04), snap,
// loop, editing tools and zoom.
Rectangle {
    id: bar
    required property var view
    implicitHeight: 84
    color: Theme.c.panel

    readonly property bool playing: bar.view.status.state === "playing"
    readonly property bool holding: bar.view.status.state === "holding"

    ColumnLayout {
    anchors.fill: parent
    anchors.leftMargin: Theme.sp.md
    anchors.rightMargin: Theme.sp.md
    anchors.topMargin: Theme.sp.xs
    anchors.bottomMargin: Theme.sp.xs
    spacing: Theme.sp.xs
    RowLayout {
        Layout.fillWidth: true
        spacing: Theme.sp.sm

        Select {
            Layout.preferredWidth: 170
            visible: bar.view.hasTimeline
            model: (bar.view.info.timelines || []).map(t => ({ value: t.id, text: t.name }))
            value: bar.view.info.id || ""
            onPicked: (v) => TimelineBackend.open(v)
        }
        Btn {
            icon: "+"
            kind: "ghost"
            tip: qsTr("New timeline")
            enabled: bar.view.editable
            onClicked: bar.view.act("new")
        }
        Divider { vertical: true; Layout.preferredHeight: 26; visible: bar.view.hasTimeline }

        Btn { icon: "⏮"; kind: "ghost"; tip: qsTr("To start") + " (Home)"; visible: bar.view.hasTimeline; onClicked: { bar.view.act("toStart"); bar.view.originUs = 0 } }
        Btn {
            icon: bar.playing ? "⏸" : "▶"
            kind: bar.playing ? "normal" : "go"
            tip: bar.playing ? qsTr("Pause timeline") : qsTr("Play timeline")
            visible: bar.view.hasTimeline
            onClicked: bar.view.act(bar.playing ? "pause" : "play")
        }
        Btn { icon: "■"; kind: "ghost"; tip: qsTr("Stop timeline"); visible: bar.view.hasTimeline; onClicked: bar.view.act("stop") }
        Btn {
            visible: bar.holding
            kind: "primary"
            text: qsTr("Continue")
            tip: qsTr("Release the hold marker (GO does the same)")
            onClicked: bar.view.act("continue")
        }
        Rectangle {
            visible: bar.view.hasTimeline
            Layout.preferredWidth: posLbl.implicitWidth + 2 * Theme.sp.md
            Layout.preferredHeight: 30
            radius: Theme.r.md
            color: Theme.c.bg
            border.color: bar.holding ? Theme.c.warning : Theme.c.border
            Label {
                id: posLbl
                anchors.centerIn: parent
                text: (bar.view.status.position || "") + "  /  " + (bar.view.info.length || "")
                font.family: Theme.f.mono
                font.pixelSize: Theme.f.md
                color: bar.playing ? Theme.c.running : (bar.holding ? Theme.c.warning : Theme.c.text)
            }
        }
        Label {
            visible: bar.holding
            text: "⏸ " + qsTr("Holding — press GO")
            color: Theme.c.warning
            font.pixelSize: Theme.f.sm
        }
        Item { Layout.fillWidth: true }
        Label {
            visible: bar.view.note !== ""
            Layout.maximumWidth: 420
            text: bar.view.note
            color: Theme.levelColor(bar.view.noteLevel)
            font.pixelSize: Theme.f.sm
        }
    }
    RowLayout {
        Layout.fillWidth: true
        spacing: Theme.sp.sm
        Segmented {
            visible: bar.view.hasTimeline
            model: [{ value: "clock", text: qsTr("mm:ss") }, { value: "frames", text: qsTr("frames") }, { value: "seconds", text: qsTr("sec") }]
            value: bar.view.timeMode
            segHeight: 24
            onPicked: (v) => { bar.view.timeMode = v; TimelineBackend.setOption("mode", v) }
        }
        Btn {
            visible: bar.view.hasTimeline
            text: qsTr("Snap")
            kind: "ghost"
            checked: bar.view.snapOn
            tip: qsTr("Snap to markers, clip edges and the grid")
            onClicked: { bar.view.snapOn = !bar.view.snapOn; TimelineBackend.setOption("snap", bar.view.snapOn ? "1" : "0") }
        }
        Btn {
            visible: bar.view.hasTimeline
            icon: "⟲"
            kind: "ghost"
            checked: !!bar.view.info.looping
            tip: qsTr("Loop the whole timeline")
            enabled: bar.view.editable
            onClicked: bar.view.act("loop")
        }

        Item { Layout.fillWidth: true }
        Btn {
            visible: bar.view.hasTimeline
            text: qsTr("+ Track")
            kind: "ghost"
            enabled: bar.view.editable
            onClicked: trackMenu.popup()
            C.Menu {
                id: trackMenu
                C.MenuItem { text: qsTr("Audio track"); onTriggered: bar.view.act("addTrack", "audio") }
                C.MenuItem { text: qsTr("Video / image track"); onTriggered: bar.view.act("addTrack", "media") }
                C.MenuItem { text: qsTr("Slides track"); onTriggered: bar.view.act("addTrack", "document") }
                C.MenuItem { text: qsTr("Control track (OSC / MIDI / HTTP)"); onTriggered: bar.view.act("addTrack", "control") }
                C.MenuItem { text: qsTr("Automation track"); onTriggered: bar.view.act("addTrack", "automation") }
            }
        }
        Btn { visible: bar.view.hasTimeline; icon: "✂"; kind: "ghost"; tip: qsTr("Split at playhead") + " (S)"; enabled: bar.view.editable; onClicked: bar.view.act("split") }
        Btn { visible: bar.view.hasTimeline; icon: "⌫"; kind: "ghost"; tip: qsTr("Delete selection") + " (⌫, ⇧⌫ = ripple)"; enabled: bar.view.editable; onClicked: bar.view.act("delete") }
        Btn { visible: bar.view.hasTimeline; icon: "◆"; kind: "ghost"; tip: qsTr("Add marker at playhead") + " (M)"; enabled: bar.view.editable; onClicked: bar.view.act("addMarker") }
        Btn {
            visible: bar.view.hasTimeline
            text: qsTr("→ Cue List")
            kind: "ghost"
            tip: qsTr("Add a cue that plays this timeline to the Cue List")
            enabled: bar.view.editable
            onClicked: bar.view.act("addToCueList")
        }
        Divider { vertical: true; Layout.preferredHeight: 26; visible: bar.view.hasTimeline }
        Btn { visible: bar.view.hasTimeline; icon: "−"; kind: "ghost"; tip: qsTr("Zoom out") + " (⌘ + wheel)"; onClicked: bar.view.zoomAt(0, 1 / 1.5) }
        Btn { visible: bar.view.hasTimeline; text: qsTr("Fit"); kind: "ghost"; tip: qsTr("Show the whole timeline"); onClicked: bar.view.zoomFit() }
        Btn { visible: bar.view.hasTimeline; icon: "+"; kind: "ghost"; tip: qsTr("Zoom in") + " (⌘ + wheel)"; onClicked: bar.view.zoomAt(0, 1.5) }
    }
}
}
