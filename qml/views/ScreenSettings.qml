pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import org.orpheus.ui

// Settings of the selected screen (VID-01): name, resolution (presets or custom), frame rate,
// background colour, remove. Each change is one `screen.set` edit (undoable).
ColumnLayout {
    id: ss
    property var screen: null
    signal edit(string op, var args)
    spacing: Theme.sp.sm
    visible: !!screen

    readonly property var presets: [
        { value: "1280x720", text: "1280×720" },
        { value: "1920x1080", text: "1920×1080" },
        { value: "3840x2160", text: "3840×2160 (4K)" },
        { value: "custom", text: qsTr("Custom") }
    ]
    readonly property string sizeKey: screen ? screen.width + "x" + screen.height : ""
    readonly property bool isPreset: presets.some(p => p.value === sizeKey)
    property bool custom: false
    property bool confirmRemove: false
    onScreenChanged: { custom = false; confirmRemove = false }

    function set(args) { if (ss.screen) ss.edit("screen.set", Object.assign({ screen: ss.screen.uid }, args)) }

    Label { text: qsTr("Screen settings"); font.weight: Font.DemiBold; font.pixelSize: Theme.f.sm }
    FormRow {
        label: qsTr("Name")
        labelWidth: 96
        Field {
            width: parent.width
            text: ss.screen ? ss.screen.name : ""
            onEditingFinished: if (ss.screen && text !== ss.screen.name) ss.set({ name: text })
        }
    }
    FormRow {
        label: qsTr("Resolution")
        labelWidth: 96
        Select {
            width: parent.width
            model: ss.presets
            value: ss.custom || !ss.isPreset ? "custom" : ss.sizeKey
            onPicked: (v) => {
                if (v === "custom") { ss.custom = true; return }
                ss.custom = false
                const p = v.split("x")
                ss.set({ width: parseInt(p[0]), height: parseInt(p[1]) })
            }
        }
    }
    FormRow {
        label: ""
        labelWidth: 96
        visible: ss.custom || !ss.isPreset
        RowLayout {
            width: parent.width
            spacing: Theme.sp.xs
            Field {
                Layout.fillWidth: true
                text: ss.screen ? String(ss.screen.width) : ""
                validator: IntValidator { bottom: 1; top: 8192 }
                onEditingFinished: if (ss.screen && parseInt(text) !== ss.screen.width) ss.set({ width: parseInt(text) })
            }
            Label { text: "×"; dim: true }
            Field {
                Layout.fillWidth: true
                text: ss.screen ? String(ss.screen.height) : ""
                validator: IntValidator { bottom: 1; top: 8192 }
                onEditingFinished: if (ss.screen && parseInt(text) !== ss.screen.height) ss.set({ height: parseInt(text) })
            }
        }
    }
    FormRow {
        label: qsTr("Frame rate")
        labelWidth: 96
        Select {
            width: parent.width
            model: [24, 25, 30, 50, 60].map(f => ({ value: String(f), text: f + " " + qsTr("fps") }))
            value: ss.screen ? String(ss.screen.fps) : ""
            onPicked: (v) => ss.set({ fps: parseInt(v) })
        }
    }
    FormRow {
        label: qsTr("Background")
        labelWidth: 96
        RowLayout {
            width: parent.width
            spacing: Theme.sp.xs
            Rectangle {
                Layout.preferredWidth: 22
                Layout.preferredHeight: 22
                radius: Theme.r.sm
                color: ss.screen ? ss.screen.background : "black"
                border.color: Theme.c.borderStrong
            }
            Field {
                Layout.fillWidth: true
                text: ss.screen ? ss.screen.background : ""
                placeholderText: "#000000"
                onEditingFinished: if (ss.screen && text !== ss.screen.background) ss.set({ background: text })
            }
        }
    }
    Btn {
        Layout.fillWidth: true
        kind: ss.confirmRemove ? "danger" : "ghost"
        icon: "✕"
        fontSize: Theme.f.sm
        text: ss.confirmRemove ? qsTr("Click again to remove the screen") : qsTr("Remove screen")
        onClicked: {
            if (!ss.confirmRemove) { ss.confirmRemove = true; confirmReset.restart(); return }
            ss.confirmRemove = false
            if (ss.screen) ss.edit("screen.remove", { screen: ss.screen.uid })
        }
        Timer { id: confirmReset; interval: 3000; onTriggered: ss.confirmRemove = false }
    }
}
