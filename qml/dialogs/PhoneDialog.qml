import QtQuick
import QtQuick.Layouts
import org.orpheus.ui

Sheet {
    id: d
    title: qsTr("Веб-управление")
    width: 520; height: 600
    property string playerId
    property var pairing: ({})
    property int index: 0
    property bool busy: false
    readonly property var link: pairing.links?.[index] || null
    onOpened: if (!busy) { busy=true; Backend.request("phoneRemote",playerId) }
    Timer {
        interval: 4000; repeat: true; running: d.visible && !!d.pairing.local
        onTriggered: if (!d.busy) { d.busy=true; Backend.request("phoneRemote",d.playerId) }
    }
    onLinkChanged: qr.requestPaint()
    Connections {
        target: Backend
        function onReply(kind,json) {
            if(kind!=="phoneRemote" && kind!=="phoneStop") return
            const next=JSON.parse(json)
            const previous=d.link?.url
            d.busy=false
            if(JSON.stringify(next)!==JSON.stringify(d.pairing)){
                d.pairing=next
                d.index=Math.max(0,next.links?.findIndex(l=>l.url===previous) ?? 0)
            }
            if(kind==="phoneStop") d.close()
        }
    }
    ColumnLayout {
        anchors.fill: parent; spacing: 10
        Label {
            Layout.fillWidth: true; wrapMode: Text.WordWrap; elide: Text.ElideNone
            text: d.link ? qsTr("Подключите телефон к той же сети. Отсканируйте QR-код или откройте ссылку в браузере.")
                         : (d.pairing.error || (d.pairing.local ? qsTr("Нет сетевого адреса для телефона. Подключите компьютер к Wi-Fi или Ethernet.") : qsTr("Запускаем локальный пульт…")))
        }
        Canvas {
            id: qr
            Layout.alignment: Qt.AlignHCenter; Layout.preferredWidth: 216; Layout.preferredHeight: 216
            visible: !!d.link
            onPaint: {
                if (!d.link) return
                const ctx=getContext("2d"), rows=d.link.rows, n=rows.length
                const cell=Math.floor(width/(n+8)), origin=Math.floor((width-n*cell)/2)
                ctx.fillStyle="white";ctx.fillRect(0,0,width,height);ctx.fillStyle="black"
                for(let y=0;y<n;y++) for(let x=0;x<n;x++) if(rows[y][x]==="1") ctx.fillRect(origin+x*cell,origin+y*cell,cell,cell)
            }
        }
        TextInput {
            Layout.alignment: Qt.AlignHCenter; text: d.link?.url || ""; readOnly: true
            selectByMouse: true; color: Theme.c.text; font.pixelSize: 18
        }
        Btn { visible: (d.pairing.links?.length || 0)>1; Layout.alignment: Qt.AlignHCenter
              text: qsTr("Другой сетевой адрес"); onClicked: d.index=(d.index+1)%d.pairing.links.length }
        Btn { visible: !!d.pairing.local; Layout.alignment: Qt.AlignHCenter
              text: qsTr("Открыть на этом компьютере"); onClicked: Qt.openUrlExternally(d.pairing.local) }
        Label { visible: !!d.pairing.local; Layout.alignment: Qt.AlignHCenter; text: qsTr("Код подключения") }
        Label { Layout.alignment: Qt.AlignHCenter; font.pixelSize: 32; font.letterSpacing: 4; text: d.pairing.code || "" }
        Item { Layout.fillHeight: true }
    }
    footer: [
        Btn { text: qsTr("Выключить пульт"); enabled: !!d.pairing.local && !d.busy; onClicked: { d.busy=true; Backend.request("phoneStop","") } },
        Btn { text: qsTr("Готово"); onClicked: d.close() }
    ]
}
