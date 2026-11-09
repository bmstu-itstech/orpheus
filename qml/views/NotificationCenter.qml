import QtQuick
import QtQuick.Controls.Basic as C
import QtQuick.Layouts
import org.orpheus.ui

// Notification centre (UI-16): all alerts grouped by level; "clear" keeps critical ones.
Sheet {
    id: nc
    title: qsTr("Notifications")
    width: 620
    height: 520
    Rows { id: alerts; source: "alerts" }
    ListView {
        anchors.fill: parent
        clip: true
        model: alerts.model
        spacing: Theme.sp.sm
        section.property: "level"
        section.delegate: Label {
            required property string section
            text: section === "critical" ? qsTr("Critical") : section === "error" ? qsTr("Errors") : section === "warning" ? qsTr("Warnings") : qsTr("Information")
            font.weight: Font.DemiBold
            dim: true
            height: 26
        }
        delegate: Rectangle {
            id: a
            required property string level
            required property string message
            required property string hint
            required property string source
            required property string time
            width: ListView.view.width
            height: col.implicitHeight + 16
            radius: Theme.r.md
            color: Theme.c.panelAlt
            border.color: a.level === "critical" || a.level === "error" ? Theme.c.error : Theme.c.border
            RowLayout {
                anchors.fill: parent
                anchors.margins: 8
                spacing: Theme.sp.sm
                Label { text: Theme.levelSymbol(a.level); color: Theme.levelColor(a.level); Layout.alignment: Qt.AlignTop }
                ColumnLayout {
                    id: col
                    Layout.fillWidth: true
                    spacing: 2
                    Label { Layout.fillWidth: true; text: a.message; wrapMode: Text.WordWrap; elide: Text.ElideNone }
                    Label { Layout.fillWidth: true; visible: a.hint !== ""; text: "→ " + a.hint; wrapMode: Text.WordWrap; elide: Text.ElideNone; dim: true; font.pixelSize: Theme.f.sm }
                }
                Label { text: (a.source !== "" ? a.source + "  " : "") + a.time; faint: true; font.pixelSize: Theme.f.xs; Layout.alignment: Qt.AlignTop }
            }
        }
        Label { anchors.centerIn: parent; visible: alerts.count === 0; text: qsTr("No notifications"); faint: true }
    }
    footer: [
        Btn { text: qsTr("Clear"); onClicked: Backend.setView("clearAlerts", "") },
        Btn { text: qsTr("Close"); kind: "primary"; onClicked: nc.close() }
    ]
}
