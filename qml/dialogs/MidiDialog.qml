import QtQuick
import QtQuick.Controls.Basic as C
import QtQuick.Layouts
import QtQuick.Dialogs
import org.orpheus.ui

// MIDI controllers (CTL-42…45): mappings (buttons → actions, faders/knobs → volumes and
// opacity, learn, test), devices (inputs with live state, channel filter, feedback output,
// Bluetooth / network MIDI) and a live monitor. State comes from the MidiControl singleton;
// mapping edits are project edits (undoable, refused in Show mode).
Sheet {
    id: d
    title: qsTr("MIDI controllers")
    width: Math.min(parent ? parent.width - 24 : 980, 980)
    height: Math.min(parent ? parent.height - 24 : 700, 700)

    property int tab: 0
    property var status: ({ settings: { enabled: true, devices: [], channels: [], feedback_output: "" }, running: false, error: "", connected: [], ports: false, inputs: [], outputs: [], monitor: [], activity: [], received: 0, errors: 0 })
    property var rows: []
    property var targets: ({ buses: [], players: [], screens: [], cues: [], boards: [] })
    property var activity: ({})
    property string learning: ""
    property bool anyDevice: true
    property bool learnNew: false
    property string note: ""
    property string noteLevel: "info"
    property bool monitorPaused: false
    property var monitorRows: []
    property string setupOs: ""
    property int tick: 0

    readonly property var actionModel: [
        { value: "go", text: qsTr("GO") },
        { value: "standby.prev", text: qsTr("Back (standby to previous cue)") },
        { value: "standby.next", text: qsTr("Standby to next cue") },
        { value: "stop", text: qsTr("Stop all") },
        { value: "pause", text: qsTr("Pause all") },
        { value: "resume", text: qsTr("Resume all") },
        { value: "pause.toggle", text: qsTr("Pause / resume all") },
        { value: "panic", text: qsTr("Panic") },
        { value: "slide.next", text: qsTr("Next slide") },
        { value: "slide.prev", text: qsTr("Previous slide") },
        { value: "slide.first", text: qsTr("First slide") },
        { value: "slide.black", text: qsTr("Black screen (presentation)") },
        { value: "cue", text: qsTr("Fire a cue") },
        { value: "board.column", text: qsTr("Launch Board column") },
        { value: "player.play", text: qsTr("Player: play") },
        { value: "player.pause", text: qsTr("Player: pause") },
        { value: "player.resume", text: qsTr("Player: resume") },
        { value: "player.stop", text: qsTr("Player: stop") },
        { value: "player.next", text: qsTr("Player: next track") },
        { value: "player.prev", text: qsTr("Player: previous track") },
        { value: "bus.mute", text: qsTr("Mute bus") },
        { value: "screen.blackout", text: qsTr("Screen blackout") },
        { value: "layer.clear", text: qsTr("Clear layer") },
        { value: "volume.master", text: qsTr("Fader: master volume") },
        { value: "volume.bus", text: qsTr("Fader: bus volume") },
        { value: "volume.player", text: qsTr("Fader: player volume") },
        { value: "layer.opacity", text: qsTr("Fader: layer opacity") }
    ]
    readonly property var valueActions: ["volume.master", "volume.bus", "volume.player", "layer.opacity"]
    readonly property var switchActions: ["bus.mute", "screen.blackout", "slide.black"]
    readonly property var contextModel: [
        { value: "global", text: qsTr("Everywhere") },
        { value: "cue_list", text: qsTr("Cue list") },
        { value: "presenter", text: qsTr("Presenter") },
        { value: "player", text: qsTr("Player") }
    ]
    readonly property var modeModel: [
        { value: "press", text: qsTr("Press") },
        { value: "toggle", text: qsTr("Toggle") },
        { value: "momentary", text: qsTr("While held") }
    ]
    readonly property var encodingModel: [
        { value: "absolute", text: qsTr("Absolute (fader)") },
        { value: "relative_twos", text: qsTr("Encoder: 2's complement") },
        { value: "relative_offset", text: qsTr("Encoder: offset 64") },
        { value: "relative_sign", text: qsTr("Encoder: sign bit") }
    ]

    function isValue(a) { return d.valueActions.indexOf(a) >= 0 }
    function needs(a, what) {
        switch (what) {
        case "bus": return a === "volume.bus" || a === "bus.mute"
        case "player": return a === "volume.player" || a.indexOf("player.") === 0
        case "screen": return a === "screen.blackout" || a === "layer.clear" || a === "layer.opacity"
        case "layer": return a === "layer.clear" || a === "layer.opacity"
        case "cue": return a === "cue"
        case "column": return a === "board.column"
        }
        return false
    }
    function layersOf(screenId) {
        const s = (d.targets.screens || []).find(x => x.id === screenId)
        return s ? s.layers : []
    }
    // Sensible parameters when the action changes.
    function defaultParams(a, old) {
        const p = {}
        const o = old || {}
        if (d.needs(a, "bus")) {
            const b = (d.targets.buses || []).find(x => x.id === o.bus) || (d.targets.buses || []).find(x => !x.master) || (d.targets.buses || [])[0]
            p.bus = b ? b.id : ""
        }
        if (d.needs(a, "player")) p.player = o.player || ((d.targets.players || [])[0] || {}).id || ""
        if (d.needs(a, "screen")) p.screen = o.screen || ((d.targets.screens || [])[0] || {}).id || ""
        if (d.needs(a, "layer")) p.layer = o.layer || (d.layersOf(p.screen)[0] || {}).id || ""
        if (d.needs(a, "cue")) p.cue = o.cue || ((d.targets.cues || [])[0] || {}).id || ""
        if (d.needs(a, "column")) { p.column = o.column || 1; p.board = o.board || "" }
        return p
    }
    function specOf(r) {
        return { id: r.id, name: r.name, source: r.assigned ? r.source : null, context: r.context, mode: r.mode,
                 action: r.action, params: r.params, min: r.min, max: r.max, invert: r.invert, pickup: r.pickup,
                 encoding: r.encoding }
    }
    function save(r, patch) {
        const s = Object.assign(d.specOf(r), patch || {})
        MidiControl.saveMapping(JSON.stringify(s))
    }
    function addMapping(fader) {
        const a = fader ? "volume.master" : "go"
        d.learnNew = true
        MidiControl.saveMapping(JSON.stringify({ id: "", name: "", source: null, context: "global", mode: "press",
                                                 action: a, params: d.defaultParams(a, {}), pickup: fader }))
    }
    function startLearn(id) {
        if (d.learning !== "") MidiControl.cancelLearn()
        d.learning = id
        MidiControl.learn(id, d.anyDevice)
    }
    function stopLearn() {
        MidiControl.cancelLearn()
        d.learning = ""
    }
    function reload() {
        d.rows = JSON.parse(MidiControl.mappings() || "[]")
        d.targets = JSON.parse(MidiControl.targets() || "{}")
    }
    function say(level, text) { d.note = text; d.noteLevel = level; noteTimer.restart() }
    function settingsWith(patch) {
        const s = Object.assign({}, d.status.settings, patch)
        MidiControl.setSettings(JSON.stringify(s))
        d.status = Object.assign({}, d.status, { settings: s })
    }
    function typeLabel(t) {
        switch (t) {
        case "note_on": return qsTr("Note on")
        case "note_off": return qsTr("Note off")
        case "control_change": return "CC"
        case "program_change": return qsTr("Program")
        case "pitch_bend": return qsTr("Pitch bend")
        }
        return t
    }
    function rowName(id) {
        if (id === "learn") return qsTr("(learn)")
        const r = d.rows.find(x => x.id === id)
        if (!r) return ""
        if (r.name) return r.name
        const a = d.actionModel.find(x => x.value === r.action)
        return (a ? a.text : r.command) + (r.target ? " · " + r.target : "")
    }

    onOpened: {
        d.reload()
        MidiControl.refresh(true)
        d.note = ""
    }
    onClosed: if (d.learning !== "") d.stopLearn()

    Timer {
        interval: 250
        running: d.opened
        repeat: true
        onTriggered: {
            d.tick += 1
            MidiControl.refresh(d.tab === 1 && d.tick % 8 === 0)
        }
    }
    Timer { id: noteTimer; interval: 6000; onTriggered: d.note = "" }

    Connections {
        target: MidiControl
        function onReply(kind, json) {
            const v = JSON.parse(json || "{}")
            if (kind === "status") {
                if (!v.ports) { v.inputs = d.status.inputs; v.outputs = d.status.outputs }
                d.status = v
                const a = {}
                for (const x of (v.activity || [])) a[x.id] = x
                d.activity = a
                if (!d.monitorPaused) d.monitorRows = (v.monitor || []).slice().reverse()
            } else if (kind === "saved") {
                d.reload()
                if (d.learnNew && v.id) { d.learnNew = false; d.startLearn(v.id) }
                if (v.added) d.say("ok", qsTr("%n mapping(s) added", "", v.added))
            } else if (kind === "learned") {
                d.learning = ""
                d.reload()
                d.say("ok", qsTr("Learned: %1").arg(v.label))
            } else if (kind === "learnEnded") {
                if (d.learning === v.id) d.learning = ""
            } else if (kind === "imported") {
                d.reload()
                d.say("ok", qsTr("%n mapping(s) imported", "", v.added))
            } else if (kind === "exported") {
                d.say("ok", qsTr("Saved to %1").arg(v.path))
            } else if (kind === "setup") {
                d.setupOs = v.os
            } else if (kind === "message") {
                d.learnNew = false
                d.say(v.level, v.code === "show-mode" ? qsTr("Mappings cannot be changed in Show mode — switch to Edit mode.") : v.text)
            }
        }
    }
    Connections {
        target: Backend
        // Undo / redo / other windows change the mappings too.
        function onStateJsonChanged() { if (d.opened && d.learning === "") d.reload() }
    }

    FileDialog {
        id: exportDialog
        title: qsTr("Export MIDI mappings")
        fileMode: FileDialog.SaveFile
        nameFilters: [qsTr("Controller profile (*.json)")]
        defaultSuffix: "json"
        onAccepted: MidiControl.exportTo(selectedFile.toString())
    }
    FileDialog {
        id: importDialog
        title: qsTr("Import MIDI mappings")
        fileMode: FileDialog.OpenFile
        nameFilters: [qsTr("Controller profile (*.json)")]
        onAccepted: MidiControl.importFrom(selectedFile.toString())
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: Theme.sp.sm

        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.sp.sm
            TabStrip {
                model: [qsTr("Mappings"), qsTr("Devices"), qsTr("Monitor")]
                current: d.tab
                onPicked: (i) => { d.tab = i; if (i === 1) MidiControl.refresh(true) }
            }
            Item { Layout.fillWidth: true }
            StatusPill {
                symbol: !d.status.settings.enabled ? "○" : (d.status.running ? "●" : "⚠")
                tone: !d.status.settings.enabled ? Theme.c.idle : (d.status.running ? Theme.c.ok : Theme.c.warning)
                text: !d.status.settings.enabled ? qsTr("MIDI off")
                      : d.status.running ? qsTr("Listening: %n device(s)", "", (d.status.connected || []).length)
                      : qsTr("MIDI unavailable")
            }
        }

        Rectangle {
            Layout.fillWidth: true
            visible: d.note !== ""
            implicitHeight: noteLabel.implicitHeight + 12
            radius: Theme.r.sm
            color: Theme.c.panelAlt
            border.color: Theme.levelColor(d.noteLevel)
            Label {
                id: noteLabel
                anchors.fill: parent
                anchors.margins: 6
                text: Theme.levelSymbol(d.noteLevel) + "  " + d.note
                wrapMode: Text.WordWrap
                font.pixelSize: Theme.f.sm
            }
        }

        StackLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            currentIndex: d.tab

            // ── Mappings ──
            ColumnLayout {
                spacing: Theme.sp.sm
                Flow {
                    Layout.fillWidth: true
                    spacing: Theme.sp.sm
                    Btn { text: qsTr("+ Button"); tip: qsTr("Map a button, pad or key to an action"); onClicked: d.addMapping(false) }
                    Btn { text: qsTr("+ Fader / knob"); tip: qsTr("Map a fader or knob to a volume or opacity"); onClicked: d.addMapping(true) }
                    Item { width: Theme.sp.md; height: 1 }
                    Btn { text: qsTr("Transport buttons"); tip: qsTr("GO, Stop, Pause, Back, Next/Previous slide — then press Learn on each"); onClicked: MidiControl.applyTemplate("transport") }
                    Btn { text: qsTr("8 faders → buses"); tip: qsTr("CC 0–7 on channel 1 → the first buses and the master (soft takeover on)"); onClicked: MidiControl.applyTemplate("faders") }
                    Item { width: Theme.sp.md; height: 1 }
                    Btn { text: qsTr("Import…"); onClicked: importDialog.open() }
                    Btn { text: qsTr("Export…"); enabled: d.rows.length > 0; onClicked: exportDialog.open() }
                    Toggle { text: qsTr("Learn from any device"); checked: d.anyDevice; onToggled: (v) => d.anyDevice = v }
                }

                ListView {
                    id: list
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    clip: true
                    spacing: Theme.sp.xs
                    model: d.rows
                    boundsBehavior: Flickable.StopAtBounds
                    C.ScrollBar.vertical: C.ScrollBar { }
                    delegate: Rectangle {
                        id: row
                        required property var modelData
                        required property int index
                        readonly property var r: modelData
                        readonly property var act: d.activity[r.id]
                        readonly property bool fresh: !!act && act.age_ms < 400
                        readonly property bool learningMe: d.learning === r.id
                        width: ListView.view.width - 12
                        height: col.implicitHeight + 2 * Theme.sp.sm
                        radius: Theme.r.md
                        color: learningMe ? Theme.c.accentDim : Theme.c.panelAlt
                        border.color: fresh ? Theme.c.accent : "transparent"

                        ColumnLayout {
                            id: col
                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.top: parent.top
                            anchors.margins: Theme.sp.sm
                            spacing: Theme.sp.xs

                            RowLayout {
                                Layout.fillWidth: true
                                spacing: Theme.sp.sm
                                Rectangle {
                                    width: 10; height: 10; radius: 5
                                    color: !row.act ? Theme.c.border : (row.act.waiting ? Theme.c.warning : (row.fresh ? Theme.c.ok : Theme.c.idle))
                                    ToolTipLite { text: row.act && row.act.waiting ? qsTr("Waiting for the control to reach the current value (soft takeover)") : ""; shown: actHover.containsMouse && text !== "" }
                                    MouseArea { id: actHover; anchors.fill: parent; hoverEnabled: true }
                                }
                                Field {
                                    Layout.preferredWidth: 150
                                    Layout.minimumWidth: 90
                                    text: row.r.name
                                    placeholderText: qsTr("Name")
                                    onEditingFinished: if (text !== row.r.name) d.save(row.r, { name: text })
                                }
                                Label {
                                    Layout.fillWidth: true
                                    Layout.minimumWidth: 80
                                    text: row.learningMe ? qsTr("Move a fader or press a button…")
                                          : (row.r.assigned ? row.r.sourceLabel : qsTr("Not assigned — press Learn"))
                                    color: row.learningMe ? Theme.c.text : (row.r.assigned ? Theme.c.text : Theme.c.warning)
                                    font.family: row.r.assigned && !row.learningMe ? Theme.f.mono : Qt.application.font.family
                                    font.pixelSize: Theme.f.sm
                                }
                                Label {
                                    visible: !!row.act
                                    text: row.act ? String(row.act.value) : ""
                                    font.family: Theme.f.mono
                                    font.pixelSize: Theme.f.sm
                                    dim: true
                                }
                                Btn {
                                    text: row.learningMe ? qsTr("Cancel") : qsTr("Learn")
                                    kind: row.learningMe ? "primary" : "normal"
                                    tip: qsTr("Assign the next MIDI control you touch")
                                    onClicked: row.learningMe ? d.stopLearn() : d.startLearn(row.r.id)
                                }
                                Btn {
                                    text: qsTr("Test")
                                    visible: !row.r.isValue
                                    tip: qsTr("Run the action once")
                                    onClicked: MidiControl.testMapping(row.r.id)
                                }
                                Btn {
                                    kind: "ghost"
                                    icon: "✕"
                                    tip: qsTr("Delete mapping")
                                    onClicked: MidiControl.removeMapping(row.r.id)
                                }
                            }

                            Flow {
                                Layout.fillWidth: true
                                spacing: Theme.sp.sm
                                Select {
                                    width: 230
                                    value: row.r.action
                                    model: row.r.action === "" ? [{ value: "", text: row.r.command }].concat(d.actionModel) : d.actionModel
                                    onPicked: (v) => {
                                        const val = d.isValue(v)
                                        d.save(row.r, { action: v, params: d.defaultParams(v, row.r.params),
                                                        mode: v === "pause.toggle" ? "toggle" : (d.switchActions.indexOf(v) >= 0 ? row.r.mode : "press"),
                                                        pickup: val ? (row.r.isValue ? row.r.pickup : true) : false })
                                    }
                                }
                                Select {
                                    visible: d.needs(row.r.action, "bus")
                                    width: 150
                                    value: row.r.params.bus || ""
                                    model: (d.targets.buses || []).map(b => ({ value: b.id, text: b.name }))
                                    onPicked: (v) => d.save(row.r, { params: Object.assign({}, row.r.params, { bus: v }) })
                                }
                                Select {
                                    visible: d.needs(row.r.action, "player")
                                    width: 150
                                    value: row.r.params.player || ""
                                    model: (d.targets.players || []).map(p => ({ value: p.id, text: p.name }))
                                    onPicked: (v) => d.save(row.r, { params: Object.assign({}, row.r.params, { player: v }) })
                                }
                                Select {
                                    visible: d.needs(row.r.action, "screen")
                                    width: 140
                                    value: row.r.params.screen || ""
                                    model: (d.targets.screens || []).map(s => ({ value: s.id, text: s.name }))
                                    onPicked: (v) => d.save(row.r, { params: Object.assign({}, row.r.params, { screen: v, layer: (d.layersOf(v)[0] || {}).id || "" }) })
                                }
                                Select {
                                    visible: d.needs(row.r.action, "layer")
                                    width: 140
                                    value: row.r.params.layer || ""
                                    model: d.layersOf(row.r.params.screen).map(l => ({ value: l.id, text: l.name }))
                                    onPicked: (v) => d.save(row.r, { params: Object.assign({}, row.r.params, { layer: v }) })
                                }
                                Select {
                                    visible: d.needs(row.r.action, "cue")
                                    width: 220
                                    value: row.r.params.cue || ""
                                    model: (d.targets.cues || []).map(c => ({ value: c.id, text: c.label }))
                                    onPicked: (v) => d.save(row.r, { params: Object.assign({}, row.r.params, { cue: v }) })
                                }
                                Row {
                                    visible: d.needs(row.r.action, "column")
                                    spacing: Theme.sp.xs
                                    Label { text: qsTr("Column"); dim: true; height: Theme.s.control; font.pixelSize: Theme.f.sm }
                                    Field {
                                        width: 56
                                        text: String(row.r.params.column || 1)
                                        validator: IntValidator { bottom: 1; top: 999 }
                                        onEditingFinished: d.save(row.r, { params: Object.assign({}, row.r.params, { column: Number(text) || 1 }) })
                                    }
                                }
                                Select {
                                    visible: d.needs(row.r.action, "column") && (d.targets.boards || []).length > 1
                                    width: 150
                                    value: row.r.params.board || ""
                                    model: [{ value: "", text: qsTr("Current board") }].concat((d.targets.boards || []).map(b => ({ value: b.id, text: b.name })))
                                    onPicked: (v) => d.save(row.r, { params: Object.assign({}, row.r.params, { board: v }) })
                                }
                                Select {
                                    visible: !row.r.isValue && d.switchActions.indexOf(row.r.action) >= 0
                                    width: 130
                                    value: row.r.mode
                                    model: d.modeModel
                                    onPicked: (v) => d.save(row.r, { mode: v })
                                }
                                Select {
                                    width: 130
                                    value: row.r.context
                                    model: d.contextModel
                                    onPicked: (v) => d.save(row.r, { context: v })
                                }
                            }

                            // Value mapping parameters.
                            Flow {
                                Layout.fillWidth: true
                                visible: row.r.isValue
                                spacing: Theme.sp.md
                                Row {
                                    spacing: Theme.sp.xs
                                    Label { text: qsTr("Range"); dim: true; height: Theme.s.control; font.pixelSize: Theme.f.sm }
                                    Field {
                                        width: 52
                                        text: String(Math.round(row.r.min * 100))
                                        validator: IntValidator { bottom: 0; top: 100 }
                                        onEditingFinished: d.save(row.r, { min: (Number(text) || 0) / 100 })
                                    }
                                    Label { text: "–"; height: Theme.s.control }
                                    Field {
                                        width: 52
                                        text: String(Math.round(row.r.max * 100))
                                        validator: IntValidator { bottom: 0; top: 100 }
                                        onEditingFinished: d.save(row.r, { max: (Number(text) || 0) / 100 })
                                    }
                                    Label { text: "%"; dim: true; height: Theme.s.control }
                                }
                                Toggle { text: qsTr("Invert"); checked: row.r.invert; onToggled: (v) => d.save(row.r, { invert: v }) }
                                Toggle {
                                    text: qsTr("Soft takeover")
                                    checked: row.r.pickup
                                    onToggled: (v) => d.save(row.r, { pickup: v })
                                }
                                Select {
                                    width: 210
                                    value: row.r.encoding
                                    model: d.encodingModel
                                    onPicked: (v) => d.save(row.r, { encoding: v })
                                }
                            }
                        }
                    }
                    Label {
                        anchors.centerIn: parent
                        width: parent.width - 40
                        horizontalAlignment: Text.AlignHCenter
                        wrapMode: Text.WordWrap
                        visible: d.rows.length === 0
                        text: qsTr("No MIDI mappings yet. Add a button or a fader, or start from a quick setup above — then press Learn and touch the control.")
                        faint: true
                    }
                }
            }

            // ── Devices ──
            Flickable {
                clip: true
                contentHeight: devCol.implicitHeight
                boundsBehavior: Flickable.StopAtBounds
                C.ScrollBar.vertical: C.ScrollBar { }
                ColumnLayout {
                    id: devCol
                    width: parent.width - 12
                    spacing: Theme.sp.sm

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: Theme.sp.md
                        Toggle {
                            text: qsTr("Listen to MIDI controllers")
                            checked: d.status.settings.enabled
                            onToggled: (v) => d.settingsWith({ enabled: v })
                        }
                        Item { Layout.fillWidth: true }
                        Btn { text: qsTr("Refresh"); onClicked: MidiControl.refresh(true) }
                    }
                    Label {
                        Layout.fillWidth: true
                        visible: d.status.error !== ""
                        text: "⚠ " + d.status.error
                        color: Theme.c.warning
                        wrapMode: Text.WordWrap
                        font.pixelSize: Theme.f.sm
                    }

                    SectionHeader {
                        title: qsTr("Inputs")
                        Btn {
                            text: qsTr("Use all")
                            kind: "ghost"
                            visible: d.status.settings.devices.length > 0
                            onClicked: d.settingsWith({ devices: [] })
                        }
                    }
                    Repeater {
                        model: d.status.inputs
                        delegate: RowLayout {
                            id: inRow
                            required property var modelData
                            Layout.fillWidth: true
                            spacing: Theme.sp.sm
                            Toggle {
                                checked: inRow.modelData.enabled
                                onToggled: (v) => {
                                    let list = d.status.settings.devices.slice()
                                    if (list.length === 0) list = d.status.inputs.map(x => x.name)
                                    list = list.filter(n => n !== inRow.modelData.name)
                                    if (v) list.push(inRow.modelData.name)
                                    d.settingsWith({ devices: list })
                                }
                            }
                            readonly property bool live: (d.status.connected || []).indexOf(inRow.modelData.name) >= 0
                            Label { Layout.fillWidth: true; text: inRow.modelData.name }
                            StatusPill {
                                symbol: inRow.live ? "●" : "○"
                                tone: inRow.live ? Theme.c.ok : Theme.c.idle
                                text: inRow.live ? qsTr("connected") : (inRow.modelData.enabled ? qsTr("not connected") : qsTr("ignored"))
                            }
                        }
                    }
                    Label {
                        visible: d.status.inputs.length === 0
                        text: qsTr("No MIDI inputs found. Plug in a controller or connect a Bluetooth / network device.")
                        faint: true
                        wrapMode: Text.WordWrap
                        Layout.fillWidth: true
                    }

                    SectionHeader { title: qsTr("Filter and feedback") }
                    FormRow {
                        label: qsTr("Channels")
                        labelWidth: 150
                        Field {
                            width: Math.min(parent.width, 240)
                            placeholderText: qsTr("all (or e.g. 1, 10)")
                            text: d.status.settings.channels.join(", ")
                            onEditingFinished: {
                                const ch = text.split(/[ ,;]+/).map(Number).filter(n => n >= 1 && n <= 16)
                                d.settingsWith({ channels: ch })
                            }
                        }
                    }
                    FormRow {
                        label: qsTr("Feedback output")
                        labelWidth: 150
                        Select {
                            width: Math.min(parent.width, 320)
                            value: d.status.settings.feedback_output
                            model: [{ value: "", text: qsTr("Off") }].concat(
                                       d.status.outputs.concat(d.status.settings.feedback_output && d.status.outputs.indexOf(d.status.settings.feedback_output) < 0
                                                               ? [d.status.settings.feedback_output] : [])
                                       .map(n => ({ value: n, text: n })))
                            onPicked: (v) => d.settingsWith({ feedback_output: v })
                        }
                    }
                    Label {
                        Layout.fillWidth: true
                        text: qsTr("Feedback sends the current value of fader mappings back to the controller (motorised faders, LED rings) when it changes elsewhere.")
                        dim: true
                        wrapMode: Text.WordWrap
                        font.pixelSize: Theme.f.sm
                    }

                    SectionHeader { title: qsTr("Wireless") }
                    RowLayout {
                        Layout.fillWidth: true
                        spacing: Theme.sp.sm
                        Btn { text: qsTr("Bluetooth / Network MIDI…"); onClicked: MidiControl.openSetup() }
                        Item { Layout.fillWidth: true }
                    }
                    Label {
                        Layout.fillWidth: true
                        wrapMode: Text.WordWrap
                        font.pixelSize: Theme.f.sm
                        dim: true
                        text: d.setupOs === "windows"
                              ? qsTr("Windows: pair the Bluetooth MIDI device in Settings → Bluetooth & devices; for network MIDI install rtpMIDI and connect a session. The device then appears in Inputs above.")
                              : d.setupOs === "linux"
                                ? qsTr("Linux: pair the Bluetooth MIDI device with bluetoothctl (BlueZ with MIDI support); network MIDI needs an RTP-MIDI daemon (e.g. rtpmidid). The device then appears in Inputs above.")
                                : qsTr("macOS: in Audio MIDI Setup choose Window → Show MIDI Studio. Bluetooth: click the Bluetooth icon (Configure Bluetooth), then Connect next to your device. Network: Window → Show MIDI Network Setup, create a session and connect. The device then appears in Inputs above within a second.")
                    }

                    SectionHeader { title: qsTr("Outputs") }
                    Label {
                        Layout.fillWidth: true
                        text: d.status.outputs.length ? d.status.outputs.join("\n") : qsTr("No MIDI outputs")
                        dim: d.status.outputs.length === 0
                        font.pixelSize: Theme.f.sm
                        wrapMode: Text.WordWrap
                    }
                }
            }

            // ── Monitor ──
            ColumnLayout {
                spacing: Theme.sp.sm
                RowLayout {
                    Layout.fillWidth: true
                    Label {
                        Layout.fillWidth: true
                        text: qsTr("Last %1 messages · received %2 · errors %3").arg(50).arg(d.status.received).arg(d.status.errors)
                        dim: true
                        font.pixelSize: Theme.f.sm
                    }
                    Toggle { text: qsTr("Pause"); checked: d.monitorPaused; onToggled: (v) => d.monitorPaused = v }
                }
                RowLayout {
                    Layout.fillWidth: true
                    spacing: Theme.sp.sm
                    Label { Layout.preferredWidth: 160; text: qsTr("Device"); faint: true; font.pixelSize: Theme.f.xs }
                    Label { Layout.preferredWidth: 32; text: qsTr("Ch"); faint: true; font.pixelSize: Theme.f.xs }
                    Label { Layout.preferredWidth: 80; text: qsTr("Type"); faint: true; font.pixelSize: Theme.f.xs }
                    Label { Layout.preferredWidth: 44; text: qsTr("No."); faint: true; font.pixelSize: Theme.f.xs }
                    Label { Layout.preferredWidth: 80; text: qsTr("Value"); faint: true; font.pixelSize: Theme.f.xs }
                    Label { Layout.fillWidth: true; text: qsTr("Mapping"); faint: true; font.pixelSize: Theme.f.xs }
                }
                ListView {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    clip: true
                    model: d.monitorRows
                    boundsBehavior: Flickable.StopAtBounds
                    C.ScrollBar.vertical: C.ScrollBar { }
                    delegate: RowLayout {
                        id: mon
                        required property var modelData
                        width: ListView.view.width - 12
                        height: 22
                        spacing: Theme.sp.sm
                        opacity: mon.modelData.age_ms < 1000 ? 1.0 : 0.75
                        Label { Layout.preferredWidth: 160; text: mon.modelData.device; font.pixelSize: Theme.f.sm }
                        Label { Layout.preferredWidth: 32; text: mon.modelData.channel; font.family: Theme.f.mono; font.pixelSize: Theme.f.sm }
                        Label { Layout.preferredWidth: 80; text: d.typeLabel(mon.modelData.type); font.pixelSize: Theme.f.sm }
                        Label { Layout.preferredWidth: 44; text: mon.modelData.type === "pitch_bend" ? "–" : mon.modelData.number; font.family: Theme.f.mono; font.pixelSize: Theme.f.sm }
                        Label { Layout.preferredWidth: 80; text: mon.modelData.value; font.family: Theme.f.mono; font.pixelSize: Theme.f.sm }
                        Label {
                            Layout.fillWidth: true
                            text: d.rowName(mon.modelData.mapping)
                            color: mon.modelData.mapping ? Theme.c.ok : Theme.c.textFaint
                            font.pixelSize: Theme.f.sm
                        }
                    }
                    Label {
                        anchors.centerIn: parent
                        visible: d.monitorRows.length === 0
                        text: d.status.running ? qsTr("Touch a control on your MIDI device…") : qsTr("MIDI input is off or unavailable (see Devices).")
                        faint: true
                    }
                }
            }
        }
    }
    footer: [ Btn { text: qsTr("Close"); kind: "primary"; onClicked: d.close() } ]
}
