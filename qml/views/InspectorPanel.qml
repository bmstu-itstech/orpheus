import QtQuick
import QtQuick.Controls.Basic as C
import QtQuick.Layouts
import org.orpheus.ui

// Inspector (CUE-14): common cue fields + kind-specific params as a key/value form generated
// from the cue's params JSON. Every edit is a `cue.update` built in Rust (actions.rs).
Item {
    id: insp
    property var cue: null
    property bool editable: true

    Rows { id: busRows; source: "buses" }
    Rows { id: screenRows; source: "screens" }
    Rows { id: assetRows; source: "assets" }

    function patch(o) { if (insp.cue) Backend.updateCue(insp.cue.id, JSON.stringify(o)) }
    function paramVal(k, defVal) {
        if (!insp.cue || !insp.cue.params) return defVal
        for (let i = 0; i < insp.cue.params.length; ++i) {
            if (insp.cue.params[i].key === k) return insp.cue.params[i].value
        }
        return defVal
    }
    readonly property bool isQuizTimer: insp.cue && (insp.cue.kind === "quiz.timer" || insp.cue.kind === "quiz_timer")
    readonly property bool isDocument: insp.cue && (insp.cue.kind === "document")
    // Screen of a quiz timer / document cue: its `screen` param, else the first screen (the
    // engine's fallback). Layers are numbered from the bottom (1 = bottom), as in the Screens tab.
    readonly property string cueScreen: {
        const v = insp.paramVal("screen", "")
        if (v !== "") return v
        const rows = screenRows.items || []
        return rows.length > 0 ? rows[0].name : ""
    }
    readonly property var screenOptions: {
        const out = []
        const rows = screenRows.items || []
        for (let i = 0; i < rows.length; ++i) out.push({ value: rows[i].name, text: rows[i].name })
        const cur = insp.cueScreen
        if (cur !== "" && !out.some(o => o.value === cur || rows.some(r => r.uid === cur && r.name === o.value)))
            out.push({ value: cur, text: cur + " " + qsTr("(missing)") })
        return out
    }
    readonly property var layerOptions: {
        const rows = screenRows.items || []
        const cur = insp.cueScreen
        let n = 0
        for (let i = 0; i < rows.length; ++i) if (rows[i].name === cur || rows[i].uid === cur) n = rows[i].layers || 0
        const out = []
        for (let k = 1; k <= Math.max(n, 1); ++k)
            out.push({ value: String(k), text: k === 1 ? qsTr("%1 (bottom)").arg(k) : (k === n ? qsTr("%1 (top)").arg(k) : String(k)) })
        const lv = insp.paramVal("layer", "")
        if (lv !== "" && !out.some(o => o.value === lv)) out.push({ value: lv, text: lv })
        return out
    }
    function screenValue(v) {   // screen param shown by name even when stored as an id
        const rows = screenRows.items || []
        for (let i = 0; i < rows.length; ++i) if (rows[i].uid === v) return rows[i].name
        return v
    }
    // Numbers stay numbers in the params (a string "2" would also be looked up as a layer name).
    function patchLayer(v) {
        insp.patch({ param: { key: "layer", type: /^[0-9]+$/.test(v) ? "number" : "string", value: v } })
    }
    readonly property var docAssetOptions: {
        const out = []
        const rows = assetRows.items || []
        for (let i = 0; i < rows.length; ++i)
            if (rows[i].kind === "pdf" || rows[i].kind === "pptx") out.push({ value: rows[i].uid, text: rows[i].name })
        const cur = insp.paramVal("asset", "")
        if (cur !== "" && !out.some(o => o.value === cur)) out.push({ value: cur, text: cur + " " + qsTr("(missing)") })
        return out
    }
    readonly property string docTransition: {
        const v = insp.paramVal("transition", "")
        if (v === "" || v === "cut") return "cut"
        if (v === "dissolve") return "dissolve"
        try { return JSON.parse(v).kind || "cut" } catch (e) { return "cut" }
    }
    // Readable labels for the generic parameter rows (unknown keys stay as they are).
    function paramLabel(k) {
        switch (k) {
        case "asset": return qsTr("File")
        case "bus": return qsTr("Bus")
        case "screen": return qsTr("Screen")
        case "layer": return qsTr("Layer")
        case "loop": return qsTr("Loop")
        case "volume_db": return qsTr("Volume, dB")
        case "gain_db": return qsTr("Gain, dB")
        case "fade_in_us": return qsTr("Fade in, µs")
        case "fade_out_us": return qsTr("Fade out, µs")
        case "in_us": return qsTr("Start, µs")
        case "out_us": return qsTr("End, µs")
        case "on_end": return qsTr("At the end")
        case "transition": return qsTr("Transition")
        case "player": return qsTr("Player")
        case "playlist": return qsTr("Playlist")
        case "action": return qsTr("Action")
        case "target": return qsTr("Target")
        case "duration_us": return qsTr("Duration, µs")
        case "level": return qsTr("Level")
        case "mode": return qsTr("Mode")
        default: return k
        }
    }
    // Library files a cue of this kind can play (asset picker of the generic form).
    function assetOptions(kind, cur) {
        const kinds = kind === "audio" ? ["audio"] : (kind === "media" ? ["video", "image"] : [])
        const out = []
        const rows = assetRows.items || []
        for (let i = 0; i < rows.length; ++i)
            if (kinds.length === 0 || kinds.indexOf(rows[i].kind) >= 0) out.push({ value: rows[i].uid, text: rows[i].name })
        if (cur && !out.some(o => o.value === cur)) out.push({ value: cur, text: cur + " " + qsTr("(missing)") })
        return out
    }
    readonly property var swatches: ["", "#e5484d", "#f5a524", "#46a758", "#3e9cf0", "#8e4ec6", "#d6409f"]

    // Diagnostics: `--screenshot-view inspector-end:<kind>` scrolls to the kind-specific part.
    Timer {
        interval: 1000
        running: Backend.option("screenshotView").indexOf("inspector-end:") === 0
        onTriggered: sv.contentY = Math.max(0, sv.contentHeight - sv.height)
    }
    Label {
        anchors.centerIn: parent
        width: parent.width - 2 * Theme.sp.xl
        visible: !insp.cue
        text: qsTr("Select a cue to see its settings")
        horizontalAlignment: Text.AlignHCenter
        wrapMode: Text.WordWrap
        elide: Text.ElideNone
        faint: true
    }

    Flickable {
        id: sv
        anchors.fill: parent
        visible: !!insp.cue
        contentWidth: width
        contentHeight: form.implicitHeight
        boundsBehavior: Flickable.StopAtBounds
        clip: true
        C.ScrollBar.vertical: C.ScrollBar { }
        ColumnLayout {
            id: form
            width: sv.width - 8
            spacing: Theme.sp.sm
            enabled: insp.editable

            RowLayout {
                Layout.fillWidth: true
                Layout.topMargin: Theme.sp.xs
                spacing: Theme.sp.sm
                Rectangle {
                    implicitWidth: kindLbl.implicitWidth + 16; implicitHeight: 22; radius: 11
                    color: Theme.c.raised
                    Label { id: kindLbl; anchors.centerIn: parent; text: insp.cue ? Labels.kind(insp.cue.kind) : ""; font.pixelSize: Theme.f.sm }
                }
                Label {
                    Layout.fillWidth: true
                    text: insp.cue ? insp.cue.target : ""
                    dim: true
                    font.pixelSize: Theme.f.sm
                }
            }
            FormRow {
                label: qsTr("Number")
                Field {
                    width: parent.width
                    text: insp.cue ? insp.cue.number : ""
                    onEditingFinished: if (insp.cue && text !== insp.cue.number) insp.patch({ number: text })
                }
            }
            FormRow {
                label: qsTr("Name")
                Field {
                    width: parent.width
                    text: insp.cue ? insp.cue.name : ""
                    onEditingFinished: if (insp.cue && text !== insp.cue.name) insp.patch({ name: text })
                }
            }
            FormRow {
                label: qsTr("Colour")
                Row {
                    spacing: 4
                    Repeater {
                        model: insp.swatches
                        delegate: Rectangle {
                            required property string modelData
                            width: 19; height: 19; radius: 9.5
                            color: modelData === "" ? Theme.c.bg : modelData
                            border.width: insp.cue && insp.cue.color === modelData ? 2 : 1
                            border.color: insp.cue && insp.cue.color === modelData ? Theme.c.text : Theme.c.borderStrong
                            Label { anchors.centerIn: parent; text: "∅"; visible: parent.modelData === ""; faint: true; font.pixelSize: 11 }
                            MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: insp.patch({ color: parent.modelData }) }
                        }
                    }
                }
            }
            FormRow {
                label: qsTr("Pre-wait, s")
                Field {
                    width: parent.width
                    text: insp.cue ? String(insp.cue.preWait) : ""
                    inputMethodHints: Qt.ImhFormattedNumbersOnly
                    onEditingFinished: insp.patch({ preWait: text })
                }
            }
            FormRow {
                label: qsTr("Duration, s")
                Field {
                    width: parent.width
                    placeholderText: qsTr("from media")
                    text: insp.cue && insp.cue.duration !== null ? String(insp.cue.duration) : ""
                    onEditingFinished: insp.patch({ duration: text === "" ? null : text })
                }
            }
            FormRow {
                label: qsTr("Post-wait, s")
                Field {
                    width: parent.width
                    text: insp.cue ? String(insp.cue.postWait) : ""
                    onEditingFinished: insp.patch({ postWait: text })
                }
            }
            FormRow {
                label: qsTr("Continue")
                Select {
                    width: parent.width
                    value: insp.cue ? insp.cue.continueMode : "none"
                    model: [
                        { value: "none", text: qsTr("Do not continue") },
                        { value: "auto_continue", text: qsTr("Auto-continue") },
                        { value: "auto_follow", text: qsTr("Auto-follow") }
                    ]
                    onPicked: (v) => insp.patch({ continueMode: v })
                }
            }
            FormRow {
                label: ""
                Flow {
                    width: parent.width
                    spacing: Theme.sp.md
                    Toggle { text: qsTr("Enabled"); checked: insp.cue ? insp.cue.enabled : true; onToggled: (v) => insp.patch({ enabled: v }) }
                    Toggle { text: qsTr("Hold"); checked: insp.cue ? insp.cue.hold : false; onToggled: (v) => insp.patch({ hold: v }) }
                }
            }
            FormRow {
                label: qsTr("Notes")
                C.TextArea {
                    id: notes
                    width: parent.width
                    height: 64
                    wrapMode: TextEdit.Wrap
                    color: Theme.c.text
                    font.pixelSize: Theme.f.md
                    text: insp.cue ? insp.cue.notes : ""
                    background: Rectangle { radius: Theme.r.md; color: Theme.c.bg; border.color: notes.activeFocus ? Theme.c.accent : Theme.c.border }
                    onActiveFocusChanged: if (!activeFocus && insp.cue && text !== insp.cue.notes) insp.patch({ notes: text })
                }
            }

            // ── Quiz Timer (Extension) Settings ──
            ColumnLayout {
                Layout.fillWidth: true
                spacing: Theme.sp.xs
                visible: insp.isQuizTimer

                SectionHeader { title: qsTr("Quiz Timer Settings"); Layout.topMargin: Theme.sp.sm }

                FormRow {
                    label: qsTr("Duration (sec)")
                    ColumnLayout {
                        width: parent.width
                        spacing: Theme.sp.xs
                        Field {
                            Layout.fillWidth: true
                            text: insp.paramVal("duration_sec", "30")
                            onEditingFinished: if (text !== insp.paramVal("duration_sec", "30"))
                                insp.patch({ param: { key: "duration_sec", type: "number", value: text } })
                        }
                        RowLayout {
                            Layout.fillWidth: true
                            spacing: Theme.sp.xs
                            Repeater {
                                model: [15, 30, 60, 120]
                                delegate: Btn {
                                    required property int modelData
                                    Layout.fillWidth: true
                                    text: qsTr("%1 s").arg(modelData)
                                    fontSize: Theme.f.xs
                                    kind: insp.paramVal("duration_sec", "30") === String(modelData) ? "primary" : "ghost"
                                    onClicked: insp.patch({ param: { key: "duration_sec", type: "number", value: String(modelData) } })
                                }
                            }
                        }
                    }
                }

                FormRow {
                    label: qsTr("Screen")
                    Select {
                        width: parent.width
                        value: insp.screenValue(insp.cueScreen)
                        model: insp.screenOptions
                        onPicked: (v) => insp.patch({ param: { key: "screen", type: "string", value: v } })
                    }
                }
                FormRow {
                    label: qsTr("Layer")
                    Select {
                        width: parent.width
                        value: insp.paramVal("layer", "2")
                        model: insp.layerOptions
                        onPicked: (v) => insp.patchLayer(v)
                    }
                }

                FormRow {
                    label: qsTr("Font Style")
                    Select {
                        width: parent.width
                        value: insp.paramVal("font_style", "digital")
                        model: [
                            { value: "digital", text: qsTr("Digital LED (7-Segment)") },
                            { value: "modern", text: qsTr("Modern Sans-Serif") },
                            { value: "classic", text: qsTr("Classic Serif") }
                        ]
                        onPicked: (v) => insp.patch({ param: { key: "font_style", type: "string", value: v } })
                    }
                }

                FormRow {
                    label: qsTr("Text Color")
                    RowLayout {
                        width: parent.width
                        spacing: Theme.sp.xs
                        Rectangle {
                            width: 22; height: 22; radius: 3
                            color: insp.paramVal("text_color", "#ffcc00")
                            border.color: Theme.c.borderStrong; border.width: 1
                        }
                        Field {
                            Layout.fillWidth: true
                            text: insp.paramVal("text_color", "#ffcc00")
                            onEditingFinished: if (text !== insp.paramVal("text_color", "#ffcc00"))
                                insp.patch({ param: { key: "text_color", type: "string", value: text } })
                        }
                    }
                }

                FormRow {
                    label: qsTr("Color Swatches")
                    RowLayout {
                        spacing: Theme.sp.xs
                        Repeater {
                            model: ["#ffcc00", "#ffffff", "#00ffcc", "#ff4444", "#44ff44", "#ff8800"]
                            delegate: Rectangle {
                                required property string modelData
                                width: 20; height: 20; radius: 10
                                color: modelData
                                border.width: insp.paramVal("text_color", "#ffcc00") === modelData ? 2 : 1
                                border.color: insp.paramVal("text_color", "#ffcc00") === modelData ? Theme.c.text : Theme.c.borderStrong
                                MouseArea {
                                    anchors.fill: parent
                                    onClicked: insp.patch({ param: { key: "text_color", type: "string", value: parent.modelData } })
                                }
                            }
                        }
                    }
                }

                FormRow {
                    label: qsTr("Background")
                    ColumnLayout {
                        width: parent.width
                        spacing: Theme.sp.xs
                        Toggle {
                            text: qsTr("Show Card Background")
                            checked: insp.paramVal("show_bg", "true") === "true"
                            onToggled: (v) => insp.patch({ param: { key: "show_bg", type: "bool", value: String(v) } })
                        }
                        RowLayout {
                            Layout.fillWidth: true
                            spacing: Theme.sp.xs
                            visible: insp.paramVal("show_bg", "true") === "true"
                            Rectangle {
                                width: 22; height: 22; radius: 3
                                color: insp.paramVal("bg_color", "#181824ee")
                                border.color: Theme.c.borderStrong; border.width: 1
                            }
                            Field {
                                Layout.fillWidth: true
                                text: insp.paramVal("bg_color", "#181824ee")
                                onEditingFinished: if (text !== insp.paramVal("bg_color", "#181824ee"))
                                    insp.patch({ param: { key: "bg_color", type: "string", value: text } })
                            }
                        }
                    }
                }

                FormRow {
                    label: qsTr("Trigger on Slide")
                    ColumnLayout {
                        width: parent.width
                        spacing: Theme.sp.xs
                        Field {
                            Layout.fillWidth: true
                            placeholderText: qsTr("e.g. 5 (leave empty for manual/GO)")
                            text: insp.paramVal("trigger_slide", "")
                            inputMethodHints: Qt.ImhDigitsOnly
                            onEditingFinished: if (text.trim() !== insp.paramVal("trigger_slide", ""))
                                insp.patch({ param: { key: "trigger_slide", type: text.trim() === "" ? "null" : "number", value: text.trim() } })
                        }
                        Label {
                            Layout.fillWidth: true
                            text: qsTr("Auto-starts when this presentation slide is shown.")
                            font.pixelSize: Theme.f.xs
                            faint: true
                            wrapMode: Text.WordWrap
                            elide: Text.ElideNone
                        }
                    }
                }

                FormRow {
                    label: qsTr("Live Test")
                    ColumnLayout {
                        width: parent.width
                        spacing: Theme.sp.xs
                        Btn {
                            Layout.fillWidth: true
                            text: qsTr("▶ Start Countdown")
                            fontSize: Theme.f.xs
                            // Runs the cue itself: its colours, font and layer, as GO would.
                            onClicked: if (insp.cue) Backend.send(JSON.stringify({ kind: "cue.start", cue: { id: insp.cue.id } }))
                        }
                        Btn {
                            Layout.fillWidth: true
                            kind: "ghost"
                            text: qsTr("⏹ Stop / Clear")
                            fontSize: Theme.f.xs
                            onClicked: if (insp.cue) Backend.send(JSON.stringify({ kind: "cue.stop", cue: { id: insp.cue.id }, fade_us: null, hard: true }))
                        }
                    }
                }
            }

            // Presentation (Document) Settings
            ColumnLayout {
                Layout.fillWidth: true
                visible: insp.isDocument
                spacing: Theme.sp.sm

                SectionHeader { title: qsTr("Presentation Settings"); Layout.topMargin: Theme.sp.sm }

                FormRow {
                    label: qsTr("Presentation File")
                    Select {
                        width: parent.width
                        value: insp.paramVal("asset", "")
                        model: insp.docAssetOptions
                        displayText: currentIndex < 0 ? qsTr("Import a PDF or PPTX into the library") : currentText
                        onPicked: (v) => insp.patch({ param: { key: "asset", type: "string", value: v } })
                    }
                }

                FormRow {
                    label: qsTr("Action")
                    Select {
                        width: parent.width
                        value: insp.paramVal("action", "open")
                        model: [
                            { value: "open", text: qsTr("Open at slide") },
                            { value: "goto", text: qsTr("Go to slide") },
                            { value: "next", text: qsTr("Next slide") },
                            { value: "prev", text: qsTr("Previous slide") },
                            { value: "close", text: qsTr("Close presentation") }
                        ]
                        onPicked: (v) => insp.patch({ param: { key: "action", type: "string", value: v } })
                    }
                }

                FormRow {
                    label: qsTr("Slide / Page")
                    visible: insp.paramVal("action", "open") === "open" || insp.paramVal("action", "open") === "goto"
                    ColumnLayout {
                        width: parent.width
                        spacing: Theme.sp.xs
                        Field {
                            Layout.fillWidth: true
                            placeholderText: "1"
                            inputMethodHints: Qt.ImhDigitsOnly
                            text: insp.paramVal("page", "1")
                            onEditingFinished: if (text !== insp.paramVal("page", "1"))
                                insp.patch({ param: { key: "page", type: "number", value: text } })
                        }
                        RowLayout {
                            Layout.fillWidth: true
                            spacing: Theme.sp.xs
                            Btn {
                                text: qsTr("First")
                                fontSize: Theme.f.xs
                                onClicked: insp.patch({ param: { key: "page", type: "number", value: "1" } })
                            }
                            Btn {
                                text: "-1"
                                fontSize: Theme.f.xs
                                onClicked: {
                                    const cur = parseInt(insp.paramVal("page", "1")) || 1
                                    const next = Math.max(1, cur - 1)
                                    insp.patch({ param: { key: "page", type: "number", value: String(next) } })
                                }
                            }
                            Btn {
                                text: "+1"
                                fontSize: Theme.f.xs
                                onClicked: {
                                    const cur = parseInt(insp.paramVal("page", "1")) || 1
                                    insp.patch({ param: { key: "page", type: "number", value: String(cur + 1) } })
                                }
                            }
                        }
                    }
                }

                FormRow {
                    label: qsTr("Screen")
                    Select {
                        width: parent.width
                        value: insp.screenValue(insp.cueScreen)
                        model: insp.screenOptions
                        onPicked: (v) => insp.patch({ param: { key: "screen", type: "string", value: v } })
                    }
                }
                FormRow {
                    label: qsTr("Layer")
                    Select {
                        width: parent.width
                        value: insp.paramVal("layer", "1")
                        model: insp.layerOptions
                        onPicked: (v) => insp.patchLayer(v)
                    }
                }

                FormRow {
                    label: qsTr("On End Action")
                    Select {
                        width: parent.width
                        value: insp.paramVal("on_end", "hold")
                        model: [
                            { value: "hold", text: qsTr("Hold last slide") },
                            { value: "loop", text: qsTr("Loop from beginning") },
                            { value: "stop", text: qsTr("Stop / Clear layer") },
                            { value: "next_cue", text: qsTr("Trigger next cue") }
                        ]
                        onPicked: (v) => insp.patch({ param: { key: "on_end", type: "string", value: v } })
                    }
                }

                FormRow {
                    label: qsTr("Transition")
                    Select {
                        width: parent.width
                        value: insp.docTransition
                        model: [
                            { value: "cut", text: qsTr("Cut (Instant)") },
                            { value: "dissolve", text: qsTr("Dissolve (Fade)") }
                        ]
                        // The engine reads a transition object ({kind, duration_us}), not a bare word.
                        onPicked: (v) => insp.patch({ param: { key: "transition", type: "json",
                            value: JSON.stringify(v === "dissolve" ? { kind: "dissolve", duration_us: 500000 } : { kind: "cut" }) } })
                    }
                }

                FormRow {
                    label: qsTr("Live Test")
                    ColumnLayout {
                        width: parent.width
                        spacing: Theme.sp.xs
                        Btn {
                            Layout.fillWidth: true
                            text: qsTr("▶ Show Slide Now")
                            fontSize: Theme.f.xs
                            onClicked: {
                                if (insp.cue) Backend.send(JSON.stringify({ kind: "cue.start", cue: { id: insp.cue.id } }))
                            }
                        }
                        Btn {
                            Layout.fillWidth: true
                            kind: "ghost"
                            text: qsTr("⏹ Close")
                            fontSize: Theme.f.xs
                            onClicked: if (insp.cue) Backend.send(JSON.stringify({ kind: "cue.stop", cue: { id: insp.cue.id }, fade_us: null, hard: true }))
                        }
                    }
                }
            }

            SectionHeader { title: qsTr("Parameters"); Layout.topMargin: Theme.sp.sm; visible: !insp.isQuizTimer && !insp.isDocument && insp.cue && insp.cue.params.length > 0 }
            Repeater {
                model: (!insp.isQuizTimer && !insp.isDocument && insp.cue) ? insp.cue.params : []
                delegate: FormRow {
                    id: pr
                    required property var modelData
                    label: insp.paramLabel(modelData.key)
                    Loader {
                        width: parent.width
                        sourceComponent: pr.modelData.key === "bus" ? busEd
                                         : (pr.modelData.key === "screen" && pr.modelData.type !== "json" ? screenEd
                                         : (pr.modelData.key === "asset" && pr.modelData.type === "string" ? assetEd
                                         : (pr.modelData.type === "bool" ? boolEd : textEd)))
                        Component {
                            id: screenEd
                            Select {
                                width: parent.width
                                value: insp.screenValue(insp.cueScreen)
                                model: insp.screenOptions
                                onPicked: (v) => insp.patch({ param: { key: "screen", type: "string", value: v } })
                            }
                        }
                        Component {
                            id: assetEd
                            Select {
                                width: parent.width
                                value: pr.modelData.value
                                model: insp.assetOptions(insp.cue ? insp.cue.kind : "", pr.modelData.value)
                                onPicked: (v) => insp.patch({ param: { key: "asset", type: "string", value: v } })
                            }
                        }
                        Component {
                            id: busEd
                            Select {
                                width: parent.width
                                value: pr.modelData.value || "Music"
                                model: {
                                    const out = []
                                    const rows = busRows.items || []
                                    for (let i = 0; i < rows.length; ++i)
                                        if (rows[i] && rows[i].name) out.push({ value: rows[i].name, text: rows[i].name })
                                    const cur = pr.modelData.value
                                    if (cur && !out.some(o => o.value === cur)) out.push({ value: cur, text: cur + " " + qsTr("(missing)") })
                                    return out.length > 0 ? out : [
                                        { value: "Music", text: qsTr("Music") },
                                        { value: "Speech", text: qsTr("Speech") },
                                        { value: "SFX", text: qsTr("SFX") },
                                        { value: "Master", text: qsTr("Master") }
                                    ]
                                }
                                onPicked: (v) => insp.patch({ param: { key: pr.modelData.key, type: pr.modelData.type, value: v } })
                            }
                        }
                        Component {
                            id: textEd
                            Field {
                                text: pr.modelData.value
                                onEditingFinished: if (text !== pr.modelData.value)
                                    insp.patch({ param: { key: pr.modelData.key, type: pr.modelData.type, value: text } })
                            }
                        }
                        Component {
                            id: boolEd
                            Toggle {
                                checked: pr.modelData.value === "true"
                                onToggled: (v) => insp.patch({ param: { key: pr.modelData.key, type: "bool", value: String(v) } })
                            }
                        }
                    }
                }
            }
            Item { Layout.preferredHeight: Theme.sp.lg }
        }
    }
}
