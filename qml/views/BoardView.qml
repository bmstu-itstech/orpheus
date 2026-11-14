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
    color: Theme.c.panel

    Rows { id: boardRows; source: "board" }

    readonly property var boardData: boardRows.count > 0 ? boardRows.get(0) : null
    readonly property var rowDefs: (boardData && Array.isArray(boardData.rows)) ? boardData.rows : []
    readonly property var colDefs: (boardData && Array.isArray(boardData.columns)) ? boardData.columns : []

    readonly property int rowHeaderWidth: 160
    readonly property int colWidth: 170
    readonly property int colHeaderHeight: 72
    readonly property int cellHeight: 80

    function send(o) { Backend.send(JSON.stringify(o)) }

    function launchColumn(idx) {
        Backend.launchBoardColumn(idx)
    }

    function createBoard() {
        send({
            kind: "sequence.add",
            sequence: {
                id: "board-main",
                kind: "board",
                name: qsTr("Main Board"),
                children: [
                    {
                        id: "col-1",
                        kind: "board_column",
                        name: qsTr("Intro"),
                        number: "1",
                        enabled: true,
                        continue_mode: "none",
                        children: []
                    },
                    {
                        id: "col-2",
                        kind: "board_column",
                        name: qsTr("Scene 1"),
                        number: "2",
                        enabled: true,
                        continue_mode: "none",
                        children: []
                    }
                ]
            }
        })
    }

    function addColumn() {
        if (!boardData) return
        const nextNum = (colDefs.length + 1).toString()
        send({
            kind: "cue.insert",
            sequence: boardData.uid,
            cue: {
                id: "col-" + Date.now(),
                kind: "board_column",
                name: qsTr("Column %1").arg(nextNum),
                number: nextNum,
                enabled: true,
                continue_mode: "none",
                children: []
            }
        })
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
                    text: qsTr("%1 columns").arg((colDefs || []).length)
                    font.pixelSize: Theme.f.sm
                    color: Theme.c.textDim
                }
            }

            Item { Layout.fillWidth: true }

            Btn {
                visible: !!boardData && view.editable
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
                text: qsTr("No Board Sequence")
                font.pixelSize: Theme.f.xl
                font.bold: true
                color: Theme.c.text
            }

            Label {
                Layout.alignment: Qt.AlignHCenter
                text: qsTr("Create a Board to organise scenes in a 2D column grid (Millumin-style dashboard).")
                color: Theme.c.textDim
            }

            Btn {
                Layout.alignment: Qt.AlignHCenter
                text: qsTr("+ Create Board Sequence")
                kind: "primary"
                onClicked: view.createBoard()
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
                text: qsTr("Layers \\ Moments")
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
                                readonly property var cellData: columnData && columnData.cells && columnData.cells[rowIndex] ? columnData.cells[rowIndex] : null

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
                                    onClicked: {
                                        if (cellBox.cellData) {
                                            view.send({ kind: "cue.start", cue: { id: cellBox.cellData.id } })
                                        }
                                    }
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
                                                text: cellBox.cellData ? (cellBox.cellData.kind === "media" ? "🎬" : "🎵") : ""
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
