import QtQuick
import QtQuick.Layouts
import org.orpheus.ui

// Bottom strip: properties of the single selected clip or marker (TL-01/03), otherwise hints.
Rectangle {
    id: ins
    required property var view
    color: Theme.c.panelAlt
    readonly property var clip: ins.view.info.clip || null
    readonly property var marker: ins.view.info.marker || null

    Divider { anchors.top: parent.top; width: parent.width }

    RowLayout {
        anchors.fill: parent
        anchors.leftMargin: Theme.sp.md
        anchors.rightMargin: Theme.sp.md
        spacing: Theme.sp.sm

        // ── clip ──
        Label { visible: !!ins.clip; text: ins.clip ? ins.clip.label : ""; font.weight: Font.Medium; Layout.maximumWidth: 220 }
        Label {
            visible: !!ins.clip
            text: ins.clip ? qsTr("at %1, length %2").arg(ins.clip.start).arg(ins.clip.duration) : ""
            dim: true
            font.pixelSize: Theme.f.sm
            font.family: Theme.f.mono
        }
        Label { visible: !!ins.clip && ins.clip.track === "audio"; text: qsTr("Gain dB"); dim: true; font.pixelSize: Theme.f.sm }
        Field {
            visible: !!ins.clip && (ins.clip.track === "audio" || ins.clip.track === "media")
            Layout.preferredWidth: 64
            text: ins.clip ? String(ins.clip.gain_db) : ""
            enabled: ins.view.editable
            onEditingFinished: ins.view.act("clipPatch", JSON.stringify({ gain_db: Number(text) || 0 }))
        }
        Label { visible: !!ins.clip && ins.clip.track === "audio"; text: qsTr("Fade in / out, s"); dim: true; font.pixelSize: Theme.f.sm }
        Field {
            visible: !!ins.clip && ins.clip.track === "audio"
            Layout.preferredWidth: 56
            text: ins.clip ? String(ins.clip.fade_in_us / 1e6) : ""
            enabled: ins.view.editable
            onEditingFinished: ins.view.act("clipPatch", JSON.stringify({ fade_in_us: Math.round((Number(text) || 0) * 1e6) }))
        }
        Field {
            visible: !!ins.clip && ins.clip.track === "audio"
            Layout.preferredWidth: 56
            text: ins.clip ? String(ins.clip.fade_out_us / 1e6) : ""
            enabled: ins.view.editable
            onEditingFinished: ins.view.act("clipPatch", JSON.stringify({ fade_out_us: Math.round((Number(text) || 0) * 1e6) }))
        }
        Label { visible: !!ins.clip && ins.clip.track === "document"; text: qsTr("Slide"); dim: true; font.pixelSize: Theme.f.sm }
        Field {
            visible: !!ins.clip && ins.clip.track === "document"
            Layout.preferredWidth: 56
            text: ins.clip && ins.clip.page ? String(ins.clip.page) : ""
            enabled: ins.view.editable
            onEditingFinished: ins.view.act("clipPatch", JSON.stringify({ page: Math.max(1, Number(text) || 1) }))
        }

        // ── marker ──
        Label { visible: !!ins.marker; text: "◆"; color: Theme.c.warning }
        Field {
            visible: !!ins.marker
            Layout.preferredWidth: 160
            text: ins.marker ? ins.marker.name : ""
            enabled: ins.view.editable
            onEditingFinished: ins.view.act("markerRename", text)
        }
        Label { visible: !!ins.marker; text: ins.marker ? ins.marker.at : ""; dim: true; font.family: Theme.f.mono; font.pixelSize: Theme.f.sm }
        Segmented {
            visible: !!ins.marker
            enabled: ins.view.editable
            segHeight: 24
            value: ins.marker ? ins.marker.action : "none"
            model: [
                { value: "none", text: qsTr("Point") },
                { value: "hold", text: qsTr("Hold (wait for GO)") },
                { value: "loop", text: qsTr("Loop region") },
                { value: "jump", text: qsTr("Jump") },
                { value: "stop", text: qsTr("Stop") }
            ]
            onPicked: (v) => ins.view.act("markerAction", v)
        }

        // ── hints ──
        Label {
            visible: !ins.clip && !ins.marker
            Layout.fillWidth: true
            text: (ins.view.info.selectionCount > 1 ? qsTr("%1 clips selected").arg(ins.view.info.selectionCount) + " · " : "")
                  + qsTr("Drag media from the library onto a track · click the ruler to move the playhead · double-click the marker lane to add a marker · ⌘ + wheel zooms")
            faint: true
            font.pixelSize: Theme.f.sm
        }
        Item { Layout.fillWidth: true; visible: !!ins.clip || !!ins.marker }
        Label {
            text: qsTr("%1 tracks · %2 clips").arg((ins.view.info.tracks || []).length).arg(ins.view.info.clipCount || 0)
            faint: true
            font.pixelSize: Theme.f.sm
        }
    }
}
