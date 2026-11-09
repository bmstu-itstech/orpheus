pragma Singleton
import QtQuick
import org.orpheus.ui

// Design tokens (UI-01) from qml/theme/tokens.json (+ $ORPHEUS_THEME override), dark by
// default (UI-02). Status colours always come with a symbol/label (UI-03).
QtObject {
    id: theme
    readonly property var t: JSON.parse(Backend.themeJson())
    readonly property var c: t.color
    readonly property var sp: t.space
    readonly property var r: t.radius
    readonly property var f: t.font
    readonly property var s: t.size
    readonly property var anim: t.anim

    function stateColor(state) {
        switch (state) {
        case "running": return c.running
        case "paused": return c.warning
        case "armed": case "arming": return c.armed
        case "failed": case "broken": return c.error
        case "finished": case "stopped": return c.finished
        default: return c.idle
        }
    }
    function levelColor(level) {
        switch (level) {
        case "critical": case "error": return c.error
        case "warning": return c.warning
        case "ok": case "saved": return c.ok
        default: return c.info
        }
    }
    function levelSymbol(level) {
        switch (level) {
        case "critical": case "error": return "⚠"
        case "warning": return "⚠"
        case "ok": case "saved": return "✓"
        default: return "●"
        }
    }
}
