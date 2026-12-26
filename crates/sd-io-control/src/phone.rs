//! Project-scoped phone remote. The public page carries no secret; pairing grants
//! control only on that socket, not access to the general HTTP command API.
use crate::{CommandSink, ratelimit::TokenBucket};
use axum::{
    Router,
    extract::{
        State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use qrcodegen::{QrCode, QrCodeEcc};
use sd_model::{Command, CommandPayload as C, CommandSource};
use serde_json::{Value, json};
use std::{
    net::{Ipv4Addr, SocketAddr, TcpListener, UdpSocket},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{Semaphore, oneshot};

struct Session {
    tickets: Mutex<std::collections::VecDeque<String>>,
    persist: Persist,
    code: String,
    player: String,
    sink: Arc<dyn CommandSink>,
    status: Box<dyn Fn() -> Value + Send + Sync>,
    attempts: Mutex<TokenBucket>,
    http_commands: Mutex<TokenBucket>,
    clients: Arc<Semaphore>,
}
type Persist = Box<dyn Fn(&C) + Send + Sync>;

pub struct PhoneRemote {
    code: String,
    port: u16,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl std::fmt::Debug for PhoneRemote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PhoneRemote").finish_non_exhaustive()
    }
}
impl PhoneRemote {
    pub fn start(
        player: String,
        sink: Arc<dyn CommandSink>,
        persist: impl Fn(&C) + Send + Sync + 'static,
        status: impl Fn() -> Value + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).map_err(|e| e.to_string())?;
        Self::listen(listener, player, sink, Box::new(persist), Box::new(status))
    }

    fn addresses() -> Result<Vec<Ipv4Addr>, String> {
        let mut ips: Vec<_> = if_addrs::get_if_addrs()
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter_map(|i| match i.ip() {
                std::net::IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => {
                    Some((i.name, ip))
                }
                _ => None,
            })
            .collect();
        let preferred = UdpSocket::bind("0.0.0.0:0").ok().and_then(|s| {
            s.connect("192.0.2.1:9").ok()?;
            Some(s.local_addr().ok()?.ip())
        });
        // A VPN often owns the default route but its address is unusable by a
        // phone on the venue Wi-Fi. Do not offer those addresses in the QR picker.
        ips.retain(|(name, _)| {
            let n = name.to_ascii_lowercase();
            let virtual_nic = [
                "utun",
                "tun",
                "tap",
                "wg",
                "bridge",
                "docker",
                "veth",
                "vmnet",
                "vbox",
                "tailscale",
                "vethernet",
                "virbr",
                "zt",
            ]
            .iter()
            .any(|prefix| n.starts_with(prefix))
                || n.contains("vpn");
            !virtual_nic
        });
        ips.sort_by_key(|(name, ip)| {
            let n = name.to_ascii_lowercase();
            let lan = ["en", "eth", "wl", "wi-fi", "wireless", "ethernet"]
                .iter()
                .any(|prefix| n.starts_with(prefix));
            (!lan, Some((*ip).into()) != preferred, !ip.is_private(), *ip)
        });
        let mut seen = std::collections::HashSet::new();
        let ips: Vec<_> = ips
            .into_iter()
            .map(|(_, ip)| ip)
            .filter(|ip| seen.insert(*ip))
            .collect();
        Ok(ips)
    }
    fn listen(
        listener: TcpListener,
        player: String,
        sink: Arc<dyn CommandSink>,
        persist: Persist,
        status: Box<dyn Fn() -> Value + Send + Sync>,
    ) -> Result<Self, String> {
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let code = format!(
            "{:06}",
            getrandom::u32().map_err(|e| e.to_string())? % 1_000_000
        );
        let session = Arc::new(Session {
            tickets: Mutex::default(),
            persist,
            code: code.clone(),
            player,
            sink,
            status,
            attempts: Mutex::new(TokenBucket::new(0.2, 10.)),
            http_commands: Mutex::new(TokenBucket::new(60., 80.)),
            clients: Arc::new(Semaphore::new(16)),
        });
        let router = Router::new()
            .route("/", get(|| async { Html(include_str!("phone.html")) }))
            .route("/control", get(upgrade))
            .route(
                "/control/http",
                axum::routing::post(http_control).layer(axum::extract::DefaultBodyLimit::max(256)),
            )
            .with_state(session);
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        let listener = {
            let _guard = rt.enter();
            tokio::net::TcpListener::from_std(listener).map_err(|e| e.to_string())?
        };
        let (stop, rx) = oneshot::channel();
        let thread=std::thread::Builder::new().name("orpheus-phone".into()).spawn(move||rt.block_on(async move{
            tokio::select!{ _=rx=>{}, r=axum::serve(listener,router.into_make_service_with_connect_info::<Destination>())=>{if let Err(e)=r{tracing::warn!("phone remote: {e}")}} }
        })).map_err(|e|e.to_string())?;
        Ok(Self {
            code,
            port,
            stop: Some(stop),
            thread: Some(thread),
        })
    }
    pub fn pairing(&self) -> Value {
        let mut links = vec![];
        for ip in Self::addresses().unwrap_or_default() {
            let url = format!("http://{ip}:{}/", self.port);
            if let Ok(qr) = QrCode::encode_text(&url, QrCodeEcc::Medium) {
                let rows: Vec<String> = (0..qr.size())
                    .map(|y| {
                        (0..qr.size())
                            .map(|x| if qr.get_module(x, y) { '1' } else { '0' })
                            .collect()
                    })
                    .collect();
                links.push(json!({"url":url,"rows":rows}));
            }
        }
        json!({"code":self.code,"links":links,"local":format!("http://127.0.0.1:{}/",self.port)})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::{
        connect_async,
        tungstenite::{Message as Frame, client::IntoClientRequest},
    };

    #[tokio::test]
    async fn http_remote_requires_pairing_and_revokes_ticket() {
        let sink = crate::RecordingSink::new();
        let remote = PhoneRemote::start(
            "music".into(),
            sink.clone(),
            |_| {},
            || json!({"state":"paused"}),
        )
        .unwrap();
        let origin = format!("http://127.0.0.1:{}", remote.port);
        let http = reqwest::Client::new();
        let post = |body: &str| {
            http.post(format!("{origin}/control/http"))
                .header("Origin", &origin)
                .body(body.to_owned())
        };
        assert_eq!(
            http.post(format!("{origin}/control/http"))
                .header("Origin", "http://other.test")
                .body(remote.code.clone())
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
        assert!(
            post("next")
                .send()
                .await
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()["error"]
                .is_string()
        );
        let ack = post(&remote.code)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        let token = ack["ticket"].as_str().unwrap();
        for (body, key) in [("status", "status"), ("next", "ok"), ("logout", "logout")] {
            assert!(
                !post(body)
                    .bearer_auth(token)
                    .send()
                    .await
                    .unwrap()
                    .json::<Value>()
                    .await
                    .unwrap()[key]
                    .is_null()
            );
        }
        assert_eq!(
            post("next")
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(sink.commands().len(), 1);
    }

    #[tokio::test]
    async fn pin_ack_does_not_wait_for_mixer_on_qr_address() {
        let (unblock, gate) = std::sync::mpsc::channel::<()>();
        let gate = Mutex::new(gate);
        let remote = PhoneRemote::start(
            "music".into(),
            crate::RecordingSink::new(),
            |_| {},
            move || {
                let _ = gate.lock().unwrap().recv_timeout(Duration::from_secs(3));
                json!({"buses":[]})
            },
        )
        .unwrap();
        let info = remote.pairing();
        let url = info["links"][0]["url"]
            .as_str()
            .unwrap_or(info["local"].as_str().unwrap());
        let mut req = format!("{}control", url.replace("http:", "ws:"))
            .into_client_request()
            .unwrap();
        req.headers_mut()
            .insert("Origin", url.trim_end_matches('/').parse().unwrap());
        let (mut ws, _) = connect_async(req).await.unwrap();
        ws.send(Frame::text(remote.code.clone())).await.unwrap();
        let ack = tokio::time::timeout(Duration::from_secs(1), ws.next())
            .await
            .expect("PIN must be confirmed while mixer is blocked")
            .unwrap()
            .unwrap();
        assert!(ack.into_text().unwrap().contains("\"paired\":true"));
        drop(unblock);
        assert!(
            ws.next()
                .await
                .unwrap()
                .unwrap()
                .into_text()
                .unwrap()
                .contains("\"status\"")
        );
    }

    #[tokio::test]
    async fn pair_before_control_and_revoke_open_sockets() {
        let sink = crate::RecordingSink::new();
        let remote = PhoneRemote::listen(
            TcpListener::bind("127.0.0.1:0").unwrap(),
            "music".into(),
            sink.clone(),
            Box::new(|_| {}),
            Box::new(|| json!({"state":"paused","buses":[{"id":"bus1"}]})),
        )
        .unwrap();
        let info = remote.pairing();
        let url = info["local"].as_str().unwrap();
        let req = || {
            let mut r = format!("{}control", url.replacen("http:", "ws:", 1))
                .into_client_request()
                .unwrap();
            r.headers_mut()
                .insert("Origin", url.trim_end_matches('/').parse().unwrap());
            r
        };
        let mut foreign = req();
        foreign
            .headers_mut()
            .insert("Origin", "http://elsewhere.test".parse().unwrap());
        assert!(connect_async(foreign).await.is_err());
        let mut wrong_host = req();
        wrong_host
            .headers_mut()
            .insert("Host", "other.test".parse().unwrap());
        wrong_host
            .headers_mut()
            .insert("Origin", "http://other.test".parse().unwrap());
        assert!(connect_async(wrong_host).await.is_err());
        let (mut bad, _) = connect_async(req()).await.unwrap();
        bad.send(Frame::text("slide.next")).await.unwrap();
        assert!(
            bad.next()
                .await
                .unwrap()
                .unwrap()
                .into_text()
                .unwrap()
                .contains("error")
        );
        assert!(sink.commands().is_empty());
        let (mut ws, _) = connect_async(req()).await.unwrap();
        ws.send(Frame::text(info["code"].as_str().unwrap().to_owned()))
            .await
            .unwrap();
        let paired: Value =
            serde_json::from_str(&ws.next().await.unwrap().unwrap().into_text().unwrap()).unwrap();
        let ticket = paired["ticket"].as_str().unwrap();
        drop(ws);
        let (mut ws, _) = connect_async(req()).await.unwrap();
        ws.send(Frame::text(ticket.to_owned())).await.unwrap();
        assert!(
            ws.next()
                .await
                .unwrap()
                .unwrap()
                .into_text()
                .unwrap()
                .contains("\"paired\":true")
        );
        for action in [
            "resume",
            "slide.next",
            "slide.prev",
            "next",
            r#"{"bus":"bus1","pos":0.75,"commit":true,"seq":17}"#,
        ] {
            ws.send(Frame::text(action)).await.unwrap();
            loop {
                let text = ws.next().await.unwrap().unwrap().into_text().unwrap();
                if text.contains("\"ok\"") {
                    if action.starts_with('{') {
                        let reply: Value = serde_json::from_str(&text).unwrap();
                        assert_eq!(reply["seq"], 17);
                        assert_eq!(reply["bus"], "bus1");
                    }
                    break;
                }
                assert!(text.contains("status"));
            }
        }
        let cmds = sink.commands();
        assert!(matches!(&cmds[0].payload,C::PlayerResume{target} if target=="music"));
        assert!(matches!(&cmds[1].payload,C::DocNext{target} if target=="presenter"));
        assert!(matches!(&cmds[2].payload, C::DocPrev { .. }));
        assert!(matches!(&cmds[3].payload, C::PlayerNext { .. }));
        assert!(
            matches!(&cmds[4].payload,C::BusGain{target,db,..} if target=="bus1" && db.abs()<0.001)
        );
        ws.send(Frame::text("logout")).await.unwrap();
        loop {
            let msg = ws.next().await.unwrap().unwrap().into_text().unwrap();
            if msg.contains("\"logout\":true") {
                break;
            }
        }
        let (mut stale, _) = connect_async(req()).await.unwrap();
        stale.send(Frame::text(ticket.to_owned())).await.unwrap();
        assert!(
            stale
                .next()
                .await
                .unwrap()
                .unwrap()
                .into_text()
                .unwrap()
                .contains("error")
        );
        drop(remote);
        assert!(connect_async(req()).await.is_err());
        tokio::time::timeout(Duration::from_secs(2), async {
            while let Some(Ok(frame)) = ws.next().await {
                if matches!(frame, Frame::Close(_)) {
                    break;
                }
                assert!(frame.into_text().unwrap().contains("\"status\""));
            }
        })
        .await
        .unwrap();
    }
}
impl Drop for PhoneRemote {
    fn drop(&mut self) {
        if let Some(tx) = self.stop.take() {
            let _ = tx.send(());
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

// The accepted socket, rather than a list captured at server startup, tells
// us which local address the browser actually connected to (including loopback).
#[derive(Clone)]
struct Destination(Option<SocketAddr>);
impl
    axum::extract::connect_info::Connected<axum::serve::IncomingStream<'_, tokio::net::TcpListener>>
    for Destination
{
    fn connect_info(stream: axum::serve::IncomingStream<'_, tokio::net::TcpListener>) -> Self {
        let _ = stream.io().set_nodelay(true);
        Self(stream.io().local_addr().ok())
    }
}
async fn upgrade(
    State(s): State<Arc<Session>>,
    axum::extract::ConnectInfo(Destination(destination)): axum::extract::ConnectInfo<Destination>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    if !same_origin(destination, &headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Ok(permit) = s.clients.clone().try_acquire_owned() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    ws.max_message_size(256)
        .max_frame_size(256)
        .on_upgrade(move |socket| async move {
            let _permit = permit;
            client(socket, s).await
        })
}
async fn send(ws: &mut WebSocket, v: Value) -> bool {
    ws.send(Message::text(v.to_string())).await.is_ok()
}
fn same_origin(destination: Option<SocketAddr>, headers: &HeaderMap) -> bool {
    let header = |k: &str| headers.get(k).and_then(|v| v.to_str().ok()).unwrap_or("");
    destination.is_some_and(|addr| addr.to_string() == header("host"))
        && header("origin") == format!("http://{}", header("host"))
}
async fn http_control(
    State(s): State<Arc<Session>>,
    axum::extract::ConnectInfo(Destination(destination)): axum::extract::ConnectInfo<Destination>,
    headers: HeaderMap,
    body: String,
) -> Response {
    if !same_origin(destination, &headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Ok(_permit) = s.clients.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let result = if let Some(token) = headers.get("authorization") {
        let token = token
            .to_str()
            .ok()
            .and_then(|h| h.strip_prefix("Bearer "))
            .unwrap_or("");
        if !s
            .tickets
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|t| t == token)
        {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        match body.as_str() {
            "status" => {
                let session = s.clone();
                match tokio::task::spawn_blocking(move || (session.status)()).await {
                    Ok(v) => json!({"status":v}),
                    Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
                }
            }
            "logout" => {
                s.tickets
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .retain(|t| t != token);
                json!({"logout":true})
            }
            action => {
                if !s
                    .http_commands
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .try_take()
                {
                    return StatusCode::TOO_MANY_REQUESTS.into_response();
                }
                command(&s, action).await
            }
        }
    } else {
        pair(&s, &body)
    };
    (
        [(axum::http::header::CACHE_CONTROL, "no-store")],
        axum::Json(result),
    )
        .into_response()
}
fn pair(s: &Session, pin: &str) -> Value {
    let resumed = pin.len() == 64
        && s.tickets
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&pin.to_string());
    let allowed = resumed
        || s.attempts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .try_take();
    if !allowed || (!resumed && pin != s.code) {
        return json!({"error":if allowed{"Неверный код"}else{"Слишком много попыток. Попробуйте позже."}});
    }
    let ticket = if resumed {
        pin.to_string()
    } else {
        let mut bytes = [0u8; 32];
        if getrandom::fill(&mut bytes).is_err() {
            return json!({"error":"Не удалось создать сессию"});
        }
        let t: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let mut tickets = s.tickets.lock().unwrap_or_else(|e| e.into_inner());
        if tickets.len() >= 128 {
            tickets.pop_front();
        }
        tickets.push_back(t.clone());
        t
    };
    json!({"paired":true,"ticket":ticket})
}
async fn client(mut ws: WebSocket, s: Arc<Session>) {
    let Ok(Some(Ok(Message::Text(pin)))) =
        tokio::time::timeout(Duration::from_secs(12), ws.recv()).await
    else {
        return;
    };
    let reply = pair(&s, pin.as_str());
    let ticket = reply["ticket"].as_str().map(str::to_owned);
    if !send(&mut ws, reply).await || ticket.is_none() {
        return;
    }
    let ticket = ticket.unwrap_or_default();
    let mut last = Value::Null;
    let mut tick = tokio::time::interval(Duration::from_millis(50));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut rate = TokenBucket::new(12., 16.);
    let mut fader_rate = TokenBucket::new(35., 40.);
    loop {
        tokio::select! {
            _=tick.tick()=>{
                let session=s.clone();
                let Ok(state)=tokio::task::spawn_blocking(move||(session.status)()).await else{break};
                if last!=state{if !send(&mut ws,json!({"status":state})).await{break}last=state;}
            }
            frame=ws.recv()=>{
                let Some(Ok(frame))=frame else{break};
                let Message::Text(action)=frame else{if matches!(frame,Message::Close(_)){break}continue};
                if action=="logout" {
                    s.tickets.lock().unwrap_or_else(|e|e.into_inner()).retain(|t|t!=&ticket);
                    send(&mut ws,json!({"logout":true})).await;
                    break
                }
                let is_fader=action.starts_with('{');
                if !(if is_fader {fader_rate.try_take()} else {rate.try_take()}) {break}
                if !send(&mut ws,command(&s,action.as_str()).await).await{break}
            }
        }
    }
}
async fn command(s: &Arc<Session>, action: &str) -> Value {
    let target = s.player.clone();
    let mut commit = false;
    let mut gesture = None;
    let cmd = match action {
        "play" => C::PlayerPlay {
            target,
            playlist: None,
            item: None,
        },
        "resume" => C::PlayerResume { target },
        "pause" => C::PlayerPause {
            target,
            fade_us: None,
        },
        "stop" => C::PlayerStop {
            target,
            hard: false,
            fade_us: None,
        },
        "prev" => C::PlayerPrev { target, mode: None },
        "next" => C::PlayerNext { target, mode: None },
        "slide.prev" => C::DocPrev {
            target: "presenter".into(),
        },
        "slide.next" => C::DocNext {
            target: "presenter".into(),
        },
        _ if action.starts_with('{') => {
            #[derive(serde::Deserialize)]
            struct Move {
                bus: String,
                pos: f64,
                commit: bool,
                #[serde(default)]
                seq: u64,
            }
            let Ok(m) = serde_json::from_str::<Move>(action) else {
                return json!({"error":"Некорректный фейдер"});
            };
            if !(0.0..=1.0).contains(&m.pos)
                || !(s.status)()["buses"]
                    .as_array()
                    .is_some_and(|v| v.iter().any(|b| b["id"] == m.bus))
            {
                return json!({"error":"Неизвестный фейдер"});
            }
            commit = m.commit;
            if commit && m.seq != 0 {
                gesture = Some((m.bus.clone(), m.seq));
            }
            C::BusGain {
                target: m.bus,
                db: crate::fader::db_for_command(crate::fader::pos_to_db(m.pos)),
                ramp_us: None,
            }
        }
        _ => return json!({"error":"Неизвестная команда"}),
    };
    let session = s.clone();
    let mut reply = match tokio::task::spawn_blocking(move || {
        let result = session
            .sink
            .submit(Command::new(CommandSource::Http, cmd.clone()));
        if commit && result.is_ok() {
            (session.persist)(&cmd)
        }
        result
    })
    .await
    {
        Ok(Ok(_)) => json!({"ok":true}),
        Ok(Err(e)) => json!({"error":e.to_string()}),
        Err(_) => json!({"error":"Команда прервана"}),
    };
    if let Some((id, seq)) = gesture {
        reply["bus"] = json!(id);
        reply["seq"] = json!(seq);
    }
    reply
}
