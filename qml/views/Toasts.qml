import QtQuick
import QtQuick.Layouts
import org.orpheus.ui

// Transient messages: command errors ("what happened → what to do", UI-12), saves, imports,
// new alerts. Critical ones stay until dismissed (UI-16).
Item {
    id: toasts
    width: 380
    height: col.implicitHeight
    ListModel { id: lm }

    function text(level, msg) {
        if (level === "saved" && msg === "settings") return qsTr("Settings saved. Language changes apply after restart.")
        if (level === "saved") return qsTr("Project saved")
        if (msg.indexOf("imported:") === 0) return qsTr("Imported %n file(s)", "", parseInt(msg.substring(9)))
        if (msg === "recovered") return qsTr("Unsaved changes restored")
        return msg
    }
    function push(level, msg, hint) {
        lm.append({ level: level, message: toasts.text(level, msg), hint: hint, sticky: level === "critical", born: Date.now() })
        while (lm.count > 5) lm.remove(0)
    }
    Connections {
        target: Backend
        function onToast(level, message, hint) { toasts.push(level, message, hint) }
    }
    Timer {
        interval: 500
        running: lm.count > 0
        repeat: true
        onTriggered: {
            const now = Date.now()
            for (let i = lm.count - 1; i >= 0; --i) {
                const t = lm.get(i)
                const ttl = t.level === "error" ? 9000 : 4500
                if (!t.sticky && now - t.born > ttl) lm.remove(i)
            }
        }
    }
    Column {
        id: col
        anchors.bottom: parent.bottom
        width: parent.width
        spacing: Theme.sp.sm
        Repeater {
            model: lm
            delegate: Rectangle {
                id: t
                required property int index
                required property string level
                required property string message
                required property string hint
                width: col.width
                height: body.implicitHeight + 2 * Theme.sp.md
                radius: Theme.r.md
                color: Theme.c.raised
                border.color: Theme.levelColor(t.level)
                Rectangle { width: 4; height: parent.height - 8; anchors.verticalCenter: parent.verticalCenter; x: 4; radius: 2; color: Theme.levelColor(t.level) }
                RowLayout {
                    id: body
                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    anchors.leftMargin: Theme.sp.lg
                    anchors.rightMargin: Theme.sp.sm
                    spacing: Theme.sp.sm
                    Label { text: Theme.levelSymbol(t.level); color: Theme.levelColor(t.level); Layout.alignment: Qt.AlignTop }
                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 2
                        Label { Layout.fillWidth: true; text: t.message; wrapMode: Text.WordWrap; elide: Text.ElideNone; maximumLineCount: 4 }
                        Label { Layout.fillWidth: true; visible: t.hint !== ""; text: "→ " + t.hint; wrapMode: Text.WordWrap; elide: Text.ElideNone; dim: true; font.pixelSize: Theme.f.sm }
                    }
                    Btn { kind: "ghost"; icon: "✕"; implicitWidth: 24; implicitHeight: 24; Layout.alignment: Qt.AlignTop; onClicked: lm.remove(t.index) }
                }
            }
        }
    }
}
