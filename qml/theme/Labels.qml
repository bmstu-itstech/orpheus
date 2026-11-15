pragma Singleton
import QtQuick

// Translated display names for model enums (cue kinds, states, modes).
QtObject {
    function kind(k) {
        switch (k) {
        case "audio": return qsTr("Audio")
        case "player": return qsTr("Player")
        case "media": return qsTr("Media")
        case "document": return qsTr("Document")
        case "fade": return qsTr("Fade")
        case "screen": return qsTr("Screen")
        case "control": return qsTr("Control")
        case "transport": return qsTr("Transport")
        case "group": return qsTr("Group")
        case "wait": return qsTr("Wait")
        case "memo": return qsTr("Memo")
        case "script": return qsTr("Script")
        case "timeline": return qsTr("Timeline")
        case "quiz.timer":
        case "quiz_timer": return qsTr("Quiz Timer")
        default: return k
        }
    }
    function state(s) {
        switch (s) {
        case "running": return qsTr("Running")
        case "paused": return qsTr("Paused")
        case "armed": return qsTr("Ready")
        case "arming": return qsTr("Loading")
        case "finished": return qsTr("Done")
        case "stopped": return qsTr("Stopped")
        case "failed": return qsTr("Error")
        case "broken": return qsTr("Broken")
        default: return qsTr("Waiting")
        }
    }
    function playlistMode(m) {
        switch (m) {
        case "repeat_one": return qsTr("Repeat track")
        case "repeat_all": return qsTr("Repeat playlist")
        case "shuffle": return qsTr("Shuffle")
        default: return qsTr("Sequential")
        }
    }
    function outputStatus(s) {
        switch (s) {
        case "ok": return qsTr("OK")
        case "missing": return qsTr("Not connected")
        case "fallback": return qsTr("Fallback")
        case "error": return qsTr("Error")
        case "disabled": return qsTr("Disabled")
        default: return qsTr("Waiting")
        }
    }
    // Shortcut text for menus/tooltips from a portable spec ("Ctrl+Shift+Z", "F1", "Space"):
    // ⇧⌘Z on macOS (Qt maps Cmd to Control there, see keys.rs), Ctrl+Shift+Z elsewhere.
    readonly property bool mac: Qt.platform.os === "osx" || Qt.platform.os === "macos"
    function shortcut(spec) {
        if (!spec) return ""
        const parts = spec.split("+")
        const key = parts.pop()
        if (!mac) {
            const k = key === "Space" ? qsTr("Space") : key
            return parts.concat([k]).join("+")
        }
        const sym = { Ctrl: "⌘", Shift: "⇧", Alt: "⌥", Meta: "⌃" }
        const order = ["Meta", "Alt", "Shift", "Ctrl"]
        const keySym = { Del: "⌫", Space: qsTr("Space") }
        return order.filter(m => parts.indexOf(m) >= 0).map(m => sym[m]).join("") + (keySym[key] || key)
    }
}
