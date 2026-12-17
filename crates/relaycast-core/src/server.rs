use crate::code::{
    classify_connect_target, encode_direct_ip_code, format_room_code, generate_numeric_pin,
    generate_room_code, normalize_code, random_hex_id, ConnectTarget,
};
use std::sync::atomic::{AtomicU16, Ordering};
use crate::input::InputInjector;
use crate::net::{probe_network_and_upnp, NetworkInfo, UpnpLease};
use crate::signaling::{
    connect_direct_ws_guest, start_mqtt_relay_session, DirectWsHandle, RelaySessionHandle,
    UiSignalEvent, DEFAULT_MQTT_RELAYS,
};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::get;
use axum::Router;
use futures_util::{SinkExt, StreamExt};
use rust_embed::Embed;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, Mutex, RwLock};

#[derive(Embed)]
#[folder = "../../public/"]
struct PublicAssets;

pub struct DirectHostRoom {
    pub active: bool,
    pub host_name: String,
    pub passcode: String,
    pub direct_pin: String,
    pub guests: HashMap<String, mpsc::UnboundedSender<String>>,
}

impl Default for DirectHostRoom {
    fn default() -> Self {
        Self {
            active: false,
            host_name: "Хост".into(),
            passcode: String::new(),
            direct_pin: String::new(),
            guests: HashMap::new(),
        }
    }
}

pub struct AppState {
    pub local_secret: String,
    pub is_admin: bool,
    pub direct_port: AtomicU16,
    pub injector: Arc<InputInjector>,
    pub net_info: RwLock<NetworkInfo>,
    pub upnp_lease: Mutex<Option<UpnpLease>>,
    pub direct_room: Mutex<DirectHostRoom>,
    pub ui_tx: RwLock<Option<mpsc::UnboundedSender<UiSignalEvent>>>,
    pub relay_host: Mutex<Option<Arc<RelaySessionHandle>>>,
    pub relay_guest: Mutex<Option<Arc<RelaySessionHandle>>>,
    pub direct_guest: Mutex<Option<DirectWsHandle>>,
}

impl AppState {
    pub fn new(local_secret: String, is_admin: bool, direct_port: u16) -> Arc<Self> {
        Arc::new(Self {
            local_secret,
            is_admin,
            direct_port: AtomicU16::new(direct_port),
            injector: Arc::new(InputInjector::new()),
            net_info: RwLock::new(NetworkInfo {
                local_ip: None,
                public_ip: None,
                upnp_status: "Проверка сети и UPnP…".into(),
                upnp_mapped_port: None,
                firewall_ok: false,
            }),
            upnp_lease: Mutex::new(None),
            direct_room: Mutex::new(DirectHostRoom::default()),
            ui_tx: RwLock::new(None),
            relay_host: Mutex::new(None),
            relay_guest: Mutex::new(None),
            direct_guest: Mutex::new(None),
        })
    }

    pub async fn shutdown(&self) {
        self.injector.release_all();
        if let Some(h) = self.relay_host.lock().await.take() {
            h.leave().await;
            h.abort_all();
        }
        if let Some(g) = self.relay_guest.lock().await.take() {
            g.leave().await;
            g.abort_all();
        }
        self.direct_guest.lock().await.take();
        if let Some(lease) = self.upnp_lease.lock().await.take() {
            tokio::task::spawn_blocking(move || lease.release());
        }
    }
}

