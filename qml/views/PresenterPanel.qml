import QtQuick
import QtQuick.Controls.Basic as C
import QtQuick.Layouts
import org.orpheus.ui

// Presenter View (DOC-20/21/23/24/31): current and next slide, n/total, elapsed + countdown,
// clock, speaker notes (adjustable size), thumbnails with click-to-go, black/white indicator,
// "document under control". Only reads state and sends doc.* commands; the audience output
// shows just the current slide (DOC-24).
Rectangle {
    id: pp
    property var st: ({})
    property bool compact: false
    property int notesSize: 18
    property int countdownMin: 20
    property real startedAt: Date.now()
    property real now: Date.now()
    property var notes: []
    property bool showThumbs: false
    readonly property var doc: st.doc || null
    readonly property string asset: doc ? doc.asset : ""
    readonly property var edition: doc && doc.edition ? doc.edition : ({})
    readonly property var prepJob: (st.jobs || []).find(j => j.id === "presentation:" + asset)
    readonly property string shownAsset: total <= 0 ? "" : (edition.shown ? asset + "@revision:" + edition.shown : asset)
    readonly property string readyAsset: total <= 0 ? "" : (edition.ready ? asset + "@revision:" + edition.ready : asset)
    readonly property int nextPage: edition.next_at_cursor ? page : (page < total ? page + 1 : 0)
    property string sourceUrl: ""
    readonly property int page: doc ? doc.page : 0
    readonly property int total: doc ? doc.total : 0
    color: Theme.c.panel

    function send(kind, extra) {
        const o = Object.assign({ kind: kind, target: "presenter" }, extra || {})
        Backend.send(JSON.stringify(o))
    }
    function hms(ms) {
        const neg = ms < 0
        const s = Math.floor(Math.abs(ms) / 1000)
        const t = Math.floor(s / 3600) > 0
            ? Math.floor(s / 3600) + ":" + String(Math.floor(s / 60) % 60).padStart(2, "0") + ":" + String(s % 60).padStart(2, "0")
            : String(Math.floor(s / 60)).padStart(2, "0") + ":" + String(s % 60).padStart(2, "0")
        return (neg ? "−" : "") + t
    }
    onShownAssetChanged: { notes = []; sourceUrl = ""; if (shownAsset !== "") Backend.request("docSummary", shownAsset) }
    Component.onCompleted: if (shownAsset !== "") Backend.request("docSummary", shownAsset)
    Connections {
        target: Backend
        function onReply(kind, json) {
            if (kind !== "docSummary") return
            const v = JSON.parse(json)
            if (!v || v.handle !== pp.shownAsset) return
            pp.notes = v.notes || []
            pp.sourceUrl = v.sourceUrl || ""
        }
    }
    Timer { interval: 500; running: pp.visible; repeat: true; onTriggered: pp.now = Date.now() }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: pp.compact ? Theme.sp.sm : Theme.sp.lg
        spacing: Theme.sp.md

        // header: document under control (DOC-31), n/total, black indicator
        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.sp.sm
            Label {
                Layout.fillWidth: true
                text: pp.doc ? qsTr("Under control: %1").arg(pp.doc.assetName || "—") : qsTr("No document under control")
                font.pixelSize: pp.compact ? Theme.f.sm : Theme.f.lg
                dim: !pp.doc
            }
            StatusPill {
                visible: pp.doc && (pp.doc.black || pp.doc.white)
                symbol: "■"
                text: pp.doc && pp.doc.white ? qsTr("WHITE SCREEN") : qsTr("BLACK SCREEN")
                tone: Theme.c.warning
            }
            Label {
                text: pp.total > 0 ? pp.page + " / " + pp.total : ""
                font.pixelSize: pp.compact ? Theme.f.lg : Theme.f.xxl
                font.weight: Font.DemiBold
                font.family: Theme.f.mono
            }
        }

        Flow {
            visible: !!pp.doc && !!pp.doc.presentation
            Layout.fillWidth: true
            Layout.preferredHeight: childrenRect.height
            spacing: Theme.sp.xs
            C.BusyIndicator { visible: !!pp.prepJob; running: visible; width: Theme.s.control; height: width }
            Label { visible: !!pp.prepJob; text: pp.prepJob ? Math.round(pp.prepJob.progress*100) + "%" : "" }
            Btn { text: qsTr("Open file"); tip: pp.sourceUrl; enabled: !!pp.sourceUrl; onClicked: Qt.openUrlExternally(pp.sourceUrl) }
            Btn { text: pp.edition.loading ? qsTr("Refreshing…") : qsTr("Refresh from file"); enabled: pp.total > 0 && !pp.edition.loading; onClicked: pp.send("doc.reload") }
            Btn { visible: pp.shownAsset !== pp.readyAsset; text: qsTr("Show updated slide"); onClicked: pp.send("doc.goto", { page: pp.page }) }
        }

        // slides
        GridLayout {
            columns: pp.compact ? 1 : 2
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.minimumHeight: pp.compact ? 120 : 260
            rowSpacing: Theme.sp.xs
            columnSpacing: Theme.sp.md
            visible: !pp.showThumbs
            SlideView {
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.preferredWidth: 55
                Layout.preferredHeight: 1
                asset: pp.shownAsset
                page: pp.edition.shown_page || pp.page
                black: pp.doc ? pp.doc.black : false
                caption: qsTr("NOW")
            }
            SlideView {
                visible: !pp.compact || (pp.page > 0 && pp.nextPage > 0)
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.preferredWidth: 45
                Layout.preferredHeight: 1
                asset: pp.readyAsset
                page: pp.nextPage
                caption: qsTr("NEXT")
            }
        }
        GridView {
            id: thumbs
            visible: pp.showThumbs
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            cellWidth: 200
            cellHeight: 130
            model: pp.total
            delegate: Item {
                id: th
                required property int index
                width: 200; height: 130
                SlideView {
                    anchors.fill: parent
                    anchors.margins: 6
                    asset: pp.readyAsset
                    page: th.index + 1
                    px: 320
                    caption: String(th.index + 1)
                    border.color: th.index + 1 === pp.page ? Theme.c.accent : Theme.c.border
                    border.width: th.index + 1 === pp.page ? 2 : 1
                }
                MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: pp.send("doc.goto", { page: th.index + 1 }) }
            }
        }

        // controls + timers
        RowLayout {
            enabled: pp.asset !== ""
            Layout.fillWidth: true
            spacing: Theme.sp.sm
            Btn { icon: "◀"; text: pp.compact ? "" : qsTr("Back"); implicitHeight: 44; onClicked: pp.send("doc.prev") }
            Btn { icon: "▶"; text: pp.compact ? "" : qsTr("Next"); kind: "primary"; implicitHeight: 44; implicitWidth: pp.compact ? 56 : 120; onClicked: pp.send("doc.next") }
            Btn { text: qsTr("Black"); icon: "■"; checked: pp.doc ? pp.doc.black : false; implicitHeight: 44; onClicked: pp.send("doc.black", { on: null }) }
            Btn { visible: !pp.compact; text: qsTr("White"); icon: "□"; checked: pp.doc ? pp.doc.white : false; implicitHeight: 44; onClicked: pp.send("doc.white", { on: null }) }
            Btn { visible: !pp.compact; text: qsTr("Slides"); icon: "▦"; checked: pp.showThumbs; implicitHeight: 44; onClicked: pp.showThumbs = !pp.showThumbs }
            Item { Layout.fillWidth: true }
            ColumnLayout {
                visible: !pp.compact
                spacing: 0
                Label { text: qsTr("ELAPSED"); font.pixelSize: Theme.f.xs; faint: true; Layout.alignment: Qt.AlignRight }
                Label { text: pp.hms(pp.now - pp.startedAt); font.pixelSize: Theme.f.xxl; font.family: Theme.f.mono; Layout.alignment: Qt.AlignRight }
            }
            ColumnLayout {
                visible: !pp.compact
                Layout.leftMargin: Theme.sp.xl
                spacing: 0
                Label { text: qsTr("REMAINING (%1 min)").arg(pp.countdownMin); font.pixelSize: Theme.f.xs; faint: true; Layout.alignment: Qt.AlignRight }
                Label {
                    readonly property real remain: pp.countdownMin * 60000 - (pp.now - pp.startedAt)
                    text: pp.hms(remain)
                    font.pixelSize: Theme.f.xxl
                    font.family: Theme.f.mono
                    color: remain < 0 ? Theme.c.error : (remain < 120000 ? Theme.c.warning : Theme.c.text)
                    Layout.alignment: Qt.AlignRight
                }
            }
            ColumnLayout {
                visible: !pp.compact
                Layout.leftMargin: Theme.sp.xl
                Layout.rightMargin: Theme.sp.md
                spacing: 0
                Label { text: qsTr("CLOCK"); font.pixelSize: Theme.f.xs; faint: true; Layout.alignment: Qt.AlignRight }
                Label { text: Qt.formatTime(new Date(pp.now), "hh:mm"); font.pixelSize: Theme.f.xxl; font.family: Theme.f.mono; Layout.alignment: Qt.AlignRight }
            }
            ColumnLayout {
                visible: !pp.compact
                spacing: 2
                Btn { text: qsTr("Reset"); fontSize: Theme.f.xs; implicitHeight: 22; onClicked: pp.startedAt = Date.now() }
                Row {
                    spacing: 2
                    Btn { text: "−5"; fontSize: Theme.f.xs; implicitHeight: 22; onClicked: pp.countdownMin = Math.max(5, pp.countdownMin - 5) }
                    Btn { text: "+5"; fontSize: Theme.f.xs; implicitHeight: 22; onClicked: pp.countdownMin += 5 }
                }
            }
        }

        // notes (DOC-21)
        Rectangle {
            visible: !pp.compact
            Layout.fillWidth: true
            Layout.preferredHeight: 170
            radius: Theme.r.md
            color: Theme.c.bg
            border.color: Theme.c.border
            RowLayout {
                anchors.fill: parent
                anchors.margins: Theme.sp.md
                C.ScrollView {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    clip: true
                    Text {
                        width: parent.width
                        readonly property string note: pp.notes[(pp.edition.shown_page || pp.page) - 1] || ""
                        text: note || qsTr("No speaker notes for this slide")
                        color: note ? Theme.c.text : Theme.c.textFaint
                        font.pixelSize: pp.notesSize
                        wrapMode: Text.WordWrap
                    }
                }
                ColumnLayout {
                    Layout.alignment: Qt.AlignTop
                    Btn { text: "A+"; implicitWidth: 36; onClicked: pp.notesSize = Math.min(48, pp.notesSize + 2) }
                    Btn { text: "A−"; implicitWidth: 36; onClicked: pp.notesSize = Math.max(10, pp.notesSize - 2) }
                }
            }
        }
    }
}
