pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import org.orpheus.ui

Rectangle {
    id: root
    property var bands: []
    color: Theme.c.panelAlt
    radius: Theme.r.md
    border.color: Theme.c.border
    clip: true

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: Theme.sp.xs + 2
        spacing: Theme.sp.xxs
        Label {
            Layout.fillWidth: true
            text: qsTr("Master spectrum")
            font.weight: Font.DemiBold
            font.pixelSize: Theme.f.sm
        }
        Item {
            id: plot
            readonly property int columns: Math.max(1, Math.min(root.bands.length, Math.floor(width / 5)))
            Layout.fillHeight: true
            Layout.fillWidth: true
            Repeater {
                model: 4
                Rectangle {
                    required property int index
                    y: Math.round(index * (plot.height - 1) / 3)
                    width: plot.width
                    height: 1
                    color: Theme.c.border
                }
            }
            Repeater {
                model: plot.columns
                Item {
                    required property int index
                    readonly property real step: plot.width / plot.columns
                    readonly property real level: {
                        const n = root.bands.length
                        let db = -72
                        for (let i = Math.floor(index*n/plot.columns); i < Math.floor((index+1)*n/plot.columns); ++i)
                            db = Math.max(db, root.bands[i])
                        return 1 + db / 72
                    }
                    x: Math.round((index + 0.5) * step - width/2)
                    anchors.bottom: parent.bottom
                    width: Math.min(3, step)
                    height: plot.height * level
                    clip: true
                    Rectangle {
                        anchors.bottom: parent.bottom; width: parent.width; height: plot.height
                        gradient: Gradient {
                            GradientStop { position: 0; color: Theme.c.meterHigh }
                            GradientStop { position: 0.12; color: Theme.c.meterMid }
                            GradientStop { position: 0.35; color: Theme.c.meterLow }
                            GradientStop { position: 1; color: Theme.c.meterLow }
                        }
                    }
                }
            }
            Label {
                text: "0 dBFS"
                font.pixelSize: Theme.f.xs
                dim: true
            }
            Label {
                anchors.bottom: parent.bottom
                text: "−72"
                font.pixelSize: Theme.f.xs
                dim: true
            }
        }
        Item {
            Layout.fillWidth: true
            implicitHeight: low.implicitHeight
            Label { id: low; text: "40 Hz"; font.pixelSize: Theme.f.xs; dim: true }
            Label {
                visible: parent.width >= 150
                x: parent.width * Math.log(1000 / 40) / Math.log(20000 / 40) - width / 2
                text: "1 kHz"; font.pixelSize: Theme.f.xs; dim: true
            }
            Label { anchors.right: parent.right; text: "20 kHz"; font.pixelSize: Theme.f.xs; dim: true }
        }
    }
}
