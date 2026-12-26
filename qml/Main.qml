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
                        id:libraryPanel
                        musicPlayer:win.st.player?.id || ""
                        onShowMusicPlayer:win.centerTab=2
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
                            PlayerView { id: playerPanel; st: win.st; ghost: ghost; editable: win.editable }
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
                    id: mixerPanel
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
    PhoneDialog { id: phoneDialog; playerId: win.st.player?.id || "" }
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
        case "phone": phoneDialog.open(); break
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
            targetDeviceId: deviceId
            targetDisplayIndex: displayIndex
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
            if(kind!=="recent" && kind!=="recovery" && kind!=="warnings") return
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
            if(view==="player-seek-load" && win.st.player) {
                win.centerTab=2
                win.send({kind:"player.play",target:win.st.player.id,playlist:null,item:null})
                seekLoadCheck.start()
            }
            if (view === "mixer-new-bus") mixerPanel.openNewBusDialog()
            if ((view === "player-slide-mix" || view === "player-slide-switch") && win.st.player) {
                win.send({kind:"player.play", target:win.st.player.id, playlist:null, item:null})
                mixCheck.start()
            }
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
            if(view==="player-catalog"){shotTimer.interval=12000;shotTimer.restart();catalogCheck.start()}
            if(view==="player-import" && win.st.player){
                const dir=Backend.option("uiTest")
                if(dir.startsWith("playlist-import:"))
                    Backend.importUrls(JSON.stringify([dir.substring(16)]),"playlist:"+win.st.player.id+":"+win.st.player.playlist)
            }
            if ((view === "player-highlights" || view === "player-queue") && win.st.player)
                win.send({ kind: "player.play", target: win.st.player.id, playlist:null, item:null })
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
            if (view === "phone") phoneDialog.open()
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
        id:catalogCheck;interval:120;repeat:true
        property int stage:0
        property int initial:0
        onTriggered:{
            const c=libraryPanel.catalog
            if(!c||!c.tracks.length)return
            if(stage===0){initial=playerPanel.trackCount;c.beginDrag(c,8,8,c.tracks[0]);stage++}
            else if(stage===1){const p=playerPanel.mapToItem(ghost.parent,playerPanel.width*.25,playerPanel.height-35);ghost.x=p.x-10;ghost.y=p.y-14;stage++}
            else if(stage===2){ghost.finish();stage++}
            else if(stage===3 && playerPanel.trackCount===initial+1){Backend.log("catalog: internal drop OK");c.play(0);stage++}
            else if(stage===4 && c.ready.length>=2){const s=JSON.parse(Backend.playerStatus(c.player));if(s.state==="playing"&&s.item===c.ready[0]){win.send({kind:"player.next",target:c.player,mode:"cut"});stage++}}
            else if(stage===5 && JSON.parse(Backend.playerStatus(c.player)).item===c.ready[1]){Backend.log("catalog: native next OK");stop();shotTimer.interval=250;shotTimer.restart()}
        }
    }
    Timer {
        id: seekLoadCheck
        interval: 100; repeat: true
        property int stage: 0
        property string firstItem: ""
        property real targetUs: 0
        property real issuedAt: 0
        onTriggered: {
            const pid=win.st.player.id, p=JSON.parse(Backend.playerStatus(pid))
            if(p.state!=="playing" || !p.item || !p.duration_us)return
            if(stage===0 && p.position_us>0){
                firstItem=p.item; stage++; win.send({kind:"player.next",target:pid,mode:"cut"})
            } else if(stage===1 && p.item!==firstItem && playerPanel.status.item===p.item){
                issuedAt=Date.now();stage++
                for(const frac of [.8,.2,.6]){
                    targetUs=Math.round(p.duration_us*frac)
                    win.send({kind:"player.seek",target:pid,position_us:targetUs})
                }
            } else if(stage===2 && p.position_us>=targetUs && p.position_us-targetUs<3000000){
                Backend.log("seek-load: last destination reached after "+(Date.now()-issuedAt)+" ms")
                stage++
            } else if(stage===3 && p.item!==firstItem && playerPanel.status.item===p.item
                      && playerPanel.bars.some(v=>v>0) && playerPanel.scores.some(v=>v[0]>0 || v[1]>0)){
                Backend.log("seek-load: next track has waveform and highlights: "+playerPanel.bars.length+"/"+playerPanel.scores.length)
                stop();shotTimer.interval=250;shotTimer.restart()
            }
        }
    }
    Timer {
        id: mixCheck
        interval: 250; repeat: true
        property bool opened: false
        property int stage: 0
        property int initialPage: 0
        property string firstItem: ""
        property int stableTicks: 0
        onTriggered: {
            const player=JSON.parse(Backend.playerStatus(win.st.player.id))
            if (!opened && player.position_us>250000) {
                const doc=JSON.parse(Backend.rowsOf("cues")).find(r=>r.kind==="document")
                if(doc) win.send({kind:"cue.start",cue:{id:doc.id}})
                opened=true
            } else if(opened) {
                const m=JSON.parse(Backend.meters())
                if (win.shotView==="player-slide-switch") {
                    const pid=win.st.player.id, page=win.st.doc?.page
                    const wave=playerPanel.bars.length>0 && JSON.parse(playerPanel.waveRequest)[1]===player.item
                    const music=m.Music?.peakL>0, slide=m.Presentation?.peakL>0
                    const cmd=(kind,extra)=>win.send(Object.assign({kind:kind,target:pid},extra||{}))
                    const mode=v=>cmd("player.mode",{playlist:null,mode:v})
                    const nav=k=>win.send({kind:k,target:"presenter"})
                    const good=slide && wave && (stage===2 ? (!music && player.state==="paused") : (music && player.state==="playing"))
                        && (stage===0 || (stage===1 ? page===initialPage+1 && firstItem!==player.item : page===initialPage))
                        && (stage!==3 || player.position_us>5000000)
                    stableTicks=good ? stableTicks+1 : 0
                    if(stableTicks<3)return
                    Backend.log("transport mix step "+stage+": page "+page+", item "+player.item+", bars "+playerPanel.bars.length)
                    stableTicks=0
                    if(stage===0){firstItem=player.item;initialPage=page;mode("shuffle");cmd("player.next",{mode:"cut"});nav("doc.next")}
                    if(stage===1){cmd("player.pause",{fade_us:0});mode("repeat_one");nav("doc.prev")}
                    if(stage===2){cmd("player.seek",{position_us:5000000});cmd("player.resume");mode("sequential")}
                    if(stage===3){stop();shotTimer.interval=300;shotTimer.restart()}
                    stage++
                    return
                }
                if (m.Music?.rmsL>0 && m.Presentation?.rmsL>0 && m.Master?.rmsL>0 && player.state==="playing") {
                    Backend.log("slide and music active: "+JSON.stringify({position:player.position_us,music:m.Music.rmsL,presentation:m.Presentation.rmsL,master:m.Master.rmsL}))
                    stop(); shotTimer.interval=300; shotTimer.restart()
                }
            }
        }
    }
    Timer {
        id: shotTimer
        interval: win.shotView === "player-seek-load" || win.shotView === "player-slide-switch" ? 75000 : win.shotView === "player-slide-mix" ? 45000 : win.shotView === "player-highlights" || win.shotView === "player-import" ? 3500 : 1500
        onTriggered: {
            const path = Backend.option("screenshot")
            const w = win.shotView.indexOf("presenter") === 0 ? presenterWin : win
            if (win.shotView === "presenter-doc") Backend.log("presenter-doc: doc " + JSON.stringify(win.st.doc))
            if (win.shotView === "player-highlights") Backend.log("highlight graph samples: " + playerPanel.scores.length)
            if(win.shotView==="player-import") Backend.log("playlist import rows: "+playerPanel.trackCount)
            if(win.shotView==="player-queue") Backend.log("upcoming tracks: "+playerPanel.queueCount)
            if (WindowGrabber.grab(w, path)) Backend.log("screenshot saved: " + path)
            else Backend.log("screenshot: cannot grab/write " + path)
            // External browser smoke test: keep the photographed pairing session
            // alive long enough to verify the URL and PIN from the rendered UI.
            if (win.shotView==="phone" && Backend.option("uiTest")==="phone-live") phoneTestExit.start()
            else Qt.quit()
        }
    }
    Timer { id: phoneTestExit; interval: 15000; onTriggered: Qt.quit() }
}
