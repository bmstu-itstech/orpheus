import QtQuick
import QtQuick.Layouts
import org.orpheus.ui

// Plugins (PLG-30): state, warnings (PLG-03: process plugins run with the user's rights),
// enable/disable for this project (plugin.set).
Sheet {
    id: d
    title: qsTr("Plugins")
    width: 720
    height: 560
    property var rows: []
    onOpened: Backend.request("plugins", "")
    Timer { id: refreshAfterToggle; interval: 400; onTriggered: if(d.opened) Backend.request("plugins","") }
    Connections {
        target: Backend
        function onReply(kind, json) { if (kind === "plugins") d.rows = JSON.parse(json) || [] }
        function onStateJsonChanged() { if (d.opened) Backend.request("plugins", "") }
    }
    function stateText(s) {
        switch (s) {
        case "active": return qsTr("Active")
        case "disabled": return qsTr("Disabled")
        case "loading": return qsTr("Loading")
        case "failed": return qsTr("Failed")
        case "incompatible": return qsTr("Incompatible")
        case "missing": return qsTr("Not installed")
        case "needs_approval": return qsTr("Needs approval")
        default: return s
        }
    }
    ColumnLayout {
        anchors.fill: parent
        spacing: Theme.sp.sm

        Rectangle {
            Layout.fillWidth: true
            implicitHeight: bannerRow.implicitHeight + 16
            radius: Theme.r.sm
            color: Theme.c.panelAlt
            border.color: Theme.c.warning
            border.width: 1

            RowLayout {
                id: bannerRow
                anchors.fill: parent
                anchors.margins: 8
                spacing: Theme.sp.sm

                Label {
                    text: "⚠"
                    color: Theme.c.warning
                    font.pixelSize: Theme.f.lg
                    Layout.alignment: Qt.AlignTop
                }

                Label {
                    Layout.fillWidth: true
                    text: qsTr("Security notice (PLG-03): process plugins run with your operating system user rights. Install and enable only plugins from authors you trust.")
                    color: Theme.c.textDim
                    font.pixelSize: Theme.f.sm
                    wrapMode: Text.WordWrap
                }
            }
        }

        ListView {
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            spacing: Theme.sp.sm
            model: d.rows
            delegate: Rectangle {
            id: p
            required property var modelData
            width: ListView.view.width
            height: col.implicitHeight + 20
            radius: Theme.r.md
            color: Theme.c.panelAlt
            RowLayout {
                anchors.fill: parent
                anchors.margins: 10
                spacing: Theme.sp.md
                ColumnLayout {
                    id: col
                    Layout.fillWidth: true
                    spacing: 3
                    RowLayout {
                        spacing: Theme.sp.sm
                        Label { text: p.modelData.name || p.modelData.id; font.weight: Font.DemiBold }
                        Label { text: p.modelData.version + "  ·  " + p.modelData.kind; faint: true; font.pixelSize: Theme.f.sm }
                    }
                    StatusPill {
                        symbol: p.modelData.state === "active" ? "✓" : (p.modelData.state === "disabled" ? "○" : "⚠")
                        tone: p.modelData.state === "active" ? Theme.c.ok : (p.modelData.state === "disabled" ? Theme.c.idle : Theme.c.warning)
                        text: d.stateText(p.modelData.state) + (p.modelData.detail ? ": " + p.modelData.detail : "")
                    }
                    Repeater {
                        model: p.modelData.warnings
                        delegate: Label {
                            required property string modelData
                            Layout.fillWidth: true
                            text: "⚠ " + modelData
                            color: Theme.c.warning
                            font.pixelSize: Theme.f.sm
                            wrapMode: Text.WordWrap
                            elide: Text.ElideNone
                        }
                    }
                    Label {
                        Layout.fillWidth: true
                        visible: p.modelData.requested.length > 0
                        text: qsTr("Permissions: %1").arg(p.modelData.requested.join(", "))
                        dim: true
                        font.pixelSize: Theme.f.sm
                        wrapMode: Text.WordWrap
                        elide: Text.ElideNone
                    }
                }
                Toggle {
                    text: qsTr("Enabled")
                    checked: p.modelData.enabled
                    onToggled: (v) => { Backend.setPluginEnabled(p.modelData.id, v); refreshAfterToggle.restart() }
                }
            }
        }
        Label {
            anchors.centerIn: parent
            visible: d.rows.length === 0
            text: qsTr("No plugins in this project")
            faint: true
        }
    }
    }
    footer: [ Btn { text: qsTr("Close"); kind: "primary"; onClicked: d.close() } ]
}
