import QtQuick
import QtQuick.Controls.Basic as C
import QtQuick.Dialogs
import QtCore
import QtQuick.Layouts
import org.orpheus.ui
import "../menu"

// Files panel (§17.2, UI-11): unified file and folder tree without artificial category splits.
// The project's own media folder is the root of the project file tree. Files dragged into the
// panel are saved in the project media folder and imported. Entire folders can be dropped or
// linked and browsed with their full tree structure (like in an IDE).
// Files dragged from the tree onto the cue list, screens, player or timeline are imported as assets.
Rectangle {
    id: lib
    property DragGhost ghost
    property bool editable: true
    color: Theme.c.panel
    clip: true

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
    property var folders: []                    // list of roots: [projectMediaDir, ...linkedFolders]
    property var expanded: ({})
    property var cache: ({})
    property var flat: []
    property string filterText: ""
    property var importedByPath: ({})
    readonly property bool persist: Backend.option("screenshot") === ""
    readonly property string projectKey: Backend.option("project")
    readonly property string projectMediaDir: FsBrowser.projectMediaDir(lib.projectKey)
    readonly property string projectName: {
        const bn = lib.baseName(lib.projectKey)
        if (bn.endsWith(".orpheus")) return bn.substring(0, bn.length - 8)
        if (bn.endsWith(".orpheusshow")) return bn.substring(0, bn.length - 12)
        if (bn.endsWith(".sdshow")) return bn.substring(0, bn.length - 7)
        return bn
    }

    Settings {
        id: folderStore
        category: "library"
        property string foldersByProject: "{}"   // JSON { projectPath: [folder, …] }
    }

    function loadStore() {
        if (!lib.persist) return
        let savedFolders = []
        try {
            const m = JSON.parse(folderStore.foldersByProject || "{}")
            savedFolders = m[lib.projectKey] || []
        } catch (e) { savedFolders = [] }

        const all = []
        if (lib.projectMediaDir !== "") {
            all.push(lib.projectMediaDir)
            if (lib.expanded[lib.projectMediaDir] === undefined) {
                lib.expanded[lib.projectMediaDir] = true
            }
        }
        for (const f of savedFolders) {
            if (f !== lib.projectMediaDir && all.indexOf(f) < 0 && FsBrowser.isDir(f)) {
                all.push(f)
            }
        }
        lib.folders = all
        lib.build()
    }

    function saveStore() {
        if (!lib.persist) return
        let m = {}
        try { m = JSON.parse(folderStore.foldersByProject || "{}") } catch (e) { m = {} }
        m[lib.projectKey] = lib.folders.filter(f => f !== lib.projectMediaDir)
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
            const isProj = (r === lib.projectMediaDir)
            const open = !!lib.expanded[r]
            const name = isProj ? (lib.projectName || qsTr("Project")) : lib.baseName(r)
            out.push({
                path: r,
                name: name,
                depth: 0,
                dir: true,
                kind: "folder",
                root: true,
                isProject: isProj,
                open: open
            })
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
        lib.saveStore()
        lib.build()
    }

    function removeFolder(path) {
        lib.folders = lib.folders.filter(f => f !== path)
        lib.saveStore()
        lib.build()
    }

    function assetFor(path) {
        if (lib.importedByPath[path]) return lib.importedByPath[path]
        const id = Backend.importFileNow(path)
        if (id !== "") lib.importedByPath[path] = id
        return id
    }

    onFilterTextChanged: lib.build()

    Component.onCompleted: {
        lib.loadStore()
        const t = Backend.option("uiTest")
        if (t.indexOf("library-folder:") === 0) {
            lib.addFolder(t.substring(15))
            const sub = lib.flat.find(n => n.dir && !n.root)
            if (sub) lib.toggle(sub.path)
        }
    }

    FolderDialog {
        id: folderPicker
        title: qsTr("Add folder to panel")
        onAccepted: lib.addFolder(FsBrowser.toPath(selectedFolder.toString()))
    }

    FileDialog {
        id: picker
        title: qsTr("Import media files into project")
        fileMode: FileDialog.OpenFiles
        onAccepted: {
            for (let i = 0; i < selectedFiles.length; i++) {
                const p = FsBrowser.toPath(selectedFiles[i].toString())
                if (p === "") continue
                if (lib.projectMediaDir !== "") {
                    const dest = FsBrowser.copyFileTo(p, lib.projectMediaDir)
                    if (dest !== "") Backend.importFileNow(dest)
                } else {
                    Backend.importFileNow(p)
                }
            }
            if (lib.projectMediaDir !== "") lib.refresh(lib.projectMediaDir)
            lib.build()
        }
    }

    AppMenu {
        id: addMenu
        AppMenuItem {
            text: qsTr("Import files…")
            onTriggered: picker.open()
        }
        AppMenuItem {
            text: qsTr("Add folder…")
            onTriggered: folderPicker.open()
        }
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        SectionHeader {
            title: qsTr("Files")
            RowLayout {
                spacing: Theme.sp.xs
                Btn {
                    kind: "ghost"; icon: "+"; width: 26; height: 26
                    enabled: lib.editable
                    tip: qsTr("Add files or folder…")
                    onClicked: addMenu.popup()
                }
                Btn {
                    kind: "ghost"; icon: "↻"; width: 26; height: 26
                    tip: qsTr("Refresh")
                    onClicked: lib.refresh()
                }
            }
        }

        SearchField {
            Layout.fillWidth: true
            Layout.leftMargin: Theme.sp.sm
            Layout.rightMargin: Theme.sp.sm
            Layout.bottomMargin: Theme.sp.sm
            placeholderText: qsTr("Search files…")
            onTextChanged: { Backend.setView("libraryFilter", text); lib.filterText = text }
        }

        ListView {
            id: tree
            Layout.fillWidth: true
            Layout.fillHeight: true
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
                color: (tma.containsMouse || (folderDrop.containsDrag && node.modelData.dir)) && !modelData.msg ? Theme.c.hover : "transparent"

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
                        text: node.modelData.dir ? (node.modelData.isProject ? "▣" : "📁") : lib.kindIcon(node.modelData.kind)
                        color: node.modelData.dir ? (node.modelData.isProject ? Theme.c.accent : Theme.c.textDim) : Theme.c.textDim
                    }
                    Label {
                        Layout.fillWidth: true
                        text: node.modelData.name
                        faint: !!node.modelData.msg
                        font.weight: node.modelData.root ? Font.DemiBold : Font.Normal
                        color: node.modelData.msg ? Theme.c.error : (node.modelData.isProject ? Theme.c.accent : Theme.c.text)
                    }
                    Btn {
                        visible: !!node.modelData.root && tma.containsMouse
                        kind: "ghost"; icon: "↻"; width: 22; height: 22
                        tip: qsTr("Refresh this folder")
                        onClicked: lib.refresh(node.modelData.path)
                    }
                    Btn {
                        visible: !!node.modelData.root && !node.modelData.isProject && tma.containsMouse
                        kind: "ghost"; icon: "✕"; width: 22; height: 22
                        tip: qsTr("Remove folder from panel (files stay on disk)")
                        onClicked: lib.removeFolder(node.modelData.path)
                    }
                }

                DropArea {
                    id: folderDrop
                    anchors.fill: parent
                    enabled: !!node.modelData.dir && lib.editable
                    keys: ["text/uri-list"]
                    onDropped: (drop) => {
                        if (!drop.hasUrls) return
                        for (let i = 0; i < drop.urls.length; i++) {
                            const p = FsBrowser.toPath(drop.urls[i].toString())
                            if (p === "") continue
                            if (FsBrowser.isDir(p)) {
                                FsBrowser.copyDirTo(p, node.modelData.path)
                            } else {
                                const dest = FsBrowser.copyFileTo(p, node.modelData.path)
                                if (dest !== "") Backend.importFileNow(dest)
                            }
                        }
                        lib.refresh(node.modelData.path)
                        lib.expanded[node.modelData.path] = true
                        lib.build()
                        drop.accept()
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
                        if (!pressed || !lib.ghost) return
                        if (!started && Math.abs(e.x - px) + Math.abs(e.y - py) > 6) {
                            if (!lib.editable) return
                            if (node.isFile) {
                                dragId = lib.assetFor(node.modelData.path)
                                if (dragId === "") return
                                started = true
                                lib.ghost.start(node, e.x, e.y, "asset", dragId, node.modelData.name)
                            } else if (node.modelData.dir && !node.modelData.loop) {
                                started = true
                                lib.ghost.start(node, e.x, e.y, "folder", node.modelData.path, node.modelData.name)
                            }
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

            Label {
                anchors.centerIn: parent
                width: parent.width - 2 * Theme.sp.xl
                visible: lib.flat.length <= 1 && (lib.flat.length === 0 || (!lib.flat[0].open || tree.count <= 1))
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.WordWrap
                elide: Text.ElideNone
                text: qsTr("Drag and drop files or folders here.\nFiles will be saved in the project;\nfolders can be browsed as trees.")
                faint: true
            }
        }
    }

    DropArea {
        anchors.fill: parent
        keys: ["text/uri-list"]
        onDropped: (drop) => {
            if (!drop.hasUrls || !lib.editable) return
            for (let i = 0; i < drop.urls.length; i++) {
                const raw = drop.urls[i].toString()
                const p = FsBrowser.toPath(raw)
                if (p === "") continue
                if (FsBrowser.isDir(p)) {
                    lib.addFolder(p)
                } else {
                    if (lib.projectMediaDir !== "") {
                        const dest = FsBrowser.copyFileTo(p, lib.projectMediaDir)
                        if (dest !== "") Backend.importFileNow(dest)
                    } else {
                        Backend.importFileNow(p)
                    }
                }
            }
            if (lib.projectMediaDir !== "") lib.refresh(lib.projectMediaDir)
            lib.build()
            drop.accept()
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
