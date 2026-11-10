import QtQuick
import QtQuick.Controls.Basic as C
import QtQuick.Dialogs
import QtCore
import QtQuick.Layouts
import org.orpheus.ui

// Library (§17.2): assets grouped Audio / Video / Images / Documents, live search, import by
// drag & drop from the file manager or the "+" button (UI-11); drag an asset onto the cue list
// or a playlist (CUE-12).
// Second view "Folders": linked folders shown as an expandable tree (lazy, one level per
// expand, FsBrowser). A file dragged out of the tree is imported into the project library at
// drag start (same as "Import media") and then behaves exactly like a library item. Linked
// folders are remembered per project in the machine's UI settings (see `folderStore`).
Rectangle {
    id: lib
    property DragGhost ghost
    property bool editable: true
    color: Theme.c.panel
    clip: true

    function groupTitle(g) {
        switch (g) {
        case "audio": return qsTr("Audio")
        case "video": return qsTr("Video")
        case "image": return qsTr("Images")
        case "document": return qsTr("Documents")
        default: return qsTr("Other")
        }
    }
    function kindIcon(k) {
        switch (k) {
        case "audio": return "♪"
        case "video": return "▶"
        case "image": return "▣"
        case "pdf": case "pptx": return "▤"
        default: return "•"
        }
    }

    // ── folder tree state ──
    property string viewMode: "categories"      // "categories" | "folders"
    property var folders: []                    // linked folder paths (this project)
    property var expanded: ({})
    property var cache: ({})
    property var flat: []
    property string filterText: ""
    property var importedByPath: ({})
    readonly property bool persist: Backend.option("screenshot") === ""
    readonly property string projectKey: Backend.option("project")

    Settings {
        id: folderStore
        category: "library"
        property string viewMode: "categories"
        property string foldersByProject: "{}"   // JSON { projectPath: [folder, …] }
    }
    function loadStore() {
        if (!lib.persist) return
        lib.viewMode = folderStore.viewMode === "folders" ? "folders" : "categories"
        try {
            const m = JSON.parse(folderStore.foldersByProject || "{}")
            lib.folders = m[lib.projectKey] || []
        } catch (e) { lib.folders = [] }
        lib.build()
    }
    function saveStore() {
        if (!lib.persist) return
        folderStore.viewMode = lib.viewMode
        let m = {}
        try { m = JSON.parse(folderStore.foldersByProject || "{}") } catch (e) { m = {} }
        m[lib.projectKey] = lib.folders
        folderStore.foldersByProject = JSON.stringify(m)
    }
    function baseName(p) {
        const t = p.replace(/[\\/]+$/, "")
        const i = Math.max(t.lastIndexOf("/"), t.lastIndexOf("\\"))
        return i >= 0 ? t.substring(i + 1) || t : t
    }
    function listing(dir) {
        if (!lib.cache[dir]) lib.cache[dir] = JSON.parse(FsBrowser.list(dir, false))
        return lib.cache[dir]
    }
    function errorText(code) {
        switch (code) {
        case "not_found": return qsTr("Folder not found")
        case "denied": return qsTr("No permission to read this folder")
        case "not_dir": return qsTr("Not a folder")
        default: return qsTr("Cannot read this folder")
        }
    }
    function addChildren(dir, depth, out) {
        const l = lib.listing(dir)
        if (l.error !== "") {
            out.push({ path: dir + "#err", name: lib.errorText(l.error), detail: l.detail, depth: depth, msg: true })
            return
        }
        const f = lib.filterText.trim().toLowerCase()
        for (const e of l.entries) {
            if (!e.is_dir && f !== "" && e.name.toLowerCase().indexOf(f) < 0) continue
            const open = e.is_dir && !e.loop && !!lib.expanded[e.path]
            out.push({ path: e.path, name: e.name, depth: depth, dir: e.is_dir, kind: e.kind, loop: e.loop, open: open })
            if (open) lib.addChildren(e.path, depth + 1, out)
        }
    }
    function build() {
        const out = []
        for (const r of lib.folders) {
            const open = !!lib.expanded[r]
            out.push({ path: r, name: lib.baseName(r), depth: 0, dir: true, kind: "folder", root: true, open: open })
            if (open) lib.addChildren(r, 1, out)
        }
        lib.flat = out
    }
    function toggle(path) {
        const e = lib.expanded
        if (e[path]) delete e[path]; else e[path] = true
        lib.expanded = e
        lib.build()
    }
    function refresh(root) {
        if (root === undefined) lib.cache = ({})
        else for (const k of Object.keys(lib.cache)) if (k.indexOf(root) === 0) delete lib.cache[k]
        lib.build()
    }
    function addFolder(path) {
        if (path === "" || lib.folders.indexOf(path) >= 0) return
        lib.folders = lib.folders.concat([path])
        lib.expanded[path] = true
        lib.viewMode = "folders"
        lib.saveStore()
        lib.build()
    }
    function removeFolder(path) {
        lib.folders = lib.folders.filter(f => f !== path)
        lib.saveStore()
        lib.build()
    }
    // Asset id for a file of the tree: import (or find) it now, so the drop targets get the
    // same payload as for a library item. "" = could not import (a toast says why).
    function assetFor(path) {
        if (lib.importedByPath[path]) return lib.importedByPath[path]
        const id = Backend.importFileNow(path)
        if (id !== "") lib.importedByPath[path] = id
        return id
    }
    onFilterTextChanged: lib.build()
    Component.onCompleted: {
        lib.loadStore()
        // Diagnostics: ORPHEUS_UI_TEST=library-folder:<path> shows that folder as a tree.
        const t = Backend.option("uiTest")
        if (t.indexOf("library-folder:") === 0) {
            lib.addFolder(t.substring(15))
            const sub = lib.flat.find(n => n.dir && !n.root)
            if (sub) lib.toggle(sub.path)
        }
    }

    Rows { id: assets; source: "assets" }
    FolderDialog {
        id: folderPicker
        title: qsTr("Add folder to the library")
        onAccepted: lib.addFolder(FsBrowser.toPath(selectedFolder.toString()))
    }
    FileDialog {
        id: picker
        title: qsTr("Import media")
        fileMode: FileDialog.OpenFiles
        onAccepted: Backend.importUrls(JSON.stringify(selectedFiles.map(u => u.toString())), "library")
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        SectionHeader {
            title: qsTr("Library")
            Btn {
                kind: "ghost"; icon: "+"; width: 26; height: 26
                enabled: lib.editable
                tip: qsTr("Import media files…")
                onClicked: picker.open()
            }
        }
        RowLayout {
            Layout.fillWidth: true
            Layout.leftMargin: Theme.sp.sm
            Layout.rightMargin: Theme.sp.sm
            Layout.bottomMargin: Theme.sp.sm
            spacing: Theme.sp.sm
            Segmented {
                value: lib.viewMode
                model: [{ value: "categories", text: qsTr("Categories") }, { value: "folders", text: qsTr("Folders") }]
                onPicked: (v) => { lib.viewMode = v; lib.saveStore() }
            }
        }
        RowLayout {
            Layout.fillWidth: true
            Layout.leftMargin: Theme.sp.sm
            Layout.rightMargin: Theme.sp.sm
            Layout.bottomMargin: Theme.sp.sm
            visible: lib.viewMode === "folders"
            spacing: Theme.sp.sm
            Btn {
                Layout.fillWidth: true
                text: qsTr("Add folder…")
                tip: qsTr("Show a folder from disk as a tree and take files from it")
                onClicked: folderPicker.open()
            }
            Btn {
                kind: "ghost"; icon: "↻"; width: 26; height: 26
                tip: qsTr("Refresh folders")
                onClicked: lib.refresh()
            }
        }
        SearchField {
            Layout.fillWidth: true
            Layout.leftMargin: Theme.sp.sm
            Layout.rightMargin: Theme.sp.sm
            Layout.bottomMargin: Theme.sp.sm
            placeholderText: qsTr("Search")
            onTextChanged: { Backend.setView("libraryFilter", text); lib.filterText = text }
        }
        ListView {
            id: tree
            Layout.fillWidth: true
            Layout.fillHeight: true
            visible: lib.viewMode === "folders"
            clip: true
            model: lib.flat
            boundsBehavior: Flickable.StopAtBounds
            C.ScrollBar.vertical: C.ScrollBar { }
            delegate: Rectangle {
                id: node
                required property var modelData
                readonly property bool isFile: !modelData.dir && !modelData.msg
                width: ListView.view.width
                height: 26
                color: tma.containsMouse && !modelData.msg ? Theme.c.hover : "transparent"
                RowLayout {
                    anchors.fill: parent
                    anchors.leftMargin: Theme.sp.sm + node.modelData.depth * 14
                    anchors.rightMargin: Theme.sp.sm
                    spacing: Theme.sp.xs
                    Label {
                        Layout.preferredWidth: 12
                        visible: !!node.modelData.dir
                        text: node.modelData.loop ? "↺" : (node.modelData.open ? "▾" : "▸")
                        dim: true
                        font.pixelSize: Theme.f.sm
                    }
                    Label {
                        Layout.preferredWidth: 14
                        visible: !node.modelData.msg
                        text: node.modelData.dir ? (node.modelData.root ? "▣" : "▤") : lib.kindIcon(node.modelData.kind)
                        color: node.modelData.dir ? Theme.c.accent : Theme.c.textDim
                    }
                    Label {
                        Layout.fillWidth: true
                        text: node.modelData.name
                        faint: !!node.modelData.msg
                        font.weight: node.modelData.root ? Font.DemiBold : Font.Normal
                        color: node.modelData.msg ? Theme.c.error : Theme.c.text
                    }
                    Btn {
                        visible: !!node.modelData.root && tma.containsMouse
                        kind: "ghost"; icon: "↻"; width: 22; height: 22
                        tip: qsTr("Refresh this folder")
                        onClicked: lib.refresh(node.modelData.path)
                    }
                    Btn {
                        visible: !!node.modelData.root && tma.containsMouse
                        kind: "ghost"; icon: "✕"; width: 22; height: 22
                        tip: qsTr("Remove folder from the panel (files stay on disk)")
                        onClicked: lib.removeFolder(node.modelData.path)
                    }
                }
                MouseArea {
                    id: tma
                    anchors.fill: parent
                    anchors.rightMargin: node.modelData.root ? 52 : 0
                    hoverEnabled: true
                    enabled: !node.modelData.msg
                    property bool started: false
                    property string dragId: ""
                    property real px: 0
                    property real py: 0
                    onPressed: (e) => { started = false; dragId = ""; px = e.x; py = e.y }
                    onClicked: if (node.modelData.dir && !node.modelData.loop) lib.toggle(node.modelData.path)
                    onPositionChanged: (e) => {
                        if (!pressed || !lib.ghost || !node.isFile) return
                        if (!started && Math.abs(e.x - px) + Math.abs(e.y - py) > 6) {
                            if (!lib.editable) return
                            dragId = lib.assetFor(node.modelData.path)
                            if (dragId === "") return
                            started = true
                            lib.ghost.start(node, e.x, e.y, "asset", dragId, node.modelData.name)
                        }
                        if (started) {
                            const p = node.mapToItem(lib.ghost.parent, e.x, e.y)
                            lib.ghost.x = p.x - 10
                            lib.ghost.y = p.y - 14
                        }
                    }
                    onReleased: if (started && lib.ghost) lib.ghost.finish()
                    ToolTipLite { text: node.modelData.path; shown: tma.containsMouse && !tma.pressed }
                }
            }
            Column {
                anchors.centerIn: parent
                width: parent.width - 2 * Theme.sp.xl
                visible: lib.folders.length === 0
                spacing: Theme.sp.md
                Label {
                    width: parent.width
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.WordWrap
                    elide: Text.ElideNone
                    text: qsTr("Add a folder to browse it here as a tree and drag files from it")
                    faint: true
                }
                Btn {
                    anchors.horizontalCenter: parent.horizontalCenter
                    kind: "primary"
                    text: qsTr("Add folder…")
                    onClicked: folderPicker.open()
                }
            }
        }
        ListView {
            id: list
            visible: lib.viewMode === "categories"
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            model: assets.model
            boundsBehavior: Flickable.StopAtBounds
            C.ScrollBar.vertical: C.ScrollBar { }
            section.property: "group"
            section.delegate: Item {
                id: sec
                required property string section
                width: ListView.view.width
                height: 30
                Label {
                    anchors.left: parent.left
                    anchors.leftMargin: Theme.sp.md
                    anchors.bottom: parent.bottom
                    anchors.bottomMargin: 4
                    text: "▾  " + lib.groupTitle(sec.section)
                    font.pixelSize: Theme.f.sm
                    font.weight: Font.DemiBold
                    dim: true
                }
            }
            delegate: Rectangle {
                id: row
                required property string uid
                required property string name
                required property string kind
                required property string info
                required property string path
                width: ListView.view.width
                height: 30
                color: ma.containsMouse ? Theme.c.hover : "transparent"
                RowLayout {
                    anchors.fill: parent
                    anchors.leftMargin: Theme.sp.lg
                    anchors.rightMargin: Theme.sp.md
                    spacing: Theme.sp.sm
                    Label { text: lib.kindIcon(row.kind); dim: true; Layout.preferredWidth: 14 }
                    Label { text: row.name; Layout.fillWidth: true }
                    Label { text: row.info; faint: true; font.pixelSize: Theme.f.sm; font.family: Theme.f.mono }
                }
                MouseArea {
                    id: ma
                    anchors.fill: parent
                    hoverEnabled: true
                    preventStealing: true
                    property bool started: false
                    property real px: 0
                    property real py: 0
                    onPressed: (e) => { started = false; px = e.x; py = e.y }
                    onPositionChanged: (e) => {
                        if (!pressed || !lib.ghost) return
                        if (!started && Math.abs(e.x - px) + Math.abs(e.y - py) > 6) {
                            started = true
                            lib.ghost.start(row, e.x, e.y, "asset", row.uid, row.name)
                        }
                        if (started) {
                            const p = row.mapToItem(lib.ghost.parent, e.x, e.y)
                            lib.ghost.x = p.x - 10
                            lib.ghost.y = p.y - 14
                        }
                    }
                    onReleased: if (started && lib.ghost) lib.ghost.finish()
                    ToolTipLite { text: row.path; shown: ma.containsMouse && !ma.pressed }
                }
            }
            Label {
                anchors.centerIn: parent
                width: parent.width - 2 * Theme.sp.xl
                visible: list.count === 0
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.WordWrap
                elide: Text.ElideNone
                text: qsTr("Drop audio, video, images, PDF or PPTX files here")
                faint: true
            }
        }
    }
    DropArea {
        anchors.fill: parent
        keys: ["text/uri-list"]
        onDropped: (drop) => {
            if (drop.hasUrls && lib.editable)
                Backend.importUrls(JSON.stringify(drop.urls.map(u => u.toString())), "library")
        }
        Rectangle {
            anchors.fill: parent
            visible: parent.containsDrag
            color: "transparent"
            border.color: Theme.c.accent
            border.width: 2
            radius: Theme.r.md
        }
    }
    Divider { vertical: true; anchors.right: parent.right; height: parent.height }
}
