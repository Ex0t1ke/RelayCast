use crate::code::{
    compute_passcode_proof, derive_room_keys, open_envelope, random_hex_id, seal_envelope,
    verify_passcode_proof,
};
use crate::mqtt::{
    decode_packets, encode_connect, encode_pingreq, encode_publish, encode_subscribe, MqttPacket,
};
use crate::net::NetworkInfo;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, mpsc, Mutex};
use tokio::task::JoinHandle;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message as WsMessage;

pub const DEFAULT_MQTT_RELAYS: &[&str] = &[
    "wss://broker.hivemq.com:8884/mqtt",
    "wss://broker.emqx.io:8084/mqtt",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RelayEnvelope {
    id: String,
    from: String,
    name: Option<String>,
    kind: String,
    #[serde(default)]
    proof: Option<String>,
    #[serde(default)]
    data: Value,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type")]
pub enum UiSignalEvent {
    #[serde(rename = "relay-status")]
    RelayStatus {
        #[serde(rename = "relaysConnected")]
        relays_connected: usize,
        #[serde(rename = "label")]
        label: String,
    },
    #[serde(rename = "net-info")]
    NetInfo { net: NetworkInfo },
    #[serde(rename = "room-joined")]
    RoomJoined {
        code: String,
        #[serde(rename = "peerId")]
        peer_id: String,
        #[serde(rename = "hostId")]
        host_id: String,
        #[serde(rename = "hostName")]
        host_name: String,
        transport: String,
    },
    #[serde(rename = "peer-joined")]
    PeerJoined {
        #[serde(rename = "peerId")]
        peer_id: String,
        name: String,
        transport: String,
    },
    #[serde(rename = "peer-left")]
    PeerLeft {
        #[serde(rename = "peerId")]
        peer_id: String,
    },
    #[serde(rename = "host-left")]
    HostLeft { code: String },
    #[serde(rename = "signal")]
    Signal {
        from: String,
        #[serde(rename = "fromName")]
        from_name: String,
        data: Value,
    },
    #[serde(rename = "error")]
    Error { code: String, message: String },
}

struct DedupeCache {
    set: HashSet<String>,
    order: VecDeque<String>,
    cap: usize,
}

impl DedupeCache {
    fn new(cap: usize) -> Self {
        Self {
            set: HashSet::with_capacity(cap),
            order: VecDeque::with_capacity(cap),
            cap,
        }
    }

    fn insert(&mut self, id: &str) -> bool {
        if self.set.contains(id) {
            return false;
        }
        if self.order.len() >= self.cap {
            if let Some(old) = self.order.pop_front() {
                self.set.remove(&old);
            }
        }
        self.set.insert(id.to_string());
        self.order.push_back(id.to_string());
        true
    }
}

pub struct RelaySessionHandle {
    pub local_peer_id: String,
    pub topic_id: String,
    aes_key: [u8; 32],
    pub norm_code: String,
    pub passcode: String,
    pub host_name: String,
    pub is_host: bool,
    pub pub_tx: broadcast::Sender<(String, Vec<u8>)>,
    tasks: Vec<JoinHandle<()>>,
    known_guests: Arc<Mutex<HashSet<String>>>,
}

impl RelaySessionHandle {
    pub async fn send_encrypted(&self, subtopic: &str, kind: &str, proof: Option<String>, data: Value) {
        let env = RelayEnvelope {
            id: random_hex_id(8),
            from: self.local_peer_id.clone(),
            name: Some(self.host_name.clone()),
            kind: kind.to_string(),
            proof,
            data,
        };
        let Ok(json) = serde_json::to_vec(&env) else {
            return;
        };
        let Ok(blob) = seal_envelope(&self.aes_key, &json) else {
            return;
        };
        let topic = format!("rc2/{}/{}", self.topic_id, subtopic);
        let _ = self.pub_tx.send((topic, blob));
    }

    pub async fn send_signal_to(&self, target_peer_id: &str, data: Value) {
        if self.is_host {
            let subtopic = format!("to-guest/{target_peer_id}");
            self.send_encrypted(&subtopic, "signal", None, data).await;
        } else {
            self.send_encrypted("to-host", "signal", None, data).await;
        }
    }

    pub async fn kick_guest(&self, target_peer_id: &str) {
        if self.is_host {
            self.known_guests.lock().await.remove(target_peer_id);
            let subtopic = format!("to-guest/{target_peer_id}");
            self.send_encrypted(&subtopic, "kicked", None, Value::Null)
                .await;
        }
    }

    pub async fn leave(&self) {
        if self.is_host {
            let guests: Vec<String> = self.known_guests.lock().await.drain().collect();
            for g in guests {
                let subtopic = format!("to-guest/{g}");
                self.send_encrypted(&subtopic, "host-left", None, Value::Null)
                    .await;
            }
        } else {
            self.send_encrypted("to-host", "peer-left", None, Value::Null)
                .await;
        }
    }

    pub fn abort_all(&self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

impl Drop for RelaySessionHandle {
    fn drop(&mut self) {
        self.abort_all();
    }
}

pub fn ensure_tls_provider() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

#[allow(clippy::too_many_arguments)]
pub async fn start_mqtt_relay_session(
    relays: Vec<String>,
    norm_code: String,
    formatted_code: String,
    passcode: String,
    display_name: String,
    is_host: bool,
    ui_tx: mpsc::UnboundedSender<UiSignalEvent>,
) -> Arc<RelaySessionHandle> {
    ensure_tls_provider();
    let (topic_id, aes_key) = derive_room_keys(&norm_code);
    let local_peer_id = random_hex_id(4);
    let subscribe_topic = if is_host {
        format!("rc2/{topic_id}/to-host")
    } else {
        format!("rc2/{topic_id}/to-guest/{local_peer_id}")
    };

    let (pub_tx, _) = broadcast::channel::<(String, Vec<u8>)>(128);
    let (ready_tx, mut ready_rx) = mpsc::channel::<()>(8);
    let connected_count = Arc::new(AtomicUsize::new(0));
    let dedupe = Arc::new(Mutex::new(DedupeCache::new(1024)));
    let known_guests = Arc::new(Mutex::new(HashSet::new()));
    let joined_once = Arc::new(Mutex::new(false));

    let relay_urls = if relays.is_empty() {
        DEFAULT_MQTT_RELAYS.iter().map(|s| s.to_string()).collect()
    } else {
        relays
    };

    let mut tasks = Vec::new();

    for url in relay_urls {
        let sub_topic = subscribe_topic.clone();
        let mut pub_rx = pub_tx.subscribe();
        let pub_tx_clone = pub_tx.clone();
        let ready_tx_clone = ready_tx.clone();
        let ui_tx_clone = ui_tx.clone();
        let count_clone = connected_count.clone();
        let dedupe_clone = dedupe.clone();
        let guests_clone = known_guests.clone();
        let joined_clone = joined_once.clone();
        let peer_id_clone = local_peer_id.clone();
        let name_clone = display_name.clone();
        let code_clone = norm_code.clone();
        let fmt_code_clone = formatted_code.clone();
        let pass_clone = passcode.clone();
        let topic_clone = topic_id.clone();

        let handle = tokio::spawn(async move {
            let mut backoff_ms = 600u64;
            loop {
                let connected = run_single_mqtt_relay(
                    &url,
                    &sub_topic,
                    &mut pub_rx,
                    &pub_tx_clone,
                    &ready_tx_clone,
                    &ui_tx_clone,
                    &count_clone,
                    &dedupe_clone,
                    &guests_clone,
                    &joined_clone,
                    &peer_id_clone,
                    &name_clone,
                    &code_clone,
                    &fmt_code_clone,
                    &pass_clone,
                    &topic_clone,
                    aes_key,
                    is_host,
                )
                .await;

                if connected {
                    backoff_ms = 800;
                } else {
                    backoff_ms = (backoff_ms * 2).min(6000);
                }
                tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
            }
        });
        tasks.push(handle);
    }

    // Wait briefly (up to 2.2s) for the fastest relay to subscribe cleanly.
    let _ = tokio::time::timeout(Duration::from_millis(2200), ready_rx.recv()).await;

    let session = Arc::new(RelaySessionHandle {
        local_peer_id,
        topic_id,
        aes_key,
        norm_code,
        passcode,
        host_name: display_name,
        is_host,
        pub_tx,
        tasks,
        known_guests,
    });

    // If guest, spawn periodic join-request retries until Host replies or session drops.
    if !is_host {
        let sess_weak = Arc::downgrade(&session);
        let joined_flag = joined_once.clone();
        let ui_tx_err = ui_tx.clone();
        tokio::spawn(async move {
            for attempt in 0..8 {
                if *joined_flag.lock().await {
                    return;
                }
                let Some(sess) = sess_weak.upgrade() else {
                    return;
                };
                let proof = if sess.passcode.is_empty() {
                    None
                } else {
                    Some(compute_passcode_proof(
                        &sess.norm_code,
                        &sess.passcode,
                        &sess.local_peer_id,
                    ))
                };
                sess.send_encrypted("to-host", "join-req", proof, Value::Null)
                    .await;
                drop(sess);
                tokio::time::sleep(Duration::from_millis(if attempt == 0 { 1100 } else { 1500 })).await;
            }
            if !*joined_flag.lock().await {
                let _ = ui_tx_err.send(UiSignalEvent::Error {
                    code: "ROOM_NOT_FOUND".into(),
                    message: "Хост с таким кодом не отвечает. Проверьте код комнаты или используйте Прямой IP.".into(),
                });
            }
        });
    }

    session
}

#[allow(clippy::too_many_arguments)]
async fn run_single_mqtt_relay(
    url: &str,
    sub_topic: &str,
    pub_rx: &mut broadcast::Receiver<(String, Vec<u8>)>,
    pub_tx: &broadcast::Sender<(String, Vec<u8>)>,
    ready_tx: &mpsc::Sender<()>,
    ui_tx: &mpsc::UnboundedSender<UiSignalEvent>,
    connected_count: &Arc<AtomicUsize>,
    dedupe: &Arc<Mutex<DedupeCache>>,
    known_guests: &Arc<Mutex<HashSet<String>>>,
    joined_once: &Arc<Mutex<bool>>,
    local_peer_id: &str,
    display_name: &str,
    norm_code: &str,
    formatted_code: &str,
    passcode: &str,
    topic_id: &str,
    aes_key: [u8; 32],
    is_host: bool,
) -> bool {
    let Ok(mut req) = url.into_client_request() else {
        return false;
    };
    req.headers_mut()
        .insert("Sec-WebSocket-Protocol", HeaderValue::from_static("mqtt"));

    let Ok(Ok((ws_stream, _))) =
        tokio::time::timeout(Duration::from_secs(5), connect_async(req)).await
    else {
        return false;
    };

    let (mut sink, mut stream) = ws_stream.split();
    let client_id = format!("rc_{}_{}", local_peer_id, random_hex_id(3));
    if sink
        .send(WsMessage::Binary(encode_connect(&client_id, 25).into()))
        .await
        .is_err()
    {
        return false;
    }

    let mut is_counted = false;
    let mut ping_interval = tokio::time::interval(Duration::from_secs(18));
    ping_interval.tick().await;

    loop {
        tokio::select! {
            _ = ping_interval.tick() => {
                if sink.send(WsMessage::Binary(encode_pingreq().into())).await.is_err() {
                    break;
                }
            }
            pub_res = pub_rx.recv() => {
                match pub_res {
                    Ok((topic, payload)) => {
                        let pkt = encode_publish(&topic, &payload);
                        if sink.send(WsMessage::Binary(pkt.into())).await.is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            frame = stream.next() => {
                let Some(Ok(msg)) = frame else {
                    break;
                };
                let data = match msg {
                    WsMessage::Binary(b) => b.to_vec(),
                    WsMessage::Ping(p) => {
                        let _ = sink.send(WsMessage::Pong(p)).await;
                        continue;
                    }
                    WsMessage::Close(_) => break,
                    _ => continue,
                };

                for pkt in decode_packets(&data) {
                    match pkt {
                        MqttPacket::ConnAck { return_code: 0 } => {
                            let sub_pkt = encode_subscribe(1, sub_topic);
                            if sink.send(WsMessage::Binary(sub_pkt.into())).await.is_err() {
                                break;
                            }
                        }
                        MqttPacket::ConnAck { .. } => {
                            break;
                        }
                        MqttPacket::SubAck { .. } => {
                            if !is_counted {
                                is_counted = true;
                                let c = connected_count.fetch_add(1, Ordering::SeqCst) + 1;
                                let _ = ready_tx.try_send(());
                                let _ = ui_tx.send(UiSignalEvent::RelayStatus {
                                    relays_connected: c,
                                    label: format!("Рандеву E2E: {c} релея онлайн"),
                                });
                            }
                        }
                        MqttPacket::Publish { payload, .. } => {
                            let Ok(plain) = open_envelope(&aes_key, &payload) else {
                                continue;
                            };
                            let Ok(env) = serde_json::from_slice::<RelayEnvelope>(&plain) else {
                                continue;
                            };
                            if env.from == local_peer_id {
                                continue;
                            }
                            if !dedupe.lock().await.insert(&env.id) {
                                continue;
                            }

                            handle_decrypted_envelope(
                                env,
                                is_host,
                                local_peer_id,
                                display_name,
                                norm_code,
                                formatted_code,
                                passcode,
                                topic_id,
                                &aes_key,
                                pub_tx,
                                ui_tx,
                                known_guests,
                                joined_once,
                            ).await;
                        }
                        MqttPacket::PingResp | MqttPacket::Other(_) => {}
                    }
                }
            }
        }
    }

    if is_counted {
        let prev = connected_count.fetch_sub(1, Ordering::SeqCst);
        let next = prev.saturating_sub(1);
        let _ = ui_tx.send(UiSignalEvent::RelayStatus {
            relays_connected: next,
            label: if next > 0 {
                format!("Рандеву E2E: {next} релея онлайн")
            } else {
                "Рандеву: переподключение…".into()
            },
        });
    }

    is_counted
}

#[allow(clippy::too_many_arguments)]
async fn handle_decrypted_envelope(
    env: RelayEnvelope,
    is_host: bool,
    local_peer_id: &str,
    display_name: &str,
    norm_code: &str,
    formatted_code: &str,
    passcode: &str,
    topic_id: &str,
    aes_key: &[u8; 32],
    pub_tx: &broadcast::Sender<(String, Vec<u8>)>,
    ui_tx: &mpsc::UnboundedSender<UiSignalEvent>,
    known_guests: &Arc<Mutex<HashSet<String>>>,
    joined_once: &Arc<Mutex<bool>>,
) {
    let sender_name = env.name.unwrap_or_else(|| "Друг".to_string());

    if is_host {
        match env.kind.as_str() {
            "join-req" => {
                if !passcode.is_empty() {
                    let ok = env
                        .proof
                        .as_deref()
                        .map(|p| verify_passcode_proof(norm_code, passcode, &env.from, p))
                        .unwrap_or(false);
                    if !ok {
                        let reject = RelayEnvelope {
                            id: random_hex_id(8),
                            from: local_peer_id.to_string(),
                            name: Some(display_name.to_string()),
                            kind: "bad-passcode".to_string(),
                            proof: None,
                            data: Value::Null,
                        };
                        if let Ok(raw) = serde_json::to_vec(&reject) {
                            if let Ok(blob) = seal_envelope(aes_key, &raw) {
                                let topic = format!("rc2/{}/to-guest/{}", topic_id, env.from);
                                let _ = pub_tx.send((topic, blob));
                            }
                        }
                        return;
                    }
                }

                let mut guests = known_guests.lock().await;
                if guests.len() >= 4 && !guests.contains(&env.from) {
                    let full = RelayEnvelope {
                        id: random_hex_id(8),
                        from: local_peer_id.to_string(),
                        name: Some(display_name.to_string()),
                        kind: "room-full".to_string(),
                        proof: None,
                        data: Value::Null,
                    };
                    if let Ok(raw) = serde_json::to_vec(&full) {
                        if let Ok(blob) = seal_envelope(aes_key, &raw) {
                            let topic = format!("rc2/{}/to-guest/{}", topic_id, env.from);
                            let _ = pub_tx.send((topic, blob));
                        }
                    }
                    return;
                }

                let is_new = guests.insert(env.from.clone());
                drop(guests);

                let ack = RelayEnvelope {
                    id: random_hex_id(8),
                    from: local_peer_id.to_string(),
                    name: Some(display_name.to_string()),
                    kind: "room-joined".to_string(),
                    proof: None,
                    data: serde_json::json!({
                        "code": formatted_code,
                        "hostName": display_name,
                    }),
                };
                if let Ok(raw) = serde_json::to_vec(&ack) {
                    if let Ok(blob) = seal_envelope(aes_key, &raw) {
                        let topic = format!("rc2/{}/to-guest/{}", topic_id, env.from);
                        let _ = pub_tx.send((topic, blob));
                    }
                }

                if is_new {
                    let _ = ui_tx.send(UiSignalEvent::PeerJoined {
                        peer_id: env.from,
                        name: sender_name,
                        transport: "room".into(),
                    });
                }
            }
            "signal" => {
                let _ = ui_tx.send(UiSignalEvent::Signal {
                    from: env.from,
                    from_name: sender_name,
                    data: env.data,
                });
            }
            "peer-left" => {
                known_guests.lock().await.remove(&env.from);
                let _ = ui_tx.send(UiSignalEvent::PeerLeft { peer_id: env.from });
            }
            _ => {}
        }
        return;
    }

    // Guest side
    match env.kind.as_str() {
        "room-joined" => {
            let mut flag = joined_once.lock().await;
            if !*flag {
                *flag = true;
                let host_name = env
                    .data
                    .get("hostName")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&sender_name)
                    .to_string();
                let _ = ui_tx.send(UiSignalEvent::RoomJoined {
                    code: formatted_code.to_string(),
                    peer_id: local_peer_id.to_string(),
                    host_id: env.from,
                    host_name,
                    transport: "e2e-relay".into(),
                });
            }
        }
        "bad-passcode" => {
            *joined_once.lock().await = true;
            let _ = ui_tx.send(UiSignalEvent::Error {
                code: "BAD_PASSCODE".into(),
                message: "Неверный пароль комнаты.".into(),
            });
        }
        "room-full" => {
            *joined_once.lock().await = true;
            let _ = ui_tx.send(UiSignalEvent::Error {
                code: "ROOM_FULL".into(),
                message: "В комнате уже максимум участников.".into(),
            });
        }
        "signal" => {
            let _ = ui_tx.send(UiSignalEvent::Signal {
                from: env.from,
                from_name: sender_name,
                data: env.data,
            });
        }
        "host-left" | "kicked" => {
            let _ = ui_tx.send(UiSignalEvent::HostLeft {
                code: formatted_code.to_string(),
            });
        }
        _ => {}
    }
}

pub struct DirectWsHandle {
    pub tx: mpsc::UnboundedSender<String>,
    pub task: JoinHandle<()>,
}

impl Drop for DirectWsHandle {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Connects as Guest directly to a friend's RelayCast Host app (`ws://IP:Port/ws`) or custom signaling server (`wss://.../ws`).
pub async fn connect_direct_ws_guest(
    ws_url: String,
    room_code: Option<String>,
    guest_name: String,
    passcode: String,
    ui_tx: mpsc::UnboundedSender<UiSignalEvent>,
) -> Result<DirectWsHandle, String> {
    ensure_tls_provider();
    let req = ws_url
        .into_client_request()
        .map_err(|_| "Некорректный адрес подключения.".to_string())?;

    let connect_res = tokio::time::timeout(Duration::from_secs(6), connect_async(req))
        .await
        .map_err(|_| {
            "Таймаут подключения к IP друга. Проверьте IP, порт или используйте Код комнаты."
                .to_string()
        })?
        .map_err(|e| {
            format!(
                "Не удалось подключиться по адресу ({e}). Если у друга закрыты порты/CGNAT, используйте Код комнаты."
            )
        })?;

    let (ws_stream, _) = connect_res;
    let (mut sink, mut stream) = ws_stream.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let tx_for_join = tx.clone();

    let task = tokio::spawn(async move {
        let mut sent_join = false;
        loop {
            tokio::select! {
                Some(out) = rx.recv() => {
                    if sink.send(WsMessage::Text(out.into())).await.is_err() {
                        break;
                    }
                }
                msg_opt = stream.next() => {
                    let Some(Ok(msg)) = msg_opt else {
                        let _ = ui_tx.send(UiSignalEvent::Error {
                            code: "WS_CLOSED".into(),
                            message: "Соединение с хостом закрыто.".into(),
                        });
                        break;
                    };
                    match msg {
                        WsMessage::Text(raw) => {
                            let Ok(val) = serde_json::from_str::<Value>(raw.as_str()) else {
                                continue;
                            };
                            let kind = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
                            match kind {
                                "welcome" if !sent_join => {
                                    sent_join = true;
                                    let join_payload = serde_json::json!({
                                        "type": "join-room",
                                        "code": room_code.clone().unwrap_or_else(|| "DIRECT".into()),
                                        "name": guest_name,
                                        "passcode": passcode,
                                    });
                                    let _ = tx_for_join.send(join_payload.to_string());
                                }
                                "room-joined" => {
                                    let _ = ui_tx.send(UiSignalEvent::RoomJoined {
                                        code: val.get("code").and_then(|v| v.as_str()).unwrap_or("DIRECT").to_string(),
                                        peer_id: val.get("peerId").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                                        host_id: val.get("hostId").and_then(|v| v.as_str()).unwrap_or("host").to_string(),
                                        host_name: val.get("hostName").and_then(|v| v.as_str()).unwrap_or("Хост").to_string(),
                                        transport: "direct-ip".into(),
                                    });
                                }
                                "signal" => {
                                    let _ = ui_tx.send(UiSignalEvent::Signal {
                                        from: val.get("from").and_then(|v| v.as_str()).unwrap_or("host").to_string(),
                                        from_name: val.get("fromName").and_then(|v| v.as_str()).unwrap_or("Хост").to_string(),
                                        data: val.get("data").cloned().unwrap_or(Value::Null),
                                    });
                                }
                                "host-left" => {
                                    let _ = ui_tx.send(UiSignalEvent::HostLeft {
                                        code: val.get("code").and_then(|v| v.as_str()).unwrap_or("DIRECT").to_string(),
                                    });
                                }
                                "error" => {
                                    let _ = ui_tx.send(UiSignalEvent::Error {
                                        code: val.get("code").and_then(|v| v.as_str()).unwrap_or("ERR").to_string(),
                                        message: val.get("message").and_then(|v| v.as_str()).unwrap_or("Ошибка подключения").to_string(),
                                    });
                                }
                                _ => {}
                            }
                        }
                        WsMessage::Ping(p) => {
                            let _ = sink.send(WsMessage::Pong(p)).await;
                        }
                        WsMessage::Close(_) => break,
                        _ => {}
                    }
                }
            }
        }
    });

    Ok(DirectWsHandle { tx, task })
}
