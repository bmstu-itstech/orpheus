import QtQuick
import QtQuick.Controls.Basic as C
import QtQuick.Layouts
import QtQuick.Window
import QtCore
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
    property string elapsed: "00:00:00"
    property bool identify: false
    property bool audioWarning: false
    property int centerTab: 0
    // View menu toggles (session only)
    property bool libraryVisible: true
    property bool inspectorVisible: true
    property bool mixerVisible: true
    property bool toolbarVisible: true
    // screenshot mode: "--screenshot-view <view>[@WxH]" (e.g. "menu@1280x720")
    readonly property string shotView: Backend.option("screenshotView").split("@")[0]

    // Splitter positions (SplitView.saveState) — per machine, not in screenshot mode.
    readonly property bool persistLayout: Backend.option("screenshot") === ""
    Settings {
        id: layoutStore
        category: "layout"
        property var inner
        property var outer
    }
    function saveLayout() {
        if (!win.persistLayout || !win.layoutReady) return
        layoutStore.inner = innerSplit.saveState()
        layoutStore.outer = outerSplit.saveState()
    }
    property bool layoutReady: false
    function restoreLayout() {
        if (win.persistLayout) {
            if (layoutStore.inner) innerSplit.restoreState(layoutStore.inner)
            if (layoutStore.outer) outerSplit.restoreState(layoutStore.outer)
        }
        win.layoutReady = true
    }

    function send(o) { Backend.send(JSON.stringify(o)) }
    // Finder "open document" (.sdshow double click / Dock drop), see cpp/helpers.cpp.
    function openFileUrl(url) { projectSwitch.openAt(url) }
    function pad(n) { return String(n).padStart(2, "0") }

    property real showStart: 0
    property real showDuration: 0
    property bool showRunning: false
    property string _lastProjectName: ""

    function resetShowTimer() {
        win.showStart = 0
        win.showDuration = 0
        win.showRunning = false
        win.elapsed = "00:00:00"
    }

    onStChanged: {
        if (win.st.projectName !== win._lastProjectName) {
            win._lastProjectName = win.st.projectName || ""
            win.resetShowTimer()
        }
    }

    Timer {
        interval: 250
        running: true
        repeat: true
        triggeredOnStart: true
        onTriggered: {
            const now = new Date()
            win.clock = Qt.formatTime(now, "hh:mm:ss")
            const hasActive = (win.st.active || []).length > 0
            if (hasActive) {
                if (!win.showRunning) {
                    if (win.showStart === 0) win.showStart = Date.now()
                    else win.showStart = Date.now() - win.showDuration
                    win.showRunning = true
                }
                win.showDuration = Date.now() - win.showStart
            } else if (win.showMode) {
                if (win.showRunning && win.showStart > 0) {
                    win.showDuration = Date.now() - win.showStart
                }
            } else if (win.showRunning) {
                win.showRunning = false
            }
            const s = Math.floor(win.showDuration / 1000)
            win.elapsed = win.pad(Math.floor(s / 3600)) + ":" + win.pad(Math.floor(s / 60) % 60) + ":" + win.pad(s % 60)
        }
    }

    // ── keyboard (UI-10): everything unhandled by controls goes to Rust (keys.rs) ──
    function handleKey(e) {
        if (e.isAutoRepeat && (e.key === Qt.Key_Space || e.key === Qt.Key_Escape)) { e.accepted = true; return }
        const area = win.showMode ? "show" : (win.centerTab === 2 ? "player" : "main")
        const r = Backend.keyPressed(e.key, e.modifiers, area)
        if (r === "") return
        e.accepted = true
        if (r === "help") shortcuts.open()
        else if (r === "delete" && win.editable && win.st.selectedId) Backend.removeCue(win.st.selectedId)
        else if (r === "palette") palette.open()
        else if (r === "cuelist.new") win.runCommand("cuelist.new")
    }

    Item {
        id: keyRoot
        anchors.fill: parent
        focus: true
        Keys.onPressed: (e) => win.handleKey(e)

        // In-window menu bar (QML on every OS) — also in Show mode, with editing disabled.
        AppMenuBar {
            id: menuBar
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            st: win.st
            showMode: win.showMode
            recent: win.recent
            centerTab: win.centerTab
            libraryVisible: win.libraryVisible
            inspectorVisible: win.inspectorVisible
            mixerVisible: win.mixerVisible
            toolbarVisible: win.toolbarVisible
            onCommand: (id) => win.runCommand(id)
            onClosed: win.restoreKeyFocus()
        }

        ColumnLayout {
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: menuBar.bottom
            anchors.bottom: parent.bottom
            spacing: 0
            visible: !win.showMode

            MainToolBar {
                id: toolBar
                Layout.fillWidth: true
                visible: win.toolbarVisible
                st: win.st
                editable: win.editable
                presenterOpen: presenterWin.visible
                identifying: win.identify
                onCommand: (id) => win.runCommand(id)
                onClosed: win.restoreKeyFocus()
            }
            TransportBar {
                Layout.fillWidth: true
                st: win.st
                clock: win.clock
                elapsed: win.elapsed
                onModePicked: (mode) => win.runCommand("runmode:" + mode)
            }
            // Resizable areas: drag the thin borders; sizes persist per machine (QtCore Settings,
            // not in screenshot mode). Outer split = work area above | mixer below.
            C.SplitView {
                id: outerSplit
                Layout.fillWidth: true
                Layout.fillHeight: true
                orientation: Qt.Vertical
                handle: SplitHandle { orientation: Qt.Vertical }
                onResizingChanged: if (!resizing) win.saveLayout()

                C.SplitView {
                    id: innerSplit
                    C.SplitView.fillHeight: true
                    C.SplitView.minimumHeight: 240
                    orientation: Qt.Horizontal
                    handle: SplitHandle { orientation: Qt.Horizontal }
                    onResizingChanged: if (!resizing) win.saveLayout()

                    LibraryPanel {
                        visible: win.libraryVisible
                        C.SplitView.preferredWidth: Theme.s.sidebar
                        C.SplitView.minimumWidth: 180
                        C.SplitView.maximumWidth: 560
                        ghost: ghost
                        editable: win.editable
                    }
                    ColumnLayout {
                        C.SplitView.fillWidth: true
                        C.SplitView.minimumWidth: 420
                        spacing: 0
                        Rectangle {
                            Layout.fillWidth: true
                            Layout.preferredHeight: 38
                            color: Theme.c.panel
                            TabStrip {
                                anchors.left: parent.left
                                anchors.leftMargin: Theme.sp.sm
                                anchors.bottom: parent.bottom
                                model: [qsTr("Cue List"), qsTr("Board"), qsTr("Player"), qsTr("Screens"), qsTr("Timeline")]
                                current: win.centerTab
                                onPicked: (i) => { win.centerTab = i; keyRoot.forceActiveFocus() }
                            }
                            Divider { anchors.bottom: parent.bottom; width: parent.width }
                        }
                        StackLayout {
                            Layout.fillWidth: true
                            Layout.fillHeight: true
                            clip: true   // a wide view never draws under the inspector
                            currentIndex: win.centerTab
                            CueListView { ghost: ghost; editable: win.editable; selectedId: win.st.selectedId || "" }
                            BoardView { ghost: ghost; editable: win.editable; onEditRequested: { win.inspectorVisible = true; rightTabs.current = 0 } }
                            PlayerView { st: win.st; ghost: ghost; editable: win.editable }
                            ScreensView { st: win.st; ghost: ghost; onIdentifyRequested: win.identifyMonitors() }
                            TimelineView { id: timelineView; ghost: ghost; editable: win.editable }
                        }
                    }
                    Rectangle {
                        visible: win.inspectorVisible
                        C.SplitView.preferredWidth: Theme.s.inspector
                        C.SplitView.minimumWidth: 240
                        C.SplitView.maximumWidth: 640
                        color: Theme.c.panel
                        ColumnLayout {
                            anchors.fill: parent
                            spacing: 0
                            Rectangle {
                                Layout.fillWidth: true
                                Layout.preferredHeight: 38
                                color: Theme.c.panel
                                TabStrip {
                                    id: rightTabs
                                    onPicked: (i) => current = i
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
                                currentIndex: rightTabs.current
                                InspectorPanel { cue: win.st.selected || null; editable: win.editable }
                                PresenterPanel { st: win.st; compact: true }
                            }
                        }
                    }
                }
                MixerPanel {
                    visible: win.mixerVisible
                    C.SplitView.preferredHeight: Theme.s.mixer
                    C.SplitView.minimumHeight: 96
                    C.SplitView.maximumHeight: 420
                }
            }
            StatusBar {
                Layout.fillWidth: true
                st: win.st
                audioWarning: win.audioWarning
                onAlertsRequested: notifications.open()
            }
        }

        ShowModeView {
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: menuBar.bottom
            anchors.bottom: showStatus.top
            visible: win.showMode
            st: win.st
            clock: win.clock
            elapsed: win.elapsed
            onAlertsRequested: notifications.open()
        }
        StatusBar {
            id: showStatus
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            height: implicitHeight
            visible: win.showMode
            st: win.st
            audioWarning: win.audioWarning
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

    PreshowDialog { id: preshow; onAutoApproved: win.send({ kind: "show.mode", mode: "auto" }) }
    PluginsDialog { id: plugins }
    SettingsDialog { id: settings }
    ShortcutsDialog { id: shortcuts }
    AboutDialog { id: about }
    RecoveryDialog { id: recovery }
    EqualizerDialog { id: eqDialog }
    MidiDialog { id: midiDialog }
    // MIDI mappings bound to a context (cue list / player / presenter) follow the panel in use.
    readonly property string midiContext: presenterWin.active ? "presenter"
                                         : (win.showMode || win.centerTab === 0) ? "cue_list"
                                         : win.centerTab === 2 ? "player" : "global"
    onMidiContextChanged: MidiControl.setContext(win.midiContext)
    NotificationCenter { id: notifications }
    ProjectSwitch { id: projectSwitch; dirty: !!win.st.dirty }
    CommandPalette {
        id: palette
        commands: win.paletteCommands()
        onTriggered: (id) => win.runCommand(id)
        onClosed: keyRoot.forceActiveFocus()
    }

    function openEqualizer(busId, busName) {
        eqDialog.openBus(busId, busName)
    }

    // ── command palette / File menu (§17.3) ──
    property var recent: []
    onActiveChanged: if (active) Backend.shellRequest("recent", "")
    function paletteCommands() {
        const c = [
            { id: "go", title: qsTr("GO — start the next cue"), hint: Labels.shortcut("Space") },
            { id: "stop", title: qsTr("Stop all cues"), hint: "Esc" },
            { id: "pause", title: qsTr("Pause all") },
            { id: "resume", title: qsTr("Resume all") },
            { id: "mode", title: win.showMode ? qsTr("Switch to Edit mode") : qsTr("Switch to Show mode") },
            { id: "save", title: qsTr("Save"), hint: Labels.shortcut("Ctrl+S") },
            { id: "undo", title: qsTr("Undo"), hint: Labels.shortcut("Ctrl+Z") },
            { id: "redo", title: qsTr("Redo"), hint: Labels.shortcut("Ctrl+Shift+Z") },
            { id: "new", title: qsTr("New project…") },
            { id: "open", title: qsTr("Open project…") },
            { id: "demo", title: qsTr("Open demo project") },
            { id: "preshow", title: qsTr("Pre-show check…") },
            { id: "equalizer", title: qsTr("Graphic Equalizer (10 bands)") },
            { id: "midi", title: qsTr("MIDI controllers…") },
            { id: "show.timer.reset", title: qsTr("Reset show timer to 00:00:00") },
            { id: "presenter", title: qsTr("Presenter View window") },
            { id: "monitors", title: qsTr("Show monitor numbers") },
            { id: "notifications", title: qsTr("Notifications…") },
            { id: "toggle.library", title: qsTr("Show/hide the library") },
            { id: "toggle.inspector", title: qsTr("Show/hide the inspector") },
            { id: "toggle.mixer", title: qsTr("Show/hide the mixer") },
            { id: "toggle.toolbar", title: qsTr("Show/hide the toolbar") },
            { id: "plugins", title: qsTr("Plugins…") },
            { id: "settings", title: qsTr("Settings…") },
            { id: "cuelist.new", title: qsTr("New cue list"), hint: Labels.shortcut("Ctrl+Shift+N") },
            { id: "shortcuts", title: qsTr("Keyboard shortcuts"), hint: "F1" },
            { id: "about", title: qsTr("About Orpheus") },
            { id: "quit", title: qsTr("Quit") }
        ]
        for (const r of win.recent) c.push({ id: "recent:" + r.path, title: qsTr("Open recent: %1").arg(r.name), hint: r.path })
        return c
    }
    // Menu bar, toolbar and palette all end here. Editing / project switching is refused in
    // Show mode (SAFE-01) even if a disabled item slipped through (the core blocks edits too).
    function runCommand(id) {
        const editOnly = ["new", "open", "demo", "undo", "redo", "delete", "cut", "paste", "duplicate", "plugins", "settings", "cuelist.new",
                          "toggle.library", "toggle.inspector", "toggle.mixer", "toggle.toolbar", "presentationPanel"]
        if (win.showMode && (editOnly.indexOf(id) >= 0 || id.indexOf("recent:") === 0
                             || id.indexOf("cue.add:") === 0 || id.indexOf("tab:") === 0)) return
        if (id.indexOf("recent:") === 0) return projectSwitch.openRecent(id.substring(7))
        if (id.indexOf("cue.add:") === 0) { const k = id.substring(8); Backend.addCue(k, k === "document" ? "" : Labels.kind(k), ""); return }
        // Cue lists: new (Edit mode) / switch (allowed in Show mode, runtime `transport.list`)
        if (id === "cuelist.new") { win.centerTab = 0; Backend.cueListEdit("new", JSON.stringify({ name: qsTr("Cue List", "new list name") })); return }
        if (id.indexOf("cuelist:") === 0) { win.send({ kind: "transport.list", sequence: id.substring(8) }); Backend.setView("selectedCue", ""); return }
        if (id.indexOf("tab:") === 0) { win.centerTab = Number(id.substring(4)); return }
        if (id === "runmode:auto") { preshow.checkAuto(); return }
        if (id.indexOf("runmode:") === 0) { win.send({ kind: "show.mode", mode: id.substring(8) }); return }
        if (id.indexOf("lang:") === 0) { Backend.setUiLanguage(id.substring(5), true); return }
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
        case "equalizer": win.openEqualizer("Master", qsTr("Master")); break
        case "midi": midiDialog.open(); break
        case "show.timer.reset": win.resetShowTimer(); break
        case "presenter": presenterWin.visible = true; break
        case "monitors": win.identifyMonitors(); break
        case "notifications": notifications.open(); break
        case "plugins": plugins.open(); break
        case "settings": settings.open(); break
        case "shortcuts": shortcuts.open(); break
        case "about": about.open(); break
        case "quit": Qt.quit(); break
        case "palette": palette.open(); break
        case "delete": if (win.st.selectedId) Backend.removeCue(win.st.selectedId); break
        case "duplicate": if (win.st.selectedId) Backend.duplicateCue(win.st.selectedId); break
        case "copy": if (win.st.selectedId) Backend.copyCue(win.st.selectedId); break
        case "cut": if (win.st.selectedId) { Backend.copyCue(win.st.selectedId); Backend.removeCue(win.st.selectedId); } break
        case "paste": Backend.pasteCue(win.st.selectedId || ""); break
        case "toggle.library": win.libraryVisible = !win.libraryVisible; break
        case "toggle.inspector": win.inspectorVisible = !win.inspectorVisible; break
        case "toggle.mixer": win.mixerVisible = !win.mixerVisible; break
        case "toggle.toolbar": win.toolbarVisible = !win.toolbarVisible; break
        case "presentationPanel": win.inspectorVisible = true; rightTabs.current = 1; break
        }
    }
    // After a menu closes, give the keyboard back to the main window (Space = GO) unless a
    // dialog opened from the menu took it.
    function restoreKeyFocus() {
        Qt.callLater(() => {
            const f = win.activeFocusItem
            if (!f || f === win.contentItem || f === keyRoot) keyRoot.forceActiveFocus()
        })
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
        MidiControl.setContext(win.midiContext)
        win.restoreLayout()
        Backend.request("warnings", "")
        if (Backend.option("screenshot") === "") Backend.request("recovery", "")
        if (Backend.option("screenshot") !== "") {
            // optional window size suffix: "main@1280x720"
            const size = /@(\d+)x(\d+)$/.exec(Backend.option("screenshotView"))
            if (size) {
                win.minimumWidth = Math.min(win.minimumWidth, Number(size[1]))
                win.minimumHeight = Math.min(win.minimumHeight, Number(size[2]))
                win.width = Number(size[1]); win.height = Number(size[2])
            }
            // "perf": run the first cue and keep going 10 s (frame transport measurement).
            if (win.shotView === "perf") shotTimer.interval = 10000
            if (win.shotView === "timelineperf") shotTimer.interval = 9000
            // "screens-media": Screens tab without test pattern (with ORPHEUS_UI_TEST=screens-play
            // the view drops a video on a layer and logs the preview frames).
            if (win.shotView === "screens-media") shotTimer.interval = 6000
            // "presenter-doc": start the first document cue, then grab Presenter View (real
            // PDF rendering through PDFium or the poppler fallback, ADR 0010).
            if (win.shotView === "presenter-doc") shotTimer.interval = 4000
            prepTimer.start()
            shotTimer.start()
        }
    }
    Timer {
        id: prepTimer
        interval: 400
        onTriggered: {
            const view = win.shotView
            if (view === "show") win.send({ kind: "app.mode", mode: "show" })
            if (view === "presenter") presenterWin.visible = true
            if (view === "presenter-doc") {
                const docCue = JSON.parse(Backend.rowsOf("cues")).find(r => r.kind === "document")
                if (docCue) win.send({ kind: "cue.start", cue: { id: docCue.id } })
                Backend.log("presenter-doc: started " + (docCue ? docCue.id : "no document cue"))
                presenterWin.visible = true
            }
            if (view === "board" || view.indexOf("board-") === 0) win.centerTab = 1
            if (view === "player" || view.indexOf("player-") === 0) win.centerTab = 2
            if (view === "timeline") win.centerTab = 4
            if (view === "timelineperf") { win.centerTab = 4; timelineView.runPerf() }
            if (view === "screens-media" || view === "layers-drop") win.centerTab = 3
            if (view === "screens") {
                win.centerTab = 3
                if (win.st.screenId) win.send({ kind: "screen.test_pattern", target: win.st.screenId, on: true })
            }
            if (view === "inspector" || view === "drop") {
                const rows = JSON.parse(Backend.rowsOf("cues"))
                if (rows.length > 2) Backend.setView("selectedCue", rows[2].id)
            }
            // "inspector:<kind>" selects the first cue of that kind (quiz.timer, document, audio…)
            if (view.indexOf("inspector:") === 0 || view.indexOf("inspector-end:") === 0) {
                const k = view.substring(view.indexOf(":") + 1)
                const c = JSON.parse(Backend.rowsOf("cues")).find(r => r.kind === k)
                if (c) Backend.setView("selectedCue", c.id)
                else Backend.log("inspector: no cue of kind " + k)
            }
            if (view === "eq") win.openEqualizer("Master", qsTr("Master"))
            if (view === "settings") settings.open()
            if (view === "shortcuts") shortcuts.open()
            if (view === "plugins") plugins.open()
            if (view === "alerts") notifications.open()
            if (view === "perf") { win.centerTab = 3; win.send({ kind: "transport.go" }) }
            if (view === "preshow") preshow.open()
            if (view === "palette") palette.open()
            if (view === "about") about.open()
            if (view === "midi") midiDialog.open()
            if (view === "midi-devices") { midiDialog.tab = 1; midiDialog.open() }
            if (view === "midi-monitor") { midiDialog.tab = 2; midiDialog.open() }
            // "menu" opens File; "menu:N" opens the N-th menu (0 File … 5 Help); "overflow"
            // opens the toolbar's » menu (narrow windows)
            if (view === "menu") menuBar.openMenu(0)
            if (view === "overflow") {
                // squeeze the toolbar to show its "»" overflow menu (diagnostics)
                toolBar.Layout.maximumWidth = 320
                toolBar.openOverflowSoon()
            }
            if (view.indexOf("menu:") === 0) menuBar.openMenu(Number(view.substring(5)))
            if (view === "showmenu") { win.send({ kind: "app.mode", mode: "show" }); menuBar.openMenu(0) }

        }
    }
    Timer {
        id: shotTimer
        interval: 1500
        onTriggered: {
            const path = Backend.option("screenshot")
            const w = win.shotView.indexOf("presenter") === 0 ? presenterWin : win
            if (win.shotView === "presenter-doc") Backend.log("presenter-doc: doc " + JSON.stringify(win.st.doc))
            if (WindowGrabber.grab(w, path)) Backend.log("screenshot saved: " + path)
            else Backend.log("screenshot: cannot grab/write " + path)
            Qt.quit()
        }
    }
}
