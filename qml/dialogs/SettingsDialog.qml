import QtQuick
import QtQuick.Layouts
import org.orpheus.ui

// Application settings: audio device, LibreOffice path, language.
Sheet {
    id: d
    title: qsTr("Settings")
    width: 600
    height: 420
    property var s: ({ language: "", audio_device: "", sample_rate: 48000, buffer_size: 256, libreoffice_path: "" })
    property var devices: []
    onOpened: { Backend.request("settings", ""); Backend.request("audioDevices", "") }
    Connections {
        target: Backend
        function onReply(kind, json) {
            if (kind === "settings") d.s = JSON.parse(json)
            else if (kind === "audioDevices") d.devices = JSON.parse(json) || []
        }
    }
    ColumnLayout {
        anchors.fill: parent
        spacing: Theme.sp.md
        FormRow {
            label: qsTr("Language")
            Select {
                width: parent.width
                value: d.s.language
                model: [ { value: "", text: qsTr("As in the system") }, { value: "ru", text: "Русский" }, { value: "en", text: "English" } ]
                onPicked: (v) => d.s = Object.assign({}, d.s, { language: v })
            }
        }
        FormRow {
            label: qsTr("Audio device")
            Select {
                width: parent.width
                value: d.s.audio_device
                model: [ { value: "", text: qsTr("System default") } ].concat(d.devices.map(n => ({ value: n, text: n })))
                onPicked: (v) => d.s = Object.assign({}, d.s, { audio_device: v })
            }
        }
        FormRow {
            label: qsTr("Buffer, frames")
            Select {
                width: parent.width
                value: String(d.s.buffer_size)
                model: ["64", "128", "256", "512", "1024", "2048"].map(n => ({ value: n, text: n }))
                onPicked: (v) => d.s = Object.assign({}, d.s, { buffer_size: parseInt(v) })
            }
        }
        FormRow {
            label: qsTr("Sample rate, Hz")
            Select {
                width: parent.width
                value: String(d.s.sample_rate)
                model: ["44100", "48000", "88200", "96000", "192000"].map(n => ({ value: n, text: n }))
                onPicked: (v) => d.s = Object.assign({}, d.s, { sample_rate: Number(v) })
            }
        }
        FormRow {
            label: qsTr("LibreOffice")
            Field {
                width: parent.width
                placeholderText: qsTr("found automatically")
                text: d.s.libreoffice_path
                onEditingFinished: d.s = Object.assign({}, d.s, { libreoffice_path: text })
            }
        }
        FormRow {
            label: qsTr("Poppler (PDF)")
            Field {
                width: parent.width
                placeholderText: qsTr("auto (PATH, /opt/homebrew/bin…)")
                text: d.s.poppler_path || ""
                onEditingFinished: d.s = Object.assign({}, d.s, { poppler_path: text })
            }
        }
        Label {
            Layout.fillWidth: true
            text: qsTr("The language switches immediately; audio changes take effect when a project is opened again.")
            dim: true
            font.pixelSize: Theme.f.sm
            wrapMode: Text.WordWrap
        }
        Item { Layout.fillHeight: true }
    }
    footer: [
        Btn { text: qsTr("Cancel"); onClicked: d.close() },
        Btn {
            text: qsTr("Save")
            kind: "primary"
            onClicked: {
                Backend.setSettings(JSON.stringify(d.s))
                Backend.setUiLanguage(d.s.language, false)
                d.close()
            }
        }
    ]
}
