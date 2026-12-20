mod stored;
mod types;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sc_app::{App, Builder, Slice};
use sc_cache::Cache;
use sc_model::display::track_display;
use sc_model::{Track, User};
use sc_player::{Player, PlayerEvent, RepeatMode};
use sc_rpc::RpcError;
use scd_http::connect::{
    ConnectCommand, ConnectPeerInfo, ConnectPlaybackState, ConnectTrack, LanEvent, LanServerConfig,
    LanServerHandle, detect_lan_ip, random_pin, random_token,
};
use tokio::sync::{mpsc, watch};
use tokio::task::AbortHandle;

use crate::ui_collection::helpers::set_if_changed;
use crate::ui_search::encode_uri;
use crate::ui_selection::read_track_entity;

use self::stored::ConnectStored;
pub use self::types::{
    ConnectEnabledArgs, ConnectNameArgs, ConnectOpenArgs, ConnectRegenArgs, ConnectRemoteCmdArgs,
    ConnectTargetArgs, ConnectTransferArgs, ConnectUiView, UI_CONNECT_KEY,
};

const MAX_TRANSFER_TRACKS: usize = 50;
const SUPPRESS_WINDOW_MS: u64 = 1500;

enum ServerSignal {
    Restart,
    Stop,
}

struct InnerState {
    open: bool,
    config: ConnectStored,
    running: bool,
    bound_port: u16,
    lan_ip: Option<String>,
    error: Option<String>,
    active_target_id: Option<String>,
    peers: BTreeMap<String, ConnectPeerInfo>,
}

#[derive(Clone)]
pub struct ConnectUiController {
    data_dir: PathBuf,
    inner: Arc<Mutex<InnerState>>,
    slice: Slice<ConnectUiView>,
    state_tx: watch::Sender<ConnectPlaybackState>,
    server: Arc<Mutex<Option<Arc<LanServerHandle>>>>,
    signal_tx: mpsc::UnboundedSender<ServerSignal>,
    suppress_until_ms: Arc<AtomicU64>,
}

pub struct ConnectUiRegistration {
    controller: ConnectUiController,
    state_rx: watch::Receiver<ConnectPlaybackState>,
    signal_rx: mpsc::UnboundedReceiver<ServerSignal>,
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
}

fn platform_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

fn parse_numeric_id(urn: &str) -> i64 {
    urn.rsplit(':')
        .next()
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0)
}

fn track_to_connect(track: &Track) -> ConnectTrack {
    let disp = track_display(track);
    let title = if disp.title.is_empty() {
        track.title.clone()
    } else {
        disp.title
    };
    let artist = if disp.artist_line.is_empty() {
        track.user.username.clone()
    } else {
        disp.artist_line
    };
    let artwork_url = track
        .artwork_url
        .clone()
        .filter(|s| !s.is_empty())
        .or_else(|| track.user.avatar_url.clone().filter(|s| !s.is_empty()));
    let artist_urn = (!track.user.urn.is_empty()).then(|| track.user.urn.clone());
    let duration_ms = u64::from(track.full_duration.unwrap_or(track.duration));
    ConnectTrack {
        urn: track.urn.clone(),
        id: if track.id != 0 {
            track.id
        } else {
            parse_numeric_id(&track.urn)
        },
        title,
        artist,
        artist_urn,
        artwork_url,
        permalink_url: track.permalink_url.clone(),
        waveform_url: track.waveform_url.clone(),
        genre: track.genre.clone(),
        duration_ms,
    }
}

