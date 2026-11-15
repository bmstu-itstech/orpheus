import QtQuick
import QtQuick.Controls.Basic as C
import QtQuick.Layouts
import org.orpheus.ui
import "../menu"

// AIMP-like player (§11.3–11.4, §17.3): now playing + seek bar, transport, playlist mode
// (AUD-20), stop after current (AUD-21), playlist tabs, item table (AUD-12), live filter
// (AUD-13), queue panel (AUD-14). Edits go through playlist/player commands.
Rectangle {
    id: pv
    property var st: ({})
    property DragGhost ghost
    property bool editable: true
    property var status: ({})
    property int dragSrcIndex: -1
    property int dragTargetIndex: -1
    property string dragItemUid: ""
    property bool isDraggingTrack: false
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
    Rows { id: buses; source: "buses" }
    property string coverUrl: ""
    property string lastCoverItem: ""
    Timer {
        interval: 100
        running: pv.visible && pv.pid !== ""
        repeat: true
        onTriggered: {
            pv.status = JSON.parse(Backend.playerStatus(pv.pid))
            const curItem = pv.status.item || ""
            if (curItem !== pv.lastCoverItem) {
                pv.lastCoverItem = curItem
                pv.coverUrl = Backend.trackCover(pv.pid)
            }
        }
    }

    C.Dialog {
        id: renameDialog
        title: qsTr("Rename Playlist")
        property string playlistId: ""
        anchors.centerIn: parent
        modal: true
        standardButtons: C.Dialog.Ok | C.Dialog.Cancel
        contentItem: ColumnLayout {
            spacing: Theme.sp.sm
            Label { text: qsTr("New playlist name:") }
            Field {
                id: renameField
                Layout.preferredWidth: 260
                onAccepted: renameDialog.accept()
            }
        }
        onAccepted: {
            if (renameField.text.trim() !== "") {
                Backend.renamePlaylist(pv.pid, playlistId, renameField.text.trim())
            }
        }
    }

    AppMenu {
        id: tabMenu
        property string playlistId: ""
        property string playlistName: ""
        AppMenuItem {
            text: qsTr("Rename playlist…")
            enabled: pv.editable
            onTriggered: {
                renameDialog.playlistId = tabMenu.playlistId
                renameField.text = tabMenu.playlistName
                renameDialog.open()
                renameField.forceActiveFocus()
            }
        }
        AppMenuItem {
            text: qsTr("Duplicate playlist")
            enabled: pv.editable
            onTriggered: Backend.duplicatePlaylist(pv.pid, tabMenu.playlistId)
        }
        AppMenuItem {
            text: qsTr("Clear playlist")
            enabled: pv.editable
            onTriggered: {
                const ids = []
                for (let i = 0; i < items.model.length; ++i) ids.push(items.model[i].id)
                if (ids.length > 0) {
                    pv.send({ kind: "playlist.items.remove", player: pv.pid, playlist: tabMenu.playlistId, ids: ids })
                }
            }
        }
        AppMenuSeparator { }
        AppMenuItem {
            text: qsTr("Delete playlist")
            enabled: pv.editable && playlists.model.length > 1
            onTriggered: Backend.removePlaylist(pv.pid, tabMenu.playlistId)
        }
    }

    AppMenu {
        id: itemMenu
        property string uid: ""
        property int itemIndex: 0
        AppMenuItem { text: qsTr("Play"); onTriggered: pv.send({ kind: "player.play", target: pv.pid, playlist: null, item: itemMenu.uid }) }
        AppMenuItem { text: qsTr("Play next"); onTriggered: pv.send({ kind: "player.queue.add", target: pv.pid, item: itemMenu.uid, next: true }) }
        AppMenuItem { text: qsTr("Add to queue"); onTriggered: pv.send({ kind: "player.queue.add", target: pv.pid, item: itemMenu.uid, next: false }) }
        AppMenuSeparator { }
        AppMenuItem {
            text: qsTr("Move up")
            enabled: pv.editable && itemMenu.itemIndex > 0
            onTriggered: Backend.movePlaylistItem(pv.pid, pv.player.playlist, itemMenu.uid, itemMenu.itemIndex - 1)
        }
        AppMenuItem {
            text: qsTr("Move down")
            enabled: pv.editable && itemMenu.itemIndex < itemList.count - 1
            onTriggered: Backend.movePlaylistItem(pv.pid, pv.player.playlist, itemMenu.uid, itemMenu.itemIndex + 2)
        }
        AppMenuItem {
            text: qsTr("Move to top")
            enabled: pv.editable && itemMenu.itemIndex > 0
            onTriggered: Backend.movePlaylistItem(pv.pid, pv.player.playlist, itemMenu.uid, 0)
        }
        AppMenuItem {
            text: qsTr("Move to bottom")
            enabled: pv.editable && itemMenu.itemIndex < itemList.count - 1
            onTriggered: Backend.movePlaylistItem(pv.pid, pv.player.playlist, itemMenu.uid, itemList.count)
        }
        AppMenuSeparator { }
        AppMenuItem {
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

                    // Album Cover Art (AUD-05)
                    Rectangle {
                        implicitWidth: 44
                        implicitHeight: 44
                        radius: 6
                        color: Theme.c.bg
                        border.color: Theme.c.border
                        border.width: 1
                        clip: true

                        Image {
                            id: coverImg
                            anchors.fill: parent
                            fillMode: Image.PreserveAspectCrop
                            source: pv.coverUrl
                            visible: pv.coverUrl !== ""
                        }

                        Label {
                            anchors.centerIn: parent
                            text: "🎵"
                            font.pixelSize: 22
                            visible: !coverImg.visible
                            dim: true
                        }
                    }

                    ColumnLayout {
                        Layout.fillWidth: true
                        Layout.leftMargin: Theme.sp.xs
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
                    Label {
                        text: qsTr("Bus:")
                        font.pixelSize: Theme.f.sm
                        dim: true
                    }
                    Select {
                        implicitWidth: 110
                        value: pv.player && pv.player.bus ? pv.player.bus : "Music"
                        model: {
                            const out = []
                            if (buses.model) {
                                for (let i = 0; i < buses.model.length; ++i) {
                                    const b = buses.model[i]
                                    if (b && b.name && b.name !== "Master") {
                                        out.push({ value: b.name, text: b.name })
                                    }
                                }
                            }
                            return out.length > 0 ? out : [
                                { value: "Music", text: qsTr("Music") },
                                { value: "Speech", text: qsTr("Speech") },
                                { value: "SFX", text: qsTr("SFX") }
                            ]
                        }
                        onPicked: (v) => Backend.setPlayerBus(pv.pid, v)
                    }
                    Btn {
                        implicitHeight: 32
                        text: "EQ"
                        fontSize: Theme.f.sm
                        tip: qsTr("Equalizer (10 bands)")
                        onClicked: {
                            const b = pv.player && pv.player.bus ? pv.player.bus : "Music"
                            win.openEqualizer(b, b)
                        }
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
            spacing: Theme.sp.xs

            Repeater {
                model: playlists.model
                delegate: RowLayout {
                    id: tabDelegate
                    required property string uid
                    required property string name
                    required property int count
                    required property bool current
                    spacing: 0
                    Rectangle {
                        height: 28
                        radius: Theme.r.sm
                        color: tabDelegate.current ? Theme.c.accentDim : (tma.containsMouse ? Theme.c.hover : "transparent")
                        border.color: tabDelegate.current ? Theme.c.borderStrong : "transparent"
                        implicitWidth: tabLabel.implicitWidth + (playlists.model.length > 1 && (tabDelegate.current || tma.containsMouse) ? 36 : 22)

                        RowLayout {
                            anchors.fill: parent
                            anchors.leftMargin: 8
                            anchors.rightMargin: 6
                            spacing: 4
                            Label {
                                id: tabLabel
                                text: tabDelegate.name + " (" + tabDelegate.count + ")"
                                font.pixelSize: Theme.f.sm
                                font.weight: tabDelegate.current ? Font.DemiBold : Font.Normal
                                color: tabDelegate.current ? Theme.c.text : Theme.c.textDim
                            }
                            Btn {
                                implicitWidth: 16; implicitHeight: 16
                                visible: playlists.model.length > 1 && (tabDelegate.current || tma.containsMouse)
                                text: "×"
                                fontSize: Theme.f.xs
                                kind: "ghost"
                                tip: qsTr("Close playlist")
                                onClicked: Backend.removePlaylist(pv.pid, tabDelegate.uid)
                            }
                        }

                        MouseArea {
                            id: tma
                            anchors.fill: parent
                            hoverEnabled: true
                            acceptedButtons: Qt.LeftButton | Qt.RightButton
                            onClicked: (e) => {
                                if (e.button === Qt.RightButton) {
                                    tabMenu.playlistId = tabDelegate.uid
                                    tabMenu.playlistName = tabDelegate.name
                                    tabMenu.popup()
                                } else {
                                    Backend.setView("playlist", tabDelegate.uid)
                                }
                            }
                        }
                    }
                }
            }

            Btn {
                implicitWidth: 26; implicitHeight: 26
                text: "+"
                fontSize: Theme.f.md
                kind: "ghost"
                tip: qsTr("New playlist")
                onClicked: Backend.createPlaylist(pv.pid, qsTr("Playlist %1").arg(playlists.model.length + 1))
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
                    interactive: !pv.isDraggingTrack
                    model: items.model
                    boundsBehavior: Flickable.StopAtBounds
                    C.ScrollBar.vertical: C.ScrollBar { }
                    delegate: ColumnLayout {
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
                        required property string folder
                        required property bool showFolderHeader
                        required property int folderTrackCount
                        required property string folderDuration

                        width: ListView.view.width
                        spacing: 0

                        // AIMP-style folder divider ribbon
                        Rectangle {
                            visible: !!it.showFolderHeader
                            Layout.fillWidth: true
                            Layout.preferredHeight: 30
                            color: Theme.c.bg
                            border.color: Theme.c.border
                            border.width: 1

                            RowLayout {
                                anchors.fill: parent
                                anchors.leftMargin: Theme.sp.md
                                anchors.rightMargin: Theme.sp.md
                                spacing: Theme.sp.sm

                                Label {
                                    text: "📁 " + it.folder
                                    font.weight: Font.DemiBold
                                    font.pixelSize: Theme.f.sm
                                    color: Theme.c.accent
                                }
                                Rectangle {
                                    Layout.fillWidth: true
                                    height: 1
                                    color: Theme.c.borderStrong
                                    opacity: 0.5
                                }
                                Label {
                                    text: it.folderTrackCount + " " + qsTr("tracks") + " · " + it.folderDuration
                                    font.pixelSize: Theme.f.xs
                                    font.family: Theme.f.mono
                                    dim: true
                                }
                            }
                        }

                        // Track row
                        Rectangle {
                            id: trackRow
                            Layout.fillWidth: true
                            Layout.preferredHeight: Theme.s.row
                            color: (pv.isDraggingTrack && it.index === pv.dragSrcIndex)
                                   ? Theme.c.accentDim
                                   : (it.current ? Theme.c.standby : (ima.containsMouse ? Theme.c.hover : (it.index % 2 ? Theme.c.panelAlt : "transparent")))
                            opacity: (pv.isDraggingTrack && it.index === pv.dragSrcIndex) ? 0.35 : 1.0

                            transform: Translate {
                                y: {
                                    if (!pv.isDraggingTrack || it.index === pv.dragSrcIndex) return 0
                                    const rowH = 28
                                    if (pv.dragSrcIndex < pv.dragTargetIndex) {
                                        if (it.index > pv.dragSrcIndex && it.index <= pv.dragTargetIndex) return -rowH
                                    } else if (pv.dragSrcIndex > pv.dragTargetIndex) {
                                        if (it.index >= pv.dragTargetIndex && it.index < pv.dragSrcIndex) return rowH
                                    }
                                    return 0
                                }
                                Behavior on y {
                                    NumberAnimation { duration: 160; easing.type: Easing.OutCubic }
                                }
                            }

                            // AIMP-style insertion indicator bar showing where the dropped item will land
                            Rectangle {
                                anchors.left: parent.left
                                anchors.right: parent.right
                                anchors.top: (pv.dragSrcIndex > pv.dragTargetIndex) ? parent.top : undefined
                                anchors.bottom: (pv.dragSrcIndex < pv.dragTargetIndex) ? parent.bottom : undefined
                                height: 3
                                color: Theme.c.accent
                                radius: 1.5
                                z: 30
                                visible: pv.isDraggingTrack && it.index === pv.dragTargetIndex && it.index !== pv.dragSrcIndex
                            }

                            RowLayout {
                                anchors.fill: parent
                                anchors.leftMargin: Theme.sp.md
                                anchors.rightMargin: Theme.sp.md
                                spacing: Theme.sp.sm

                                // Track number / playing indicator
                                Item {
                                    Layout.preferredWidth: 28
                                    Layout.preferredHeight: 20

                                    Label {
                                        anchors.centerIn: parent
                                        text: it.playing ? "▶" : String(it.num)
                                        color: it.playing ? Theme.c.running : Theme.c.textDim
                                        font.family: Theme.f.mono
                                        font.pixelSize: Theme.f.sm
                                    }
                                }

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
                                property real startX: 0
                                property real startY: 0
                                property bool dragging: false
                                onPressed: (e) => {
                                    startX = e.x
                                    startY = e.y
                                    dragging = false
                                }
                                onPositionChanged: (e) => {
                                    if (!pressed || !pv.ghost || !pv.editable) return
                                    const dist = Math.hypot(e.x - startX, e.y - startY)
                                    if (!dragging && dist > 5) {
                                        dragging = true
                                        pv.isDraggingTrack = true
                                        pv.dragSrcIndex = it.index
                                        pv.dragTargetIndex = it.index
                                        pv.dragItemUid = it.uid
                                        pv.ghost.start(ima, e.x, e.y, "playlistItem", it.uid, it.title)
                                    }
                                    if (dragging) {
                                        const p = mapToItem(pv.ghost.parent, e.x, e.y)
                                        pv.ghost.x = p.x - 10
                                        pv.ghost.y = p.y - 14

                                        const ptInList = mapToItem(itemList, e.x, e.y)
                                        const targetY = ptInList.y + itemList.contentY
                                        let target = itemList.indexAt(10, targetY)
                                        if (target < 0) {
                                            if (targetY <= 0) target = 0
                                            else target = Math.min(itemList.count - 1, Math.max(0, Math.floor(targetY / Theme.s.row)))
                                        }
                                        if (target >= 0 && target < itemList.count && target !== pv.dragTargetIndex) {
                                            pv.dragTargetIndex = target
                                        }
                                    }
                                }
                                onReleased: {
                                    if (dragging) {
                                        const fromIdx = pv.dragSrcIndex
                                        const toIdx = pv.dragTargetIndex
                                        const uid = pv.dragItemUid
                                        dragging = false
                                        pv.isDraggingTrack = false
                                        pv.dragSrcIndex = -1
                                        pv.dragTargetIndex = -1
                                        pv.dragItemUid = ""
                                        if (pv.ghost) pv.ghost.finish()
                                        if (fromIdx >= 0 && toIdx >= 0 && fromIdx !== toIdx) {
                                            const destIdx = (fromIdx < toIdx) ? (toIdx + 1) : toIdx
                                            Backend.movePlaylistItem(pv.pid, pv.player.playlist, uid, destIdx)
                                        }
                                    }
                                }
                                onClicked: (e) => {
                                    if (dragging) return
                                    if (e.button === Qt.RightButton) {
                                        itemMenu.uid = it.uid
                                        itemMenu.itemIndex = it.index
                                        itemMenu.popup()
                                    }
                                }
                                onDoubleClicked: if (!dragging) pv.send({ kind: "player.play", target: pv.pid, playlist: null, item: it.uid })
                            }

                            DropArea {
                                anchors.fill: parent
                                keys: ["playlistItem"]
                                onDropped: (d) => {
                                    if (d.keys.indexOf("playlistItem") >= 0 && d.source.payload !== it.uid) {
                                        Backend.movePlaylistItem(pv.pid, pv.player.playlist, d.source.payload, it.index)
                                    }
                                    d.accept()
                                }
                            }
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
        keys: ["asset", "folder", "text/uri-list"]
        onDropped: (d) => {
            const pl = pv.player ? pv.player.playlist : ""
            if (d.hasUrls) Backend.importUrls(JSON.stringify(d.urls.map(u => u.toString())), "playlist:" + pv.pid + ":" + pl)
            else if (d.keys.indexOf("asset") >= 0) Backend.addAssetsToPlaylist(JSON.stringify([d.source.payload]), pv.pid, pl)
            else if (d.keys.indexOf("folder") >= 0) Backend.importUrls(JSON.stringify(["file://" + d.source.payload]), "playlist:" + pv.pid + ":" + pl)
            d.accept()
        }
    }
}
