import QtQuick
import QtQuick.Controls.Basic as C
import QtQuick.Layouts
import org.orpheus.ui

// 10-band Graphic Equalizer (AUD-44): ISO octave frequencies (31.25 Hz .. 16 kHz), ±12 dB range.
// Presets, reset / flat, bypass toggle, bus selection.
Sheet {
    id: eqSheet
    title: qsTr("Graphic Equalizer")
    width: 720
    height: 480

    property string currentBusId: "Master"
    property string currentBusName: qsTr("Master")
    property var gains: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    property var bypassedGains: null
    property bool enabledState: true

    readonly property var freqs: ["31", "62", "125", "250", "500", "1k", "2k", "4k", "8k", "16k"]

    Rows {
        id: busRows
        source: "buses"
        onItemsChanged: if (eqSheet.opened && !eqSheet.dragging) eqSheet.syncFromBus()
    }
    // True while a band is being dragged: the project echo must not fight the pointer.
    property bool dragging: false

    function openBus(busId, busName) {
        if (busId) eqSheet.currentBusId = busId
        if (busName) eqSheet.currentBusName = busName
        eqSheet.syncFromBus()
        eqSheet.open()
    }

    function syncFromBus() {
        const rows = busRows.items || []
        for (let i = 0; i < rows.length; ++i) {
            const b = rows[i]
            if (b.uid === eqSheet.currentBusId || b.name === eqSheet.currentBusId || (eqSheet.currentBusName !== "" && b.name === eqSheet.currentBusName)
                    || (eqSheet.currentBusId === "Master" && b.master)) {
                eqSheet.currentBusId = b.uid
                eqSheet.currentBusName = b.name
                const eq = b.eq || []
                const newGains = []
                for (let k = 0; k < 10; ++k) {
                    newGains.push(k < eq.length ? Number(eq[k]) : 0.0)
                }
                eqSheet.gains = newGains
                // A flat curve right after bypass keeps the remembered gains; anything else is "on".
                if (newGains.some(v => Math.abs(v) > 0.01)) eqSheet.enabledState = true
                return
            }
        }
    }

    function commitGains() {
        if (!eqSheet.currentBusId) return
        const sendGains = eqSheet.enabledState ? eqSheet.gains : [0,0,0,0,0,0,0,0,0,0]
        Backend.setBusEq(eqSheet.currentBusId, JSON.stringify(sendGains))
    }

    function applyPreset(name) {
        let p = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
        switch (name) {
            case "flat": p = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0]; break
            case "bass": p = [6, 5, 4, 2, 0, 0, 0, 0, 0, 0]; break
            case "treble": p = [0, 0, 0, 0, 0, 1, 2, 3, 5, 6]; break
            case "rock": p = [4, 3, 1, 0, -1, 0, 1, 2, 3, 4]; break
            case "vocal": p = [-2, -1, 0, 2, 3, 3, 2, 1, 0, -1]; break
            case "club": p = [3, 4, 2, 0, 0, 0, 1, 2, 3, 0]; break
            case "pop": p = [-1, 1, 3, 4, 3, 1, 0, 1, 2, 2]; break
            case "acoustic": p = [2, 2, 1, 0, 1, 1, 2, 2, 3, 2]; break
        }
        eqSheet.gains = p
        eqSheet.enabledState = true
        eqSheet.commitGains()
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: Theme.sp.md

        // ── Controls header: bus selector, bypass, reset, preset ──
        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.sp.md

            Label {
                text: qsTr("Bus:")
                font.weight: Font.Medium
                font.pixelSize: Theme.f.md
            }

            Select {
                id: busSelect
                Layout.preferredWidth: 160
                value: eqSheet.currentBusId
                model: {
                    const out = []
                    const rows = busRows.items || []
                    for (let i = 0; i < rows.length; ++i)
                        out.push({ value: rows[i].uid, text: rows[i].master ? qsTr("Master") : rows[i].name })
                    return out
                }
                onPicked: (v) => {
                    eqSheet.currentBusId = v
                    eqSheet.currentBusName = ""
                    eqSheet.bypassedGains = null
                    eqSheet.enabledState = true
                    eqSheet.syncFromBus()
                }
            }

            Toggle {
                text: qsTr("On")
                checked: eqSheet.enabledState
                onToggled: (v) => {
                    eqSheet.enabledState = v
                    if (!v) {
                        eqSheet.bypassedGains = eqSheet.gains.slice()
                    } else if (eqSheet.bypassedGains) {
                        eqSheet.gains = eqSheet.bypassedGains.slice()
                    }
                    eqSheet.commitGains()
                }
            }

            Item { Layout.fillWidth: true }

            Label {
                text: qsTr("Preset:")
                font.pixelSize: Theme.f.sm
                dim: true
            }

            Select {
                id: presetSelect
                Layout.preferredWidth: 140
                value: "custom"
                model: [
                    { value: "custom", text: qsTr("Preset…") },
                    { value: "flat", text: qsTr("Flat (Reset)") },
                    { value: "bass", text: qsTr("Bass Boost") },
                    { value: "treble", text: qsTr("Treble Boost") },
                    { value: "rock", text: qsTr("Rock") },
                    { value: "vocal", text: qsTr("Vocal") },
                    { value: "club", text: qsTr("Club") },
                    { value: "pop", text: qsTr("Pop") },
                    { value: "acoustic", text: qsTr("Acoustic") }
                ]
                onPicked: (v) => {
                    if (v !== "custom") {
                        eqSheet.applyPreset(v)
                        presetSelect.value = "custom"
                    }
                }
            }

            Btn {
                text: qsTr("Reset")
                kind: "ghost"
                tip: qsTr("Reset all bands to 0 dB")
                onClicked: eqSheet.applyPreset("flat")
            }
        }

        Divider { Layout.fillWidth: true }

        // ── 10 Sliders Area ──
        Rectangle {
            Layout.fillWidth: true
            Layout.fillHeight: true
            color: Theme.c.panelAlt
            radius: Theme.r.md
            border.color: Theme.c.border

            RowLayout {
                anchors.fill: parent
                anchors.margins: Theme.sp.md
                spacing: 0

                // dB scale labels on the left
                ColumnLayout {
                    Layout.fillHeight: true
                    Layout.preferredWidth: 38
                    spacing: 0
                    Label { text: "+12 dB"; font.pixelSize: Theme.f.xs; font.family: Theme.f.mono; dim: true }
                    Item { Layout.fillHeight: true }
                    Label { text: "+6 dB"; font.pixelSize: Theme.f.xs; font.family: Theme.f.mono; dim: true }
                    Item { Layout.fillHeight: true }
                    Label { text: " 0 dB"; font.pixelSize: Theme.f.xs; font.family: Theme.f.mono; font.weight: Font.DemiBold; color: Theme.c.textDim }
                    Item { Layout.fillHeight: true }
                    Label { text: "-6 dB"; font.pixelSize: Theme.f.xs; font.family: Theme.f.mono; dim: true }
                    Item { Layout.fillHeight: true }
                    Label { text: "-12 dB"; font.pixelSize: Theme.f.xs; font.family: Theme.f.mono; dim: true }
                    Item { Layout.preferredHeight: 34 } // Spacing matching the band labels
                }

                // 10 Slider Columns
                Repeater {
                    model: 10
                    delegate: Item {
                        id: bandItem
                        required property int index
                        Layout.fillWidth: true
                        Layout.fillHeight: true

                        readonly property real gainVal: (eqSheet.gains && index < eqSheet.gains.length) ? eqSheet.gains[index] : 0.0
                        readonly property string freqLabel: eqSheet.freqs[index]

                        ColumnLayout {
                            anchors.fill: parent
                            spacing: Theme.sp.xs

                            // Value display
                            Label {
                                Layout.fillWidth: true
                                horizontalAlignment: Text.AlignHCenter
                                font.pixelSize: Theme.f.xs
                                font.family: Theme.f.mono
                                font.weight: Math.abs(bandItem.gainVal) > 0.01 ? Font.DemiBold : Font.Normal
                                color: !eqSheet.enabledState ? Theme.c.textFaint : (Math.abs(bandItem.gainVal) > 0.01 ? Theme.c.accent : Theme.c.textDim)
                                text: (bandItem.gainVal > 0 ? "+" : "") + bandItem.gainVal.toFixed(1)
                            }

                            // Slider area
                            Item {
                                id: sliderBox
                                Layout.fillWidth: true
                                Layout.fillHeight: true

                                // Background track
                                Rectangle {
                                    width: 4
                                    anchors.horizontalCenter: parent.horizontalCenter
                                    anchors.top: parent.top
                                    anchors.bottom: parent.bottom
                                    radius: 2
                                    color: Theme.c.bg
                                    border.color: Theme.c.border
                                }

                                // 0 dB center reference line
                                Rectangle {
                                    width: 14; height: 1
                                    anchors.horizontalCenter: parent.horizontalCenter
                                    anchors.verticalCenter: parent.verticalCenter
                                    color: Theme.c.borderStrong
                                }

                                // Active fill from 0 dB to current value
                                Rectangle {
                                    width: 4
                                    anchors.horizontalCenter: parent.horizontalCenter
                                    readonly property real normY: (12.0 - bandItem.gainVal) / 24.0 * (sliderBox.height - knob.height) + knob.height / 2
                                    readonly property real centerY: sliderBox.height / 2
                                    y: Math.min(normY, centerY)
                                    height: Math.abs(normY - centerY)
                                    color: eqSheet.enabledState ? Theme.c.accent : Theme.c.textFaint
                                    opacity: 0.6
                                }

                                // Slider Knob
                                Rectangle {
                                    id: knob
                                    width: 24; height: 14
                                    radius: 3
                                    anchors.horizontalCenter: parent.horizontalCenter
                                    y: Math.max(0, Math.min(sliderBox.height - height, (12.0 - bandItem.gainVal) / 24.0 * (sliderBox.height - height)))
                                    color: sma.pressed ? Theme.c.text : (Math.abs(bandItem.gainVal) > 0.01 && eqSheet.enabledState ? Theme.c.accent : Theme.c.raised)
                                    border.color: Theme.c.borderStrong

                                    Rectangle {
                                        width: parent.width - 6; height: 1
                                        anchors.centerIn: parent
                                        color: sma.pressed ? Theme.c.bg : Theme.c.textDim
                                    }
                                }

                                MouseArea {
                                    id: sma
                                    anchors.fill: parent
                                    cursorShape: Qt.SizeVerCursor
                                    preventStealing: true

                                    function setDbFromY(my) {
                                        const usable = sliderBox.height - knob.height
                                        if (usable <= 0) return
                                        const frac = Math.max(0, Math.min(1, (my - knob.height / 2) / usable))
                                        // 0 -> +12, 1 -> -12
                                        let val = 12.0 - frac * 24.0
                                        // snap to 0.5 dB
                                        val = Math.round(val * 2) / 2
                                        if (Math.abs(val) < 0.2) val = 0.0
                                        const copy = eqSheet.gains.slice()
                                        copy[bandItem.index] = val
                                        eqSheet.gains = copy
                                    }

                                    // Saved once per gesture (one undo step), not on every move.
                                    onPressed: (e) => { eqSheet.dragging = true; setDbFromY(e.y) }
                                    onPositionChanged: (e) => { if (pressed) setDbFromY(e.y) }
                                    onReleased: { eqSheet.dragging = false; eqSheet.commitGains() }
                                    onCanceled: { eqSheet.dragging = false; eqSheet.commitGains() }
                                    onDoubleClicked: {
                                        const copy = eqSheet.gains.slice()
                                        copy[bandItem.index] = 0.0
                                        eqSheet.gains = copy
                                        eqSheet.commitGains()
                                    }
                                }

                                WheelHandler {
                                    onWheel: (e) => {
                                        const delta = e.angleDelta.y > 0 ? 0.5 : -0.5
                                        let val = Math.max(-12.0, Math.min(12.0, bandItem.gainVal + delta))
                                        val = Math.round(val * 2) / 2
                                        if (Math.abs(val) < 0.2) val = 0.0
                                        const copy = eqSheet.gains.slice()
                                        copy[bandItem.index] = val
                                        eqSheet.gains = copy
                                        eqSheet.commitGains()
                                    }
                                }
                            }

                            // Frequency label
                            Label {
                                Layout.fillWidth: true
                                horizontalAlignment: Text.AlignHCenter
                                font.pixelSize: Theme.f.xs
                                font.family: Theme.f.mono
                                font.weight: Font.Medium
                                color: Theme.c.textDim
                                text: bandItem.freqLabel
                            }
                        }
                    }
                }
            }
        }
    }
}