fn stub_track(ct: &ConnectTrack) -> Track {
    let dur = ct.duration_ms.min(u64::from(u32::MAX)) as u32;
    let id = if ct.id != 0 {
        ct.id
    } else {
        parse_numeric_id(&ct.urn)
    };
    Track {
        id,
        urn: ct.urn.clone(),
        title: ct.title.clone(),
        duration: dur,
        full_duration: (dur > 0).then_some(dur),
        artwork_url: ct.artwork_url.clone(),
        permalink_url: ct.permalink_url.clone(),
        waveform_url: ct.waveform_url.clone(),
        genre: ct.genre.clone(),
        tag_list: None,
        description: None,
        language: None,
        release_year: None,
        release_date: None,
        created_at: None,
        last_modified: None,
        sharing: None,
        comment_count: None,
        playback_count: None,
        likes_count: None,
        favoritings_count: None,
        reposts_count: None,
        user_favorite: None,
        user_superlike: None,
        publisher_metadata: None,
        user: User {
            id: ct
                .artist_urn
                .as_deref()
                .map(parse_numeric_id)
                .unwrap_or(0),
            urn: ct.artist_urn.clone().unwrap_or_default(),
            username: ct.artist.clone(),
            avatar_url: None,
            banner_url: None,
            permalink_url: None,
            verified: None,
            country_code: None,
            city: None,
            description: None,
            followers_count: None,
            followings_count: None,
            track_count: None,
            playlist_count: None,
            public_favorites_count: None,
            likes_count: None,
        },
        enrichment: None,
        highlight: None,
        videos: None,
        scd_meta: None,
    }
}

fn resolve_connect_track(app: &App, ct: &ConnectTrack) -> Track {
    read_track_entity(app.store(), app.state::<Cache>(), &ct.urn)
        .unwrap_or_else(|| stub_track(ct))
}

fn repeat_to_str(mode: RepeatMode) -> &'static str {
    match mode {
        RepeatMode::Off => "off",
        RepeatMode::All => "all",
        RepeatMode::One => "one",
    }
}

fn str_to_repeat(raw: &str) -> RepeatMode {
    match raw {
        "one" => RepeatMode::One,
        "all" => RepeatMode::All,
        _ => RepeatMode::Off,
    }
}

fn current_pos_ms(player: &Player) -> u64 {
    let clock = player.clock();
    let now = now_unix_ms();
    let pos_sec = if clock.playing {
        let elapsed = now.saturating_sub(clock.at) as f64 / 1000.0;
        (clock.pos + elapsed * clock.rate).max(0.0)
    } else {
        clock.pos.max(0.0)
    };
    (pos_sec * 1000.0).round().max(0.0) as u64
}

fn snapshot_local_player(player: &Player) -> ConnectPlaybackState {
    let now = player.now();
    let queue = player.queue();
    let track = player.current().map(|t| track_to_connect(&t));
    let duration_ms = track.as_ref().map_or(0, |t| t.duration_ms);
    let pos_ms = current_pos_ms(player);
    ConnectPlaybackState {
        playing: now.playing,
        position_ms: pos_ms,
        updated_at_ms: now_unix_ms(),
        duration_ms,
        volume: now.volume.min(100),
        shuffle: queue.shuffle,
        repeat: repeat_to_str(queue.repeat).to_owned(),
        track,
        queue_length: queue.tracks.len().min(u32::MAX as usize) as u32,
        queue_index: queue.index.unwrap_or(0).min(u32::MAX as usize) as u32,
    }
}

fn collect_transfer_window(
    player: &Player,
    fallback_track: Option<&Track>,
) -> (Vec<ConnectTrack>, usize) {
    let tracks = player.tracks();
    let queue = player.queue();
    if tracks.is_empty() {
        return match fallback_track {
            Some(track) => (vec![track_to_connect(track)], 0),
            None => (Vec::new(), 0),
        };
    }
    let idx = queue.index.unwrap_or(0).min(tracks.len().saturating_sub(1));
    let half = MAX_TRANSFER_TRACKS / 2;
    let start = idx.saturating_sub(half);
    let end = (start + MAX_TRANSFER_TRACKS).min(tracks.len());
    let slice: Vec<ConnectTrack> = tracks[start..end]
        .iter()
        .map(|t| track_to_connect(t))
        .collect();
    (slice, idx.saturating_sub(start))
}

