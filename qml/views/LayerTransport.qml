pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import org.orpheus.ui

// Transport of the selected layer (VID-12/14): what plays (from telemetry `layer.<id>`),
// play/pause, seek, loop, clear with the chosen transition, "create cue from this".
Rectangle {
    id: lt
    property var layerRow: null
    property var status: ({})
    property int fadeUs: 500000
    signal command(string kind, var extra)
    signal fadeChosen(int us)
    signal createCue()

    readonly property bool hasMedia: !!status.asset
    readonly property bool isVideo: status.kind === "video"
    readonly property real duration: status.duration_us || 0
    readonly property real position: status.position_us || 0

    implicitHeight: col.implicitHeight + 2 * Theme.sp.sm
    radius: Theme.r.md
    clip: true
    color: Theme.c.panelAlt
    border.color: Theme.c.border

    function fmt(us) {
        if (!us || us < 0) return "00:00"
        const s = Math.floor(us / 1000000)
        return String(Math.floor(s / 60)).padStart(2, "0") + ":" + String(s % 60).padStart(2, "0")
    }

    ColumnLayout {
        id: col
        anchors.fill: parent
        anchors.margins: Theme.sp.sm
        spacing: Theme.sp.xs
        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.sp.sm
            Label {
                text: lt.layerRow ? lt.layerRow.name : qsTr("No layer")
                font.weight: Font.DemiBold
            }
            Label {
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                Layout.preferredWidth: 10
                text: !lt.layerRow ? ""
                      : lt.hasMedia ? (lt.isVideo ? "▶ " : "▣ ") + lt.status.name
                                      + (lt.status.cue ? "  · " + qsTr("cue %1").arg(lt.status.cue) : "")
                                      + (lt.status.paused ? "  · " + qsTr("paused") : "")
                                      + (lt.status.finished ? "  · " + qsTr("ended") : "")
                      : qsTr("Empty — drag an image or video from the Library onto a layer or the preview")
                dim: !lt.hasMedia
                font.pixelSize: Theme.f.sm
            }
            Label { visible: lt.width >= 560; text: qsTr("Transition"); dim: true; font.pixelSize: Theme.f.sm }
            Segmented {
                segHeight: 22
                value: String(lt.fadeUs)
                model: [
                    { value: "0", text: qsTr("Cut") },
                    { value: "500000", text: "0.5 s" },
                    { value: "1000000", text: "1 s" },
                    { value: "2000000", text: "2 s" }
                ]
                onPicked: (v) => lt.fadeChosen(parseInt(v))
            }
        }
        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.sp.sm
            enabled: lt.hasMedia
            Btn {
                icon: lt.status.paused || lt.status.finished ? "▶" : "⏸"
                tip: lt.status.paused ? qsTr("Resume") : qsTr("Pause")
                enabled: lt.isVideo
                onClicked: {
                    if (lt.status.finished) lt.command("layer.seek", { position_us: 0 })
                    else lt.command(lt.status.paused ? "layer.resume" : "layer.pause", {})
                }
            }
            Btn {
                icon: "■"
                tip: qsTr("Clear the layer (with the chosen transition)")
                onClicked: lt.command("layer.clear", { fade_us: lt.fadeUs })
            }
            Label { text: lt.fmt(lt.position); font.family: Theme.f.mono; font.pixelSize: Theme.f.sm; dim: true }
            HSlider {
                id: seek
                Layout.fillWidth: true
                implicitWidth: 60
                live: false
                enabled: lt.isVideo && lt.duration > 0
                value: lt.duration > 0 ? lt.position / lt.duration : 0
                onCommitted: (v) => lt.command("layer.seek", { position_us: Math.round(v * lt.duration) })
            }
            Label { text: lt.fmt(lt.duration); font.family: Theme.f.mono; font.pixelSize: Theme.f.sm; dim: true }
            Toggle {
                text: qsTr("Loop")
                enabled: lt.isVideo
                checked: !!lt.status.loop
                onToggled: (v) => lt.command("layer.loop", { on: v })
            }
            Btn {
                text: lt.width < 560 ? "" : qsTr("Create cue")   // narrow: icon + tooltip
                icon: "+"
                fontSize: Theme.f.sm
                tip: qsTr("Add a media cue to the Cue List that plays this on this layer")
                onClicked: lt.createCue()
            }
        }
    }
}
