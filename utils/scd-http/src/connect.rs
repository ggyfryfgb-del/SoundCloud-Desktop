use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, UdpSocket as StdUdpSocket};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use ts_rs::TS;

use crate::token;

pub const DEFAULT_CONNECT_PORT: u16 = 19847;
pub const DISCOVERY_PORT: u16 = 19848;
pub const DISCOVERY_MAGIC: &[u8] = b"SCD_CONNECT_DISCOVER_V1";

const PEER_QUEUE_CAP: usize = 64;
const EVENT_QUEUE_CAP: usize = 128;
const STOP_WAIT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConnectTrack {
    pub urn: String,
    #[ts(type = "number")]
    pub id: i64,
    pub title: String,
    pub artist: String,
    #[serde(default)]
    pub artist_urn: Option<String>,
    #[serde(default)]
    pub artwork_url: Option<String>,
    #[serde(default)]
    pub permalink_url: Option<String>,
    #[serde(default)]
    pub waveform_url: Option<String>,
    #[serde(default)]
    pub genre: Option<String>,
    #[serde(default)]
    #[ts(type = "number")]
    pub duration_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConnectPlaybackState {
    #[serde(default)]
    pub playing: bool,
    #[serde(default)]
    #[ts(type = "number")]
    pub position_ms: u64,
    #[serde(default)]
    #[ts(type = "number")]
    pub updated_at_ms: u64,
    #[serde(default)]
    #[ts(type = "number")]
    pub duration_ms: u64,
    #[serde(default = "default_volume")]
    pub volume: u32,
    #[serde(default)]
    pub shuffle: bool,
    #[serde(default = "default_repeat")]
    pub repeat: String,
    #[serde(default)]
    pub track: Option<ConnectTrack>,
    #[serde(default)]
    pub queue_length: u32,
    #[serde(default)]
    pub queue_index: u32,
}

fn default_volume() -> u32 {
    100
}

fn default_repeat() -> String {
    "off".to_owned()
}

impl Default for ConnectPlaybackState {
    fn default() -> Self {
        Self {
            playing: false,
            position_ms: 0,
            updated_at_ms: 0,
            duration_ms: 0,
            volume: 100,
            shuffle: false,
            repeat: "off".to_owned(),
            track: None,
            queue_length: 0,
            queue_index: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ConnectCommand {
    Toggle,
    Play,
    Pause,
    Next,
    Prev,
    #[serde(rename_all = "camelCase")]
    Seek {
        position_ms: u64,
    },
    Volume {
        volume: u32,
    },
    Shuffle {
        on: bool,
    },
    ToggleShuffle,
    Repeat {
        mode: String,
    },
    ToggleRepeat,
    #[serde(rename_all = "camelCase")]
    PlayTracks {
        tracks: Vec<ConnectTrack>,
        #[serde(default)]
        start_index: usize,
        #[serde(default)]
        position_ms: u64,
        #[serde(default = "default_true")]
        play: bool,
        #[serde(default)]
        shuffle: bool,
    },
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConnectPeerInfo {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub state: ConnectPlaybackState,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum WireMessage {
    #[serde(rename_all = "camelCase")]
    Hello {
        device_id: String,
        name: String,
        platform: String,
    },
    #[serde(rename_all = "camelCase")]
    State {
        device_id: String,
        name: String,
        platform: String,
        state: ConnectPlaybackState,
    },
    Cmd {
        #[serde(flatten)]
        cmd: ConnectCommand,
    },
    Ping {
        ts: u64,
    },
    Pong {
        ts: u64,
    },
}

#[derive(Debug, Clone)]
pub struct LanServerConfig {
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub port: u16,
    pub pin: String,
    pub token: String,
}

#[derive(Debug, Clone)]
pub enum LanEvent {
    PeerConnected {
        id: String,
        name: String,
        platform: String,
    },
    PeerDisconnected {
        id: String,
    },
    PeerState {
        id: String,
        name: String,
        platform: String,
        state: ConnectPlaybackState,
    },
    IncomingCommand {
        from_id: String,
        cmd: ConnectCommand,
    },
}

struct Identity {
    device_id: String,
    device_name: String,
    platform: String,
    pin: String,
    token: String,
}

struct Shared {
    identity: Mutex<Identity>,
    port: u16,
    peers: Mutex<HashMap<String, mpsc::Sender<ConnectCommand>>>,
    events_tx: mpsc::Sender<LanEvent>,
    desktop_state_rx: watch::Receiver<ConnectPlaybackState>,
    stop_rx: watch::Receiver<bool>,
}

pub struct LanServerHandle {
    shared: Arc<Shared>,
    stop_tx: watch::Sender<bool>,
    http_task: JoinHandle<()>,
    udp_task: Option<JoinHandle<()>>,
}

#[derive(Serialize)]
struct InfoResponse {
    v: u8,
    id: String,
    name: String,
    platform: String,
    port: u16,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PairRequest {
    pin: String,
}

#[derive(Serialize)]
struct PairResponse {
    v: u8,
    id: String,
    name: String,
    platform: String,
    port: u16,
    token: String,
}

#[derive(Deserialize)]
struct WsQuery {
    token: Option<String>,
    id: Option<String>,
    name: Option<String>,
    platform: Option<String>,
}

pub fn random_pin() -> String {
    let mut bytes = [0u8; 4];
    getrandom::fill(&mut bytes).expect("the os has no random source");
    let raw = u32::from_le_bytes(bytes) % 1_000_000;
    format!("{raw:06}")
}

pub fn random_token() -> String {
    token::random_hex()
}

pub fn detect_lan_ip() -> Option<String> {
    let socket = StdUdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect("1.1.1.1:80").ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => Some(ip.to_string()),
        _ => None,
    }
}

impl LanServerHandle {
    pub async fn start(
        config: LanServerConfig,
        desktop_state_rx: watch::Receiver<ConnectPlaybackState>,
    ) -> io::Result<(Self, mpsc::Receiver<LanEvent>)> {
        let listener = match TcpListener::bind((Ipv4Addr::UNSPECIFIED, config.port)).await {
            Ok(listener) => listener,
            Err(_) if config.port != 0 => TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).await?,
            Err(err) => return Err(err),
        };
        let port = listener.local_addr()?.port();
        let (events_tx, events_rx) = mpsc::channel(EVENT_QUEUE_CAP);
        let (stop_tx, stop_rx) = watch::channel(false);

        let shared = Arc::new(Shared {
            identity: Mutex::new(Identity {
                device_id: config.device_id,
                device_name: config.device_name,
                platform: config.platform,
                pin: config.pin,
                token: config.token,
            }),
            port,
            peers: Mutex::new(HashMap::new()),
            events_tx,
            desktop_state_rx,
            stop_rx: stop_rx.clone(),
        });

        let router = Router::new()
            .route("/connect/info", get(handle_info))
            .route("/connect/pair", post(handle_pair))
            .route("/connect/ws", get(handle_ws))
            .with_state(Arc::clone(&shared));

        let mut graceful = stop_rx.clone();
        let http_task = tokio::spawn(async move {
            let shutdown = async move {
                wait_stopped(&mut graceful).await;
            };
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(shutdown)
                .await;
        });

        let udp_task = match UdpSocket::bind((Ipv4Addr::UNSPECIFIED, DISCOVERY_PORT)).await {
            Ok(udp) => {
                let _ = udp.set_broadcast(true);
                let udp_shared = Arc::clone(&shared);
                Some(tokio::spawn(run_discovery(udp, udp_shared, stop_rx)))
            }
            Err(_) => None,
        };

        Ok((
            Self {
                shared,
                stop_tx,
                http_task,
                udp_task,
            },
            events_rx,
        ))
    }

    pub fn port(&self) -> u16 {
        self.shared.port
    }

    pub fn update_identity(&self, device_name: String, pin: String, new_token: String) {
        let mut id = self
            .shared
            .identity
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        id.device_name = device_name;
        id.pin = pin;
        id.token = new_token;
    }

    pub fn send_command(&self, peer_id: &str, cmd: ConnectCommand) -> bool {
        let sender = self
            .shared
            .peers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(peer_id)
            .cloned();
        match sender {
            Some(tx) => tx.try_send(cmd).is_ok(),
            None => false,
        }
    }

    pub async fn stop(self) {
        self.stop_tx.send_replace(true);
        let mut http = self.http_task;
        if tokio::time::timeout(STOP_WAIT, &mut http).await.is_err() {
            http.abort();
        }
        if let Some(mut udp) = self.udp_task
            && tokio::time::timeout(STOP_WAIT, &mut udp).await.is_err()
        {
            udp.abort();
        }
    }
}

async fn wait_stopped(rx: &mut watch::Receiver<bool>) {
    while !*rx.borrow_and_update() {
        if rx.changed().await.is_err() {
            break;
        }
    }
}

async fn run_discovery(udp: UdpSocket, shared: Arc<Shared>, mut stop_rx: watch::Receiver<bool>) {
    let mut buf = [0u8; 256];
    loop {
        tokio::select! {
            _ = wait_stopped(&mut stop_rx) => break,
            recv = udp.recv_from(&mut buf) => {
                let Ok((len, addr)) = recv else {
                    continue;
                };
                if !buf[..len].starts_with(DISCOVERY_MAGIC) {
                    continue;
                }
                let payload = {
                    let id = shared
                        .identity
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    InfoResponse {
                        v: 1,
                        id: id.device_id.clone(),
                        name: id.device_name.clone(),
                        platform: id.platform.clone(),
                        port: shared.port,
                    }
                };
                if let Ok(bytes) = serde_json::to_vec(&payload) {
                    let _ = udp.send_to(&bytes, addr).await;
                }
            }
        }
    }
}

fn info_of(shared: &Shared) -> InfoResponse {
    let id = shared
        .identity
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    InfoResponse {
        v: 1,
        id: id.device_id.clone(),
        name: id.device_name.clone(),
        platform: id.platform.clone(),
        port: shared.port,
    }
}

async fn handle_info(State(shared): State<Arc<Shared>>) -> Response {
    Json(info_of(&shared)).into_response()
}

async fn handle_pair(
    State(shared): State<Arc<Shared>>,
    Json(req): Json<PairRequest>,
) -> Response {
    let candidate = req.pin.trim();
    let response = {
        let id = shared
            .identity
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if !token::same(&id.pin, candidate) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        PairResponse {
            v: 1,
            id: id.device_id.clone(),
            name: id.device_name.clone(),
            platform: id.platform.clone(),
            port: shared.port,
            token: id.token.clone(),
        }
    };
    Json(response).into_response()
}

fn extract_bearer(headers: &HeaderMap) -> Option<&str> {
    let raw = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    raw.strip_prefix("Bearer ").map(str::trim)
}

async fn handle_ws(
    State(shared): State<Arc<Shared>>,
    headers: HeaderMap,
    Query(query): Query<WsQuery>,
    ws: WebSocketUpgrade,
) -> Response {
    let provided = query
        .token
        .as_deref()
        .or_else(|| extract_bearer(&headers))
        .unwrap_or_default();
    let authorized = {
        let id = shared
            .identity
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        token::same(&id.token, provided)
    };
    if !authorized {
        return StatusCode::UNAUTHORIZED.into_response();
    }

    let peer_id = query
        .id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(token::random_hex);
    let peer_name = query
        .name
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Android".to_owned());
    let peer_platform = query
        .platform
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "android".to_owned());

    ws.on_upgrade(move |socket| run_peer_socket(socket, shared, peer_id, peer_name, peer_platform))
}

async fn run_peer_socket(
    mut socket: WebSocket,
    shared: Arc<Shared>,
    peer_id: String,
    mut peer_name: String,
    mut peer_platform: String,
) {
    let (cmd_tx, mut cmd_rx) = mpsc::channel(PEER_QUEUE_CAP);
    {
        let mut peers = shared
            .peers
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        peers.insert(peer_id.clone(), cmd_tx);
    }

    let _ = shared
        .events_tx
        .send(LanEvent::PeerConnected {
            id: peer_id.clone(),
            name: peer_name.clone(),
            platform: peer_platform.clone(),
        })
        .await;

    let mut state_rx = shared.desktop_state_rx.clone();
    let mut stop_rx = shared.stop_rx.clone();

    let (hello_msg, initial_state_msg) = {
        let id = shared
            .identity
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let state = state_rx.borrow_and_update().clone();
        (
            WireMessage::Hello {
                device_id: id.device_id.clone(),
                name: id.device_name.clone(),
                platform: id.platform.clone(),
            },
            WireMessage::State {
                device_id: id.device_id.clone(),
                name: id.device_name.clone(),
                platform: id.platform.clone(),
                state,
            },
        )
    };

    if send_wire(&mut socket, &hello_msg).await.is_ok()
        && send_wire(&mut socket, &initial_state_msg).await.is_ok()
    {
        loop {
            tokio::select! {
                _ = wait_stopped(&mut stop_rx) => break,
                changed = state_rx.changed() => {
                    if changed.is_err() {
                        break;
                    }
                    let state = state_rx.borrow_and_update().clone();
                    let msg = {
                        let id = shared
                            .identity
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner);
                        WireMessage::State {
                            device_id: id.device_id.clone(),
                            name: id.device_name.clone(),
                            platform: id.platform.clone(),
                            state,
                        }
                    };
                    if send_wire(&mut socket, &msg).await.is_err() {
                        break;
                    }
                }
                cmd = cmd_rx.recv() => {
                    let Some(cmd) = cmd else {
                        break;
                    };
                    if send_wire(&mut socket, &WireMessage::Cmd { cmd }).await.is_err() {
                        break;
                    }
                }
                incoming = socket.recv() => match incoming {
                    Some(Ok(Message::Text(text))) => {
                        let Ok(msg) = serde_json::from_str::<WireMessage>(&text) else {
                            continue;
                        };
                        match msg {
                            WireMessage::Hello { name, platform, .. } => {
                                if !name.trim().is_empty() {
                                    peer_name = name;
                                }
                                if !platform.trim().is_empty() {
                                    peer_platform = platform;
                                }
                            }
                            WireMessage::State { name, platform, state, .. } => {
                                if !name.trim().is_empty() {
                                    peer_name = name;
                                }
                                if !platform.trim().is_empty() {
                                    peer_platform = platform;
                                }
                                let _ = shared.events_tx.send(LanEvent::PeerState {
                                    id: peer_id.clone(),
                                    name: peer_name.clone(),
                                    platform: peer_platform.clone(),
                                    state,
                                }).await;
                            }
                            WireMessage::Cmd { cmd } => {
                                let _ = shared.events_tx.send(LanEvent::IncomingCommand {
                                    from_id: peer_id.clone(),
                                    cmd,
                                }).await;
                            }
                            WireMessage::Ping { ts } => {
                                let pong = WireMessage::Pong { ts };
                                if send_wire(&mut socket, &pong).await.is_err() {
                                    break;
                                }
                            }
                            WireMessage::Pong { .. } => {}
                        }
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        if socket.send(Message::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                    Some(Ok(Message::Binary(_) | Message::Pong(_))) => {}
                }
            }
        }
    }

    {
        let mut peers = shared
            .peers
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        peers.remove(&peer_id);
    }
    let _ = shared
        .events_tx
        .send(LanEvent::PeerDisconnected { id: peer_id })
        .await;
}

async fn send_wire(socket: &mut WebSocket, msg: &WireMessage) -> Result<(), axum::Error> {
    let Ok(text) = serde_json::to_string(msg) else {
        return Ok(());
    };
    socket.send(Message::Text(text.into())).await
}