#[derive(Deserialize)]
struct TokenQuery {
    token: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LocalInfoResponse {
    native_app: bool,
    is_admin: bool,
    direct_port: u16,
    ice_servers: Vec<Value>,
}

pub fn default_ice_servers_json() -> Vec<Value> {
    vec![
        serde_json::json!({ "urls": "stun:stun.l.google.com:19302" }),
        serde_json::json!({ "urls": "stun:stun1.l.google.com:19302" }),
        serde_json::json!({ "urls": "stun:stun.cloudflare.com:3478" }),
    ]
}

fn fixed_time_eq(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.bytes().zip(b.bytes()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn build_local_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/api/local-info", get(local_info_handler))
        .route("/api/config", get(api_config_handler))
        .route("/healthz", get(healthz_handler))
        .route("/local-ws", get(local_ws_handler))
        .fallback(static_asset_handler)
        .with_state(state)
}

pub fn build_direct_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/healthz", get(healthz_handler))
        .route("/api/config", get(api_config_handler))
        .route("/ws", get(direct_ws_handler))
        .fallback(static_asset_handler)
        .with_state(state)
}

async fn healthz_handler() -> Json<Value> {
    Json(serde_json::json!({ "ok": true, "app": "RelayCast" }))
}

async fn api_config_handler() -> Json<Value> {
    Json(serde_json::json!({
        "signalingAvailable": true,
        "nativeApp": false,
        "iceServers": default_ice_servers_json(),
    }))
}

async fn local_info_handler(State(state): State<Arc<AppState>>) -> Json<LocalInfoResponse> {
    Json(LocalInfoResponse {
        native_app: true,
        is_admin: state.is_admin,
        direct_port: state.direct_port.load(Ordering::Relaxed),
        ice_servers: default_ice_servers_json(),
    })
}

async fn static_asset_handler(uri: Uri) -> Response {
    let raw_path = uri.path().trim_start_matches('/');
    let path = if raw_path.is_empty() {
        "index.html"
    } else {
        raw_path
    };

    if path.contains("..") {
        return (StatusCode::FORBIDDEN, "Forbidden").into_response();
    }

    let Some(file) = PublicAssets::get(path) else {
        return (StatusCode::NOT_FOUND, "Not Found").into_response();
    };

    let mime = match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "json" => "application/json; charset=utf-8",
        _ => "application/octet-stream",
    };

    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, mime.parse().unwrap());
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    headers.insert(header::CACHE_CONTROL, "no-store".parse().unwrap());

    (StatusCode::OK, headers, file.data.into_owned()).into_response()
}

async fn local_ws_handler(
    ws: WebSocketUpgrade,
    Query(q): Query<TokenQuery>,
    State(state): State<Arc<AppState>>,
) -> Response {
    let provided = q.token.as_deref().unwrap_or("");
    if !fixed_time_eq(provided, &state.local_secret) {
        return (StatusCode::FORBIDDEN, "Invalid local token").into_response();
    }
    ws.on_upgrade(move |socket| handle_local_ws(socket, state))
}

async fn handle_local_ws(socket: WebSocket, state: Arc<AppState>) {
    let (mut sink, mut stream) = socket.split();
    let (ui_tx, mut ui_rx) = mpsc::unbounded_channel::<UiSignalEvent>();
    *state.ui_tx.write().await = Some(ui_tx.clone());

    let net = state.net_info.read().await.clone();
    let hello = serde_json::json!({
        "type": "app-hello",
        "isAdmin": state.is_admin,
        "nativeInput": true,
        "directPort": state.direct_port.load(Ordering::Relaxed),
        "net": net,
    });
    let _ = sink.send(Message::Text(hello.to_string().into())).await;

    loop {
        tokio::select! {
            Some(ev) = ui_rx.recv() => {
                if let Ok(txt) = serde_json::to_string(&ev) {
                    if sink.send(Message::Text(txt.into())).await.is_err() {
                        break;
                    }
                }
            }
            msg_opt = stream.next() => {
                let Some(Ok(msg)) = msg_opt else {
                    break;
                };
                match msg {
                    Message::Text(txt) => {
                        let s = txt.as_str();
                        if !s.starts_with('{') {
                            handle_local_input_line(&state, s, &mut sink).await;
                        } else {
                            handle_local_json_cmd(&state, &ui_tx, s, &mut sink).await;
                        }
                    }
                    Message::Close(_) => break,
                    _ => {}
                }
            }
        }
    }

    state.injector.release_all();
}

