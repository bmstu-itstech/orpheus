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

    function patch(o) { if (insp.cue) Backend.updateCue(insp.cue.id, JSON.stringify(o)) }
    function paramVal(k, defVal) {
        if (!insp.cue || !insp.cue.params) return defVal
        for (let i = 0; i < insp.cue.params.length; ++i) {
            if (insp.cue.params[i].key === k) return insp.cue.params[i].value
        }
        return defVal
    }
    readonly property bool isQuizTimer: insp.cue && (insp.cue.kind === "quiz.timer" || insp.cue.kind === "quiz_timer")
    readonly property var swatches: ["", "#e5484d", "#f5a524", "#46a758", "#3e9cf0", "#8e4ec6", "#d6409f"]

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
                                    text: modelData + "s"
                                    fontSize: Theme.f.xs
                                    kind: insp.paramVal("duration_sec", "30") === String(modelData) ? "primary" : "ghost"
                                    onClicked: insp.patch({ param: { key: "duration_sec", type: "number", value: String(modelData) } })
                                }
                            }
                        }
                    }
                }

                FormRow {
                    label: qsTr("Screen & Layer")
                    RowLayout {
                        width: parent.width
                        spacing: Theme.sp.xs
                        Field {
                            Layout.preferredWidth: 90
                            placeholderText: "Main"
                            text: insp.paramVal("screen", "Main")
                            onEditingFinished: if (text !== insp.paramVal("screen", "Main"))
                                insp.patch({ param: { key: "screen", type: "string", value: text } })
                        }
                        Label { text: qsTr("Layer:"); font.pixelSize: Theme.f.xs; dim: true }
                        Field {
                            Layout.fillWidth: true
                            placeholderText: "2"
                            text: insp.paramVal("layer", "2")
                            onEditingFinished: if (text !== insp.paramVal("layer", "2"))
                                insp.patch({ param: { key: "layer", type: "string", value: text } })
                        }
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
                    label: qsTr("Live Test")
                    RowLayout {
                        width: parent.width
                        spacing: Theme.sp.xs
                        Btn {
                            Layout.fillWidth: true
                            text: qsTr("▶ Start Countdown")
                            fontSize: Theme.f.xs
                            onClicked: {
                                const scr = insp.paramVal("screen", "Main")
                                const lay = insp.paramVal("layer", "2")
                                const sec = parseInt(insp.paramVal("duration_sec", "30")) || 30
                                Backend.startQuickTimer(scr, lay, sec)
                            }
                        }
                        Btn {
                            kind: "ghost"
                            text: qsTr("⏹ Stop / Clear")
                            fontSize: Theme.f.xs
                            onClicked: {
                                const scr = insp.paramVal("screen", "Main")
                                const lay = insp.paramVal("layer", "2")
                                Backend.clearLayer(scr, lay)
                            }
                        }
                    }
                }
            }

            SectionHeader { title: qsTr("Parameters"); Layout.topMargin: Theme.sp.sm; visible: !insp.isQuizTimer && insp.cue && insp.cue.params.length > 0 }
            Repeater {
                model: (!insp.isQuizTimer && insp.cue) ? insp.cue.params : []
                delegate: FormRow {
                    id: pr
                    required property var modelData
                    label: modelData.key
                    Loader {
                        width: parent.width
                        sourceComponent: pr.modelData.key === "bus" ? busEd : (pr.modelData.type === "bool" ? boolEd : textEd)
                        Component {
                            id: busEd
                            Select {
                                width: parent.width
                                value: pr.modelData.value || "Music"
                                model: {
                                    const out = []
                                    if (busRows.model) {
                                        for (let i = 0; i < busRows.model.length; ++i) {
                                            const b = busRows.model[i]
                                            if (b && b.name) out.push({ value: b.name, text: b.name })
                                        }
                                    }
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
