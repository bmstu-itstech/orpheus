import QtQuick
import org.orpheus.ui

// Text with theme defaults.
Text {
    property bool dim: false
    property bool faint: false
    color: faint ? Theme.c.textFaint : (dim ? Theme.c.textDim : Theme.c.text)
    font.pixelSize: Theme.f.md
    font.family: Theme.f.family !== "" ? Theme.f.family : Qt.application.font.family
    elide: Text.ElideRight
    verticalAlignment: Text.AlignVCenter
}