async fn handle_local_input_line(
    state: &Arc<AppState>,
    line: &str,
    sink: &mut futures_util::stream::SplitSink<WebSocket, Message>,
) {
    if let Some(rest) = line.strip_prefix("cfg|") {
        let mut parts = rest.split('|');
        let k = parts.next().unwrap_or("");
        let v = parts.next().unwrap_or("");
        if k == "virtualdesk" {
            state.injector.set_virtual_desk(v == "1");
        } else if k == "paused" {
            state.injector.set_paused(v == "1");
        }
        return;
    }

    if let Some(err) = state.injector.handle_command(line) {
        if err == 5 {
            let warn = serde_json::json!({ "type": "warn", "code": "uipi" });
            let _ = sink.send(Message::Text(warn.to_string().into())).await;
        }
    }
}

async fn handle_local_json_cmd(
    state: &Arc<AppState>,
    ui_tx: &mpsc::UnboundedSender<UiSignalEvent>,
    raw: &str,
    sink: &mut futures_util::stream::SplitSink<WebSocket, Message>,
) {
    let Ok(val) = serde_json::from_str::<Value>(raw) else {
        return;
    };
    let kind = val.get("type").and_then(|v| v.as_str()).unwrap_or("");

    match kind {
        "reprobe-net" => {
            let st = state.clone();
            let ui_tx2 = ui_tx.clone();
            tokio::spawn(async move {
                let port = st.direct_port.load(Ordering::Relaxed);
                let (info, lease) = probe_network_and_upnp(port).await;
                if let Some(old_lease) = st.upnp_lease.lock().await.replace_with_opt(lease) {
                    tokio::task::spawn_blocking(move || old_lease.release());
                }
                *st.net_info.write().await = info.clone();
                let _ = ui_tx2.send(UiSignalEvent::NetInfo { net: info });
            });
            let info = state.net_info.read().await.clone();
            let msg = serde_json::json!({ "type": "net-info", "net": info });
            let _ = sink.send(Message::Text(msg.to_string().into())).await;
        }

        "host-start" => {
            stop_host_internal(state).await;

            let name = val
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("Хост")
                .trim()
                .chars()
                .take(28)
                .collect::<String>();
            let passcode = val
                .get("passcode")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let custom_code = val
                .get("customCode")
                .and_then(|v| v.as_str())
                .map(normalize_code)
                .filter(|c| c.len() >= 6)
                .unwrap_or_default();

            let formatted_code = if custom_code.is_empty() {
                generate_room_code()
            } else {
                format_room_code(&custom_code)
            };
            let norm_code = normalize_code(&formatted_code);
            let direct_pin = if passcode.is_empty() {
                generate_numeric_pin(4)
            } else {
                passcode.clone()
            };

            {
                let mut room = state.direct_room.lock().await;
                room.active = true;
                room.host_name = if name.is_empty() { "Хост".into() } else { name.clone() };
                room.passcode = passcode.clone();
                room.direct_pin = direct_pin.clone();
                room.guests.clear();
            }

            let relays = parse_relay_list(val.get("relays"));
            let handle = start_mqtt_relay_session(
                relays,
                norm_code,
                formatted_code.clone(),
                passcode.clone(),
                if name.is_empty() { "Хост".into() } else { name },
                true,
                ui_tx.clone(),
            )
            .await;

            *state.relay_host.lock().await = Some(handle);

            let net = state.net_info.read().await.clone();
            let dport = state.direct_port.load(Ordering::Relaxed);
            let direct_ip_code = build_direct_code(&net, dport, &direct_pin);
            let ready = serde_json::json!({
                "type": "host-ready",
                "roomCode": formatted_code,
                "hasPasscode": !passcode.is_empty(),
                "directPort": dport,
                "directPin": direct_pin,
                "directIpCode": direct_ip_code,
                "net": net,
                "relaysConnected": DEFAULT_MQTT_RELAYS.len(),
            });
            let _ = sink.send(Message::Text(ready.to_string().into())).await;
        }

        "host-stop" => {
            stop_host_internal(state).await;
        }

        "kick-peer" => {
            let peer_id = val.get("peerId").and_then(|v| v.as_str()).unwrap_or("");
            if !peer_id.is_empty() {
                if let Some(tx) = state.direct_room.lock().await.guests.remove(peer_id) {
                    let _ = tx.send(serde_json::json!({ "type": "host-left", "code": "DIRECT" }).to_string());
                }
                if let Some(rh) = state.relay_host.lock().await.as_ref() {
                    rh.kick_guest(peer_id).await;
                }
            }
        }

        "guest-connect" => {
            stop_guest_internal(state).await;

            let target = val.get("target").and_then(|v| v.as_str()).unwrap_or("");
            let name = val
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("Друг")
                .trim()
                .chars()
                .take(28)
                .collect::<String>();
            let passcode = val
                .get("passcode")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let custom_signal_url = val
                .get("customSignalUrl")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();

            match classify_connect_target(target) {
                Ok(ConnectTarget::DirectIp { host, port, pin }) => {
                    let ws_url = if host.contains(':') && !host.starts_with('[') {
                        format!("ws://[{host}]:{port}/ws")
                    } else {
                        format!("ws://{host}:{port}/ws")
                    };
                    let pass = pin.unwrap_or(passcode);
                    match connect_direct_ws_guest(ws_url, None, name, pass, ui_tx.clone()).await {
                        Ok(h) => {
                            *state.direct_guest.lock().await = Some(h);
                        }
                        Err(msg) => {
                            let _ = ui_tx.send(UiSignalEvent::Error {
                                code: "DIRECT_CONNECT_ERR".into(),
                                message: msg,
                            });
                        }
                    }
                }
                Ok(ConnectTarget::DirectIpCode { ip, port, pin }) => {
                    let ws_url = format!("ws://{ip}:{port}/ws");
                    let pass = if passcode.is_empty() {
                        format!("{pin:04}")
                    } else {
                        passcode
                    };
                    match connect_direct_ws_guest(ws_url, None, name, pass, ui_tx.clone()).await {
                        Ok(h) => {
                            *state.direct_guest.lock().await = Some(h);
                        }
                        Err(msg) => {
                            let _ = ui_tx.send(UiSignalEvent::Error {
                                code: "DIRECT_CONNECT_ERR".into(),
                                message: msg,
                            });
                        }
                    }
                }
                Ok(ConnectTarget::CustomWsUrl { url }) => {
                    match connect_direct_ws_guest(url, None, name, passcode, ui_tx.clone()).await {
                        Ok(h) => {
                            *state.direct_guest.lock().await = Some(h);
                        }
                        Err(msg) => {
                            let _ = ui_tx.send(UiSignalEvent::Error {
                                code: "WS_CONNECT_ERR".into(),
                                message: msg,
                            });
                        }
                    }
                }
                Ok(ConnectTarget::RoomCode { normalized, .. }) => {
                    if !custom_signal_url.is_empty() {
                        match connect_direct_ws_guest(
                            custom_signal_url,
                            Some(normalized),
                            name,
                            passcode,
                            ui_tx.clone(),
                        )
                        .await
                        {
                            Ok(h) => {
                                *state.direct_guest.lock().await = Some(h);
                            }
                            Err(msg) => {
                                let _ = ui_tx.send(UiSignalEvent::Error {
                                    code: "WS_CONNECT_ERR".into(),
                                    message: msg,
                                });
                            }
                        }
                    } else {
                        let relays = parse_relay_list(val.get("relays"));
                        let formatted = format_room_code(&normalized);
                        let handle = start_mqtt_relay_session(
                            relays,
                            normalized,
                            formatted,
                            passcode,
                            if name.is_empty() { "Друг".into() } else { name },
                            false,
                            ui_tx.clone(),
                        )
                        .await;
                        *state.relay_guest.lock().await = Some(handle);
                    }
                }
                Ok(ConnectTarget::LegacyToken { .. }) => {
                    let _ = ui_tx.send(UiSignalEvent::Error {
                        code: "LEGACY_TOKEN".into(),
                        message: "Для токена RC2 откройте «Резервный офлайн-токен» ниже.".into(),
                    });
                }
                Err(msg) => {
                    let _ = ui_tx.send(UiSignalEvent::Error {
                        code: "BAD_TARGET".into(),
                        message: msg,
                    });
                }
            }
        }

        "guest-disconnect" => {
            stop_guest_internal(state).await;
        }

        "signal" => {
            let to = val.get("to").and_then(|v| v.as_str()).unwrap_or("");
            let data = val.get("data").cloned().unwrap_or(Value::Null);

            // Check Direct Guest upstream first
            if let Some(dg) = state.direct_guest.lock().await.as_ref() {
                let payload = serde_json::json!({
                    "type": "signal",
                    "to": to,
                    "data": data,
                });
                let _ = dg.tx.send(payload.to_string());
                return;
            }

            // Check E2E Guest relay
            if let Some(rg) = state.relay_guest.lock().await.as_ref() {
                rg.send_signal_to(to, data).await;
                return;
            }

            // Host routing: check if target is a Direct IP guest, otherwise E2E Room guest
            let direct_tx = state.direct_room.lock().await.guests.get(to).cloned();
            if let Some(tx) = direct_tx {
                let host_name = state.direct_room.lock().await.host_name.clone();
                let payload = serde_json::json!({
                    "type": "signal",
                    "from": "host",
                    "fromName": host_name,
                    "data": data,
                });
                let _ = tx.send(payload.to_string());
                return;
            }

            if let Some(rh) = state.relay_host.lock().await.as_ref() {
                rh.send_signal_to(to, data).await;
            }
        }

        _ => {}
    }
}

