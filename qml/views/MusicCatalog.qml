import QtQuick
import QtQuick.Controls.Basic as C
import QtQuick.Layouts
import org.orpheus.ui

ColumnLayout {
    id: panel
    property DragGhost ghost
    property string player: ""
    property bool editable
    signal showPlayer()
    signal movePanel()
    property string section: "saved"
    property var tracks: []
    property double browseSerial: Date.now()
    property double playSerial: Date.now()
    property bool loading: false
    property int page:0
    property string query:""
    property bool hasMore:false
    property var warmed:({})
    property string message: ""
    property var sequence: []
    property var ready: []
    property bool preparing: false
    property bool radio: false
    property bool extending: false
    property bool settingsOpen: false
    spacing: 3
    function link(t){return "https://music.yandex.ru/track/"+t.id}
    function beginDrag(item,x,y,track){
        showPlayer()
        ghost.start(item,x,y,"yandexTrack",link(track),track.title)
    }
    function browse(kind,q){
        section=kind;query=q||"";page=0;hasMore=true;tracks=[];entries.clear();++browseSerial
        loadPage()
    }
    function loadPage(){
        loading=true;message="Загрузка…"
        const cursor=section==="wave" && tracks.length ? tracks[tracks.length-1].id : query
        Backend.request("musicCatalog",JSON.stringify({section:section,query:cursor,page:page,serial:browseSerial}))
    }
    function play(i){
        if(!player||!editable)return
        ++playSerial;radio=section==="wave";extending=false;message=""
        sequence=tracks.slice(i);ready=[];warmed={};prepare()
    }
    function prepare(){
        const i=ready.length
        if(i>=sequence.length)return
        preparing=true
        Backend.request("musicPrepare",JSON.stringify({player:player,link:link(sequence[i]),after:i?ready[i-1]:"",serial:playSerial}))
        // Fetch ahead concurrently; playlist edits still commit in catalog order.
        for(let j=i+1;j<Math.min(sequence.length,i+4);++j){
            const url=link(sequence[j])
            if(!warmed[url]){warmed[url]=true;Backend.request("musicPrefetch",JSON.stringify({link:url,serial:playSerial}))}
        }
    }
    Timer {
        interval:350;repeat:true;running:panel.sequence.length>0 && !panel.preparing && !panel.extending
        onTriggered:{
            const s=JSON.parse(Backend.playerStatus(panel.player))
            const i=panel.ready.indexOf(s.item)
            if(i<0 || s.state!=="playing" || panel.ready.length-i>2)return
            if(panel.ready.length<panel.sequence.length)panel.prepare()
            else if(panel.radio){
                panel.extending=true
                Backend.request("musicRadioMore",JSON.stringify({section:"wave",query:panel.sequence[panel.sequence.length-1].id,serial:panel.playSerial}))
            }
        }
    }
    Connections {
        target:Backend
        function onReply(kind,raw){
            if(kind!=="musicCatalog" && kind!=="musicPrepare" && kind!=="musicRadioMore")return
            const r=JSON.parse(raw)
            if(kind==="musicCatalog"){
                if(r.serial!==panel.browseSerial)return
                const seen=new Set(panel.tracks.map(t=>t.id)), extra=[]
                for(const t of r.data||[])if(!seen.has(t.id)){seen.add(t.id);extra.push(t);entries.append({trackId:t.id,title:t.title,artist:t.artist||""})}
                panel.hasMore=!r.error && extra.length>0
                panel.tracks=panel.tracks.concat(extra);panel.page++;panel.loading=false
                panel.message=r.error||(panel.tracks.length?"":"Нет треков")
            }else if(r.serial===panel.playSerial){
                if(kind==="musicRadioMore"){
                    panel.extending=false
                    const seen=new Set(panel.sequence.map(t=>t.id))
                    const next=(r.data||[]).filter(t=>!seen.has(t.id))
                    if(!next.length){panel.radio=false;panel.message=r.error||"Больше рекомендаций нет";return}
                    panel.sequence=panel.sequence.concat(next);panel.prepare();return
                }
                panel.preparing=false
                if(r.error){panel.message=r.error;panel.sequence=[];return}
                const first=!panel.ready.length
                panel.ready=panel.ready.concat([r.data.item])
                if(first){
                    Backend.setView("playlist",r.data.playlist)
                    panel.showPlayer()
                    Backend.send(JSON.stringify({kind:"player.play",target:panel.player,playlist:r.data.playlist,item:r.data.item}))
                    if(panel.sequence.length>1)panel.prepare()
                }
            }
        }
    }
    onPlayerChanged:{++playSerial;sequence=[];ready=[];preparing=false;extending=false}
    Component.onCompleted:browse("saved")
    SectionHeader {
        title:"Яндекс Музыка"
        Btn{text:"↕";kind:"ghost";tip:"Переместить панель вверх или вниз";onClicked:panel.movePanel()}
        Btn {text:"⚙";kind:"ghost";tip:"Настроить OAuth-токен";onClicked:panel.settingsOpen=!panel.settingsOpen}
    }
    Field {
        visible:panel.settingsOpen;Layout.fillWidth:true
        echoMode:TextInput.Password;placeholderText:"OAuth-токен ↵"
        onAccepted:{Backend.yandexToken(text);clear();panel.settingsOpen=false;panel.browse(panel.section,search.text)}
    }
    Field {
        id:search;Layout.fillWidth:true;placeholderText:"Трек или исполнитель ↵"
        onAccepted:if(text.trim())panel.browse("search",text.trim())
    }
    RowLayout{
        Layout.fillWidth:true;spacing:2
        Repeater {
            model:[["saved","↓","Скачанные в проект"],["likes","♥","Мне нравится"],["wave","Волна","Моя волна"],["chart","Чарт","Чарт Яндекс Музыки"]]
            Btn {required property var modelData;Layout.fillWidth:true;Layout.minimumWidth:0
                text:modelData[1];kind:panel.section===modelData[0]?"primary":"ghost";tip:modelData[2];onClicked:panel.browse(modelData[0])}
        }
    }
    Label {
        Layout.fillWidth:true;visible:panel.preparing||panel.message!==""
        text:panel.preparing?"Подготовка аудио…":panel.message
        font.pixelSize:Theme.f.sm;wrapMode:Text.Wrap;elide:Text.ElideNone
    }
    ListModel{id:entries}
    ListView {
        Layout.fillWidth:true;Layout.fillHeight:true;clip:true;model:entries
        function maybeMore(){if(count && !panel.loading && panel.hasMore && contentY+height>=contentHeight-84)panel.loadPage()}
        onContentYChanged:maybeMore()
        onHeightChanged:maybeMore()
        footer:Btn{visible:panel.hasMore && !panel.loading;text:"Ещё";onClicked:panel.loadPage()}
        C.ScrollBar.vertical:C.ScrollBar{}
        delegate:Rectangle{
            id:row
            required property string title
            required property string artist
            required property string trackId
            required property int index
            width:ListView.view.width;height:42;color:area.containsMouse?Theme.c.hover:"transparent"
            Column{
                anchors.verticalCenter:parent.verticalCenter;width:parent.width-32
                Label{width:parent.width;text:row.title}
                Label{width:parent.width;text:row.artist;dim:true;font.pixelSize:Theme.f.sm}
            }
            MouseArea{
                id:area;anchors.fill:parent;anchors.rightMargin:30;hoverEnabled:true
                property point origin
                property bool dragging:false
                onPressed:e=>{origin=Qt.point(e.x,e.y);dragging=false}
                onPositionChanged:e=>{
                    if(!pressed||!panel.editable||!panel.ghost)return
                    if(!dragging&&Math.hypot(e.x-origin.x,e.y-origin.y)>6){
                        dragging=true;panel.beginDrag(area,e.x,e.y,{id:row.trackId,title:row.title})
                    }
                    if(dragging){const p=area.mapToItem(panel.ghost.parent,e.x,e.y);panel.ghost.x=p.x-10;panel.ghost.y=p.y-14}
                }
                onReleased:if(dragging){panel.ghost.finish();dragging=false}
                onCanceled:if(dragging){panel.ghost.dragging=false;dragging=false}
                onDoubleClicked:panel.play(row.index)
            }
            Btn{anchors.right:parent.right;anchors.verticalCenter:parent.verticalCenter;width:29;text:"▶";kind:"ghost";enabled:panel.editable;tip:"Воспроизвести основным плеером";onClicked:panel.play(row.index)}
        }
    }
}
