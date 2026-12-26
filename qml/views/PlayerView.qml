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
    // Reorder by dragging a row (AIMP-style): the row follows the pointer, the rows between
    // its old place and the gap slide aside. `dragGap` is the insertion gap among the visible
    // rows (0…count); the drop is translated to the real playlist index via the `num` role,
    // so it also works with a filter or folder headers.
    property int dragSrcIndex: -1
    property int dragGap: -1
    property string dragItemUid: ""
    property bool isDraggingTrack: false
    // Visual drag state; outlives the pointer until the reordered rows arrive (no flicker).
    property bool dragVisual: false
    property real dragRowH: 28
    property real dragDy: 0
    property real dragPressContentY: 0
    property real dragViewY: 0
    readonly property var curPlaylist: {
        playlists.count
        for (let i = 0; i < playlists.count; ++i) if (playlists.get(i).current) return playlists.get(i)
        return null
    }
    readonly property bool reorderable: editable && !!curPlaylist && !curPlaylist.locked
    readonly property string playMode: player ? (status.playlist_modes?.[player.playlist] || player.mode || "sequential") : "sequential"
    readonly property bool byFilename: !!curPlaylist && (curPlaylist.sortMode || "").startsWith("file")
    function dragShift(i) {
        if (!dragVisual || i === dragSrcIndex) return 0
        if (dragGap > dragSrcIndex + 1 && i > dragSrcIndex && i < dragGap) return -dragRowH
        if (dragGap < dragSrcIndex && i >= dragGap && i < dragSrcIndex) return dragRowH
        return 0
    }
    function dragUpdate() {
        const cy = dragViewY + itemList.contentY
        dragDy = cy - dragPressContentY
        const n = itemList.count
        let gap
        const idx = itemList.indexAt(1, cy)
        if (idx < 0) {
            gap = cy < 0 ? 0 : n
        } else {
            const d = itemList.itemAtIndex(idx)
            const mid = d ? d.y + d.height - dragRowH / 2 : 0
            gap = (d && cy >= mid) ? idx + 1 : idx
        }
        dragGap = Math.max(0, Math.min(n, gap))
    }
    function dragClear() {
        dropSettle.stop()
        dragVisual = false
        dragSrcIndex = -1
        dragGap = -1
        dragItemUid = ""
        dragDy = 0
    }
    function dragEnd(commit) {
        const from = dragSrcIndex, gap = dragGap, uid = dragItemUid, n = itemList.count
        isDraggingTrack = false
        if (!commit || from < 0 || gap < 0 || gap === from || gap === from + 1 || !pv.player || n === 0) {
            dragClear()
            return
        }
        // Index in the playlist *before* removal (the core adjusts for the removed item).
        const dest = gap < n ? items.get(gap).num - 1 : items.get(n - 1).num
        dropSettle.restart()
        Backend.movePlaylistItem(pv.pid, pv.player.playlist, uid, dest)
    }
    Timer { id: dropSettle; interval: 600; onTriggered: pv.dragClear() }   // safety net
    // Diagnostics: `--screenshot-view player-drag` freezes a drag of the first row onto the
    // gap before the 4th one; `player-drop` also drops it and logs the order before/after.
    Timer {
        readonly property string shot: Backend.option("screenshotView").split("@")[0]
        interval: 700
        running: shot === "player-drag" || shot === "player-drop"
        onTriggered: {
            const order = () => { const r = []; for (let i = 0; i < items.count; ++i) r.push(items.get(i).title); return r.join(" | ") }
            Backend.log("player-drag: before " + order())
            pv.dragRowH = Theme.s.row
            pv.dragSrcIndex = 0
            pv.dragItemUid = items.get(0).uid
            pv.dragPressContentY = Theme.s.row / 2
            pv.isDraggingTrack = true
            pv.dragVisual = true
            const d3 = itemList.itemAtIndex(3)
            pv.dragViewY = (d3 ? d3.y + d3.height - Theme.s.row * 0.75 : 3 * Theme.s.row) - itemList.contentY
            pv.dragUpdate()
            Backend.log("player-drag: gap " + pv.dragGap)
            if (shot === "player-drop") {
                pv.dragEnd(true)
                logAfter.start()
            }
        }
    }
    Timer {
        id: logAfter
        interval: 400
        onTriggered: { const r = []; for (let i = 0; i < items.count; ++i) r.push(items.get(i).title); Backend.log("player-drag: after " + r.join(" | ")) }
    }
    Connections {
        target: items
        function onItemsChanged() { if (pv.dragVisual && !pv.isDraggingTrack) pv.dragClear() }
    }
    Timer {   // auto-scroll while dragging near the list edges
        interval: 30
        repeat: true
        running: pv.isDraggingTrack
        onTriggered: {
            const edge = 28
            let v = 0
            if (pv.dragViewY < edge) v = -Math.ceil((edge - pv.dragViewY) / 3)
            else if (pv.dragViewY > itemList.height - edge) v = Math.ceil((pv.dragViewY - itemList.height + edge) / 3)
            if (v === 0) return
            const maxY = Math.max(0, itemList.contentHeight - itemList.height)
            const ny = Math.max(0, Math.min(maxY, itemList.contentY + v))
            if (ny !== itemList.contentY) {
                itemList.contentY = ny
                pv.dragUpdate()
            }
        }
    }
    readonly property var player: st.player || null
    // Narrow list: artist and gain columns give way to the title.
    readonly property bool wideList: itemList.width > 620
    readonly property string pid: player ? player.id : ""
    color: Theme.c.panel

    function send(o) { Backend.send(JSON.stringify(o)) }
    Connections {
        target: SystemMedia
        function onRequested(cmd) {
            if (!pv.pid) return
            const state = JSON.parse(Backend.playerStatus(pv.pid)).state
            if (state !== "playing" && state !== "paused") return
            if (cmd === "toggle") cmd = state === "playing" ? "pause" : "play"
            if (cmd === "pause" && state === "playing") pv.send({kind:"player.pause",target:pv.pid,fade_us:0})
            else if (cmd === "play" && state === "paused") pv.send({kind:"player.resume",target:pv.pid})
            else if (cmd === "next" || cmd === "prev") pv.send({kind:"player."+cmd,target:pv.pid,mode:null})
        }
    }
    Timer {
        interval:250; repeat:true; running:Qt.platform.os==="osx"
        property string key:""
        property var meta:({})
        onTriggered:{
            const s=pv.pid?JSON.parse(Backend.playerStatus(pv.pid)):{}
            const active=s.item && (s.state==="playing" || s.state==="paused")
            const k=active?JSON.stringify([pv.pid,s.item]):""
            if(k!==key){meta=active?(JSON.parse(Backend.mediaMetadata(pv.pid,s.item))||{}):{};key=k}
            SystemMedia.update(k,meta.title||"",meta.artist||"",s.state==="playing",(s.position_us||0)/1e6,(s.duration_us||0)/1e6)
        }
    }
    function fmt(us) {
        if (us === undefined || us === null || us < 0) return "--:--"
        const s = Math.floor(us / 1e6)
        return Math.floor(s / 60) + ":" + String(s % 60).padStart(2, "0")
    }

    Rows { id: playlists; source: "playlists" }
    Rows { id: items; source: "playlistItems" }
    readonly property int trackCount:items.count
    Rows { id: queue; source: "queue" }
    readonly property int queueCount: queue.count
    property int queueGap: -1
    property real queueWidth: -1
    property real queuePointerY: 0
    function queueGapAt(source, x, y) {
        const p = source.mapToItem(ql, x, y)
        if (!ql.visible || p.x < 0 || p.x > ql.width || p.y < 0 || p.y > ql.height) return -1
        queuePointerY = p.y
        return Math.max(0, Math.min(ql.count, Math.floor((p.y + ql.contentY - ql.originY) / Theme.s.row + 0.5)))
    }
    Timer {
        interval: 35; repeat: true; running: pv.queueGap >= 0
        onTriggered: {
            const y = pv.queuePointerY
            const dy = y < 22 ? -8 : y > ql.height - 22 ? 8 : 0
            if (dy) {
                ql.contentY = Math.max(ql.originY, Math.min(ql.originY + ql.contentHeight - ql.height, ql.contentY + dy))
                pv.queueGap = pv.queueGapAt(ql, ql.width/2, y)
            }
        }
    }
    Rows { id: buses; source: "buses" }
    property string coverUrl: ""
    property string lastCoverItem: ""
    readonly property string waveKey: status.item && status.state !== "stopped" ? JSON.stringify([pid,status.item]) : ""
    property var bars: []
    property int waveGeneration: 0
    property string waveRequest: ""
    property int waveRetries: 0
    readonly property string scoreKey: visible && (status.highlights || status.entry) && waveKey ?
        JSON.stringify([pid,status.item,status.highlights ? "graphs" : "",status.entry ? "entry" : ""]) : ""
    property var scores: []
    readonly property int entryBin: scores.findIndex(v => v[2] === 1)
    readonly property real entryFraction: entryBin >= 0 ? entryBin/scores.length : 0
    property bool scoring: false
    property int scoreGeneration: 0
    property int scoreRetries: 0
    property string scoreRequest: ""
    onScoreKeyChanged: {
        scores=[]; scoring=!!scoreKey; scoreRetries=0; scoreRequest=""
        scoreDelay.restart()
    }
    Timer {
        id: scoreDelay; interval: pv.scoreKey ? 450 * (1 << pv.scoreRetries) : 0
        onTriggered: if(pv.pid) {
            const args=pv.scoreKey ? JSON.parse(pv.scoreKey) : [pv.pid,""]
            args.push(String(++pv.scoreGeneration))
            pv.scoreRequest=JSON.stringify(args)
            Backend.request("highlights",pv.scoreRequest)
        }
    }
    function requestWave() {
        const key=waveKey ? JSON.parse(waveKey) : [pid,""]
        waveRequest = JSON.stringify([key[0],key[1],String(++waveGeneration)])
        if (pid) Backend.request("waveform",waveRequest)
    }
    onWaveKeyChanged: {
        bars=[]; waveRetries=0
        waveRetry.stop(); requestWave()
    }
    Timer { id: waveRetry; interval: 350 * (1 << pv.waveRetries); onTriggered: if(pv.waveKey) pv.requestWave() }
    Connections {
        target: Backend
        function onReply(kind,json) {
            if(kind==="cover"){
                const r=JSON.parse(json)
                if(r.key===pv.lastCoverItem) pv.coverUrl=r.url
                return
            }
            if(kind==="highlights"){
                const r=JSON.parse(json)
                if(r.key===pv.scoreRequest && pv.scoreKey){
                    if(!r.scores.length && pv.scoreRetries<3){pv.scoreRetries++;scoreDelay.restart()}
                    else {pv.scores=r.scores;pv.scoring=false}
                }
                return
            }
            if (kind !== "waveform" && kind !== "wavePreview") return
            const reply = JSON.parse(json)
            if (reply.key === pv.waveRequest) {
                if (reply.bars.length) pv.bars = reply.bars
                if(kind==="waveform" && pv.waveKey && !reply.bars.length && pv.waveRetries<3) {
                    pv.waveRetries++; waveRetry.restart()
                }
            }
        }
    }
    Timer {
        interval: 100
        running: pv.visible && pv.pid !== ""
        repeat: true
        onTriggered: {
            pv.status = JSON.parse(Backend.playerStatus(pv.pid))
            const curItem = pv.status.item ? JSON.stringify([pv.pid,pv.status.item]) : ""
            if (curItem !== pv.lastCoverItem) {
                pv.lastCoverItem = curItem
                pv.coverUrl=""
                if(curItem) Backend.request("cover",curItem)
            }
        }
    }

    Sheet {
        id: renameDialog
        title: qsTr("Rename Playlist")
        width: 420
        property string playlistId: ""
        function accept() {
            if (renameField.text.trim() !== "")
                Backend.renamePlaylist(pv.pid, playlistId, renameField.text.trim())
            close()
        }
        onOpened: { renameField.forceActiveFocus(); renameField.selectAll() }
        ColumnLayout {
            width: parent.width
            spacing: Theme.sp.sm
            Label { text: qsTr("New playlist name:") }
            Field {
                id: renameField
                Layout.fillWidth: true
                onAccepted: renameDialog.accept()
            }
        }
        footer: [
            Btn { text: qsTr("Cancel"); kind: "ghost"; onClicked: renameDialog.close() },
            Btn { text: qsTr("Rename"); kind: "primary"; enabled: renameField.text.trim() !== ""; onClicked: renameDialog.accept() }
        ]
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
            }
        }
        AppMenuItem {
            text: qsTr("Duplicate playlist")
            enabled: pv.editable
            onTriggered: Backend.duplicatePlaylist(pv.pid, tabMenu.playlistId)
        }
        AppMenuItem {
            // The item rows are those of the current playlist only.
            text: qsTr("Clear playlist")
            enabled: pv.editable && !!pv.player && tabMenu.playlistId === pv.player.playlist && items.count > 0
            onTriggered: {
                const ids = []
                const rows = items.items || []
                for (let i = 0; i < rows.length; ++i) ids.push(rows[i].uid)
                if (ids.length > 0) {
                    pv.send({ kind: "playlist.items.remove", player: pv.pid, playlist: tabMenu.playlistId, ids: ids })
                }
            }
        }
        AppMenuSeparator { }
        AppMenuItem {
            text: qsTr("Delete playlist")
            enabled: pv.editable && playlists.count > 1
            onTriggered: Backend.removePlaylist(pv.pid, tabMenu.playlistId)
        }
    }

    AppMenu {
        id: itemMenu
        property string uid: ""
        property int num: 0      // 1-based position in the playlist (not in the filtered view)
        property int total: 0    // items in the playlist
        AppMenuItem { text: qsTr("Play"); onTriggered: pv.send({ kind: "player.play", target: pv.pid, playlist: null, item: itemMenu.uid }) }
        AppMenuItem { text: qsTr("Play next"); onTriggered: pv.send({ kind: "player.queue.add", target: pv.pid, item: itemMenu.uid, next: true }) }
        AppMenuItem { text: qsTr("Add to queue"); onTriggered: pv.send({ kind: "player.queue.add", target: pv.pid, item: itemMenu.uid, next: false }) }
        AppMenuSeparator { }
        AppMenuItem {
            text: qsTr("Duplicate track")
            enabled: pv.reorderable
            onTriggered: Backend.duplicateTrack(pv.pid,pv.player.playlist,itemMenu.uid)
        }
        AppMenuItem {
            text: qsTr("Move up")
            enabled: pv.editable && itemMenu.num > 1
            onTriggered: Backend.movePlaylistItem(pv.pid, pv.player.playlist, itemMenu.uid, itemMenu.num - 2)
        }
        AppMenuItem {
            text: qsTr("Move down")
            enabled: pv.editable && itemMenu.num < itemMenu.total
            onTriggered: Backend.movePlaylistItem(pv.pid, pv.player.playlist, itemMenu.uid, itemMenu.num + 1)
        }
        AppMenuItem {
            text: qsTr("Move to top")
            enabled: pv.editable && itemMenu.num > 1
            onTriggered: Backend.movePlaylistItem(pv.pid, pv.player.playlist, itemMenu.uid, 0)
        }
        AppMenuItem {
            text: qsTr("Move to bottom")
            enabled: pv.editable && itemMenu.num < itemMenu.total
            onTriggered: Backend.movePlaylistItem(pv.pid, pv.player.playlist, itemMenu.uid, 2147483647)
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
            Layout.preferredHeight: nowCol.implicitHeight + 2 * Theme.sp.md
            color: Theme.c.panelAlt
            ColumnLayout {
                id: nowCol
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
                        icon: pv.status.state === "playing" ? "⏸" : "▶"
                        fontSize: Theme.f.lg
                        tip: qsTr("Play / pause")
                        onClicked: {
                            const state = JSON.parse(Backend.playerStatus(pv.pid)).state
                            if (state === "playing") pv.send({ kind: "player.pause", target: pv.pid, fade_us: 0 })
                            else if (state === "paused") pv.send({ kind: "player.resume", target: pv.pid })
                            else pv.send({ kind: "player.play", target: pv.pid, playlist: pv.player ? pv.player.playlist : null, item: null })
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
                            asynchronous: true
                            sourceSize: Qt.size(96,96)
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
                            text: pv.player ? pv.player.name + " · " + Labels.playlistMode(pv.playMode) : ""
                            font.pixelSize: Theme.f.sm
                            dim: true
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
                        readonly property int graphHeight: pv.scoreKey ? 46 : 0
                        Layout.preferredHeight: 42 + graphHeight
                        Row {
                            visible: !!seek.graphHeight
                            spacing: 12
                            Label { visible: pv.scoring || !!pv.status.highlights; text: pv.scoring ? qsTr("Analyzing locally…") : qsTr("Drop"); font.pixelSize: Theme.f.xs; color: Theme.c.warning }
                            Label { visible: !pv.scoring && !!pv.status.highlights; text: pv.scores.length ? qsTr("Chorus / hook") : qsTr("No estimate"); font.pixelSize: Theme.f.xs; color: Theme.c.info }
                            Label { visible: pv.entryBin>=0; text: "● "+qsTr("Best start")+" "+pv.fmt(pv.entryFraction*(pv.status.duration_us || 0)); color: Theme.c.ok; font.pixelSize: Theme.f.xs }
                        }
                        Canvas {
                            id: scoreGraph
                            y: 16; width: parent.width; height: 28
                            visible: !!seek.graphHeight && !!pv.status.highlights
                            property var values: pv.scores
                            onValuesChanged: requestPaint()
                            onWidthChanged: requestPaint()
                            onVisibleChanged: requestPaint()
                            onPaint: {
                                const c=getContext("2d"); c.clearRect(0,0,width,height)
                                const n=values.length
                                for(let line=0;line<2 && n;line++){
                                    c.beginPath();c.strokeStyle=line===0?Theme.c.warning:Theme.c.info;c.lineWidth=1.6
                                    for(let i=0;i<n;i++){
                                        const x=(i+.5)*width/n, y=height-1-values[i][line]/255*(height-2)
                                        if(i===0)c.moveTo(0,y)
                                        c.lineTo(x,y)
                                        if(i===n-1)c.lineTo(width,y)
                                    }
                                    c.stroke()
                                }
                            }
                        }
                        readonly property real frac: pv.status.duration_us > 0 ? Math.min(1, pv.status.position_us / pv.status.duration_us) : 0
                        Item {
                            visible: !!seek.graphHeight && pv.entryBin>=0 && pv.status.duration_us>0
                            z: 2
                            x: Math.max(0,Math.min(seek.width-width,seek.width*pv.entryFraction-width/2))
                            y:scoreGraph.y; height:scoreGraph.height; width:16
                            Rectangle { anchors.horizontalCenter:parent.horizontalCenter; width:1; height:parent.height; color:Theme.c.ok }
                            Rectangle { anchors.horizontalCenter:parent.horizontalCenter; width:9; height:9; radius:5; border.color:Theme.c.bg; color:Theme.c.ok }
                            MouseArea {
                                anchors.fill: parent; cursorShape:Qt.PointingHandCursor
                                onClicked: pv.send({kind:"player.seek",target:pv.pid,position_us:Math.round(pv.entryFraction*pv.status.duration_us)})
                            }
                        }
                        readonly property int columns: Math.min(pv.bars.length, Math.max(1,Math.floor(width/4)))
                        Repeater {
                            model: seek.columns
                            Rectangle {
                                required property int index
                                readonly property real step: seek.width/seek.columns
                                readonly property real level: {
                                    const n=pv.bars.length, cols=seek.columns
                                    if (!cols) return 0
                                    const start=Math.floor(index*n/cols), end=Math.floor((index+1)*n/cols)
                                    let sum=0
                                    for(let j=start; j<end; ++j) sum+=pv.bars[j]
                                    return sum/(255*Math.max(1,end-start))
                                }
                                x: index*step
                                width: Math.max(1,step-1)
                                height: Math.max(1, level*27)
                                y: seek.graphHeight+29-height
                                color: (index+0.5)/seek.columns <= seek.frac ? Theme.c.accent : Theme.c.textDim
                            }
                        }
                        Rectangle { y:seek.graphHeight+33; width: parent.width; height: 6; radius: 3; color: Theme.c.bg }
                        Rectangle { y:seek.graphHeight+33; width: parent.width * seek.frac; height: 6; radius: 3; color: Theme.c.accent }
                        Rectangle {
                            x: parent.width * seek.frac - 6; y:seek.graphHeight+30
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
                // Wraps on narrow windows instead of pushing past the panel edge.
                Flow {
                    Layout.fillWidth: true
                    spacing: Theme.sp.sm
                    Select {
                        implicitWidth: 170
                        value: pv.playMode
                        model: [
                            { value: "sequential", text: qsTr("Sequential") },
                            { value: "repeat_one", text: qsTr("Repeat track") },
                            { value: "repeat_all", text: qsTr("Repeat playlist") },
                            { value: "shuffle", text: qsTr("Shuffle") }
                        ]
                        onPicked: (v) => pv.send({ kind: "player.mode", target: pv.pid, playlist: pv.player ? pv.player.playlist : null, mode: v })
                    }
                    Toggle {
                        text: qsTr("Stop after current")
                        checked: !!pv.status.stop_after_current
                        onToggled: (v) => pv.send({ kind: "player.stop_after_current", target: pv.pid, enabled: v })
                    }
                    Label {
                        height: 32
                        verticalAlignment: Text.AlignVCenter
                        text: qsTr("Bus:")
                        font.pixelSize: Theme.f.sm
                        dim: true
                    }
                    Select {
                        implicitWidth: 110
                        value: pv.player && pv.player.bus ? pv.player.bus : "Music"
                        model: {
                            const out = []
                            const rows = buses.items || []
                            for (let i = 0; i < rows.length; ++i) {
                                const b = rows[i]
                                if (b && b.name && !b.master) out.push({ value: b.name, text: b.name })
                            }
                            return out.length > 0 ? out : [
                                { value: "Music", text: qsTr("Music") },
                                { value: "Presentation", text: qsTr("Presentation") }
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
            }
        }

        // ── playlist tabs + filter ──
        RowLayout {
            Layout.fillWidth: true
            Layout.leftMargin: Theme.sp.sm
            Layout.rightMargin: Theme.sp.md
            spacing: Theme.sp.xs

            ListView {
                id: tabStrip
                Layout.fillWidth: true; Layout.minimumWidth: 0; Layout.preferredHeight: 32
                orientation: ListView.Horizontal; clip: true; spacing: 2
                boundsBehavior: Flickable.StopAtBounds
                currentIndex: playlists.items.findIndex(r=>r.current)
                onCurrentIndexChanged: if(currentIndex>=0) positionViewAtIndex(currentIndex,ListView.Contain)
                C.ScrollBar.horizontal: C.ScrollBar { height: 4 }
                WheelHandler {
                    onWheel: (event) => {
                        const delta=event.pixelDelta.x || event.pixelDelta.y || (event.angleDelta.x || event.angleDelta.y)/2
                        tabStrip.contentX=Math.max(tabStrip.originX,Math.min(tabStrip.originX+tabStrip.contentWidth-tabStrip.width,tabStrip.contentX-delta))
                        event.accepted=true
                    }
                }
                model: playlists.model
                property string moving: ""
                property int gap: -1
                property real markerX: 0
                function updateGap(x) {
                    // Compare against midpoints in content coordinates, including
                    // partially visible tabs at either end of the viewport.
                    const cx=contentX+Math.max(0,Math.min(width,x))
                    let i=indexAt(cx,12)
                    if(i<0) i=indexAt(cx-2,12)
                    if(i<0) i=cx<=originX ? 0 : count
                    const tab=itemAtIndex(i)
                    gap=tab && cx>=tab.x+tab.width/2 ? i+1 : i
                    markerX=(tab ? tab.x+(gap===i?0:tab.width) : originX+contentWidth)-contentX
                }
                DragHandler {
                    id: tabDrag
                    parent: tabStrip
                    enabled: pv.editable && tabStrip.count>1
                    acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad
                    acceptedButtons: Qt.LeftButton
                    target: null
                    yAxis.enabled: false
                    onActiveChanged: {
                        if(active) {
                            const i=tabStrip.indexAt(tabStrip.contentX+centroid.pressPosition.x,12)
                            tabStrip.moving=i>=0 ? playlists.get(i).uid : ""
                            tabStrip.updateGap(centroid.position.x)
                        }
                    }
                    onActiveTranslationChanged: if(active) tabStrip.updateGap(centroid.position.x)
                    onGrabChanged: (transition,point) => {
                        if(transition===PointerDevice.UngrabExclusive || transition===PointerDevice.CancelGrabExclusive) {
                            const uid=tabStrip.moving, gap=tabStrip.gap
                            tabStrip.moving="";tabStrip.gap=-1
                            const from=playlists.items.findIndex(r=>r.uid===uid)
                            if(transition===PointerDevice.UngrabExclusive && pv.editable && from>=0
                                    && gap>=0 && gap!==from && gap!==from+1)
                                pv.send({kind:"playlist.move",player:pv.pid,id:uid,before:gap<playlists.count ? playlists.get(gap).uid : null})
                        }
                    }
                }
                Timer {
                    interval: 35; repeat: true; running: tabDrag.active && tabStrip.moving!==""
                    onTriggered: {
                        const x=tabDrag.centroid.position.x, step=x<20?-8:(x>tabStrip.width-20?8:0)
                        if(step){tabStrip.contentX=Math.max(tabStrip.originX,Math.min(tabStrip.originX+tabStrip.contentWidth-tabStrip.width,tabStrip.contentX+step));tabStrip.updateGap(x)}
                    }
                }
                Rectangle {
                    parent: tabStrip; z: 8; width: 3; height: 28
                    x: Math.max(0,Math.min(tabStrip.width-width,tabStrip.markerX))
                    visible: !!tabStrip.moving; color: Theme.c.accent
                }
                delegate: RowLayout {
                    id: tabDelegate
                    required property string uid
                    required property string name
                    required property int count
                    required property bool current
                    opacity: tabStrip.moving===uid ? 0.55 : 1
                    spacing: 0
                    Rectangle {
                        height: 28
                        radius: Theme.r.sm
                        color: tabDelegate.current ? Theme.c.accentDim : (tabHover.hovered ? Theme.c.hover : "transparent")
                        border.color: tabDelegate.current ? Theme.c.borderStrong : "transparent"
                        readonly property bool closable: pv.editable && playlists.count > 1 && (tabDelegate.current || tabHover.hovered)
                        implicitWidth: Math.min(210, tabLabel.implicitWidth + (closable ? 36 : 22))

                        // Hover via a handler: it keeps reporting while the pointer is over the × button.
                        HoverHandler { id: tabHover }
                        // Below the row, so the × button gets its own clicks.
                        MouseArea {
                            id: tma
                            anchors.fill: parent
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
                            onDoubleClicked: (e) => {
                                if (e.button !== Qt.LeftButton || !pv.editable) return
                                renameDialog.playlistId = tabDelegate.uid
                                renameField.text = tabDelegate.name
                                renameDialog.open()
                            }
                        }

                        RowLayout {
                            anchors.fill: parent
                            anchors.leftMargin: 8
                            anchors.rightMargin: 6
                            spacing: 4
                            Label {
                                id: tabLabel
                                Layout.fillWidth: true; Layout.minimumWidth: 0
                                text: tabDelegate.name + " (" + tabDelegate.count + ")"
                                font.pixelSize: Theme.f.sm
                                font.weight: tabDelegate.current ? Font.DemiBold : Font.Normal
                                color: tabDelegate.current ? Theme.c.text : Theme.c.textDim
                            }
                            Btn {
                                implicitWidth: 16; implicitHeight: 16
                                visible: parent.parent.closable
                                text: "×"
                                fontSize: Theme.f.xs
                                kind: "ghost"
                                tip: qsTr("Close playlist")
                                onClicked: Backend.removePlaylist(pv.pid, tabDelegate.uid)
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
                enabled: pv.editable && pv.pid !== ""
                tip: qsTr("New playlist")
                onClicked: Backend.createPlaylist(pv.pid, qsTr("Playlist %1").arg(playlists.count + 1))
            }

            Select {
                Layout.preferredWidth: pv.width >= 640 ? 166 : 126
                warmPopup: true
                enabled: pv.reorderable && pv.curPlaylist.count > 0
                value: pv.curPlaylist ? pv.curPlaylist.sortMode || "" : ""
                displayText: currentIndex < 0 ? qsTr("Manual order") : model[currentIndex].text
                Accessible.name: displayText
                model: [
                    {value: "fileAsc", text: qsTr("File name ↑")},
                    {value: "fileDesc", text: qsTr("File name ↓")},
                    {value: "titleAsc", text: qsTr("Track title ↑")},
                    {value: "titleDesc", text: qsTr("Track title ↓")}
                ]
                onPicked: (mode) => Backend.sortPlaylist(pv.pid, pv.curPlaylist.uid, mode)
            }
            SearchField {
                Layout.preferredWidth: pv.wideList ? 220 : Math.min(120,pv.width*0.23)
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
                        H { Layout.fillWidth: true; Layout.minimumWidth: 80; Layout.preferredWidth: 3; text: pv.byFilename ? qsTr("File name") : qsTr("TITLE") }
                        H { visible: pv.wideList; Layout.fillWidth: true; Layout.maximumWidth: 160; Layout.preferredWidth: 1; text: qsTr("ARTIST") }
                        H { Layout.preferredWidth: 64; text: qsTr("TIME"); horizontalAlignment: Text.AlignRight }
                        H { visible: pv.wideList; Layout.preferredWidth: 52; text: qsTr("GAIN"); horizontalAlignment: Text.AlignRight }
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
                        required property string filename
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
                        readonly property bool dragged: pv.dragVisual && it.index === pv.dragSrcIndex
                        z: dragged ? 10 : 0
                        transform: Translate {
                            y: pv.dragShift(it.index)
                            Behavior on y {
                                enabled: pv.isDraggingTrack
                                NumberAnimation { duration: 140; easing.type: Easing.OutCubic }
                            }
                        }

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
                                    text: qsTr("%n track(s)", "", it.folderTrackCount) + " · " + it.folderDuration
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
                            color: it.dragged
                                   ? Theme.c.accentDim
                                   : (it.current ? Theme.c.standby : (ima.containsMouse ? Theme.c.hover : (it.index % 2 ? Theme.c.panelAlt : "transparent")))
                            border.color: it.dragged ? Theme.c.accent : "transparent"
                            border.width: it.dragged ? 1 : 0
                            opacity: it.dragged ? 0.92 : 1.0
                            transform: Translate { y: it.dragged ? pv.dragDy : 0 }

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

                                Label { Layout.fillWidth: true; Layout.minimumWidth: 80; Layout.preferredWidth: 3; text: pv.byFilename ? it.filename : it.title; font.weight: it.current ? Font.DemiBold : Font.Normal }
                                Label { visible: pv.wideList; Layout.fillWidth: true; Layout.maximumWidth: 160; Layout.preferredWidth: 1; text: it.artist; dim: true }
                                Label { Layout.preferredWidth: 64; text: it.duration; font.family: Theme.f.mono; font.pixelSize: Theme.f.sm; horizontalAlignment: Text.AlignRight }
                                Label { visible: pv.wideList; Layout.preferredWidth: 52; text: it.gain; dim: true; font.family: Theme.f.mono; font.pixelSize: Theme.f.sm; horizontalAlignment: Text.AlignRight }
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
                                preventStealing: true
                                acceptedButtons: Qt.LeftButton | Qt.RightButton
                                property real startY: 0
                                property real startX: 0
                                property bool dragging: false
                                property bool wasDrag: false
                                onPressed: (e) => {
                                    startX = e.x
                                    startY = e.y
                                    dragging = false
                                    wasDrag = false
                                }
                                onPositionChanged: (e) => {
                                    if (!pressed || !(e.buttons & Qt.LeftButton)) return
                                    const p = mapToItem(itemList, e.x, e.y)
                                    if (!dragging && Math.hypot(e.x - startX, e.y - startY) > 5) {
                                        dragging = true
                                        wasDrag = true
                                        const p0 = mapToItem(itemList, startX, startY)
                                        pv.dragRowH = trackRow.height
                                        pv.dragPressContentY = p0.y + itemList.contentY
                                        pv.dragSrcIndex = it.index
                                        pv.dragGap = it.index
                                        pv.dragItemUid = it.uid
                                        pv.isDraggingTrack = true
                                        pv.dragVisual = true
                                    }
                                    if (dragging) {
                                        pv.queueGap = pv.queueGapAt(ima,e.x,e.y)
                                        pv.dragViewY = p.y
                                        if (pv.reorderable && pv.queueGap < 0) pv.dragUpdate()
                                    }
                                }
                                onReleased: (e) => {
                                    if (dragging) {
                                        dragging = false
                                        const gap = pv.queueGapAt(ima,e.x,e.y)
                                        if (gap >= 0) pv.send({kind:"player.queue.insert", target:pv.pid, items:[pv.dragItemUid], index:gap===ql.count ? null : gap})
                                        pv.queueGap = -1
                                        pv.dragEnd(gap < 0 && pv.reorderable)
                                    }
                                }
                                onCanceled: {
                                    pv.queueGap = -1
                                    if (dragging) {
                                        dragging = false
                                        pv.dragEnd(false)
                                    }
                                }
                                onClicked: (e) => {
                                    if (wasDrag) return
                                    if (e.button === Qt.RightButton) {
                                        itemMenu.uid = it.uid
                                        itemMenu.num = it.num
                                        itemMenu.total = pv.curPlaylist ? pv.curPlaylist.count : itemList.count
                                        itemMenu.popup()
                                    }
                                }
                                onDoubleClicked: if (!wasDrag) pv.send({ kind: "player.play", target: pv.pid, playlist: null, item: it.uid })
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
            MouseArea {
                Layout.preferredWidth: 8; Layout.fillHeight: true; visible: pv.width >= 640
                hoverEnabled: true; preventStealing: true; cursorShape: Qt.SplitHCursor
                property real pressX
                property real initialWidth
                onPressed: (e) => { pressX = mapToItem(pv,e.x,0).x; initialWidth = queuePanel.width }
                onPositionChanged: (e) => { if (pressed) pv.queueWidth = Math.max(160, Math.min(pv.width-300, initialWidth + pressX - mapToItem(pv,e.x,0).x)) }
                Rectangle { anchors.centerIn: parent; height: parent.height; width: parent.containsMouse ? 3 : 1; color: parent.containsMouse ? Theme.c.accent : Theme.c.border }
            }
            // ── queue (AUD-14); hidden on very narrow panels (the track list needs the room) ──
            ColumnLayout {
                id: queuePanel
                visible: pv.width >= 640
                Layout.preferredWidth: pv.queueWidth < 0 ? Math.max(170, Math.min(240, pv.width * 0.24)) : Math.min(pv.queueWidth, pv.width-300)
                Layout.fillWidth: false
                Layout.fillHeight: true
                spacing: 0
                SectionHeader {
                    title: qsTr("Queue")
                    Btn { kind: "ghost"; text: qsTr("Clear"); fontSize: Theme.f.sm; height: 24; onClicked: pv.send({ kind: "player.queue.clear", target: pv.pid }) }
                }
                Label {
                    visible: !!pv.status.item && pv.status.state !== "stopped"
                    Layout.fillWidth: true
                    padding: Theme.sp.sm
                    text: (pv.status.state === "paused" ? "⏸  " : "▶  ") + (pv.player?.title || "")
                    color: Theme.c.accent; font.bold: true; elide: Text.ElideRight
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
                            Btn { kind: "ghost"; icon: "✕"; implicitWidth: 22; implicitHeight: 22; onClicked: pv.send({ kind: "player.queue.remove", target: pv.pid, index: q.index }) }
                        }
                        MouseArea {
                            id: qma
                            anchors.fill: parent; anchors.rightMargin: 26
                            hoverEnabled: true; preventStealing: true
                            property int from: -1
                            property var snapshot
                            onPressed: { from = q.index; snapshot = queue.items }
                            onPositionChanged: (e) => { if (pressed) pv.queueGap = pv.queueGapAt(qma,e.x,e.y) }
                            onReleased: (e) => {
                                const gap = pv.queueGapAt(qma,e.x,e.y)
                                const to = gap > from ? gap-1 : gap
                                if (snapshot === queue.items && to >= 0 && from !== to)
                                    pv.send({kind:"player.queue.move",target:pv.pid,from:from,to:to})
                                pv.queueGap = -1
                            }
                            onCanceled: pv.queueGap = -1
                        }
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
                    Rectangle {
                        parent: ql.contentItem; z: 5; width: ql.width; height: 2
                        y: ql.originY + pv.queueGap * Theme.s.row
                        visible: pv.queueGap >= 0; color: Theme.c.accent
                    }
                }
            }
        }
    }
    DropArea {
        anchors.fill: parent
        keys: ["asset", "mediaFile", "folder", "yandexTrack", "text/uri-list", "text/plain"]
        onPositionChanged: (d) => pv.queueGap = pv.queueGapAt(dropTarget,d.x,d.y)
        onExited: pv.queueGap = -1
        onDropped: (d) => {
            const pl = pv.player ? pv.player.playlist : ""
            if (!pv.editable) return
            const external=d.hasUrls ? d.urls.map(u=>u.toString()) : d.hasText && /^https:\/\/music\.yandex\./i.test(d.text.trim()) ? [d.text.trim()] : null
            if(!external && !d.source) return
            const gap = pv.queueGapAt(dropTarget,d.x,d.y)
            pv.queueGap = -1
            if (gap >= 0) {
                const index = gap === ql.count ? -1 : gap
                if (d.keys.indexOf("asset") >= 0) Backend.queueAsset(d.source.payload,pv.pid,pl,index)
                else Backend.importUrls(JSON.stringify(external || [d.source.payload]), "queue:"+pv.pid+":"+pl+":"+index)
            } else if (external) Backend.importUrls(JSON.stringify(external), "playlist:" + pv.pid + ":" + pl)
            else if (d.keys.indexOf("asset") >= 0) Backend.addAssetsToPlaylist(JSON.stringify([d.source.payload]), pv.pid, pl)
            else if (d.keys.indexOf("folder") >= 0 || d.keys.indexOf("mediaFile") >= 0 || d.keys.indexOf("yandexTrack") >= 0) Backend.importUrls(JSON.stringify([d.source.payload]), "playlist:" + pv.pid + ":" + pl)
            d.accept()
        }
        id: dropTarget
    }
}