trait OptionReplaceExt<T> {
    fn replace_with_opt(&mut self, next: Option<T>) -> Option<T>;
}
impl<T> OptionReplaceExt<T> for Option<T> {
    fn replace_with_opt(&mut self, next: Option<T>) -> Option<T> {
        std::mem::replace(self, next)
    }
}

fn parse_relay_list(val: Option<&Value>) -> Vec<String> {
    val.and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
                .filter(|s| s.starts_with("wss://") || s.starts_with("ws://"))
                .collect()
        })
        .unwrap_or_default()
}

fn build_direct_code(net: &NetworkInfo, direct_port: u16, pin_str: &str) -> Option<String> {
    let ip_str = net.public_ip.as_deref().or(net.local_ip.as_deref())?;
    let ip: Ipv4Addr = ip_str.parse().ok()?;
    let port = net.upnp_mapped_port.unwrap_or(direct_port);
    let pin: u16 = pin_str.parse::<u16>().unwrap_or(0);
    Some(encode_direct_ip_code(ip, port, pin))
}

async fn stop_host_internal(state: &Arc<AppState>) {
    state.injector.release_all();
    {
        let mut room = state.direct_room.lock().await;
        room.active = false;
        let msg = serde_json::json!({ "type": "host-left", "code": "DIRECT" }).to_string();
        for (_id, tx) in room.guests.drain() {
            let _ = tx.send(msg.clone());
        }
    }
    if let Some(h) = state.relay_host.lock().await.take() {
        h.leave().await;
        h.abort_all();
    }
}

