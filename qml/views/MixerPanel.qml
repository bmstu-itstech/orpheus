pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic as C
import QtQuick.Layouts
import org.orpheus.ui

// Bottom mixer: one strip per bus, master last. Meters are polled at 30 Hz from telemetry.
Rectangle {
    id: mixer
    property var meters: ({})
    readonly property int stripWidth: 92
    color: Theme.c.panel
    Rows { id: buses; source: "buses" }
    Timer {
        interval: 33
        running: mixer.visible
        repeat: true
        onTriggered: {
            mixer.meters = JSON.parse(Backend.meters())
            spectrum.bands = JSON.parse(Backend.masterSpectrum())
        }
    }
    Component.onCompleted: Backend.setSpectrumVisible(visible)
    onVisibleChanged: Backend.setSpectrumVisible(visible)
    Component.onDestruction: Backend.setSpectrumVisible(false)
    function openNewBusDialog() { newBusDialog.open() }

    Sheet {
        id: newBusDialog
        title: qsTr("Add Mixer Bus")
        // Sheet limits its height against its parent. The resizable mixer may be
        // shorter than the form; size the popup against the window instead.
        parent: C.Overlay.overlay
        width: Math.min(420, parent ? parent.width - 24 : 420)
        function accept() {
            const name = busNameField.text.trim()
            if (name === "") return
            Backend.createBus(name)
            busNameField.text = ""
            close()
        }
        onOpened: busNameField.forceActiveFocus()
        ColumnLayout {
            width: parent.width
            spacing: Theme.sp.sm
            Label { text: qsTr("Bus name:") }
            Field {
                id: busNameField
                Layout.fillWidth: true
                placeholderText: qsTr("e.g. Ambient, Click, SFX 2")
                onAccepted: newBusDialog.accept()
            }
            Label {
                Layout.fillWidth: true
                text: qsTr("The new bus is routed to the master. Cues and players pick it by name.")
                wrapMode: Text.WordWrap
                elide: Text.ElideNone
                faint: true
                font.pixelSize: Theme.f.sm
            }
        }
        footer: [
            Btn { text: qsTr("Cancel"); kind: "ghost"; onClicked: newBusDialog.close() },
            Btn { text: qsTr("Add"); kind: "primary"; enabled: busNameField.text.trim() !== ""; onClicked: newBusDialog.accept() }
        ]
    }

    RowLayout {
        anchors.fill: parent
        spacing: 0
        ColumnLayout {
            Layout.preferredWidth: 34
            Layout.fillHeight: true
            spacing: Theme.sp.xs
            Btn {
                Layout.alignment: Qt.AlignHCenter
                Layout.topMargin: Theme.sp.xs
                implicitWidth: 28
                implicitHeight: 22
                text: "EQ"
                fontSize: Theme.f.xs
                tip: qsTr("Open Equalizer")
                onClicked: win.openEqualizer("Master", qsTr("Master"))
            }
            Btn {
                Layout.alignment: Qt.AlignHCenter
                implicitWidth: 28
                implicitHeight: 22
                text: "+"
                fontSize: Theme.f.sm
                tip: qsTr("Add Mixer Bus")
                onClicked: mixer.openNewBusDialog()
            }
            Item { Layout.fillHeight: true }
            Label {
                Layout.alignment: Qt.AlignHCenter
                rotation: -90
                text: qsTr("MIXER")
                font.pixelSize: Theme.f.xs
                font.weight: Font.DemiBold
                font.letterSpacing: 1
                dim: true
            }
            Item { Layout.fillHeight: true }
        }
        ListView {
            // Use the strips' actual footprint until the spectrum reaches its minimum.
            // Beyond that point only the faders scroll.
            Layout.preferredWidth: Math.min(count * mixer.stripWidth + Math.max(0, count - 1) * spacing,
                                            Math.max(0, mixer.width - 34 - 140))
            Layout.minimumWidth: 0
            Layout.fillHeight: true
            Layout.topMargin: Theme.sp.sm
            Layout.bottomMargin: Theme.sp.sm
            orientation: ListView.Horizontal
            spacing: Theme.sp.sm
            model: buses.model
            clip: true
            boundsBehavior: Flickable.StopAtBounds
            delegate: MixerStrip {
                width: mixer.stripWidth
                height: ListView.view.height
                meter: mixer.meters[name] || null
                livePos: mixer.meters._positions?.[uid] ?? pos
            }
        }
        MasterSpectrum {
            id: spectrum
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.margins: Theme.sp.sm
        }
    }
    Divider { anchors.top: parent.top; width: parent.width }
}
