import QtQuick
import org.orpheus.ui

// A ListModel kept in sync with Backend rows of one `source` (cues, assets, buses…).
// Rows are patched in place (set/append/remove) so views keep scroll position and selection.
// The `id` field is exposed as the `uid` role (`id` is reserved in QML).
Item {
    id: root
    property string source
    property alias model: lm
    readonly property alias count: lm.count
    property var _cache: []
    property var items: []
    visible: false

    ListModel { id: lm; dynamicRoles: root.source !== "playlistItems" }

    function sync(json) {
        let rows = []
        try { rows = JSON.parse(json) } catch (e) { rows = [] }
        const n = rows.length
        const fixedRows = []
        for (let k = 0; k < n; ++k) {
            fixedRows.push(root.fix(rows[k]))
        }
        root.items = fixedRows
        const common = Math.min(n, lm.count)
        const cache = root._cache
        for (let i = 0; i < common; ++i) {
            const s = JSON.stringify(fixedRows[i])
            if (cache[i] !== s) {
                lm.set(i, fixedRows[i])
                cache[i] = s
            }
        }
        if (lm.count > n) {
            lm.remove(n, lm.count - n)
            cache.length = n
        }
        if(n>common) lm.append(fixedRows.slice(common))
        for (let j = common; j < n; ++j) {
            cache[j] = JSON.stringify(fixedRows[j])
        }
    }
    function fix(row) {
        if (!row) return row
        if (row.id !== undefined && row.uid === undefined) { row.uid = row.id; delete row.id }
        return row
    }
    function get(i) {
        if (root.items && i >= 0 && i < root.items.length) {
            return root.items[i]
        }
        return lm.get(i)
    }

    Component.onCompleted: sync(Backend.rowsOf(source))
    Connections {
        target: Backend
        function onRowsChanged(src, json) { if (src === root.source) root.sync(json) }
    }
}
