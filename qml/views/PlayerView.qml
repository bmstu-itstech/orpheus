import QtQuick
import QtQuick.Controls.Basic as C
import QtQuick.Layouts
import org.orpheus.ui

// AIMP-like player (§11.3–11.4, §17.3): now playing + seek bar, transport, playlist mode
// (AUD-20), stop after current (AUD-21), playlist tabs, item table (AUD-12), live filter
// (AUD-13), queue panel (AUD-14). Edits go through playlist/player commands.
Rectangle {
    id: pv
    property var st: ({})
    property DragGhost ghost
    property bool editable: true
    property var status: ({})
    readonly property var player: st.player || null
    readonly property string pid: player ? player.id : ""
    color: Theme.c.panel

    function send(o) { Backend.send(JSON.stringify(o)) }
    function fmt(us) {
        if (us === undefined || us === null || us < 0) return "--:--"
        const s = Math.floor(us / 1e6)
        return Math.floor(s / 60) + ":" + String(s % 60).padStart(2, "0")
    }

    Rows { id: playlists; source: "playlists" }
    Rows { id: items; source: "playlistItems" }
    Rows { id: queue; source: "queue" }
    Timer {
        interval: 100
        running: pv.visible && pv.pid !== ""
        repeat: true
        onTriggered: pv.status = JSON.parse(Backend.playerStatus(pv.pid))
    }

    C.Menu {
        id: itemMenu
        property string uid: ""
        C.MenuItem { text: qsTr("Play"); onTriggered: pv.send({ kind: "player.play", target: pv.pid, playlist: null, item: itemMenu.uid }) }
        C.MenuItem { text: qsTr("Play next"); onTriggered: pv.send({ kind: "player.queue.add", target: pv.pid, item: itemMenu.uid, next: true }) }
        C.MenuItem { text: qsTr("Add to queue"); onTriggered: pv.send({ kind: "player.queue.add", target: pv.pid, item: itemMenu.uid, next: false }) }
        C.MenuSeparator { }
        C.MenuItem {
            text: qsTr("Remove from playlist")
            enabled: pv.editable
            onTriggered: pv.send({ kind: "playlist.items.remove", player: pv.pid, playlist: pv.player.playlist, ids: [itemMenu.uid] })
        }
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        // ── now playing / transport ──
        Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: 104
            color: Theme.c.panelAlt
            ColumnLayout {
                anchors.fill: parent
                anchors.margins: Theme.sp.md
                spacing: Theme.sp.sm
                RowLayout {
                    Layout.fillWidth: true
                    spacing: Theme.sp.sm
                    Btn { icon: "⏮"; implicitWidth: 40; tip: qsTr("Previous"); onClicked: pv.send({ kind: "player.prev", target: pv.pid, mode: null }) }
                    Btn {
                        implicitWidth: 52; implicitHeight: 40
                        kind: "go"
                        icon: pv.player && pv.player.playing ? "⏸" : "▶"
                        fontSize: Theme.f.lg
                        tip: qsTr("Play / pause")
                        onClicked: {
                            if (pv.player && pv.player.playing) pv.send({ kind: "player.pause", target: pv.pid, fade_us: null })
                            else if (pv.status.state === "paused") pv.send({ kind: "player.resume", target: pv.pid })
                            else pv.send({ kind: "player.play", target: pv.pid, playlist: null, item: null })
                        }
                    }
                    Btn { icon: "■"; implicitWidth: 40; tip: qsTr("Stop with fade"); onClicked: pv.send({ kind: "player.stop", target: pv.pid, fade_us: null }) }
                    Btn { icon: "⏭"; implicitWidth: 40; tip: qsTr("Next"); onClicked: pv.send({ kind: "player.next", target: pv.pid, mode: null }) }
                    ColumnLayout {
                        Layout.fillWidth: true
                        Layout.leftMargin: Theme.sp.md
                        spacing: 0
                        Label {
                            Layout.fillWidth: true
                            text: pv.player && pv.player.title !== "" ? pv.player.title : qsTr("Nothing playing")
                            font.pixelSize: Theme.f.xl
                            font.weight: Font.Medium
                            color: pv.player && pv.player.title !== "" ? Theme.c.text : Theme.c.textFaint
                        }
                        Label {
                            text: pv.player ? pv.player.name + " · " + Labels.playlistMode(pv.player.mode) : ""
                            font.pixelSize: Theme.f.sm
                            dim: true
                        }
                    }
                    Select {
                        implicitWidth: 170
                        value: pv.player && pv.player.mode ? pv.player.mode : "sequential"
                        model: [
                            { value: "sequential", text: qsTr("Sequential") },
                            { value: "repeat_one", text: qsTr("Repeat track") },
                            { value: "repeat_all", text: qsTr("Repeat playlist") },
                            { value: "shuffle", text: qsTr("Shuffle") }
                        ]
                        onPicked: (v) => pv.send({ kind: "player.mode", target: pv.pid, playlist: null, mode: v })
                    }
                    Toggle {
                        text: qsTr("Stop after current")
                        checked: !!pv.status.stop_after_current
                        onToggled: (v) => pv.send({ kind: "player.stop_after_current", target: pv.pid, enabled: v })
                    }
                }
                RowLayout {
                    Layout.fillWidth: true
                    spacing: Theme.sp.sm
                    Label { text: pv.fmt(pv.status.position_us); font.family: Theme.f.mono; font.pixelSize: Theme.f.sm; dim: true }
                    Item {
                        id: seek
                        Layout.fillWidth: true
                        Layout.preferredHeight: 18
                        readonly property real frac: pv.status.duration_us > 0 ? Math.min(1, pv.status.position_us / pv.status.duration_us) : 0
                        Rectangle { anchors.verticalCenter: parent.verticalCenter; width: parent.width; height: 6; radius: 3; color: Theme.c.bg }
                        Rectangle { anchors.verticalCenter: parent.verticalCenter; width: parent.width * seek.frac; height: 6; radius: 3; color: Theme.c.accent }
                        Rectangle {
                            x: parent.width * seek.frac - 6; anchors.verticalCenter: parent.verticalCenter
                            width: 12; height: 12; radius: 6; color: Theme.c.text
                            visible: pv.status.duration_us > 0
                        }
                        MouseArea {
                            anchors.fill: parent
                            cursorShape: Qt.PointingHandCursor
                            onClicked: (e) => {
                                if (pv.status.duration_us > 0)
                                    pv.send({ kind: "player.seek", target: pv.pid, position_us: Math.round(pv.status.duration_us * e.x / width) })
                            }
                        }
                    }
                    Label { text: pv.fmt(pv.status.duration_us); font.family: Theme.f.mono; font.pixelSize: Theme.f.sm; dim: true }
                }
            }
        }

        // ── playlist tabs + filter ──
        RowLayout {
            Layout.fillWidth: true
            Layout.leftMargin: Theme.sp.sm
            Layout.rightMargin: Theme.sp.md
            spacing: Theme.sp.sm
            Repeater {
                model: playlists.model
                delegate: Btn {
                    required property string uid
                    required property string name
                    required property int count
                    required property bool current
                    kind: "ghost"
                    checked: current
                    text: name + "  " + count
                    onClicked: Backend.setView("playlist", uid)
                }
            }
            Item { Layout.fillWidth: true }
            SearchField {
                Layout.preferredWidth: 220
                placeholderText: qsTr("Filter playlist")
                onTextChanged: Backend.setView("playlistFilter", text)
            }
        }
        Divider { Layout.fillWidth: true }

        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 0
            // ── items ──
            ColumnLayout {
                Layout.fillWidth: true
                Layout.fillHeight: true
                spacing: 0
                Rectangle {
                    Layout.fillWidth: true
                    Layout.preferredHeight: 26
                    color: Theme.c.panelAlt
                    RowLayout {
                        anchors.fill: parent
                        anchors.leftMargin: Theme.sp.md
                        anchors.rightMargin: Theme.sp.md
                        spacing: Theme.sp.sm
                        component H: Label { font.pixelSize: Theme.f.xs; font.weight: Font.DemiBold; faint: true }
                        H { Layout.preferredWidth: 34; text: "№" }
                        H { Layout.fillWidth: true; text: qsTr("TITLE") }
                        H { Layout.preferredWidth: 160; text: qsTr("ARTIST") }
                        H { Layout.preferredWidth: 64; text: qsTr("TIME"); horizontalAlignment: Text.AlignRight }
                        H { Layout.preferredWidth: 52; text: qsTr("GAIN"); horizontalAlignment: Text.AlignRight }
                        H { Layout.preferredWidth: 70; text: qsTr("STATUS") }
                        H { Layout.preferredWidth: 30; text: "Q" }
                    }
                }
                ListView {
                    id: itemList
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    clip: true
                    model: items.model
                    boundsBehavior: Flickable.StopAtBounds
                    C.ScrollBar.vertical: C.ScrollBar { }
                    delegate: Rectangle {
                        id: it
                        required property int index
                        required property string uid
                        required property string title
                        required property string artist
                        required property string duration
                        required property string gain
                        required property string status
                        required property bool current
                        required property bool playing
                        required property int queuePos
                        required property int num
                        width: ListView.view.width
                        height: Theme.s.row
                        color: current ? Theme.c.standby : (ima.containsMouse ? Theme.c.hover : (index % 2 ? Theme.c.panelAlt : "transparent"))
                        RowLayout {
                            anchors.fill: parent
                            anchors.leftMargin: Theme.sp.md
                            anchors.rightMargin: Theme.sp.md
                            spacing: Theme.sp.sm
                            Label { Layout.preferredWidth: 34; text: it.playing ? "▶" : String(it.num); color: it.playing ? Theme.c.running : Theme.c.textDim; font.family: Theme.f.mono; font.pixelSize: Theme.f.sm }
                            Label { Layout.fillWidth: true; text: it.title; font.weight: it.current ? Font.DemiBold : Font.Normal }
                            Label { Layout.preferredWidth: 160; text: it.artist; dim: true }
                            Label { Layout.preferredWidth: 64; text: it.duration; font.family: Theme.f.mono; font.pixelSize: Theme.f.sm; horizontalAlignment: Text.AlignRight }
                            Label { Layout.preferredWidth: 52; text: it.gain; dim: true; font.family: Theme.f.mono; font.pixelSize: Theme.f.sm; horizontalAlignment: Text.AlignRight }
                            Label {
                                Layout.preferredWidth: 70
                                text: it.status === "ok" ? "✓ OK" : "⚠ " + qsTr("Missing")
                                color: it.status === "ok" ? Theme.c.ok : Theme.c.error
                                font.pixelSize: Theme.f.sm
                            }
                            Label { Layout.preferredWidth: 30; text: it.queuePos > 0 ? String(it.queuePos) : ""; color: Theme.c.accent; font.weight: Font.DemiBold }
                        }
                        MouseArea {
                            id: ima
                            anchors.fill: parent
                            hoverEnabled: true
                            acceptedButtons: Qt.LeftButton | Qt.RightButton
                            onClicked: (e) => { if (e.button === Qt.RightButton) { itemMenu.uid = it.uid; itemMenu.popup() } }
                            onDoubleClicked: pv.send({ kind: "player.play", target: pv.pid, playlist: null, item: it.uid })
                        }
                    }
                    Label {
                        anchors.centerIn: parent
                        visible: itemList.count === 0
                        text: qsTr("Drag audio from the library or from Finder here")
                        faint: true
                    }
                }
            }
            Divider { vertical: true; Layout.fillHeight: true }
            // ── queue (AUD-14) ──
            ColumnLayout {
                Layout.preferredWidth: 240
                Layout.fillWidth: false
                Layout.fillHeight: true
                spacing: 0
                SectionHeader {
                    title: qsTr("Queue")
                    Btn { kind: "ghost"; text: qsTr("Clear"); fontSize: Theme.f.sm; height: 24; onClicked: pv.send({ kind: "player.queue.clear", target: pv.pid }) }
                }
                ListView {
                    id: ql
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    clip: true
                    model: queue.model
                    delegate: Rectangle {
                        id: q
                        required property int index
                        required property int pos
                        required property string title
                        required property string duration
                        width: ListView.view.width
                        height: Theme.s.row
                        color: qma.containsMouse ? Theme.c.hover : "transparent"
                        RowLayout {
                            anchors.fill: parent
                            anchors.leftMargin: Theme.sp.md
                            anchors.rightMargin: Theme.sp.xs
                            spacing: Theme.sp.xs
                            Label { text: String(q.pos); color: Theme.c.accent; font.weight: Font.DemiBold; Layout.preferredWidth: 18 }
                            Label { text: q.title; Layout.fillWidth: true }
                            Btn { kind: "ghost"; icon: "↑"; implicitWidth: 22; implicitHeight: 22; visible: qma.containsMouse && q.index > 0; onClicked: pv.send({ kind: "player.queue.move", target: pv.pid, from: q.index, to: q.index - 1 }) }
                            Btn { kind: "ghost"; icon: "✕"; implicitWidth: 22; implicitHeight: 22; visible: qma.containsMouse; onClicked: pv.send({ kind: "player.queue.remove", target: pv.pid, index: q.index }) }
                        }
                        MouseArea { id: qma; anchors.fill: parent; hoverEnabled: true; acceptedButtons: Qt.NoButton }
                    }
                    Label {
                        anchors.centerIn: parent
                        width: parent.width - 32
                        visible: ql.count === 0
                        wrapMode: Text.WordWrap
                        elide: Text.ElideNone
                        horizontalAlignment: Text.AlignHCenter
                        text: qsTr("Queue is empty. Right-click a track → “Play next”.")
                        faint: true
                        font.pixelSize: Theme.f.sm
                    }
                }
            }
        }
    }
    DropArea {
        anchors.fill: parent
        anchors.topMargin: 150
        keys: ["asset", "text/uri-list"]
        onDropped: (d) => {
            const pl = pv.player ? pv.player.playlist : ""
            if (d.hasUrls) Backend.importUrls(JSON.stringify(d.urls.map(u => u.toString())), "playlist:" + pv.pid + ":" + pl)
            else if (d.keys.indexOf("asset") >= 0) Backend.addAssetsToPlaylist(JSON.stringify([d.source.payload]), pv.pid, pl)
            d.accept()
        }
    }
}