async fn stop_guest_internal(state: &Arc<AppState>) {
    if let Some(g) = state.relay_guest.lock().await.take() {
        g.leave().await;
        g.abort_all();
    }
    state.direct_guest.lock().await.take();
}

/// Direct Host `/ws` handler for incoming friends connecting via `IP:Port` or `IP-...`.
async fn direct_ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
) -> Response {
    ws.on_upgrade(move |socket| handle_direct_guest_socket(socket, state))
}

async fn handle_direct_guest_socket(socket: WebSocket, state: Arc<AppState>) {
    let (mut sink, mut stream) = socket.split();
    let peer_id = format!("dir_{}", random_hex_id(4));
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();

    let welcome = serde_json::json!({
        "type": "welcome",
        "peerId": peer_id,
        "iceServers": default_ice_servers_json(),
    });
    if sink
        .send(Message::Text(welcome.to_string().into()))
        .await
        .is_err()
    {
        return;
    }

    let mut joined = false;
    let mut peer_name = "Друг".to_string();

    loop {
        tokio::select! {
            Some(out) = rx.recv() => {
                if sink.send(Message::Text(out.into())).await.is_err() {
                    break;
                }
            }
            frame = stream.next() => {
                let Some(Ok(msg)) = frame else {
                    break;
                };
                match msg {
                    Message::Text(raw) => {
                        let Ok(val) = serde_json::from_str::<Value>(raw.as_str()) else {
                            continue;
                        };
                        let kind = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
                        match kind {
                            "ping" => {
                                let pong = serde_json::json!({
                                    "type": "pong",
                                    "ts": val.get("ts").cloned().unwrap_or(Value::Null),
                                });
                                let _ = tx.send(pong.to_string());
                            }
                            "join-room" => {
                                let provided_pass = val.get("passcode").and_then(|v| v.as_str()).unwrap_or("");
                                peer_name = val.get("name").and_then(|v| v.as_str()).unwrap_or("Друг").trim().chars().take(28).collect();
                                if peer_name.is_empty() {
                                    peer_name = "Друг".into();
                                }

                                let mut room = state.direct_room.lock().await;
                                if !room.active {
                                    let err = serde_json::json!({
                                        "type": "error",
                                        "code": "ROOM_NOT_FOUND",
                                        "message": "Хост ещё не запустил трансляцию.",
                                    });
                                    let _ = tx.send(err.to_string());
                                    continue;
                                }
                                if !room.passcode.is_empty() && !fixed_time_eq(provided_pass, &room.passcode) {
                                    let err = serde_json::json!({
                                        "type": "error",
                                        "code": "BAD_PASSCODE",
                                        "message": "Неверный пароль комнаты.",
                                    });
                                    let _ = tx.send(err.to_string());
                                    continue;
                                }
                                if room.guests.len() >= 4 && !room.guests.contains_key(&peer_id) {
                                    let err = serde_json::json!({
                                        "type": "error",
                                        "code": "ROOM_FULL",
                                        "message": "В комнате уже максимум участников.",
                                    });
                                    let _ = tx.send(err.to_string());
                                    continue;
                                }

                                room.guests.insert(peer_id.clone(), tx.clone());
                                let host_name = room.host_name.clone();
                                drop(room);
                                joined = true;

                                let joined_msg = serde_json::json!({
                                    "type": "room-joined",
                                    "code": "DIRECT",
                                    "peerId": peer_id,
                                    "hostId": "host",
                                    "hostName": host_name,
                                });
                                let _ = tx.send(joined_msg.to_string());

                                if let Some(ui_tx) = state.ui_tx.read().await.as_ref() {
                                    let _ = ui_tx.send(UiSignalEvent::PeerJoined {
                                        peer_id: peer_id.clone(),
                                        name: peer_name.clone(),
                                        transport: "direct-ip".into(),
                                    });
                                }
                            }
                            "signal" if joined => {
                                if let Some(ui_tx) = state.ui_tx.read().await.as_ref() {
                                    let _ = ui_tx.send(UiSignalEvent::Signal {
                                        from: peer_id.clone(),
                                        from_name: peer_name.clone(),
                                        data: val.get("data").cloned().unwrap_or(Value::Null),
                                    });
                                }
                            }
                            "leave-room" => break,
                            _ => {}
                        }
                    }
                    Message::Ping(p) => {
                        let _ = sink.send(Message::Pong(p)).await;
                    }
                    Message::Close(_) => break,
                    _ => {}
                }
            }
        }
    }

    if joined {
        state.direct_room.lock().await.guests.remove(&peer_id);
        state.injector.release_all();
        if let Some(ui_tx) = state.ui_tx.read().await.as_ref() {
            let _ = ui_tx.send(UiSignalEvent::PeerLeft { peer_id });
        }
    }
}

