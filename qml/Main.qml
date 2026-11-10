import QtQuick
import QtQuick.Controls.Basic as C
import QtQuick.Layouts
import QtQuick.Window
import org.orpheus.ui

// Main window (§17.2). Layout only — state comes from Backend (Rust), actions go back as
// commands. Edit mode: library | cue list / player / screens | inspector, mixer, status bar.
// Show mode (SAFE-01): ShowModeView.
C.ApplicationWindow {
    id: win
    width: 1600
    height: 960
    minimumWidth: 1100
    minimumHeight: 700
    visible: true
    color: Theme.c.bg
    title: (st.projectName ? st.projectName + " — " : "") + "Orpheus" + (st.dirty ? " •" : "")

    readonly property var st: JSON.parse(Backend.stateJson || "{}")
    readonly property bool showMode: st.appMode === "show"
    readonly property bool editable: !showMode
    property string clock: ""
    property real showStart: 0
    property string elapsed: "00:00:00"
    property bool identify: false
    property bool audioWarning: false
    property int centerTab: 0

    function send(o) { Backend.send(JSON.stringify(o)) }
    function pad(n) { return String(n).padStart(2, "0") }

    Timer {
        interval: 500
        running: true
        repeat: true
        triggeredOnStart: true
        onTriggered: {
            const now = new Date()
            win.clock = Qt.formatTime(now, "hh:mm:ss")
            if (win.showStart === 0 && (win.st.active || []).length > 0) win.showStart = Date.now()
            const s = win.showStart > 0 ? Math.floor((Date.now() - win.showStart) / 1000) : 0
            win.elapsed = win.pad(Math.floor(s / 3600)) + ":" + win.pad(Math.floor(s / 60) % 60) + ":" + win.pad(s % 60)
        }
    }

    // ── keyboard (UI-10): everything unhandled by controls goes to Rust (keys.rs) ──
    function handleKey(e) {
        if (e.isAutoRepeat && (e.key === Qt.Key_Space || e.key === Qt.Key_Escape)) { e.accepted = true; return }
        const area = win.showMode ? "show" : (win.centerTab === 1 ? "player" : "main")
        const r = Backend.keyPressed(e.key, e.modifiers, area)
        if (r === "") return
        e.accepted = true
        if (r === "help") shortcuts.open()
        else if (r === "delete" && win.editable && win.st.selectedId) Backend.removeCue(win.st.selectedId)
        else if (r === "palette") palette.open()
    }

    Item {
        id: keyRoot
        anchors.fill: parent
        focus: true
        Keys.onPressed: (e) => win.handleKey(e)

        ColumnLayout {
            anchors.fill: parent
            spacing: 0
            visible: !win.showMode

            TransportBar {
                Layout.fillWidth: true
                st: win.st
                clock: win.clock
                elapsed: win.elapsed
                onMenuRequested: (a) => mainMenu.popup(a, 0, a.height)
            }
            RowLayout {
                Layout.fillWidth: true
                Layout.fillHeight: true
                spacing: 0
                LibraryPanel {
                    Layout.preferredWidth: Theme.s.sidebar
                    Layout.fillHeight: true
                    ghost: ghost
                    editable: win.editable
                }
                ColumnLayout {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    spacing: 0
                    Rectangle {
                        Layout.fillWidth: true
                        Layout.preferredHeight: 38
                        color: Theme.c.panel
                        TabStrip {
                            anchors.left: parent.left
                            anchors.leftMargin: Theme.sp.sm
                            anchors.bottom: parent.bottom
                            model: [qsTr("Cue List"), qsTr("Player"), qsTr("Screens"), qsTr("Timeline")]
                            current: win.centerTab
                            onPicked: (i) => { win.centerTab = i; keyRoot.forceActiveFocus() }
                        }
                        Divider { anchors.bottom: parent.bottom; width: parent.width }
                    }
                    StackLayout {
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        currentIndex: win.centerTab
                        CueListView { ghost: ghost; editable: win.editable; selectedId: win.st.selectedId || "" }
                        PlayerView { st: win.st; ghost: ghost; editable: win.editable }
                        ScreensView { st: win.st; onIdentifyRequested: win.identifyMonitors() }
                        TimelineView { id: timelineView; ghost: ghost; editable: win.editable }
                    }
                }
                Rectangle {
                    Layout.preferredWidth: Theme.s.inspector
                    Layout.fillHeight: true
                    color: Theme.c.panel
                    Divider { vertical: true; height: parent.height }
                    ColumnLayout {
                        anchors.fill: parent
                        anchors.leftMargin: 1
                        spacing: 0
                        Rectangle {
                            Layout.fillWidth: true
                            Layout.preferredHeight: 38
                            color: Theme.c.panel
                            TabStrip {
                                id: rightTabs
                                anchors.left: parent.left
                                anchors.leftMargin: Theme.sp.sm
                                anchors.bottom: parent.bottom
                                model: [qsTr("Inspector"), qsTr("Presentation")]
                            }
                            Btn {
                                anchors.right: parent.right
                                anchors.rightMargin: Theme.sp.sm
                                anchors.verticalCenter: parent.verticalCenter
                                visible: rightTabs.current === 1
                                kind: "ghost"
                                icon: "⧉"
                                tip: qsTr("Open Presenter View in a separate window")
                                onClicked: presenterWin.visible = true
                            }
                            Divider { anchors.bottom: parent.bottom; width: parent.width }
                        }
                        StackLayout {
                            Layout.fillWidth: true
                            Layout.fillHeight: true
                            Layout.margins: Theme.sp.md
                            // never let a child's minimum size push the column wider
                            Layout.minimumWidth: 0
                            Layout.maximumWidth: Theme.s.inspector - 2 * Theme.sp.md
                            currentIndex: rightTabs.current
                            InspectorPanel { cue: win.st.selected || null; editable: win.editable }
                            PresenterPanel { st: win.st; compact: true }
                        }
                    }
                }
            }
            MixerPanel {
                Layout.fillWidth: true
                Layout.preferredHeight: Theme.s.mixer
            }
            StatusBar {
                Layout.fillWidth: true
                st: win.st
                audioWarning: win.audioWarning
                onAlertsRequested: notifications.open()
            }
        }

        ShowModeView {
            anchors.fill: parent
            visible: win.showMode
            st: win.st
            clock: win.clock
            elapsed: win.elapsed
            onAlertsRequested: notifications.open()
        }

        DragGhost { id: ghost }

        Toasts {
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            anchors.rightMargin: Theme.sp.lg
            anchors.bottomMargin: Theme.s.statusBar + Theme.sp.lg
        }
    }

    C.Menu {
        id: mainMenu
        C.MenuItem { text: qsTr("New project…"); onTriggered: projectSwitch.newProject() }
        C.MenuItem { text: qsTr("Open project…"); onTriggered: projectSwitch.openProject() }
        C.Menu {
            id: recentMenu
            title: qsTr("Open recent")
            enabled: win.recent.length > 0
            Instantiator {
                model: win.recent
                delegate: C.MenuItem {
                    required property var modelData
                    text: modelData.name
                    onTriggered: projectSwitch.openRecent(modelData.path)
                }
                onObjectAdded: (i, o) => recentMenu.insertItem(i, o)
                onObjectRemoved: (i, o) => recentMenu.removeItem(o)
            }
        }
        C.MenuItem { text: qsTr("Open demo project"); onTriggered: projectSwitch.openDemo() }
        C.MenuSeparator { }
        C.MenuItem { text: qsTr("Save") + "\t⌘S"; onTriggered: Backend.save() }
        C.MenuItem { text: qsTr("Command palette…") + "\t⌘K"; onTriggered: palette.open() }
        C.MenuItem { text: qsTr("Undo") + (win.st.undoLabel ? " " + win.st.undoLabel : ""); enabled: !!win.st.canUndo && win.editable; onTriggered: win.send({ kind: "edit.undo" }) }
        C.MenuItem { text: qsTr("Redo"); enabled: !!win.st.canRedo && win.editable; onTriggered: win.send({ kind: "edit.redo" }) }
        C.MenuSeparator { }
        C.MenuItem { text: qsTr("Pre-show check…"); onTriggered: preshow.open() }
        C.MenuItem { text: qsTr("Presenter View"); onTriggered: presenterWin.visible = true }
        C.MenuItem { text: qsTr("Show monitor numbers"); onTriggered: win.identifyMonitors() }
        C.MenuItem { text: qsTr("Notifications…"); onTriggered: notifications.open() }
        C.MenuSeparator { }
        C.MenuItem { text: qsTr("Plugins…"); onTriggered: plugins.open() }
        C.MenuItem { text: qsTr("Settings…"); onTriggered: settings.open() }
        C.MenuItem { text: qsTr("Keyboard shortcuts"); onTriggered: shortcuts.open() }
        C.MenuItem { text: qsTr("About Orpheus"); onTriggered: about.open() }
        C.MenuSeparator { }
        C.MenuItem { text: qsTr("Quit"); onTriggered: Qt.quit() }
    }

    PreshowDialog { id: preshow }
    PluginsDialog { id: plugins }
    SettingsDialog { id: settings }
    ShortcutsDialog { id: shortcuts }
    AboutDialog { id: about }
    RecoveryDialog { id: recovery }
    NotificationCenter { id: notifications }
    ProjectSwitch { id: projectSwitch; dirty: !!win.st.dirty }
    CommandPalette {
        id: palette
        commands: win.paletteCommands()
        onTriggered: (id) => win.runCommand(id)
        onClosed: keyRoot.forceActiveFocus()
    }

    // ── command palette / File menu (§17.3) ──
    property var recent: []
    onActiveChanged: if (active) Backend.shellRequest("recent", "")
    function paletteCommands() {
        const c = [
            { id: "go", title: qsTr("GO — start the next cue"), hint: "Space" },
            { id: "stop", title: qsTr("Stop all cues"), hint: "Esc" },
            { id: "pause", title: qsTr("Pause all") },
            { id: "resume", title: qsTr("Resume all") },
            { id: "mode", title: win.showMode ? qsTr("Switch to Edit mode") : qsTr("Switch to Show mode") },
            { id: "save", title: qsTr("Save"), hint: "⌘S" },
            { id: "undo", title: qsTr("Undo"), hint: "⌘Z" },
            { id: "redo", title: qsTr("Redo"), hint: "⌘⇧Z" },
            { id: "new", title: qsTr("New project…") },
            { id: "open", title: qsTr("Open project…") },
            { id: "demo", title: qsTr("Open demo project") },
            { id: "preshow", title: qsTr("Pre-show check…") },
            { id: "presenter", title: qsTr("Presenter View") },
            { id: "monitors", title: qsTr("Show monitor numbers") },
            { id: "notifications", title: qsTr("Notifications…") },
            { id: "plugins", title: qsTr("Plugins…") },
            { id: "settings", title: qsTr("Settings…") },
            { id: "shortcuts", title: qsTr("Keyboard shortcuts"), hint: "F1" },
            { id: "about", title: qsTr("About Orpheus") },
            { id: "quit", title: qsTr("Quit") }
        ]
        for (const r of win.recent) c.push({ id: "recent:" + r.path, title: qsTr("Open recent: %1").arg(r.name), hint: r.path })
        return c
    }
    function runCommand(id) {
        if (id.indexOf("recent:") === 0) return projectSwitch.openRecent(id.substring(7))
        switch (id) {
        case "go": win.send({ kind: "transport.go" }); break
        case "stop": win.send({ kind: "transport.stop", fade_us: null }); break
        case "pause": win.send({ kind: "transport.pause" }); break
        case "resume": win.send({ kind: "transport.resume" }); break
        case "mode": win.send({ kind: "app.mode", mode: win.showMode ? "edit" : "show" }); break
        case "save": Backend.save(); break
        case "undo": win.send({ kind: "edit.undo" }); break
        case "redo": win.send({ kind: "edit.redo" }); break
        case "new": projectSwitch.newProject(); break
        case "open": projectSwitch.openProject(); break
        case "demo": projectSwitch.openDemo(); break
        case "preshow": preshow.open(); break
        case "presenter": presenterWin.visible = true; break
        case "monitors": win.identifyMonitors(); break
        case "notifications": notifications.open(); break
        case "plugins": plugins.open(); break
        case "settings": settings.open(); break
        case "shortcuts": shortcuts.open(); break
        case "about": about.open(); break
        case "quit": Qt.quit(); break
        }
    }

    PresenterWindow { id: presenterWin; st: win.st; visible: false }

    // ── Output windows (VID-02/03) ──
    Rows { id: outputs; source: "outputs" }
    Instantiator {
        model: outputs.model
        delegate: OutputWindow {
            required property string uid
            required property string name
            required property string kind
            required property string deviceId
            required property bool enabled
            required property int displayIndex
            outputId: uid
            outputName: name
            active: kind === "display" && enabled
            windowed: Backend.option("windowedOutputs") !== ""
        }
    }
    // ── "Show monitor numbers" ──
    function identifyMonitors() { win.identify = true; identifyTimer.restart() }
    Timer { id: identifyTimer; interval: 3000; onTriggered: win.identify = false }
    Instantiator {
        model: win.identify ? Qt.application.screens : []
        delegate: MonitorLabel {
            required property var modelData
            required property int index
            target: modelData
            number: index + 1
        }
    }

    // ── start-up: warnings, recovery offer (NFR-06), screenshot mode ──
    Connections {
        target: Backend
        function onReply(kind, json) {
            if (kind === "projectChosen") { Qt.exit(0); return }   // sd-app opens the chosen project
            const v = JSON.parse(json)
            if (kind === "recent") win.recent = (v || []).filter(r => r.exists && r.path !== Backend.option("project"))
            if (kind === "recovery" && v) recovery.open()
            if (kind === "warnings" && v) {
                for (const w of v) {
                    if (w.indexOf("audio device unavailable") === 0) win.audioWarning = true
                    Backend.log("warning: " + w)
                }
            }
        }
    }
    Component.onCompleted: {
        Backend.request("warnings", "")
        if (Backend.option("screenshot") === "") Backend.request("recovery", "")
        if (Backend.option("screenshot") !== "") {
            // "perf": run the first cue and keep going 10 s (frame transport measurement).
            if (Backend.option("screenshotView") === "perf") shotTimer.interval = 10000
            if (Backend.option("screenshotView") === "timelineperf") shotTimer.interval = 9000
            prepTimer.start()
            shotTimer.start()
        }
    }
    Timer {
        id: prepTimer
        interval: 400
        onTriggered: {
            const view = Backend.option("screenshotView")
            if (view === "show") win.send({ kind: "app.mode", mode: "show" })
            if (view === "presenter") presenterWin.visible = true
            if (view === "player") win.centerTab = 1
            if (view === "timeline") win.centerTab = 3
            if (view === "timelineperf") { win.centerTab = 3; timelineView.runPerf() }
            if (view === "screens") {
                win.centerTab = 2
                if (win.st.screenId) win.send({ kind: "screen.test_pattern", target: win.st.screenId, on: true })
            }
            if (view === "inspector" || view === "drop") {
                const rows = JSON.parse(Backend.rowsOf("cues"))
                if (rows.length > 2) Backend.setView("selectedCue", rows[2].id)
            }
            if (view === "alerts") notifications.open()
            if (view === "perf") { win.centerTab = 2; win.send({ kind: "transport.go" }) }
            if (view === "preshow") preshow.open()
            if (view === "palette") palette.open()

        }
    }
    Timer {
        id: shotTimer
        interval: 1500
        onTriggered: {
            const path = Backend.option("screenshot")
            const w = Backend.option("screenshotView") === "presenter" ? presenterWin : win
            if (WindowGrabber.grab(w, path)) Backend.log("screenshot saved: " + path)
            else Backend.log("screenshot: cannot grab/write " + path)
            Qt.quit()
        }
    }
}
