pragma ComponentBehavior: Bound
import QtQuick
import org.orpheus.ui

// In-window menu bar (§17.2), drawn by QML on every OS (no native/global menu bar): File, Edit,
// Show, View, Tools, Help. Items only emit `command(id)`; Main.qml runs them (the same ids as the
// command palette). In Show mode (SAFE-01) editing items are disabled.
Rectangle {
    id: bar
    property var st: ({})
    property bool showMode: false
    property var recent: []
    property int centerTab: 0
    property bool libraryVisible: true
    property bool inspectorVisible: true
    property bool mixerVisible: true
    property bool toolbarVisible: true
    readonly property bool editable: !showMode
    readonly property bool menuOpen: openIndex >= 0
    property int openIndex: -1
    property int lastClosed: -1
    property real lastClosedAt: 0
    signal command(string id)
    signal closed()

    implicitHeight: 28
    color: Theme.c.bg

    readonly property var menus: [fileMenu, editMenu, showMenu, viewMenu, toolsMenu, helpMenu]
    readonly property var titles: [qsTr("File"), qsTr("Edit"), qsTr("Show"), qsTr("View"), qsTr("Tools"), qsTr("Help")]

    function openMenu(i) {
        if (i < 0 || i >= menus.length) return
        const t = titleRep.itemAt(i)
        if (!t) return
        bar.openIndex = i   // first, so closing the previous menu does not report "all closed"
        for (let k = 0; k < menus.length; ++k) if (k !== i && menus[k].visible) menus[k].close()
        menus[i].popup(t, 0, t.height)
    }
    function menuClosed(i) {
        if (bar.openIndex === i) bar.openIndex = -1
        bar.lastClosed = i
        bar.lastClosedAt = Date.now()
        if (bar.openIndex < 0) bar.closed()
    }
    function run(id) { bar.command(id) }

    Row {
        id: titleRow
        anchors.left: parent.left
        anchors.leftMargin: Theme.sp.xs
        anchors.top: parent.top
        anchors.bottom: parent.bottom
        Repeater {
            id: titleRep
            model: bar.titles
            delegate: Rectangle {
                id: title
                required property string modelData
                required property int index
                width: label.implicitWidth + 2 * Theme.sp.md
                height: titleRow.height
                radius: Theme.r.sm
                color: bar.openIndex === index ? Theme.c.accentDim : (ma.containsMouse ? Theme.c.hover : "transparent")
                Label {
                    id: label
                    anchors.centerIn: parent
                    text: title.modelData
                    font.pixelSize: Theme.f.md
                    color: bar.openIndex === title.index ? Theme.c.text : Theme.c.textDim
                }
                MouseArea {
                    id: ma
                    anchors.fill: parent
                    hoverEnabled: true
                    // switch menus by hovering while one is open (like a desktop menu bar)
                    onEntered: if (bar.menuOpen && bar.openIndex !== title.index) bar.openMenu(title.index)
                    onPressed: {
                        // the press that closed this very menu must not reopen it
                        if (bar.lastClosed === title.index && Date.now() - bar.lastClosedAt < 300) return
                        if (bar.openIndex === title.index) bar.menus[title.index].close()
                        else bar.openMenu(title.index)
                    }
                }
            }
        }
    }
    Divider { anchors.bottom: parent.bottom; width: parent.width }

    Rows { id: cueLists; source: "cueLists" }

    // ── File ──
    AppMenu {
        id: fileMenu
        onAboutToHide: bar.menuClosed(0)
        AppMenuItem { text: qsTr("New project…"); enabled: bar.editable; onTriggered: bar.run("new") }
        AppMenuItem { text: qsTr("Open project…"); enabled: bar.editable; onTriggered: bar.run("open") }
        AppMenu {
            id: recentMenu
            title: qsTr("Open recent")
            enabled: bar.editable && bar.recent.length > 0
            Instantiator {
                model: bar.recent
                delegate: AppMenuItem {
                    required property var modelData
                    text: modelData.name
                    onTriggered: bar.run("recent:" + modelData.path)
                }
                onObjectAdded: (i, o) => recentMenu.insertItem(i, o)
                onObjectRemoved: (i, o) => recentMenu.removeItem(o)
            }
        }
        AppMenuItem { text: qsTr("Open demo project"); enabled: bar.editable; onTriggered: bar.run("demo") }
        AppMenuSeparator { }
        AppMenuItem { text: qsTr("Save"); shortcut: "Ctrl+S"; onTriggered: bar.run("save") }
        AppMenuSeparator { }
        AppMenuItem { text: qsTr("Quit"); onTriggered: bar.run("quit") }
    }

    // ── Edit ──
    AppMenu {
        id: editMenu
        onAboutToHide: bar.menuClosed(1)
        AppMenuItem {
            text: qsTr("Undo") + (bar.st.undoLabel ? " " + bar.st.undoLabel : "")
            shortcut: "Ctrl+Z"
            enabled: !!bar.st.canUndo && bar.editable
            onTriggered: bar.run("undo")
        }
        AppMenuItem {
            text: qsTr("Redo")
            shortcut: "Ctrl+Shift+Z"
            enabled: !!bar.st.canRedo && bar.editable
            onTriggered: bar.run("redo")
        }
        AppMenuSeparator { }
        AppMenuItem {
            text: qsTr("Cut")
            shortcut: "Ctrl+X"
            enabled: bar.editable && !!bar.st.selectedId
            onTriggered: bar.run("cut")
        }
        AppMenuItem {
            text: qsTr("Copy")
            shortcut: "Ctrl+C"
            enabled: !!bar.st.selectedId
            onTriggered: bar.run("copy")
        }
        AppMenuItem {
            text: qsTr("Paste")
            shortcut: "Ctrl+V"
            enabled: bar.editable && Backend.hasCueClipboard()
            onTriggered: bar.run("paste")
        }
        AppMenuItem {
            text: qsTr("Duplicate")
            shortcut: "Ctrl+D"
            enabled: bar.editable && !!bar.st.selectedId
            onTriggered: bar.run("duplicate")
        }
        AppMenuSeparator { }
        AppMenu {
            id: addMenu
            title: qsTr("Add cue")
            enabled: bar.editable
            Instantiator {
                model: ["document", "quiz.timer", "memo", "wait", "group", "player", "fade", "screen", "transport"]
                delegate: AppMenuItem {
                    required property string modelData
                    text: Labels.kind(modelData)
                    onTriggered: bar.run("cue.add:" + modelData)
                }
                onObjectAdded: (i, o) => addMenu.insertItem(i, o)
                onObjectRemoved: (i, o) => addMenu.removeItem(o)
            }
        }
        AppMenuItem {
            text: qsTr("Delete selected cue")
            shortcut: "Del"
            enabled: bar.editable && !!bar.st.selectedId
            onTriggered: bar.run("delete")
        }
    }

    // ── Show ──
    AppMenu {
        id: showMenu
        onAboutToHide: bar.menuClosed(2)
        AppMenuItem { text: qsTr("GO — start the next cue"); shortcut: "Space"; onTriggered: bar.run("go") }
        AppMenuItem { text: qsTr("Pause all"); enabled: !bar.st.paused; onTriggered: bar.run("pause") }
        AppMenuItem { text: qsTr("Resume all"); enabled: !!bar.st.paused; onTriggered: bar.run("resume") }
        AppMenuItem { text: qsTr("Stop all cues"); shortcut: "Esc"; onTriggered: bar.run("stop") }
        AppMenuSeparator { }
        AppMenu {
            title: qsTr("Run mode")
            AppMenuItem { text: qsTr("Manual"); mark: bar.st.runMode === "manual"; onTriggered: bar.run("runmode:manual") }
            AppMenuItem { text: qsTr("Semi-auto"); mark: (bar.st.runMode || "semi_auto") === "semi_auto"; onTriggered: bar.run("runmode:semi_auto") }
            AppMenuItem { text: qsTr("Auto"); mark: bar.st.runMode === "auto"; onTriggered: bar.run("runmode:auto") }
        }
        AppMenuItem {
            text: bar.showMode ? qsTr("Switch to Edit mode") : qsTr("Switch to Show mode")
            onTriggered: bar.run("mode")
        }
        AppMenuSeparator { }
        // Cue lists: GO acts on the active one; switching is allowed in Show mode.
        AppMenuItem { text: qsTr("New cue list"); shortcut: "Ctrl+Shift+N"; enabled: bar.editable; onTriggered: bar.run("cuelist.new") }
        AppMenu {
            id: listsMenu
            title: qsTr("Active cue list")
            enabled: cueLists.count > 1
            Instantiator {
                model: cueLists.model
                delegate: AppMenuItem {
                    required property string uid
                    required property string name
                    required property bool current
                    text: name
                    mark: current
                    onTriggered: bar.run("cuelist:" + uid)
                }
                onObjectAdded: (i, o) => listsMenu.insertItem(i, o)
                onObjectRemoved: (i, o) => listsMenu.removeItem(o)
            }
        }
        AppMenuSeparator { }
        AppMenuItem { text: qsTr("Reset show timer"); onTriggered: bar.run("show.timer.reset") }
        AppMenuItem { text: qsTr("Pre-show check…"); onTriggered: bar.run("preshow") }
        AppMenuItem { text: qsTr("Notifications…"); onTriggered: bar.run("notifications") }
    }

    // ── View ──
    AppMenu {
        id: viewMenu
        onAboutToHide: bar.menuClosed(3)
        AppMenuItem { text: qsTr("Cue List"); enabled: bar.editable; mark: bar.centerTab === 0; onTriggered: bar.run("tab:0") }
        AppMenuItem { text: qsTr("Board"); enabled: bar.editable; mark: bar.centerTab === 1; onTriggered: bar.run("tab:1") }
        AppMenuItem { text: qsTr("Player"); enabled: bar.editable; mark: bar.centerTab === 2; onTriggered: bar.run("tab:2") }
        AppMenuItem { text: qsTr("Screens"); enabled: bar.editable; mark: bar.centerTab === 3; onTriggered: bar.run("tab:3") }
        AppMenuItem { text: qsTr("Timeline"); enabled: bar.editable; mark: bar.centerTab === 4; onTriggered: bar.run("tab:4") }
        AppMenuSeparator { }
        AppMenuItem { text: qsTr("Toolbar"); enabled: bar.editable; mark: bar.toolbarVisible; onTriggered: bar.run("toggle.toolbar") }
        AppMenuItem { text: qsTr("Library"); enabled: bar.editable; mark: bar.libraryVisible; onTriggered: bar.run("toggle.library") }
        AppMenuItem { text: qsTr("Inspector"); enabled: bar.editable; mark: bar.inspectorVisible; onTriggered: bar.run("toggle.inspector") }
        AppMenuItem { text: qsTr("Mixer"); enabled: bar.editable; mark: bar.mixerVisible; onTriggered: bar.run("toggle.mixer") }
        AppMenuSeparator { }
        AppMenuItem { text: qsTr("Presentation panel"); enabled: bar.editable; onTriggered: bar.run("presentationPanel") }
        AppMenuItem { text: qsTr("Presenter View window"); onTriggered: bar.run("presenter") }
        AppMenuItem { text: qsTr("Show monitor numbers"); onTriggered: bar.run("monitors") }
        AppMenuSeparator { }
        AppMenu {
            title: qsTr("Language")
            AppMenuItem { text: "Русский"; mark: Backend.language === "ru"; onTriggered: bar.run("lang:ru") }
            AppMenuItem { text: "English"; mark: Backend.language === "en"; onTriggered: bar.run("lang:en") }
        }
    }

    // ── Tools ──
    AppMenu {
        id: toolsMenu
        onAboutToHide: bar.menuClosed(4)
        AppMenuItem { text: qsTr("Command palette…"); shortcut: "Ctrl+K"; onTriggered: bar.run("palette") }
        AppMenuSeparator { }
        AppMenuItem { text: qsTr("Equalizer…"); onTriggered: bar.run("equalizer") }
        AppMenuItem { text: qsTr("Веб-управление…"); onTriggered: bar.run("phone") }
        AppMenuItem { text: qsTr("MIDI controllers…"); onTriggered: bar.run("midi") }
        AppMenuItem { text: qsTr("Plugins…"); enabled: bar.editable; onTriggered: bar.run("plugins") }
        AppMenuItem { text: qsTr("Settings…"); enabled: bar.editable; onTriggered: bar.run("settings") }
        AppMenuSeparator { }
        AppMenuItem {
            // information only: how output windows were opened (--windowed-outputs)
            enabled: false
            text: Backend.option("windowedOutputs") !== "" ? qsTr("Outputs: windowed (test mode)")
                                                           : qsTr("Outputs: full screen on displays")
        }
    }

    // ── Help ──
    AppMenu {
        id: helpMenu
        onAboutToHide: bar.menuClosed(5)
        AppMenuItem { text: qsTr("Keyboard shortcuts"); shortcut: "F1"; onTriggered: bar.run("shortcuts") }
        AppMenuSeparator { }
        AppMenuItem { text: qsTr("About Orpheus"); onTriggered: bar.run("about") }
    }
}
