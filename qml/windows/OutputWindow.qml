import QtQuick
import QtQuick.Window
import org.orpheus.ui

// One Output (VID-02/03): a frameless, always-on-top window covering the chosen monitor
// (the screen named by Output.device_id, else the screen named like the output, else by
// position: display output N → screen N). The pre-show check (PRE-03) mirrors this rule in
// sd_engine::preshow::choose_display — keep them in sync.
// No native fullscreen (macOS Spaces). Presence and pixel size are reported to the video
// engine; a missing monitor reports `missing` and the show goes on (§8.7).
Window {
    id: ow
    property string outputId
    property string outputName
    property string targetDeviceId
    property int targetDisplayIndex: 1
    property bool windowed: false
    // Only enabled display outputs get a window; others are ignored entirely.
    property bool active: true
    readonly property var screens: Qt.application.screens
    readonly property var target: {
        const list = ow.screens
        for (let i = 0; i < list.length; ++i)
            if (ow.targetDeviceId !== "" && list[i].name === ow.targetDeviceId) return list[i]
        for (let j = 0; j < list.length; ++j)
            if (ow.outputName !== "" && list[j].name === ow.outputName) return list[j]
        return ow.targetDisplayIndex >= 0 && ow.targetDisplayIndex < list.length ? list[ow.targetDisplayIndex] : null
    }
    readonly property bool present: active && (windowed || target !== null)

    title: qsTr("Output: %1").arg(outputName)
    color: "black"
    flags: windowed ? Qt.Window : (Qt.Window | Qt.FramelessWindowHint | Qt.WindowStaysOnTopHint | Qt.WindowDoesNotAcceptFocus)
    visible: present
    width: windowed ? 960 : (target ? target.width : 640)
    height: windowed ? 540 : (target ? target.height : 360)
    screen: !windowed && target ? target : null
    x: !windowed && target ? target.virtualX : 80
    y: !windowed && target ? target.virtualY : 80

    readonly property rect monitorRect: target ? Qt.rect(target.virtualX, target.virtualY, target.width, target.height) : Qt.rect(0, 0, 0, 0)
    function coverMonitor() {
        if (Qt.platform.os === "osx" && visible && present && !windowed && target)
            AudienceWindow.configure(ow, monitorRect, false)
    }
    // Apply after Qt has shown/reconfigured the native window (including hotplug).
    onVisibleChanged: Qt.callLater(coverMonitor)
    onScreenChanged: Qt.callLater(coverMonitor)
    onMonitorRectChanged: Qt.callLater(coverMonitor)

    function report() {
        if (!active) return
        const msg = present ? qsTr("Output «%1» is on").arg(outputName) : qsTr("Monitor for output «%1» is not connected").arg(outputName)
        Backend.outputPresent(outputId, present, msg)
        if (present)
            Backend.outputSize(outputId, Math.round(width * Screen.devicePixelRatio), Math.round(height * Screen.devicePixelRatio))
    }
    onPresentChanged: report()
    onWidthChanged: if (present) report()
    onHeightChanged: if (present) report()
    Component.onCompleted: { report(); Qt.callLater(coverMonitor) }
    Component.onDestruction: if (active) Backend.outputPresent(outputId, false, "output window closed")
    onClosing: if (active) Backend.outputPresent(outputId, false, qsTr("Output window closed"))

    FrameItem {
        id: frame
        anchors.fill: parent
        source: "output:" + ow.outputId
        stretch: true
        pollInterval: 4
    }
    Timer {
        // ORPHEUS_FPS_LOG=1: log display rate vs. frames produced by the engine.
        property real lastPresented: 0
        interval: 2000
        repeat: true
        running: ow.present && Backend.option("fpsLog") !== ""
        onTriggered: {
            const p = Backend.framesPresented()
            Backend.log("output " + ow.outputName + ": shown " + frame.displayFps.toFixed(1) + " fps, produced "
                        + ((p - lastPresented) / 2).toFixed(1) + " fps, " + frame.frameWidth + "x" + frame.frameHeight)
            lastPresented = p
        }
    }
    Text {
        visible: ow.windowed
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.margins: 6
        text: frame.frameWidth + "×" + frame.frameHeight + "  " + frame.displayFps.toFixed(1) + " fps"
        color: "#80ffffff"
        font.pixelSize: 11
    }
}
