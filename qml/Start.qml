pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic as C
import QtQuick.Layouts
import QtQuick.Window
import org.orpheus.ui

// Start phase (no project open): the first-run wizard (UI-13) or the welcome screen
// ("open or create a project"). Ends when a project is chosen (sd-app opens it) or the window
// is closed (the application quits).
C.ApplicationWindow {
    id: win
    width: 980
    height: 680
    minimumWidth: 820
    minimumHeight: 600
    visible: true
    color: Theme.c.bg
    title: wizard ? qsTr("Orpheus — first start") : "Orpheus"

    property bool wizard: Backend.option("startMode") === "wizard"
    readonly property string hint: Backend.option("projectHint")
    readonly property string error: Backend.option("startError")
    // Wizard pages: 0 language, 1 audio, 2 displays, 3 LibreOffice, 4 project.
    property int page: 0
    readonly property int lastPage: 4
    property var settings: ({ language: "", audio_device: "", sample_rate: 48000, buffer_size: 256, libreoffice_path: "" })
    property var devices: []
    property string toneState: ""      // "" | playing | done | error text
    property var office: null
    property bool identify: false

    // Finder "open document" (.sdshow double click / Dock drop), see cpp/helpers.cpp.
    function openFileUrl(url) { Backend.openProject(url, false) }
    function saveSettings(patch) {
        win.settings = Object.assign({}, win.settings, patch)
        Backend.setSettings(JSON.stringify(win.settings))
    }
    function goTo(p) {
        win.page = p
        if (p === 3 && win.office === null) Backend.shellRequest("libreoffice", win.settings.libreoffice_path || "")
        // Screenshot runs must not change the user's settings.
        if (p === win.lastPage && Backend.option("screenshot") === "") Backend.finishFirstRun()
    }

    Connections {
        target: Backend
        function onReply(kind, json) {
            if (kind === "projectChosen") { Qt.exit(0); return }   // sd-app opens the chosen project
            const v = JSON.parse(json)
            if (kind === "settings" && v) win.settings = v
            else if (kind === "audioDevices") win.devices = v || []
            else if (kind === "testTone") win.toneState = v && v.ok ? "done" : (v ? v.error : "error")
            else if (kind === "libreoffice") win.office = v

        }
        // Errors (e.g. "not an Orpheus project") arrive as toasts.
        function onToast(level, message, hint) { if (level === "error") { errorText.text = message; errorText.visible = true } }
    }
    Component.onCompleted: {
        Backend.shellRequest("settings", "")
        Backend.shellRequest("audioDevices", "")
        const view = Backend.option("screenshotView")
        if (view === "wizard-audio") win.goTo(1)
        else if (view === "wizard-displays") win.goTo(2)
        else if (view === "wizard-office") win.goTo(3)
        else if (view === "wizard-project") win.goTo(4)
        if (Backend.option("screenshot") !== "") shotTimer.start()
    }
    Timer {
        id: shotTimer
        interval: 1500
        onTriggered: {
            const path = Backend.option("screenshot")
            if (WindowGrabber.grab(win, path)) Backend.log("screenshot saved: " + path)
            else Backend.log("screenshot: cannot grab/write " + path)
            Qt.quit()
        }
    }

    // "Show monitor numbers"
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

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: Theme.sp.xl
        spacing: Theme.sp.lg

        // ── header: name, language ──
        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.sp.md
            Rectangle {
                implicitWidth: 44; implicitHeight: 44; radius: 22
                color: Theme.c.accentDim
                Label { anchors.centerIn: parent; text: "♪"; font.pixelSize: 24 }
            }
            ColumnLayout {
                spacing: 0
                Label { text: "Orpheus"; font.pixelSize: Theme.f.xxl; font.weight: Font.DemiBold }
                Label { text: qsTr("Show control: sound, video, presentations"); dim: true; font.pixelSize: Theme.f.sm }
            }
            Item { Layout.fillWidth: true }
            Segmented {
                visible: !(win.wizard && win.page === 0)
                value: Backend.language
                model: [ { value: "ru", text: "Русский" }, { value: "en", text: "English" } ]
                onPicked: (v) => { Backend.setUiLanguage(v, true); win.settings = Object.assign({}, win.settings, { language: v }) }
            }
        }

        // ── wizard step indicator ──
        RowLayout {
            visible: win.wizard
            Layout.fillWidth: true
            spacing: Theme.sp.xs
            Repeater {
                model: [qsTr("Welcome"), qsTr("Sound"), qsTr("Monitors"), qsTr("LibreOffice"), qsTr("Project")]
                delegate: Rectangle {
                    id: step
                    required property string modelData
                    required property int index
                    Layout.fillWidth: true
                    implicitHeight: 30
                    radius: Theme.r.md
                    color: step.index === win.page ? Theme.c.accentDim : (step.index < win.page ? Theme.c.raised : Theme.c.panel)
                    border.color: step.index === win.page ? Theme.c.accent : Theme.c.border
                    Label {
                        anchors.centerIn: parent
                        text: (step.index < win.page ? "✓ " : (step.index + 1) + ". ") + step.modelData
                        font.pixelSize: Theme.f.sm
                        dim: step.index > win.page
                    }
                    MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: win.goTo(step.index) }
                }
            }
        }

        // ── content ──
        Rectangle {
            Layout.fillWidth: true
            Layout.fillHeight: true
            radius: Theme.r.lg
            color: Theme.c.panel
            border.color: Theme.c.border

            StackLayout {
                anchors.fill: parent
                anchors.margins: Theme.sp.xl
                currentIndex: win.wizard ? win.page : win.lastPage

                // 0 — welcome / language
                ColumnLayout {
                    spacing: Theme.sp.md
                    Label { text: qsTr("Welcome to Orpheus"); font.pixelSize: Theme.f.xl; font.weight: Font.DemiBold }
                    Label {
                        Layout.fillWidth: true
                        text: qsTr("A few quick steps prepare this computer for a show: the interface language, the sound output, the monitors and LibreOffice for PowerPoint files. Every step can be changed later in Settings.")
                        wrapMode: Text.WordWrap; elide: Text.ElideNone; dim: true
                    }
                    FormRow {
                        Layout.topMargin: Theme.sp.md
                        label: qsTr("Language")
                        labelWidth: 160
                        Segmented {
                            value: Backend.language
                            model: [ { value: "ru", text: "Русский" }, { value: "en", text: "English" } ]
                            onPicked: (v) => { Backend.setUiLanguage(v, true); win.settings = Object.assign({}, win.settings, { language: v }) }
                        }
                    }
                    Label {
                        Layout.fillWidth: true
                        text: qsTr("The language switches immediately.")
                        faint: true; font.pixelSize: Theme.f.sm
                    }
                    Item { Layout.fillHeight: true }
                }

                // 1 — audio device + test tone
                ColumnLayout {
                    spacing: Theme.sp.md
                    Label { text: qsTr("Sound output"); font.pixelSize: Theme.f.xl; font.weight: Font.DemiBold }
                    Label {
                        Layout.fillWidth: true
                        text: qsTr("Choose the audio interface connected to the sound system and play a short test tone.")
                        wrapMode: Text.WordWrap; elide: Text.ElideNone; dim: true
                    }
                    FormRow {
                        label: qsTr("Audio device")
                        labelWidth: 160
                        Select {
                            width: Math.min(parent.width, 420)
                            value: win.settings.audio_device
                            model: [ { value: "", text: qsTr("System default") } ].concat(win.devices.map(n => ({ value: n, text: n })))
                            onPicked: (v) => { win.saveSettings({ audio_device: v }); win.toneState = "" }
                        }
                    }
                    RowLayout {
                        spacing: Theme.sp.md
                        Btn {
                            icon: "♪"
                            text: win.toneState === "playing" ? qsTr("Playing…") : qsTr("Play test tone")
                            enabled: win.toneState !== "playing"
                            onClicked: { win.toneState = "playing"; Backend.shellRequest("testTone", win.settings.audio_device || "") }
                        }
                        Label {
                            visible: win.toneState !== "" && win.toneState !== "playing"
                            text: win.toneState === "done" ? qsTr("✓ Did you hear a 1-second tone? If not, check the cable, the volume and the device.") : "⚠ " + win.toneState
                            color: win.toneState === "done" ? Theme.c.ok : Theme.c.warning
                            Layout.fillWidth: true
                            wrapMode: Text.WordWrap; elide: Text.ElideNone
                        }
                    }
                    Label {
                        Layout.fillWidth: true
                        text: qsTr("The device change applies to projects opened from now on.")
                        faint: true; font.pixelSize: Theme.f.sm
                    }
                    Item { Layout.fillHeight: true }
                }

                // 2 — monitors
                ColumnLayout {
                    spacing: Theme.sp.md
                    Label { text: qsTr("Monitors and projectors"); font.pixelSize: Theme.f.xl; font.weight: Font.DemiBold }
                    Label {
                        Layout.fillWidth: true
                        text: qsTr("Monitor 1 is where Orpheus runs. Video outputs go to the other monitors: output 1 → monitor 2, output 2 → monitor 3 (or the monitor chosen for the output in the Screens tab).")
                        wrapMode: Text.WordWrap; elide: Text.ElideNone; dim: true
                    }
                    Repeater {
                        model: Qt.application.screens
                        delegate: Rectangle {
                            id: scr
                            required property var modelData
                            required property int index
                            Layout.fillWidth: true
                            implicitHeight: 44
                            radius: Theme.r.md
                            color: Theme.c.panelAlt
                            RowLayout {
                                anchors.fill: parent
                                anchors.leftMargin: Theme.sp.md
                                anchors.rightMargin: Theme.sp.md
                                spacing: Theme.sp.md
                                Label { text: String(scr.index + 1); font.pixelSize: Theme.f.xl; font.weight: Font.DemiBold; color: Theme.c.accent }
                                Label { text: scr.modelData.name; Layout.fillWidth: true }
                                Label { text: scr.modelData.width + "×" + scr.modelData.height; dim: true; font.family: Theme.f.mono }
                                Label { text: scr.index === 0 ? qsTr("operator") : qsTr("output %1").arg(scr.index); faint: true }
                            }
                        }
                    }
                    Label {
                        visible: Qt.application.screens.length < 2
                        Layout.fillWidth: true
                        text: qsTr("⚠ Only one monitor is connected. Connect the projector before the show; for rehearsals outputs can be shown as windows.")
                        color: Theme.c.warning
                        wrapMode: Text.WordWrap; elide: Text.ElideNone
                    }
                    Btn { text: qsTr("Show monitor numbers"); icon: "▣"; onClicked: { win.identify = true; identifyTimer.restart() } }
                    Item { Layout.fillHeight: true }
                }

                // 3 — LibreOffice
                ColumnLayout {
                    spacing: Theme.sp.md
                    Label { text: "LibreOffice"; font.pixelSize: Theme.f.xl; font.weight: Font.DemiBold }
                    Label {
                        Layout.fillWidth: true
                        text: qsTr("PowerPoint files (PPTX) are converted with the free LibreOffice. PDF files work without it.")
                        wrapMode: Text.WordWrap; elide: Text.ElideNone; dim: true
                    }
                    Label {
                        Layout.fillWidth: true
                        text: win.office === null ? qsTr("Looking for LibreOffice…")
                             : win.office.found ? "✓ " + qsTr("Found: %1").arg(win.office.detail)
                             : "⚠ " + qsTr("Not found. Install LibreOffice (libreoffice.org) or give the path to soffice.")
                        color: win.office === null ? Theme.c.textDim : (win.office.found ? Theme.c.ok : Theme.c.warning)
                        wrapMode: Text.WordWrap; elide: Text.ElideNone
                    }
                    FormRow {
                        label: qsTr("Path to soffice")
                        labelWidth: 160
                        Field {
                            id: officePath
                            width: Math.min(parent.width, 520)
                            placeholderText: qsTr("found automatically")
                            text: win.settings.libreoffice_path
                        }
                    }
                    Btn {
                        text: qsTr("Check again")
                        onClicked: {
                            win.saveSettings({ libreoffice_path: officePath.text })
                            win.office = null
                            Backend.shellRequest("libreoffice", officePath.text)
                        }
                    }
                    Item { Layout.fillHeight: true }
                }

                // 4 — project (also the whole welcome screen)
                ColumnLayout {
                    spacing: Theme.sp.md
                    Label {
                        text: win.wizard ? qsTr("Your first project") : qsTr("Open or create a project")
                        font.pixelSize: Theme.f.xl; font.weight: Font.DemiBold
                    }
                    Label {
                        Layout.fillWidth: true
                        text: win.hint !== "" ? qsTr("Ready. Open the project you started Orpheus with, or choose another one.")
                             : qsTr("A project is a folder (.orpheus) with the show, its media and settings. Try the demo project to see how it works.")
                        wrapMode: Text.WordWrap; elide: Text.ElideNone; dim: true
                    }
                    Btn {
                        visible: win.hint !== ""
                        kind: "primary"
                        implicitHeight: 44
                        text: qsTr("Open «%1»").arg(win.hint.split("/").pop())
                        onClicked: Backend.openProject(win.hint, false)
                    }
                    ProjectChooser {
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                    }
                }
            }
        }

        Label {
            id: errorText
            Layout.fillWidth: true
            visible: win.error !== ""
            text: win.error
            color: Theme.c.error
            wrapMode: Text.WordWrap; elide: Text.ElideNone
        }

        // ── footer ──
        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.sp.sm
            Btn {
                visible: win.wizard && win.page < win.lastPage
                kind: "ghost"
                text: qsTr("Skip setup")
                tip: qsTr("Everything can be set later in Settings")
                onClicked: win.goTo(win.lastPage)
            }
            Btn {
                visible: !win.wizard
                kind: "ghost"
                text: qsTr("Setup wizard…")
                onClicked: { win.wizard = true; win.goTo(0) }
            }
            Item { Layout.fillWidth: true }
            Label { text: qsTr("Version %1").arg(Backend.option("version")); faint: true; font.pixelSize: Theme.f.xs }
            Btn { visible: win.wizard && win.page > 0; text: qsTr("Back"); onClicked: win.goTo(win.page - 1) }
            Btn { visible: win.wizard && win.page < win.lastPage; kind: "primary"; text: qsTr("Next"); onClicked: win.goTo(win.page + 1) }
        }
    }
}