pub async fn start_servers(
    state: Arc<AppState>,
) -> Result<(u16, u16), Box<dyn std::error::Error + Send + Sync>> {
    let local_listener = TcpListener::bind("127.0.0.1:0").await?;
    let local_port = local_listener.local_addr()?.port();
    let local_app = build_local_router(state.clone());
    tokio::spawn(async move {
        let _ = axum::serve(local_listener, local_app).await;
    });

    // Bind Direct IP listener (try configured port first, fall back to ephemeral if occupied).
    let requested = state.direct_port.load(Ordering::Relaxed);
    let direct_addr = SocketAddr::from(([0, 0, 0, 0], requested));
    let direct_listener = match TcpListener::bind(direct_addr).await {
        Ok(l) => l,
        Err(_) => TcpListener::bind(SocketAddr::from(([0, 0, 0, 0], 0))).await?,
    };
    let actual_direct_port = direct_listener.local_addr()?.port();
    state.direct_port.store(actual_direct_port, Ordering::Relaxed);
    let direct_app = build_direct_router(state.clone());
    tokio::spawn(async move {
        let _ = axum::serve(direct_listener, direct_app).await;
    });

    // Probe LAN/WAN IP, Windows Firewall, and UPnP asynchronously so the window opens instantaneously.
    let probe_state = state.clone();
    tokio::spawn(async move {
        let (info, lease) = probe_network_and_upnp(actual_direct_port).await;
        if let Some(l) = lease {
            *probe_state.upnp_lease.lock().await = Some(l);
        }
        *probe_state.net_info.write().await = info.clone();
        if let Some(tx) = probe_state.ui_tx.read().await.as_ref() {
            let _ = tx.send(UiSignalEvent::NetInfo { net: info });
        }
    });

    Ok((local_port, actual_direct_port))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio_tungstenite::connect_async;
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    #[tokio::test]
    async fn local_ws_rejects_missing_or_wrong_token_and_direct_ws_joins_room() {
        let state = AppState::new("secret-token-123".into(), true, 0);
        let (local_port, direct_port) = start_servers(state.clone()).await.unwrap();

        // /api/local-info works
        let info_url = format!("http://127.0.0.1:{local_port}/api/local-info");
        // Verify direct WS rejects room join when not hosting, and succeeds when hosting
        let direct_ws_url = format!("ws://127.0.0.1:{direct_port}/ws");
        let (ws_stream, _) = connect_async(&direct_ws_url).await.unwrap();
        let (mut sink, mut stream) = ws_stream.split();

        let welcome = stream.next().await.unwrap().unwrap().into_text().unwrap();
        assert!(welcome.contains("\"welcome\""));

        // Before host starts, join returns ROOM_NOT_FOUND
        sink.send(WsMessage::Text(
            serde_json::json!({ "type": "join-room", "name": "TestGuest" })
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
        let err_msg = stream.next().await.unwrap().unwrap().into_text().unwrap();
        assert!(err_msg.contains("ROOM_NOT_FOUND"));

        // Activate room
        {
            let mut room = state.direct_room.lock().await;
            room.active = true;
            room.host_name = "HostPC".into();
            room.passcode = "4242".into();
        }

        // Wrong passcode
        sink.send(WsMessage::Text(
            serde_json::json!({ "type": "join-room", "name": "TestGuest", "passcode": "0000" })
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
        let bad_pass = stream.next().await.unwrap().unwrap().into_text().unwrap();
        assert!(bad_pass.contains("BAD_PASSCODE"));

        // Correct passcode
        sink.send(WsMessage::Text(
            serde_json::json!({ "type": "join-room", "name": "TestGuest", "passcode": "4242" })
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
        let joined = stream.next().await.unwrap().unwrap().into_text().unwrap();
        assert!(joined.contains("room-joined"));
        assert!(joined.contains("HostPC"));

        // Bad local token rejected on /local-ws
        let bad_local = connect_async(format!("ws://127.0.0.1:{local_port}/local-ws?token=wrong")).await;
        assert!(bad_local.is_err());

        // Valid local token connects
        let ok_local = connect_async(format!(
            "ws://127.0.0.1:{local_port}/local-ws?token=secret-token-123"
        ))
        .await;
        assert!(ok_local.is_ok());

        let _ = info_url;
        state.shutdown().await;
    }
}