fn build_view(inner: &InnerState) -> ConnectUiView {
    let port = if inner.running && inner.bound_port > 0 {
        inner.bound_port
    } else {
        inner.config.port
    };
    let pair_url = inner.lan_ip.as_ref().map(|ip| {
        format!(
            "scd-connect://pair?host={}&port={}&token={}&name={}",
            encode_uri(ip),
            port,
            encode_uri(&inner.config.token),
            encode_uri(&inner.config.device_name),
        )
    });
    ConnectUiView {
        open: inner.open,
        enabled: inner.config.enabled,
        running: inner.running,
        device_id: inner.config.device_id.clone(),
        device_name: inner.config.device_name.clone(),
        lan_ip: inner.lan_ip.clone(),
        port,
        pin: inner.config.pin.clone(),
        pair_url,
        active_target_id: inner.active_target_id.clone(),
        peers: inner.peers.values().cloned().collect(),
        error: inner.error.clone(),
    }
}

impl ConnectUiController {
    fn sync_slice(&self) {
        let view = {
            let inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            build_view(&inner)
        };
        set_if_changed(&self.slice, view);
    }

    pub(crate) fn close_overlay_if_open(&self) -> bool {
        let changed = {
            let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            if inner.open {
                inner.open = false;
                true
            } else {
                false
            }
        };
        if changed {
            self.sync_slice();
        }
        changed
    }

    fn active_target(&self) -> Option<String> {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .active_target_id
            .clone()
    }

    fn send_to_peer(&self, peer_id: &str, cmd: ConnectCommand) -> bool {
        let server = self
            .server
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        match server {
            Some(handle) => handle.send_command(peer_id, cmd),
            None => false,
        }
    }

    fn suppress_forward(&self) {
        self.suppress_until_ms
            .store(now_unix_ms() + SUPPRESS_WINDOW_MS, Ordering::Relaxed);
    }

    fn is_forward_suppressed(&self) -> bool {
        now_unix_ms() < self.suppress_until_ms.load(Ordering::Relaxed)
    }

    fn server_config(&self) -> (bool, LanServerConfig) {
        let inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        (
            inner.config.enabled,
            LanServerConfig {
                device_id: inner.config.device_id.clone(),
                device_name: inner.config.device_name.clone(),
                platform: platform_name().to_owned(),
                port: inner.config.port,
                pin: inner.config.pin.clone(),
                token: inner.config.token.clone(),
            },
        )
    }
}

pub fn register(app: &mut Builder) -> ConnectUiRegistration {
    let data_dir = app.config().data_dir.clone();
    let config = stored::load(&data_dir);
    let lan_ip = detect_lan_ip();
    let initial_inner = InnerState {
        open: false,
        bound_port: config.port,
        config,
        running: false,
        lan_ip,
        error: None,
        active_target_id: None,
        peers: BTreeMap::new(),
    };
    let initial_view = build_view(&initial_inner);
    let slice = app.slice(UI_CONNECT_KEY, initial_view);
    let (state_tx, state_rx) = watch::channel(ConnectPlaybackState::default());
    let (signal_tx, signal_rx) = mpsc::unbounded_channel();

    let controller = ConnectUiController {
        data_dir,
        inner: Arc::new(Mutex::new(initial_inner)),
        slice,
        state_tx,
        server: Arc::new(Mutex::new(None)),
        signal_tx,
        suppress_until_ms: Arc::new(AtomicU64::new(0)),
    };
    app.provide(controller.clone());

    app.method("connect.set_open", rpc_set_open);
    app.method("connect.toggle", rpc_toggle);
    app.method("connect.set_enabled", rpc_set_enabled);
    app.method("connect.set_name", rpc_set_name);
    app.method("connect.regen_pin", rpc_regen_pin);
    app.method("connect.select_target", rpc_select_target);
    app.method("connect.transfer", rpc_transfer);
    app.method("connect.remote_cmd", rpc_remote_cmd);

    ConnectUiRegistration {
        controller,
        state_rx,
        signal_rx,
    }
}

