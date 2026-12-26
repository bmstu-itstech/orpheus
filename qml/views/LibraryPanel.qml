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
    property bool musicPlugin: false
    property string musicPlayer: ""
    property bool fileGesture:false
    property bool pendingTree:false
    readonly property alias catalog:catalogLoader.item
    signal showMusicPlayer()
    onMusicPluginChanged: if (!musicPlugin) MusicWebWindow.close()
    Component.onDestruction: if (musicPlugin) MusicWebWindow.close()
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
    property int listingToken: 0
    property string diagnosticRoot: ""
    property var flat: []
    property string filterText: ""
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
        property bool catalogAbove:false
        property real catalogFraction:0.48
    }

    function loadStore() {
        let savedFolders = []
        try {
            const m = JSON.parse(folderStore.foldersByProject || "{}")
            savedFolders = lib.persist ? (m[lib.projectKey] || []) : []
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
        if (!lib.cache[dir]) {
            const token=++lib.listingToken
            lib.cache[dir]={token:token,entries:[],error:""}
            Backend.request("libraryDir",JSON.stringify([dir,token]))
        }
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
        if(fileGesture){pendingTree=true;return}
        pendingTree=false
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

    function importFiles(urls, dest) {
        if (urls.length) Backend.importUrls(JSON.stringify(urls),dest ? "library-copy:"+dest : "library")
    }
    Connections {
        target: Backend
        function onReply(kind, json) {
            if(kind==="plugins") lib.musicPlugin=(JSON.parse(json)||[]).some(p=>p.id==="org.orpheus.yandex-music" && p.state==="active")
            if(kind==="libraryCopied") lib.refresh(JSON.parse(json))
            if(kind!=="libraryDir") return
            const result=JSON.parse(json)
            if(lib.cache[result.dir]?.token!==result.token) return
            lib.cache[result.dir]=result
            if(result.dir===lib.diagnosticRoot){
                lib.diagnosticRoot=""
                const sub=result.entries.find(e=>e.is_dir && !e.loop)
                if(sub) lib.expanded[sub.path]=true
            }
            Qt.callLater(lib.build)
        }
    }

    onFilterTextChanged: lib.build()

    Component.onCompleted: {
        Backend.request("plugins","")
        lib.loadStore()
        const t = Backend.option("uiTest")
        if (t.indexOf("library-folder:") === 0) {
            lib.diagnosticRoot=t.substring(15)
            lib.addFolder(lib.diagnosticRoot)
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
            lib.importFiles(selectedFiles.map(u=>u.toString()),lib.projectMediaDir)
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
        anchors.left:parent.left;anchors.right:parent.right
        y:lib.musicPlugin && folderStore.catalogAbove ? catalogLoader.height+divider.height : 0
        height:lib.height-(lib.musicPlugin?catalogLoader.height+divider.height:0)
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
                        visible: !!node.modelData.root
                        kind: "ghost"; icon: "↻"; width: 22; height: 22
                        tip: qsTr("Refresh this folder")
                        onClicked: lib.refresh(node.modelData.path)
                    }
                    Btn {
                        visible: !!node.modelData.root && !node.modelData.isProject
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
                        lib.importFiles(drop.urls.map(u=>u.toString()),node.modelData.path)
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
                    preventStealing:true
                    function releaseGesture(cancel){
                        if(started && lib.ghost){if(cancel)lib.ghost.dragging=false;else lib.ghost.finish()}
                        started=false;lib.fileGesture=false
                        if(lib.pendingTree)Qt.callLater(lib.build)
                    }

                    onPressed: (e) => { lib.fileGesture=true;started = false; dragId = ""; px = e.x; py = e.y }
                    onClicked: if (!dragId && node.modelData.dir && !node.modelData.loop) lib.toggle(node.modelData.path)
                    onPositionChanged: (e) => {
                        if (!pressed || !lib.ghost) return
                        if (!started && Math.abs(e.x - px) + Math.abs(e.y - py) > 6) {
                            if (!lib.editable) return
                            dragId=node.modelData.path
                            if (node.isFile) {
                                started = true
                                lib.ghost.start(node, e.x, e.y, "mediaFile", node.modelData.path, node.modelData.name)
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
                    onReleased:releaseGesture(false)
                    onCanceled:releaseGesture(true)
                    Component.onDestruction:if(pressed||started)releaseGesture(true)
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
    Loader {
            id:catalogLoader
            visible:active;active:lib.musicPlugin
            x:Theme.sp.sm;width:parent.width-2*x
            height:Math.min(lib.height*.8,Math.max(150,lib.height*folderStore.catalogFraction))
            y:folderStore.catalogAbove?0:lib.height-height
            sourceComponent:MusicCatalog{ghost:lib.ghost;player:lib.musicPlayer;editable:lib.editable;onShowPlayer:lib.showMusicPlayer();onMovePanel:folderStore.catalogAbove=!folderStore.catalogAbove}
    }
    Rectangle{
        id:divider;visible:lib.musicPlugin;height:8;width:lib.width
        y:folderStore.catalogAbove?catalogLoader.height:catalogLoader.y-height
        color:handle.containsMouse||handle.pressed?Theme.c.accent:Theme.c.border
        MouseArea{id:handle;anchors.fill:parent;cursorShape:Qt.SizeVerCursor;hoverEnabled:true;preventStealing:true
            onPositionChanged:e=>{if(pressed){const h=mapToItem(lib,e.x,e.y).y;folderStore.catalogFraction=Math.max(.2,Math.min(.8,(folderStore.catalogAbove?h:lib.height-h)/lib.height))}}
        }
    }

    DropArea {
        anchors.fill: parent
        keys: ["text/uri-list"]
        onDropped: (drop) => {
            if (!drop.hasUrls || !lib.editable) return
            const files=[]
            for (let i = 0; i < drop.urls.length; i++) {
                const raw = drop.urls[i].toString()
                const p = FsBrowser.toPath(raw)
                if (p === "") continue
                if (FsBrowser.isDir(p)) {
                    lib.addFolder(p)
                } else {
                    files.push(raw)
                }
            }
            lib.importFiles(files,lib.projectMediaDir)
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
