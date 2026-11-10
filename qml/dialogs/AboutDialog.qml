import QtQuick
import QtQuick.Layouts
import org.orpheus.ui

// About (§18.5): version, licence, third-party notices incl. the Qt LGPL notice.
Sheet {
    id: d
    title: qsTr("About Orpheus")
    width: 600
    height: 500
    // Active PDF renderer (PDFium, or the poppler fallback — ADR 0010), from sd-app.
    property var renderer: null
    onOpened: Backend.shellRequest("pdfRenderer", "")
    Connections {
        target: Backend
        function onReply(kind, json) { if (kind === "pdfRenderer") d.renderer = JSON.parse(json) }
    }
    ColumnLayout {
        anchors.fill: parent
        spacing: Theme.sp.md
        Label { text: "Orpheus " + Backend.option("version"); font.pixelSize: Theme.f.xxl; font.weight: Font.DemiBold }
        Label {
            Layout.fillWidth: true
            text: qsTr("Open-source stage show controller: cue list, AIMP-like player, screens and presentations.")
            wrapMode: Text.WordWrap
            elide: Text.ElideNone
            dim: true
        }
        Label { text: qsTr("Licence: GNU GPL v3 or later"); }
        Label {
            Layout.fillWidth: true
            text: d.renderer === null ? qsTr("PDF renderer: checking…")
                : d.renderer.found ? qsTr("PDF renderer: %1").arg(d.renderer.detail)
                : qsTr("PDF renderer: not available (%1)").arg(d.renderer.detail)
            wrapMode: Text.WordWrap
            elide: Text.ElideNone
            font.pixelSize: Theme.f.sm
            dim: true
        }
        Divider { Layout.fillWidth: true }
        Label {
            Layout.fillWidth: true
            text: qsTr("This program uses the Qt framework (Qt 6) under the GNU LGPL v3. Qt is dynamically linked; you may replace the Qt libraries with your own build. Qt source code: https://download.qt.io/. Copyright © The Qt Company Ltd. and other contributors.")
            wrapMode: Text.WordWrap
            elide: Text.ElideNone
            font.pixelSize: Theme.f.sm
        }
        Label {
            Layout.fillWidth: true
            text: qsTr("Other components: cxx-qt (MIT/Apache-2.0), FFmpeg (LGPL/GPL, separate process), PDFium (BSD-3-Clause), Symphonia (MPL-2.0), cpal (Apache-2.0). Full list: THIRD_PARTY_NOTICES.md.")
            wrapMode: Text.WordWrap
            elide: Text.ElideNone
            font.pixelSize: Theme.f.sm
            dim: true
        }
        Item { Layout.fillHeight: true }
    }
    footer: [ Btn { text: qsTr("Close"); kind: "primary"; onClicked: d.close() } ]
}
