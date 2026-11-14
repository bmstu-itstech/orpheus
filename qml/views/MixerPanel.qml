import QtQuick
import QtQuick.Layouts
import org.orpheus.ui

// Bottom mixer: one strip per bus, master last. Meters are polled at 30 Hz from telemetry.
Rectangle {
    id: mixer
    property var meters: ({})
    color: Theme.c.panel
    Rows { id: buses; source: "buses" }
    Timer {
        interval: 33
        running: mixer.visible
        repeat: true
        onTriggered: mixer.meters = JSON.parse(Backend.meters())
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
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.topMargin: Theme.sp.sm
            Layout.bottomMargin: Theme.sp.sm
            orientation: ListView.Horizontal
            spacing: Theme.sp.sm
            model: buses.model
            clip: true
            boundsBehavior: Flickable.StopAtBounds
            delegate: MixerStrip {
                height: ListView.view.height
                meter: mixer.meters[name] || null
            }
        }
    }
    Divider { anchors.top: parent.top; width: parent.width }
}
