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

            SectionHeader { title: qsTr("Parameters"); Layout.topMargin: Theme.sp.sm; visible: insp.cue && insp.cue.params.length > 0 }
            Repeater {
                model: insp.cue ? insp.cue.params : []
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
