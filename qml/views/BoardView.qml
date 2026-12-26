import QtQuick
import QtQuick.Controls.Basic as C
import QtQuick.Layouts
import org.orpheus.ui

// Board View (§17, BRD-01..BRD-08): Millumin-style 2D sequence matrix.
// Columns = scenes / show moments; Rows = screen layers.
// Supports column transitions, empty cell inheritance, independent layer badges,
// rehearsal skipping, and direct column launches.
Rectangle {
    id: view
    property DragGhost ghost
    property bool editable: true
    // Edit in Inspector: the cue is already selected; the host shows the Inspector.
    signal editRequested()
    color: Theme.c.panel

    Rows { id: boardRows; source: "board" }
    Rows { id: assetRows; source: "assets" }

    // Library assets a cell can play, by group (pdf/pptx · video/image · audio).
    function assetsOf(kinds) {
        const rows = assetRows.items || []
        return rows.filter(a => a && kinds.indexOf(a.kind) >= 0)
    }
    readonly property var docAssets: assetsOf(["pdf", "pptx"])
    readonly property var mediaAssets: assetsOf(["video", "image"])
    readonly property var audioAssets: assetsOf(["audio"])

    function toArray(val) {
        if (!val) return []
        if (Array.isArray(val)) return val
        if (val.count !== undefined) {
            const arr = []
            for (let i = 0; i < val.count; ++i) arr.push(val.get(i))
            return arr
        }
        return []
    }

    readonly property var boardData: (boardRows.items && boardRows.items.length > 0) ? boardRows.items[0] : (boardRows.count > 0 ? boardRows.get(0) : null)
    readonly property var rowDefs: toArray(boardData ? boardData.rows : null)
    readonly property var colDefs: toArray(boardData ? boardData.columns : null)

    readonly property int rowHeaderWidth: width < 760 ? 112 : 160
    readonly property int colWidth: 170
    readonly property int colHeaderHeight: 72
    readonly property int cellHeight: 80

    // Diagnostics: `--screenshot-view board-menu` opens the cell menu of column 2, row 1;
    // `board-colmenu` the header menu of column 1; `board-edit` opens cell 1/1 in the Inspector.
    Timer {
        readonly property string shot: Backend.option("screenshotView").split("@")[0]
        interval: 900
        running: shot === "board-menu" || shot === "board-colmenu" || shot === "board-edit"
        onTriggered: {
            if (shot === "board-colmenu") {
                view.openColumnMenu(0)
                colMenu.popup(view, 200, 60)
                return
            }
            if (shot === "board-edit") {
                const c = view.colDefs[0] ? view.colDefs[0].cells[0] : null
                if (c) view.editCue(c.id)
                return
            }
            const r = view.rowDefs[0]
            cellMenu.colIndex = 1; cellMenu.screenId = r ? r.screen_id : ""; cellMenu.layerNum = "1"
            cellMenu.hasCell = true; cellMenu.cellId = ""
            cellMenu.popup(view, 400, 200); mediaMenu.popup(view, 640, 260)
        }
    }
    function send(o) { Backend.send(JSON.stringify(o)) }

    // Select `id` (a cell or column cue) for the Inspector and ask the host to show it.
    function editCue(id) {
        if (!id) return
        Backend.setView("selectedCue", id)
        view.editRequested()
    }

    function openColumnMenu(idx) {
        const c = view.colDefs[idx]
        if (!c) return
        colMenu.colIndex = idx
        colMenu.colId = c.id
        colMenu.colName = c.name || ""
        colMenu.cellCount = c.cellCount || 0
    }

    function launchColumn(idx) {
        Backend.launchBoardColumn(idx)
    }

    function createBoard() {
        Backend.createBoard(qsTr("Main Board"))
    }

    function addColumn() {
        if (!boardData) return
        const nextNum = ((colDefs || []).length + 1).toString()
        Backend.addBoardColumn(qsTr("Column %1").arg(nextNum))
    }

    AppMenu {
        id: cellMenu
        property int colIndex: 0
        property int rowIndex: 0
        property string screenId: ""   // the row's screen (rows are screen × layer)
        property string layerNum: "1"
        property string cellId: ""
        property bool hasCell: false
        property bool isRunning: false
        property bool inherited: false

        AppMenuItem {
            text: cellMenu.isRunning ? qsTr("Stop") : qsTr("Start")
            visible: cellMenu.hasCell
            onTriggered: {
                if (cellMenu.isRunning) {
                    view.send({ kind: "cue.stop", cue: { id: cellMenu.cellId }, hard: false })
                } else {
                    view.send({ kind: "cue.start", cue: { id: cellMenu.cellId } })
                }
            }
        }
        AppMenuItem {
            // An inherited cell is the earlier column's cue: editing it changes that column.
            text: qsTr("Edit in Inspector")
            visible: cellMenu.hasCell
            onTriggered: view.editCue(cellMenu.cellId)
        }
        AppMenuSeparator { visible: cellMenu.hasCell }
        AppMenu {
            id: docMenu
            title: qsTr("Presentation")
            enabled: view.editable && view.docAssets.length > 0
            Instantiator {
                model: view.docAssets
                delegate: AppMenuItem {
                    required property var modelData
                    text: modelData.name
                    onTriggered: Backend.setBoardCell(cellMenu.colIndex, cellMenu.screenId, cellMenu.layerNum, modelData.uid)
                }
                onObjectAdded: (i, o) => docMenu.insertItem(i, o)
                onObjectRemoved: (i, o) => docMenu.removeItem(o)
            }
        }
        AppMenu {
            id: mediaMenu
            title: qsTr("Video / image")
            enabled: view.editable && view.mediaAssets.length > 0
            Instantiator {
                model: view.mediaAssets
                delegate: AppMenuItem {
                    required property var modelData
                    text: modelData.name
                    onTriggered: Backend.setBoardCell(cellMenu.colIndex, cellMenu.screenId, cellMenu.layerNum, modelData.uid)
                }
                onObjectAdded: (i, o) => mediaMenu.insertItem(i, o)
                onObjectRemoved: (i, o) => mediaMenu.removeItem(o)
            }
        }
        AppMenu {
            id: audioMenu
            title: qsTr("Audio")
            enabled: view.editable && view.audioAssets.length > 0
            Instantiator {
                model: view.audioAssets
                delegate: AppMenuItem {
                    required property var modelData
                    text: modelData.name
                    onTriggered: Backend.setBoardCell(cellMenu.colIndex, cellMenu.screenId, cellMenu.layerNum, modelData.uid)
                }
                onObjectAdded: (i, o) => audioMenu.insertItem(i, o)
                onObjectRemoved: (i, o) => audioMenu.removeItem(o)
            }
        }
        AppMenuSeparator { }
        AppMenuItem {
            text: qsTr("⏱ Add Quiz Timer (30s)")
            enabled: view.editable
            onTriggered: Backend.addTimerToBoard(cellMenu.colIndex, cellMenu.screenId, cellMenu.layerNum, 30)
        }
        AppMenuItem {
            text: qsTr("⏱ Add Quiz Timer (60s)")
            enabled: view.editable
            onTriggered: Backend.addTimerToBoard(cellMenu.colIndex, cellMenu.screenId, cellMenu.layerNum, 60)
        }
        AppMenuSeparator { }
        AppMenuItem {
            text: qsTr("Clear cell")
            // An inherited cell belongs to an earlier column: nothing to clear here.
            enabled: view.editable && cellMenu.hasCell && !cellMenu.inherited
            onTriggered: Backend.clearBoardCell(cellMenu.colIndex, cellMenu.screenId, cellMenu.layerNum)
        }
    }

    AppMenu {
        id: colMenu
        property int colIndex: 0
        property string colId: ""
        property string colName: ""
        property int cellCount: 0
        AppMenuItem { text: qsTr("Launch column"); onTriggered: view.launchColumn(colMenu.colIndex) }
        AppMenuItem { text: qsTr("Edit in Inspector"); onTriggered: view.editCue(colMenu.colId) }
        AppMenuSeparator { }
        AppMenuItem {
            text: qsTr("Rename column…")
            enabled: view.editable
            onTriggered: {
                colRename.colIndex = colMenu.colIndex
                colRenameField.text = colMenu.colName
                colRename.open()
            }
        }
        AppMenuItem {
            text: qsTr("Delete column…")
            enabled: view.editable
            onTriggered: {
                colDelete.colIndex = colMenu.colIndex
                colDelete.name = colMenu.colName
                colDelete.cells = colMenu.cellCount
                colDelete.open()
            }
        }
    }

    Sheet {
        id: colRename
        title: qsTr("Rename Column")
        width: 420
        property int colIndex: 0
        function accept() {
            if (colRenameField.text.trim() !== "")
                Backend.renameBoardColumn(colIndex, colRenameField.text.trim())
            close()
        }
        onOpened: { colRenameField.forceActiveFocus(); colRenameField.selectAll() }
        ColumnLayout {
            width: parent.width
            spacing: Theme.sp.sm
            Label { text: qsTr("New column name:") }
            Field {
                id: colRenameField
                Layout.fillWidth: true
                onAccepted: colRename.accept()
            }
        }
        footer: [
            Btn { text: qsTr("Cancel"); kind: "ghost"; onClicked: colRename.close() },
            Btn { text: qsTr("Rename"); kind: "primary"; enabled: colRenameField.text.trim() !== ""; onClicked: colRename.accept() }
        ]
    }

    Sheet {
        id: colDelete
        property int colIndex: 0
        property string name: ""
        property int cells: 0
        title: qsTr("Delete the column?")
        width: 440
        Label {
            width: parent.width
            wrapMode: Text.WordWrap
            elide: Text.ElideNone
            text: qsTr("“%1” will be deleted together with its cells (%2). Running cues keep playing. This can be undone (⌘/Ctrl+Z).")
                      .arg(colDelete.name).arg(colDelete.cells)
        }
        footer: [
            Btn { text: qsTr("Cancel"); onClicked: colDelete.close() },
            Btn {
                text: qsTr("Delete")
                kind: "danger"
                onClicked: { Backend.removeBoardColumn(colDelete.colIndex); colDelete.close() }
            }
        ]
    }

    // Top action bar
    Rectangle {
        id: topBar
        anchors.top: parent.top
        anchors.left: parent.left
        anchors.right: parent.right
        height: 38
        color: Theme.c.bg

        RowLayout {
            anchors.fill: parent
            anchors.leftMargin: Theme.sp.md
            anchors.rightMargin: Theme.sp.md
            spacing: Theme.sp.sm

            Label {
                text: boardData ? boardData.name : qsTr("Board")
                font.bold: true
                color: Theme.c.text
            }

            Rectangle {
                visible: (colDefs || []).length > 0
                radius: 4
                color: Theme.c.panel
                border.color: Theme.c.border
                implicitWidth: colCountLabel.implicitWidth + 12
                implicitHeight: 22

                Label {
                    id: colCountLabel
                    anchors.centerIn: parent
                    text: qsTr("%n column(s)", "", (colDefs || []).length)
                    font.pixelSize: Theme.f.sm
                    color: Theme.c.textDim
                }
            }

            Item { Layout.fillWidth: true }

            Btn {
                visible: !!boardData && (colDefs || []).length > 0 && view.editable
                text: qsTr("+ Add Column")
                kind: "ghost"
                onClicked: view.addColumn()
            }
        }

        Divider { anchors.bottom: parent.bottom; width: parent.width }
    }

    // Empty state if no board sequence
    Item {
        anchors.top: topBar.bottom
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        visible: !boardData || (colDefs || []).length === 0

        ColumnLayout {
            anchors.centerIn: parent
            spacing: Theme.sp.md

            Label {
                Layout.alignment: Qt.AlignHCenter
                text: view.boardData ? qsTr("The board has no columns") : qsTr("No Board Sequence")
                font.pixelSize: Theme.f.xl
                font.bold: true
                color: Theme.c.text
            }

            Label {
                Layout.alignment: Qt.AlignHCenter
                Layout.maximumWidth: Math.max(200, view.width - 64)
                text: qsTr("Create a Board to organise scenes in a 2D column grid (Millumin-style dashboard).")
                color: Theme.c.textDim
                wrapMode: Text.WordWrap
                elide: Text.ElideNone
                horizontalAlignment: Text.AlignHCenter
            }

            Btn {
                Layout.alignment: Qt.AlignHCenter
                text: view.boardData ? qsTr("+ Add Column") : qsTr("+ Create Board Sequence")
                kind: "primary"
                visible: view.editable
                onClicked: view.boardData ? view.addColumn() : view.createBoard()
            }
        }
    }

    // Main 2D Grid
    Item {
        id: gridArea
        anchors.top: topBar.bottom
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        visible: !!boardData && (colDefs || []).length > 0
        clip: true

        // Top-left corner cell (intersection of row header and col header)
        Rectangle {
            id: cornerBox
            width: view.rowHeaderWidth
            height: view.colHeaderHeight
            color: Theme.c.bg
            border.color: Theme.c.border
            z: 10

            Label {
                anchors.centerIn: parent
                text: qsTr("Layers / Moments")
                font.pixelSize: Theme.f.sm
                font.bold: true
                color: Theme.c.textDim
            }

            Divider { anchors.right: parent.right; height: parent.height }
            Divider { anchors.bottom: parent.bottom; width: parent.width }
        }

        // Horizontal Column Headers (synchronised X with grid)
        Flickable {
            id: colHeaderFlick
            anchors.top: parent.top
            anchors.left: cornerBox.right
            anchors.right: parent.right
            height: view.colHeaderHeight
            contentWidth: (colDefs || []).length * view.colWidth
            contentHeight: view.colHeaderHeight
            contentX: mainGrid.contentX
            interactive: false
            clip: true
            z: 9

            Row {
                id: colHeaderRow
                height: view.colHeaderHeight
                spacing: 0

                Repeater {
                    model: colDefs

                    Rectangle {
                        id: colHeaderCell
                        width: view.colWidth
                        height: view.colHeaderHeight
                        color: modelData && modelData.is_standby ? Qt.rgba(0.2, 0.45, 0.3, 0.25) : Theme.c.bg
                        border.color: modelData && modelData.is_standby ? Theme.c.accent : Theme.c.border

                        // Right-click: column menu (launch, edit, rename, delete).
                        MouseArea {
                            anchors.fill: parent
                            acceptedButtons: Qt.RightButton
                            onClicked: { view.openColumnMenu(index); colMenu.popup() }
                        }

                        Rectangle {
                            anchors.top: parent.top
                            anchors.left: parent.left
                            anchors.right: parent.right
                            height: 3
                            color: modelData && modelData.cueState === "running" ? Theme.c.accent : (modelData && modelData.is_standby ? Qt.rgba(0.3, 0.8, 0.4, 1.0) : "transparent")
                        }

                        ColumnLayout {
                            anchors.fill: parent
                            anchors.margins: 6
                            spacing: 2

                            RowLayout {
                                Layout.fillWidth: true
                                spacing: 4

                                Label {
                                    text: modelData && modelData.number ? modelData.number : ("#" + (index + 1))
                                    font.bold: true
                                    font.pixelSize: Theme.f.sm
                                    color: modelData && modelData.is_standby ? Theme.c.accent : Theme.c.textDim
                                }

                                Label {
                                    Layout.fillWidth: true
                                    text: modelData && modelData.name ? modelData.name : ""
                                    font.bold: true
                                    elide: Text.ElideRight
                                    color: Theme.c.text
                                }

                                Rectangle {
                                    id: goBtn
                                    width: 28
                                    height: 22
                                    radius: 3
                                    color: goHover.containsMouse ? Theme.c.accent : Qt.rgba(0.2, 0.6, 0.3, 0.7)

                                    Label {
                                        anchors.centerIn: parent
                                        text: "▶"
                                        font.pixelSize: 10
                                        color: "#ffffff"
                                    }

                                    MouseArea {
                                        id: goHover
                                        anchors.fill: parent
                                        hoverEnabled: true
                                        cursorShape: Qt.PointingHandCursor
                                        onClicked: view.launchColumn(index)
                                    }
                                }
                            }

                            RowLayout {
                                Layout.fillWidth: true
                                spacing: 4

                                Label {
                                    visible: !!(modelData && modelData.duration)
                                    text: "⏱ " + ((modelData && modelData.duration) || "")
                                    font.pixelSize: 10
                                    color: Theme.c.textDim
                                }

                                Item { Layout.fillWidth: true }

                                Label {
                                    visible: !!(modelData && !modelData.enabled)
                                    text: qsTr("Skip")
                                    font.pixelSize: 9
                                    font.bold: true
                                    color: "#e06c75"
                                }
                            }
                        }

                        Divider { anchors.right: parent.right; height: parent.height }
                        Divider { anchors.bottom: parent.bottom; width: parent.width }
                    }
                }
            }
        }

        // Vertical Row Headers (synchronised Y with grid)
        Flickable {
            id: rowHeaderFlick
            anchors.top: cornerBox.bottom
            anchors.bottom: parent.bottom
            anchors.left: parent.left
            width: view.rowHeaderWidth
            contentWidth: view.rowHeaderWidth
            contentHeight: (rowDefs || []).length * view.cellHeight
            contentY: mainGrid.contentY
            interactive: false
            clip: true
            z: 9

            Column {
                id: rowHeaderCol
                width: view.rowHeaderWidth
                spacing: 0

                Repeater {
                    model: rowDefs

                    Rectangle {
                        width: view.rowHeaderWidth
                        height: view.cellHeight
                        color: Theme.c.bg
                        border.color: Theme.c.border

                        ColumnLayout {
                            anchors.fill: parent
                            anchors.margins: 8
                            spacing: 4

                            Label {
                                text: modelData && modelData.screen_name ? modelData.screen_name : ""
                                font.pixelSize: 10
                                color: Theme.c.textDim
                                elide: Text.ElideRight
                            }

                            Label {
                                text: modelData && modelData.layer_name ? modelData.layer_name : ""
                                font.bold: true
                                font.pixelSize: Theme.f.sm
                                color: Theme.c.text
                                elide: Text.ElideRight
                            }

                            Rectangle {
                                visible: !!(modelData && modelData.independent)
                                radius: 3
                                color: Qt.rgba(0.5, 0.4, 0.2, 0.3)
                                border.color: Qt.rgba(0.8, 0.6, 0.2, 0.6)
                                implicitWidth: indepLabel.implicitWidth + 8
                                implicitHeight: 16

                                Label {
                                    id: indepLabel
                                    anchors.centerIn: parent
                                    text: qsTr("Independent")
                                    font.pixelSize: 9
                                    color: Qt.rgba(0.9, 0.8, 0.4, 1.0)
                                }
                            }
                        }

                        Divider { anchors.right: parent.right; height: parent.height }
                        Divider { anchors.bottom: parent.bottom; width: parent.width }
                    }
                }
            }
        }

        // Scrollable Grid of Cells
        Flickable {
            id: mainGrid
            anchors.top: cornerBox.bottom
            anchors.bottom: parent.bottom
            anchors.left: cornerBox.right
            anchors.right: parent.right
            contentWidth: (colDefs || []).length * view.colWidth
            contentHeight: (rowDefs || []).length * view.cellHeight
            clip: true
            boundsBehavior: Flickable.StopAtBounds

            C.ScrollBar.vertical: C.ScrollBar { policy: C.ScrollBar.AsNeeded }
            C.ScrollBar.horizontal: C.ScrollBar { policy: C.ScrollBar.AsNeeded }

            Row {
                spacing: 0

                Repeater {
                    id: colRepeater
                    model: colDefs

                    // Column of cells
                    Column {
                        id: colCellCol
                        width: view.colWidth
                        spacing: 0
                        readonly property int colIndex: index
                        readonly property var columnData: modelData

                        Repeater {
                            model: rowDefs

                            Rectangle {
                                id: cellBox
                                width: view.colWidth
                                height: view.cellHeight
                                readonly property int rowIndex: index
                                // Read from the parsed rows (plain JS objects): the delegate's `modelData`
                                // is a converted copy whose nested arrays are not JS arrays.
                                function getCell(cIdx, rIdx) {
                                    const col = view.colDefs[cIdx]
                                    const cells = col ? col.cells : null
                                    return cells && rIdx < cells.length ? (cells[rIdx] || null) : null
                                }
                                readonly property var cellData: getCell(colCellCol.colIndex, cellBox.rowIndex)

                                color: {
                                    if (!cellData) return Theme.c.panel
                                    if (cellData.cueState === "running") return Qt.rgba(0.15, 0.35, 0.2, 0.35)
                                    if (cellData.is_inherited) return Qt.rgba(0.2, 0.2, 0.25, 0.15)
                                    return Qt.rgba(0.25, 0.28, 0.32, 0.25)
                                }
                                border.color: {
                                    if (!cellData) return Qt.rgba(Theme.c.border.r, Theme.c.border.g, Theme.c.border.b, 0.3)
                                    if (cellData.cueState === "running") return Theme.c.accent
                                    if (cellData.is_inherited) return Qt.rgba(0.4, 0.5, 0.6, 0.3)
                                    return Theme.c.border
                                }

                                MouseArea {
                                    id: cellMouse
                                    anchors.fill: parent
                                    hoverEnabled: true
                                    acceptedButtons: Qt.LeftButton | Qt.RightButton
                                    onClicked: (mouse) => {
                                        const row = rowDefs ? rowDefs[cellBox.rowIndex] : null
                                        const lNum = row ? String((row.layer_index || 0) + 1) : "1"
                                        cellMenu.screenId = row ? (row.screen_id || "") : ""
                                        if (mouse.button === Qt.RightButton) {
                                            cellMenu.colIndex = colCellCol.colIndex
                                            cellMenu.rowIndex = cellBox.rowIndex
                                            cellMenu.layerNum = lNum
                                            cellMenu.cellId = cellBox.cellData ? cellBox.cellData.id : ""
                                            cellMenu.hasCell = !!cellBox.cellData
                                            cellMenu.isRunning = !!cellBox.cellData && cellBox.cellData.cueState === "running"
                                            cellMenu.inherited = !!cellBox.cellData && !!cellBox.cellData.is_inherited
                                            cellMenu.popup()
                                            return
                                        }
                                        if (cellBox.cellData) {
                                            if (cellBox.cellData.cueState === "running") {
                                                view.send({ kind: "cue.stop", cue: { id: cellBox.cellData.id }, hard: false })
                                            } else {
                                                view.send({ kind: "cue.start", cue: { id: cellBox.cellData.id } })
                                            }
                                        } else {
                                            cellMenu.colIndex = colCellCol.colIndex
                                            cellMenu.rowIndex = cellBox.rowIndex
                                            cellMenu.layerNum = lNum
                                            cellMenu.cellId = ""
                                            cellMenu.hasCell = false
                                            cellMenu.isRunning = false
                                            cellMenu.inherited = false
                                            cellMenu.popup()
                                        }
                                    }
                                }

                                DropArea {
                                    id: cellDrop
                                    anchors.fill: parent
                                    keys: ["asset", "mediaFile","text/uri-list"]
                                    enabled: view.editable
                                    onDropped: (d) => {
                                        if (rowDefs && rowDefs[cellBox.rowIndex]) {
                                            const row = rowDefs[cellBox.rowIndex]
                                            const screenId = row.screen_id || ""
                                            const layerNum = String((row.layer_index || 0) + 1)
                                            if ((d.keys.indexOf("asset") >= 0 || d.keys.indexOf("mediaFile") >= 0) && d.source && d.source.payload) {
                                                const asset=d.source.assetId()
                                                if(asset) Backend.setBoardCell(colCellCol.colIndex, screenId, layerNum, asset)
                                                d.accept()
                                            } else if (d.hasUrls && d.urls.length > 0) {
                                                const path = FsBrowser.toPath(d.urls[0].toString())
                                                const imported = path !== "" ? Backend.importFileNow(path) : ""
                                                if (imported !== "") {
                                                    Backend.setBoardCell(colCellCol.colIndex, screenId, layerNum, imported)
                                                    d.accept()
                                                }
                                            }
                                        }
                                    }
                                }

                                Rectangle {
                                    anchors.fill: parent
                                    color: Qt.rgba(0.2, 0.6, 0.9, 0.2)
                                    border.color: Theme.c.accent
                                    border.width: 2
                                    visible: cellDrop.containsDrag
                                }

                                // Cell Content
                                Item {
                                    anchors.fill: parent
                                    anchors.margins: 6

                                    // When cell has media/cue
                                    ColumnLayout {
                                        anchors.fill: parent
                                        visible: !!cellBox.cellData
                                        spacing: 2

                                        RowLayout {
                                            Layout.fillWidth: true
                                            spacing: 4

                                            Label {
                                                text: {
                                                    if (!cellBox.cellData) return ""
                                                    const k = cellBox.cellData.kind || ""
                                                    if (k === "media") return "🎬"
                                                    if (k === "document") return "📄"
                                                    if (k.indexOf("timer") >= 0) return "⏱"
                                                    return "🎵"
                                                }
                                                font.pixelSize: 11
                                            }

                                            Label {
                                                Layout.fillWidth: true
                                                text: cellBox.cellData ? cellBox.cellData.name : ""
                                                font.bold: true
                                                font.pixelSize: Theme.f.sm
                                                elide: Text.ElideRight
                                                color: cellBox.cellData && cellBox.cellData.is_inherited ? Theme.c.textDim : Theme.c.text
                                            }
                                        }

                                        RowLayout {
                                            Layout.fillWidth: true
                                            spacing: 4

                                            // BRD-04 inheritance indicator
                                            Rectangle {
                                                visible: !!(cellBox.cellData && cellBox.cellData.is_inherited)
                                                radius: 2
                                                color: Qt.rgba(0.4, 0.5, 0.7, 0.2)
                                                implicitWidth: inhLabel.implicitWidth + 6
                                                implicitHeight: 14

                                                Label {
                                                    id: inhLabel
                                                    anchors.centerIn: parent
                                                    text: "↳ " + qsTr("Inherited")
                                                    font.pixelSize: 8
                                                    color: Qt.rgba(0.6, 0.7, 0.9, 1.0)
                                                }
                                            }

                                            Item { Layout.fillWidth: true }

                                            Label {
                                                visible: !!(cellBox.cellData && cellBox.cellData.duration)
                                                text: cellBox.cellData && cellBox.cellData.duration ? cellBox.cellData.duration : ""
                                                font.pixelSize: 9
                                                color: Theme.c.textDim
                                            }
                                        }
                                    }

                                    // Empty Cell placeholder
                                    Label {
                                        anchors.centerIn: parent
                                        visible: !cellBox.cellData
                                        text: "—"
                                        font.pixelSize: 12
                                        color: Qt.rgba(Theme.c.textDim.r, Theme.c.textDim.g, Theme.c.textDim.b, 0.4)
                                    }
                                }

                                Divider { anchors.right: parent.right; height: parent.height }
                                Divider { anchors.bottom: parent.bottom; width: parent.width }
                            }
                        }
                    }
                }
            }
        }
    }
}