pub fn bind(app: &App, reg: ConnectUiRegistration) -> Vec<AbortHandle> {
    let ctrl = reg.controller;
    let player = app.state::<Player>().clone();
    let _ = ctrl.state_tx.send(snapshot_local_player(&player));

    let follower_ctrl = ctrl.clone();
    let follower_player = player.clone();
    let follower_task = app
        .runtime()
        .spawn(run_player_follower(follower_ctrl, follower_player))
        .abort_handle();

    let server_app = app.clone();
    let server_task = app
        .runtime()
        .spawn(run_server_supervisor(
            server_app,
            ctrl,
            reg.state_rx,
            reg.signal_rx,
        ))
        .abort_handle();

    vec![follower_task, server_task]
}

async fn run_player_follower(ctrl: ConnectUiController, player: Player) {
    let mut events = player.subscribe();
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            recv = events.recv() => {
                match recv {
                    Ok(PlayerEvent::Track(start)) => {
                        if let Some(peer_id) = ctrl.active_target()
                            && !ctrl.is_forward_suppressed()
                        {
                            ctrl.suppress_forward();
                            player.pause();
                            let (tracks, start_index) =
                                collect_transfer_window(&player, Some(&start.track));
                            if !tracks.is_empty() {
                                let pos_ms = (start.start.max(0.0) * 1000.0).round() as u64;
                                let _ = ctrl.send_to_peer(
                                    &peer_id,
                                    ConnectCommand::PlayTracks {
                                        tracks,
                                        start_index,
                                        position_ms: pos_ms,
                                        play: true,
                                        shuffle: player.queue().shuffle,
                                    },
                                );
                            }
                        }
                        let snap = snapshot_local_player(&player);
                        let _ = ctrl.state_tx.send(snap);
                    }
                    Ok(_) => {
                        let snap = snapshot_local_player(&player);
                        let _ = ctrl.state_tx.send(snap);
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        let snap = snapshot_local_player(&player);
                        let _ = ctrl.state_tx.send(snap);
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
            _ = tick.tick() => {
                let snap = snapshot_local_player(&player);
                let prev = ctrl.state_tx.borrow().clone();
                if snap.playing
                    || snap.track != prev.track
                    || snap.volume != prev.volume
                    || snap.shuffle != prev.shuffle
                    || snap.repeat != prev.repeat
                {
                    let _ = ctrl.state_tx.send(snap);
                }
            }
        }
    }
}

async fn run_server_supervisor(
    app: App,
    ctrl: ConnectUiController,
    state_rx: watch::Receiver<ConnectPlaybackState>,
    mut signal_rx: mpsc::UnboundedReceiver<ServerSignal>,
) {
    let mut active_handle: Option<Arc<LanServerHandle>> = None;
    let mut events_rx: Option<mpsc::Receiver<LanEvent>> = None;

    start_or_stop(&ctrl, &state_rx, &mut active_handle, &mut events_rx).await;

    loop {
        tokio::select! {
            sig = signal_rx.recv() => {
                match sig {
                    Some(ServerSignal::Restart) => {
                        stop_active(&ctrl, &mut active_handle, &mut events_rx).await;
                        start_or_stop(&ctrl, &state_rx, &mut active_handle, &mut events_rx).await;
                    }
                    Some(ServerSignal::Stop) => {
                        stop_active(&ctrl, &mut active_handle, &mut events_rx).await;
                    }
                    None => {
                        stop_active(&ctrl, &mut active_handle, &mut events_rx).await;
                        break;
                    }
                }
            }
            ev = recv_lan_event(&mut events_rx) => {
                if let Some(ev) = ev {
                    handle_lan_event(&app, &ctrl, ev);
                }
            }
        }
    }
}

async fn recv_lan_event(rx: &mut Option<mpsc::Receiver<LanEvent>>) -> Option<LanEvent> {
    match rx {
        Some(receiver) => receiver.recv().await,
        None => std::future::pending().await,
    }
}

async fn stop_active(
    ctrl: &ConnectUiController,
    active_handle: &mut Option<Arc<LanServerHandle>>,
    events_rx: &mut Option<mpsc::Receiver<LanEvent>>,
) {
    *events_rx = None;
    {
        let mut slot = ctrl.server.lock().unwrap_or_else(PoisonError::into_inner);
        *slot = None;
    }
    if let Some(handle) = active_handle.take()
        && let Ok(owned) = Arc::try_unwrap(handle)
    {
        owned.stop().await;
    }
    {
        let mut inner = ctrl.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.running = false;
        inner.peers.clear();
        inner.active_target_id = None;
    }
    ctrl.sync_slice();
}

async fn start_or_stop(
    ctrl: &ConnectUiController,
    state_rx: &watch::Receiver<ConnectPlaybackState>,
    active_handle: &mut Option<Arc<LanServerHandle>>,
    events_rx: &mut Option<mpsc::Receiver<LanEvent>>,
) {
    let (enabled, config) = ctrl.server_config();
    if !enabled {
        let mut inner = ctrl.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.running = false;
        inner.error = None;
        drop(inner);
        ctrl.sync_slice();
        return;
    }

    match LanServerHandle::start(config, state_rx.clone()).await {
        Ok((handle, rx)) => {
            let port = handle.port();
            let lan_ip = detect_lan_ip();
            let handle = Arc::new(handle);
            {
                let mut slot = ctrl.server.lock().unwrap_or_else(PoisonError::into_inner);
                *slot = Some(Arc::clone(&handle));
            }
            *active_handle = Some(handle);
            *events_rx = Some(rx);
            {
                let mut inner = ctrl.inner.lock().unwrap_or_else(PoisonError::into_inner);
                inner.running = true;
                inner.bound_port = port;
                inner.lan_ip = lan_ip;
                inner.error = None;
            }
            ctrl.sync_slice();
        }
        Err(err) => {
            tracing::warn!(%err, "failed to start connect LAN server");
            {
                let mut inner = ctrl.inner.lock().unwrap_or_else(PoisonError::into_inner);
                inner.running = false;
                inner.error = Some(err.to_string());
            }
            ctrl.sync_slice();
        }
    }
}

fn handle_lan_event(app: &App, ctrl: &ConnectUiController, ev: LanEvent) {
    match ev {
        LanEvent::PeerConnected { id, name, platform } => {
            {
                let mut inner = ctrl.inner.lock().unwrap_or_else(PoisonError::into_inner);
                inner.peers.insert(
                    id.clone(),
                    ConnectPeerInfo {
                        id,
                        name,
                        platform,
                        state: ConnectPlaybackState::default(),
                    },
                );
            }
            ctrl.sync_slice();
        }
        LanEvent::PeerDisconnected { id } => {
            {
                let mut inner = ctrl.inner.lock().unwrap_or_else(PoisonError::into_inner);
                inner.peers.remove(&id);
                if inner.active_target_id.as_deref() == Some(id.as_str()) {
                    inner.active_target_id = None;
                }
            }
            ctrl.sync_slice();
        }
        LanEvent::PeerState {
            id,
            name,
            platform,
            state,
        } => {
            {
                let mut inner = ctrl.inner.lock().unwrap_or_else(PoisonError::into_inner);
                inner.peers.insert(
                    id.clone(),
                    ConnectPeerInfo {
                        id,
                        name,
                        platform,
                        state,
                    },
                );
            }
            ctrl.sync_slice();
        }
        LanEvent::IncomingCommand { from_id: _, cmd } => {
            apply_incoming_command(app, ctrl, cmd);
        }
    }
}

fn apply_incoming_command(app: &App, ctrl: &ConnectUiController, cmd: ConnectCommand) {
    let player = app.state::<Player>();
    match cmd {
        ConnectCommand::Toggle => player.toggle(),
        ConnectCommand::Play => player.resume(),
        ConnectCommand::Pause => player.pause(),
        ConnectCommand::Next => player.next(),
        ConnectCommand::Prev => player.prev(),
        ConnectCommand::Seek { position_ms } => {
            player.seek((position_ms as f64) / 1000.0);
        }
        ConnectCommand::Volume { volume } => {
            player.set_volume(f64::from(volume.min(150)));
        }
        ConnectCommand::Shuffle { on } => player.set_shuffle(on),
        ConnectCommand::ToggleShuffle => player.toggle_shuffle(),
        ConnectCommand::Repeat { mode } => player.set_repeat(str_to_repeat(&mode)),
        ConnectCommand::ToggleRepeat => player.toggle_repeat(),
        ConnectCommand::PlayTracks {
            tracks,
            start_index,
            position_ms,
            play,
            shuffle,
        } => {
            if tracks.is_empty() {
                return;
            }
            ctrl.suppress_forward();
            {
                let mut inner = ctrl.inner.lock().unwrap_or_else(PoisonError::into_inner);
                inner.active_target_id = None;
            }
            ctrl.sync_slice();

            let resolved: Vec<Track> = tracks
                .iter()
                .map(|ct| resolve_connect_track(app, ct))
                .collect();
            let idx = start_index.min(resolved.len().saturating_sub(1));
            let first = resolved[idx].clone();
            player.play(first, Some(resolved), None);
            if shuffle {
                player.set_shuffle(true);
            }
            if position_ms > 500 {
                player.seek((position_ms as f64) / 1000.0);
            }
            if !play {
                player.pause();
            }
        }
    }
    let _ = ctrl.state_tx.send(snapshot_local_player(player));
}

async fn rpc_set_open(app: App, args: ConnectOpenArgs) -> Result<ConnectUiView, RpcError> {
    let ctrl = app.state::<ConnectUiController>().clone();
    {
        let mut inner = ctrl.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.open = args.open;
        if args.open {
            inner.lan_ip = detect_lan_ip();
        }
    }
    ctrl.sync_slice();
    Ok(ctrl.slice.get())
}

async fn rpc_toggle(app: App, _: ()) -> Result<ConnectUiView, RpcError> {
    let open = !app
        .state::<ConnectUiController>()
        .inner
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .open;
    rpc_set_open(app, ConnectOpenArgs { open }).await
}

async fn rpc_set_enabled(app: App, args: ConnectEnabledArgs) -> Result<ConnectUiView, RpcError> {
    let ctrl = app.state::<ConnectUiController>().clone();
    let cfg = {
        let mut inner = ctrl.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.config.enabled = args.enabled;
        inner.config.clone()
    };
    stored::save(&ctrl.data_dir, &cfg);
    let _ = ctrl.signal_tx.send(if args.enabled {
        ServerSignal::Restart
    } else {
        ServerSignal::Stop
    });
    ctrl.sync_slice();
    Ok(ctrl.slice.get())
}

async fn rpc_set_name(app: App, args: ConnectNameArgs) -> Result<ConnectUiView, RpcError> {
    let ctrl = app.state::<ConnectUiController>().clone();
    let cleaned: String = args.name.trim().chars().take(48).collect();
    if cleaned.is_empty() {
        return Ok(ctrl.slice.get());
    }
    let cfg = {
        let mut inner = ctrl.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.config.device_name = cleaned;
        inner.config.clone()
    };
    stored::save(&ctrl.data_dir, &cfg);
    if let Some(handle) = ctrl
        .server
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
    {
        handle.update_identity(cfg.device_name, cfg.pin, cfg.token);
    }
    ctrl.sync_slice();
    Ok(ctrl.slice.get())
}

async fn rpc_regen_pin(app: App, args: ConnectRegenArgs) -> Result<ConnectUiView, RpcError> {
    let ctrl = app.state::<ConnectUiController>().clone();
    let cfg = {
        let mut inner = ctrl.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.config.pin = random_pin();
        if args.reset_paired {
            inner.config.token = random_token();
        }
        inner.config.clone()
    };
    stored::save(&ctrl.data_dir, &cfg);
    if args.reset_paired {
        let _ = ctrl.signal_tx.send(ServerSignal::Restart);
    } else if let Some(handle) = ctrl
        .server
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
    {
        handle.update_identity(cfg.device_name, cfg.pin, cfg.token);
    }
    ctrl.sync_slice();
    Ok(ctrl.slice.get())
}

async fn rpc_select_target(app: App, args: ConnectTargetArgs) -> Result<ConnectUiView, RpcError> {
    let ctrl = app.state::<ConnectUiController>().clone();
    {
        let mut inner = ctrl.inner.lock().unwrap_or_else(PoisonError::into_inner);
        match args.peer_id {
            Some(id) if inner.peers.contains_key(&id) => {
                inner.active_target_id = Some(id);
            }
            _ => {
                inner.active_target_id = None;
            }
        }
    }
    ctrl.sync_slice();
    Ok(ctrl.slice.get())
}

async fn rpc_transfer(app: App, args: ConnectTransferArgs) -> Result<ConnectUiView, RpcError> {
    let ctrl = app.state::<ConnectUiController>().clone();
    let player = app.state::<Player>().clone();

    match args.peer_id {
        Some(target_id) => {
            let exists = ctrl
                .inner
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .peers
                .contains_key(&target_id);
            if !exists {
                return Ok(ctrl.slice.get());
            }
            let pos_ms = current_pos_ms(&player);
            let current = player.current();
            let (tracks, start_index) = collect_transfer_window(&player, current.as_deref());
            let shuffle = player.queue().shuffle;
            ctrl.suppress_forward();
            player.pause();
            if !tracks.is_empty() {
                let _ = ctrl.send_to_peer(
                    &target_id,
                    ConnectCommand::PlayTracks {
                        tracks,
                        start_index,
                        position_ms: pos_ms,
                        play: true,
                        shuffle,
                    },
                );
            }
            {
                let mut inner = ctrl.inner.lock().unwrap_or_else(PoisonError::into_inner);
                inner.active_target_id = Some(target_id);
            }
            ctrl.sync_slice();
        }
        None => {
            let source_peer = {
                let inner = ctrl.inner.lock().unwrap_or_else(PoisonError::into_inner);
                inner
                    .active_target_id
                    .as_ref()
                    .and_then(|id| inner.peers.get(id).cloned())
                    .or_else(|| inner.peers.values().find(|p| p.state.track.is_some()).cloned())
            };
            if let Some(peer) = source_peer {
                let _ = ctrl.send_to_peer(&peer.id, ConnectCommand::Pause);
                if let Some(ref ct) = peer.state.track {
                    let est_pos_ms = if peer.state.playing {
                        peer.state
                            .position_ms
                            .saturating_add(now_unix_ms().saturating_sub(peer.state.updated_at_ms))
                    } else {
                        peer.state.position_ms
                    };
                    ctrl.suppress_forward();
                    let track = resolve_connect_track(&app, ct);
                    player.play(track.clone(), Some(vec![track]), None);
                    if est_pos_ms > 500 {
                        player.seek((est_pos_ms as f64) / 1000.0);
                    }
                }
            }
            {
                let mut inner = ctrl.inner.lock().unwrap_or_else(PoisonError::into_inner);
                inner.active_target_id = None;
            }
            ctrl.sync_slice();
        }
    }
    Ok(ctrl.slice.get())
}

async fn rpc_remote_cmd(app: App, args: ConnectRemoteCmdArgs) -> Result<bool, RpcError> {
    let ctrl = app.state::<ConnectUiController>().clone();
    let cmd = match args.action.as_str() {
        "toggle" => ConnectCommand::Toggle,
        "play" => ConnectCommand::Play,
        "pause" => ConnectCommand::Pause,
        "next" => ConnectCommand::Next,
        "prev" => ConnectCommand::Prev,
        "seek" => ConnectCommand::Seek {
            position_ms: args.position_ms.unwrap_or(0),
        },
        "volume" => ConnectCommand::Volume {
            volume: args.volume.unwrap_or(100).min(100),
        },
        "shuffle" => ConnectCommand::Shuffle {
            on: args.on.unwrap_or(false),
        },
        "toggle_shuffle" => ConnectCommand::ToggleShuffle,
        "repeat" => ConnectCommand::Repeat {
            mode: args.mode.unwrap_or_else(|| "off".to_owned()),
        },
        "toggle_repeat" => ConnectCommand::ToggleRepeat,
        _ => return Ok(false),
    };
    Ok(ctrl.send_to_peer(&args.peer_id, cmd))
}
