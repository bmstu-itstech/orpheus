import QtQuick
import QtQuick.Shapes
import org.orpheus.ui

// Line icon drawn from a 24×24 SVG path (no font/emoji dependency — looks the same on every
// OS). `name` picks a path from the table below.
Item {
    id: ic
    property string name: ""
    property color color: Theme.c.text
    property real size: 18
    implicitWidth: size
    implicitHeight: size

    readonly property var paths: ({
        "new": "M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z M14 3v5h5 M12 11v6 M9 14h6",
        "open": "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z M3 10h18",
        "save": "M5 3h11l3 3v13a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z M8 3v5h7V3 M7 21v-7h10v7",
        "undo": "M9 14L4 9l5-5 M4 9h10.5a5.5 5.5 0 0 1 0 11H11",
        "redo": "M15 14l5-5-5-5 M20 9H9.5a5.5 5.5 0 0 0 0 11H13",
        "preshow": "M9 11l3 3 8-8 M20 12v7a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h11",
        "presenter": "M3 4h18v12H3z M8 20h8 M12 16v4 M7 8h6 M7 11h10",
        "monitors": "M2 5h9v7H2z M13 5h9v7h-9z M6.5 12v3 M17.5 12v3 M4 15h5 M15 15h5",
        "settings": "M4 6h9 M17 6h3 M4 12h3 M11 12h9 M4 18h11 M19 18h1 M15 4v4 M9 10v4 M17 16v4",
        "palette": "M11 11m-7 0a7 7 0 1 0 14 0a7 7 0 1 0-14 0 M21 21l-5-5",
        "more": "M6 7l5 5-5 5 M13 7l5 5-5 5"
    })

    Shape {
        width: 24
        height: 24
        scale: ic.size / 24
        transformOrigin: Item.TopLeft
        preferredRendererType: Shape.CurveRenderer
        ShapePath {
            strokeColor: ic.color
            strokeWidth: 1.8
            fillColor: "transparent"
            capStyle: ShapePath.RoundCap
            joinStyle: ShapePath.RoundJoin
            PathSvg { path: ic.paths[ic.name] || "" }
        }
    }
}
