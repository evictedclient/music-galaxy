//! Playback, Spotify sync, Soloist control, background workers and message
//! handling. Secrets (tokens, Soloist API keys) are never logged or included in
//! toast text.

use std::sync::mpsc::{Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui;
use galaxy_audio::reactive_frame_from_playback;
use galaxy_core::demo::demo_library;
use galaxy_core::discovery::similar_tracks_to;
use galaxy_core::model::Library;
use galaxy_core::NodeKind;
use galaxy_spotify::{
    login_interactive, refresh_access_token, start_soloist_process, PlaybackState, PlaybackStatus,
    RemoteSearchItem, SoloistClient, SoloistCommand, SoloistEvent, SoloistProcess, SpotifyApi,
    SyncProgress, TokenSet,
};

use crate::app::{
    BgMsg, CollectionTab, CoverState, Modal, MusicGalaxyApp, PlayRoute, Section, ToastKind,
};

// ===========================================================================
// Background workers
// ===========================================================================

pub(crate) fn spawn_login(tx: Sender<BgMsg>, client_id: String, port: u16) {
    thread::spawn(move || {
        let result = login_interactive(&client_id, port, 180).map_err(|e| e.to_string());
        let _ = tx.send(BgMsg::Login(result));
    });
}

pub(crate) fn spawn_refresh(
    tx: Sender<BgMsg>,
    client_id: String,
    tokens: TokenSet,
    context: String,
) {
    thread::spawn(move || {
        let now = chrono::Utc::now().timestamp();
        let Some(refresh) = tokens.refresh_token.clone() else {
            let _ = tx.send(BgMsg::RefreshFailed {
                context,
                error: "No refresh token is stored for this session.".into(),
            });
            return;
        };
        match refresh_access_token(&client_id, &refresh, now) {
            Ok(tokens) => {
                let _ = tx.send(BgMsg::TokensUpdated { tokens, context });
            }
            Err(e) => {
                let _ = tx.send(BgMsg::RefreshFailed {
                    context,
                    error: e.to_string(),
                });
            }
        }
    });
}

pub(crate) fn spawn_sync(tx: Sender<BgMsg>, client_id: String, tokens: TokenSet) {
    thread::spawn(move || {
        let now = chrono::Utc::now().timestamp();
        let mut tokens = tokens;
        if tokens.expires_soon(now) {
            let Some(refresh) = tokens.refresh_token.clone() else {
                let _ = tx.send(BgMsg::SyncDone(Err(
                    "The Spotify session expired. Connect Spotify again.".into(),
                )));
                return;
            };
            match refresh_access_token(&client_id, &refresh, now) {
                Ok(fresh) => {
                    tokens = fresh;
                    let _ = tx.send(BgMsg::TokensUpdated {
                        tokens: tokens.clone(),
                        context: "sync".into(),
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgMsg::SyncDone(Err(e.to_string())));
                    return;
                }
            }
        }
        let api = SpotifyApi::new(&client_id);
        let run = |tokens: &TokenSet,
                   tx: &Sender<BgMsg>|
         -> Result<Library, galaxy_spotify::SpotifyError> {
            api.sync_library(&tokens.access_token, &mut |p: SyncProgress| {
                let _ = tx.send(BgMsg::SyncProgress(p));
            })
        };
        let result = match run(&tokens, &tx) {
            Ok(lib) => Ok(lib),
            Err(e) if e.is_unauthorized() => {
                let refresh = tokens.refresh_token.clone();
                match refresh {
                    Some(refresh) => {
                        let now = chrono::Utc::now().timestamp();
                        match refresh_access_token(&client_id, &refresh, now) {
                            Ok(fresh) => {
                                tokens = fresh;
                                let _ = tx.send(BgMsg::TokensUpdated {
                                    tokens: tokens.clone(),
                                    context: "sync".into(),
                                });
                                run(&tokens, &tx).map_err(|e| e.to_string())
                            }
                            Err(e) => Err(format!("Session refresh failed: {e}")),
                        }
                    }
                    None => Err("The Spotify session expired. Connect Spotify again.".into()),
                }
            }
            Err(e) => Err(e.to_string()),
        };
        let _ = tx.send(BgMsg::SyncDone(result));
    });
}

fn spawn_api_call<F>(tx: Sender<BgMsg>, client_id: String, label: &'static str, call: F)
where
    F: FnOnce(SpotifyApi) -> Result<(), galaxy_spotify::SpotifyError> + Send + 'static,
{
    thread::spawn(move || {
        let api = SpotifyApi::new(client_id);
        let result = call(api).map_err(|e| e.to_string());
        let _ = tx.send(BgMsg::ApiResult {
            label: label.to_string(),
            error: result.err(),
        });
    });
}

pub(crate) fn spawn_devices(tx: Sender<BgMsg>, client_id: String, token: String) {
    thread::spawn(move || {
        let api = SpotifyApi::new(client_id);
        let result = api.devices(&token).map_err(|e| e.to_string());
        let _ = tx.send(BgMsg::Devices(result));
    });
}

pub(crate) fn spawn_remote_search(
    tx: Sender<BgMsg>,
    client_id: String,
    token: String,
    query: String,
) {
    thread::spawn(move || {
        let api = SpotifyApi::new(client_id);
        let result = api.search(&token, &query, 8).map_err(|e| e.to_string());
        let _ = tx.send(BgMsg::RemoteSearch { query, result });
    });
}

pub(crate) fn spawn_cover(tx: Sender<BgMsg>, url: String) {
    thread::spawn(move || {
        let result = (|| -> Result<egui::ColorImage, String> {
            let client = reqwest::blocking::Client::builder()
                .user_agent("Music Galaxy/0.1 (+https://github.com/evictedclient/music-galaxy)")
                .timeout(Duration::from_secs(15))
                .build()
                .map_err(|e| format!("HTTP client error: {e}"))?;
            let response = client
                .get(&url)
                .send()
                .map_err(|e| format!("Cover download failed: {e}"))?;
            if !response.status().is_success() {
                return Err(format!(
                    "Cover server returned HTTP {}",
                    response.status().as_u16()
                ));
            }
            let bytes = response.bytes().map_err(|e| e.to_string())?;
            let decoded = image::load_from_memory(&bytes).map_err(|e| e.to_string())?;
            let thumb = decoded.thumbnail(320, 320).to_rgba8();
            let (w, h) = thumb.dimensions();
            Ok(egui::ColorImage::from_rgba_unmultiplied(
                [w as usize, h as usize],
                thumb.as_raw(),
            ))
        })();
        let _ = tx.send(BgMsg::Cover { url, result });
    });
}

pub(crate) fn spawn_soloist_connect(tx: Sender<BgMsg>, url: String) {
    thread::spawn(move || {
        let result = (|| -> Result<(SoloistClient, Receiver<SoloistEvent>), String> {
            let mut client = SoloistClient::connect(&url).map_err(|e| e.to_string())?;
            let events = client.take_events().ok_or_else(|| {
                "Soloist connected but no event stream was available.".to_string()
            })?;
            Ok((client, events))
        })();
        let _ = tx.send(BgMsg::SoloistConnected { url, result });
    });
}

pub(crate) fn spawn_soloist_launch(
    tx: Sender<BgMsg>,
    path: String,
    device: String,
    ws_addr: String,
    api_key: String,
    ws_url: String,
) {
    thread::spawn(move || {
        let result =
            (|| -> Result<(SoloistProcess, SoloistClient, Receiver<SoloistEvent>), String> {
                let mut process = start_soloist_process(&path, &device, &ws_addr, &api_key, None)
                    .map_err(|e| e.to_string())?;
                let mut last_err = String::new();
                for _ in 0..6 {
                    thread::sleep(Duration::from_millis(700));
                    match SoloistClient::connect(&ws_url) {
                        Ok(mut client) => {
                            if let Some(events) = client.take_events() {
                                return Ok((process, client, events));
                            }
                            last_err = "no event stream was available".into();
                            break;
                        }
                        Err(e) => last_err = e.to_string(),
                    }
                }
                process.stop();
                Err(format!(
                    "Soloist started, but its local WebSocket did not answer. {last_err}"
                ))
            })();
        let _ = tx.send(BgMsg::SoloistLaunched { result });
    });
}

pub(crate) fn spawn_api_play(
    tx: Sender<BgMsg>,
    client_id: String,
    token: String,
    uri: Option<String>,
    device_id: Option<String>,
) {
    spawn_api_call(tx, client_id, "Play", move |api| {
        api.play(&token, uri.as_deref(), device_id.as_deref())
    });
}

pub(crate) fn spawn_api_pause(tx: Sender<BgMsg>, client_id: String, token: String) {
    spawn_api_call(tx, client_id, "Pause", move |api| api.pause(&token, None));
}

pub(crate) fn spawn_api_seek(tx: Sender<BgMsg>, client_id: String, token: String, ms: u32) {
    spawn_api_call(tx, client_id, "Seek", move |api| api.seek(&token, ms));
}

pub(crate) fn spawn_api_save_track(
    tx: Sender<BgMsg>,
    client_id: String,
    token: String,
    uri: String,
    saved: bool,
) {
    spawn_api_call(tx, client_id, "Library update", move |api| {
        api.set_track_saved(&token, &uri, saved)
    });
}

pub(crate) fn spawn_api_add_queue(
    tx: Sender<BgMsg>,
    client_id: String,
    token: String,
    uri: String,
) {
    spawn_api_call(tx, client_id, "Queue update", move |api| {
        api.add_to_queue(&token, &uri)
    });
}

pub(crate) fn spawn_api_create_playlist(
    tx: Sender<BgMsg>,
    client_id: String,
    token: String,
    name: String,
    description: String,
    uris: Vec<String>,
) {
    spawn_api_call(tx, client_id, "Playlist save", move |api| {
        api.create_playlist(&token, &name, &description, &uris)
            .map(|_| ())
    });
}

pub(crate) fn spawn_api_add_playlist_items(
    tx: Sender<BgMsg>,
    client_id: String,
    token: String,
    playlist_id: String,
    uris: Vec<String>,
) {
    spawn_api_call(tx, client_id, "Playlist update", move |api| {
        api.add_playlist_items(&token, &playlist_id, &uris)
    });
}

fn soloist_ws_addr(url: &str) -> String {
    url.trim()
        .trim_start_matches("ws://")
        .trim_start_matches("wss://")
        .split('/')
        .next()
        .unwrap_or("127.0.0.1:9090")
        .to_string()
}

// ===========================================================================
// App playback methods
// ===========================================================================

impl MusicGalaxyApp {
    pub fn current_route(&self) -> PlayRoute {
        if self.is_demo {
            PlayRoute::Demo
        } else if self.soloist.connected {
            PlayRoute::Soloist
        } else {
            PlayRoute::SpotifyApi
        }
    }

    pub fn open_connect(&mut self) {
        self.ui.modal = Some(Modal::Connect);
        self.ui.connect_error = None;
    }

    pub fn open_soloist(&mut self) {
        self.ui.modal = Some(Modal::Soloist);
        self.ui.soloist_error = None;
    }

    fn client_id(&self) -> String {
        self.settings.spotify_client_id.trim().to_string()
    }

    fn access_token(&self) -> Option<String> {
        self.session.as_ref().map(|s| s.tokens.access_token.clone())
    }

    fn store_tokens(&mut self, tokens: &TokenSet, ctx: &egui::Context) {
        match serde_json::to_string(tokens) {
            Ok(json) => {
                if let Err(e) = self.store.save_session_json(&json) {
                    self.toast(
                        ctx,
                        format!("Could not save the session: {e}"),
                        ToastKind::Error,
                    );
                }
            }
            Err(_) => {
                self.toast(ctx, "Could not encode the session.", ToastKind::Error);
            }
        }
    }

    pub fn start_connect(&mut self, _ctx: &egui::Context) {
        let id = self.ui.connect_client_id.trim().to_string();
        let port: u16 = self
            .ui
            .connect_port
            .trim()
            .parse()
            .ok()
            .filter(|p| *p >= 1024)
            .unwrap_or(8888);
        if id.is_empty() {
            self.ui.connect_error = Some("Enter your Spotify Client ID first.".into());
            return;
        }
        self.settings.spotify_client_id = id.clone();
        self.settings.spotify_redirect_port = port;
        self.settings_dirty = true;
        self.ui.connect_error = None;
        self.ui.connect_pending = true;
        spawn_login(self.bg_tx.clone(), id, port);
    }

    pub fn start_sync(&mut self, _ctx: &egui::Context) {
        if self.sync.active {
            return;
        }
        let client_id = self.client_id();
        let Some(tokens) = self.session.as_ref().map(|s| s.tokens.clone()) else {
            self.open_connect();
            return;
        };
        if client_id.is_empty() {
            self.open_connect();
            self.ui.connect_error = Some("Enter your Spotify Client ID to sync.".into());
            return;
        }
        self.sync.active = true;
        self.sync.discard = false;
        self.sync.detail = "Starting sync…".into();
        self.sync.done = 0;
        self.sync.total = None;
        spawn_sync(self.bg_tx.clone(), client_id, tokens);
    }

    pub fn sign_out(&mut self, ctx: &egui::Context) {
        self.session = None;
        let _ = self.store.clear_session();
        self.sync.active = false;
        self.sync.discard = true;
        self.ui.connect_pending = false;
        self.ui.connect_error = None;
        self.player.playing = false;
        self.disconnect_soloist_state();
        self.toast(
            ctx,
            "Signed out of Spotify. The cached library stays on this PC.",
            ToastKind::Info,
        );
    }

    pub fn use_demo(&mut self, ctx: &egui::Context) {
        self.is_demo = true;
        // Drop any in-flight sync and release Soloist: demo playback must not
        // keep a Spotify device alive or let a late sync overwrite the demo.
        self.sync.active = false;
        self.sync.discard = true;
        self.disconnect_soloist_state();
        self.library = demo_library(chrono::Utc::now().timestamp());
        self.era = None;
        self.selected_node = None;
        self.hovered = None;
        self.active_constellation = None;
        self.follow_node = None;
        self.player.playing = false;
        self.player.current_track = None;
        self.player.queue.clear();
        self.player.queue_index = None;
        self.player.remote_now = None;
        self.cinematic = false;
        self.stop_tour();
        self.ui.modal = None;
        self.ui.section = Section::Universe;
        self.rebuild_layout(false);
        self.enter_overview(true);
        self.toast(
            ctx,
            "Demo observatory restored. 420 tracks and 14 galaxies are yours to explore.",
            ToastKind::Good,
        );
    }

    pub fn start_soloist_connect(&mut self, ctx: &egui::Context) {
        let url = self.ui.soloist_url.trim().to_string();
        if url.is_empty() {
            self.ui.soloist_error = Some("Enter the Soloist WebSocket address.".into());
            return;
        }
        self.settings.soloist_ws_url = url.clone();
        self.settings_dirty = true;
        self.ui.soloist_error = None;
        self.ui.soloist_pending = true;
        spawn_soloist_connect(self.bg_tx.clone(), url);
        let _ = ctx;
    }

    pub fn start_soloist_launch(&mut self, ctx: &egui::Context) {
        let path = self.ui.soloist_path.trim().to_string();
        let device = self.ui.soloist_device.trim().to_string();
        let url = self.ui.soloist_url.trim().to_string();
        let key = self.ui.soloist_key.trim().to_string();
        if path.is_empty() {
            self.ui.soloist_error =
                Some("Enter the path to soloist.exe, or connect to a running Soloist.".into());
            return;
        }
        if device.is_empty() {
            self.ui.soloist_error = Some("Enter a device name for Soloist.".into());
            return;
        }
        if key.is_empty() {
            self.ui.soloist_error =
                Some("Paste your Soloist API key. It is used once and never saved.".into());
            return;
        }
        if url.is_empty() {
            self.ui.soloist_error = Some("Enter the Soloist WebSocket address.".into());
            return;
        }
        self.settings.soloist_path = path.clone();
        self.settings.soloist_device_name = device.clone();
        self.settings.soloist_ws_url = url.clone();
        self.settings_dirty = true;
        // The key stays in this modal field only and is cleared after launch.
        self.ui.soloist_error = None;
        self.ui.soloist_pending = true;
        let ws_addr = soloist_ws_addr(&url);
        spawn_soloist_launch(self.bg_tx.clone(), path, device, ws_addr, key, url);
        let _ = ctx;
    }

    pub fn refresh_devices(&mut self) {
        let Some(client_id) = Some(self.client_id()).filter(|s| !s.is_empty()) else {
            return;
        };
        let Some(token) = self.access_token() else {
            return;
        };
        spawn_devices(self.bg_tx.clone(), client_id, token);
    }

    pub fn disconnect_soloist_state(&mut self) {
        self.soloist.client = None;
        self.soloist.rx = None;
        self.soloist.connected = false;
        self.soloist.playback = None;
        self.soloist.auth = None;
        if let Some(process) = &mut self.soloist.process {
            process.stop();
        }
        self.soloist.process = None;
    }

    // -----------------------------------------------------------------------
    // Message pump
    // -----------------------------------------------------------------------

    pub fn ingest_bg(&mut self, ctx: &egui::Context) {
        let mut messages = Vec::new();
        while let Ok(msg) = self.bg_rx.try_recv() {
            messages.push(msg);
        }
        for msg in messages {
            match msg {
                BgMsg::Login(result) => {
                    self.ui.connect_pending = false;
                    match result {
                        Ok(tokens) => {
                            self.ui.connect_error = None;
                            let owner = if self.is_demo {
                                "Spotify listener".to_string()
                            } else {
                                self.library.owner_name.clone()
                            };
                            self.session = Some(crate::app::SpotifySession {
                                tokens: tokens.clone(),
                                display_name: Some(owner),
                                product: None,
                            });
                            self.store_tokens(&tokens, ctx);
                            self.settings.spotify_client_id =
                                self.ui.connect_client_id.trim().to_string();
                            if let Ok(port) = self.ui.connect_port.trim().parse::<u16>() {
                                self.settings.spotify_redirect_port = port;
                            }
                            self.settings_dirty = true;
                            self.ui.modal = None;
                            self.toast(
                                ctx,
                                "Spotify connected. Building your universe…",
                                ToastKind::Good,
                            );
                            self.start_sync(ctx);
                        }
                        Err(e) => {
                            self.ui.connect_error = Some(e);
                        }
                    }
                }
                BgMsg::TokensUpdated { tokens, context } => {
                    // Ignore refreshes that land after sign-out or that belong
                    // to a sync the user cancelled by switching to the demo.
                    let stale = self.session.is_none() || (context == "sync" && self.sync.discard);
                    if !stale {
                        if let Some(session) = &mut self.session {
                            session.tokens = tokens.clone();
                        }
                        self.store_tokens(&tokens, ctx);
                        if context == "session" {
                            self.toast(ctx, "Spotify session refreshed.", ToastKind::Info);
                        }
                    }
                }
                BgMsg::RefreshFailed { context, error } => {
                    if context == "session" && self.session.is_some() {
                        self.toast(
                            ctx,
                            format!("Spotify session refresh failed: {error}"),
                            ToastKind::Error,
                        );
                    }
                }
                BgMsg::SyncProgress(p) => {
                    if self.session.is_some() && !self.sync.discard {
                        self.sync.active = true;
                        self.sync.detail = format!("{} · {}", p.stage.label(), p.detail);
                        self.sync.done = p.done;
                        self.sync.total = p.total;
                    }
                }
                BgMsg::SyncDone(result) => {
                    let stale = self.sync.discard || self.session.is_none();
                    self.sync.active = false;
                    self.sync.discard = false;
                    if !stale {
                        match result {
                            Ok(lib) => {
                                let n_tracks = lib.tracks.len();
                                let n_artists = lib.artists.len();
                                let owner = lib.owner_name.clone();
                                self.library = lib.clone();
                                self.spotify_lib = Some(lib);
                                self.is_demo = false;
                                self.era = None;
                                self.selected_node = None;
                                self.hovered = None;
                                self.active_constellation = None;
                                self.follow_node = None;
                                self.stop_tour();
                                if let Some(session) = &mut self.session {
                                    session.display_name = Some(owner);
                                }
                                if let Err(e) = self.store.save_library(&self.library) {
                                    self.toast(
                                        ctx,
                                        format!("Library synced, but could not be saved: {e}"),
                                        ToastKind::Error,
                                    );
                                }
                                self.rebuild_layout(false);
                                self.enter_overview(true);
                                self.toast(
                                ctx,
                                format!("Universe rebuilt: {n_tracks} tracks, {n_artists} artists in orbit."),
                                ToastKind::Good,
                            );
                                self.device_id = None;
                                self.devices_fetched = false;
                                self.refresh_devices();
                            }
                            Err(e) => {
                                self.toast(
                                    ctx,
                                    format!("Spotify sync failed: {e}"),
                                    ToastKind::Error,
                                );
                            }
                        }
                    }
                }
                BgMsg::ApiResult { label, error } => {
                    if let Some(err) = error {
                        if label == "Play" {
                            if self.current_route() == PlayRoute::SpotifyApi {
                                self.player.playing = false;
                            }
                            self.devices_fetched = false;
                            self.toast(
                                ctx,
                                format!("Playback did not start: {err}. Start Spotify Soloist or open Spotify on a device."),
                                ToastKind::Error,
                            );
                        } else {
                            self.toast(ctx, format!("{label} failed: {err}"), ToastKind::Error);
                        }
                    }
                }
                BgMsg::Cover { url, result } => match result {
                    Ok(image) => {
                        let handle = ctx.load_texture(
                            format!("cover:{url}"),
                            image,
                            egui::TextureOptions::LINEAR,
                        );
                        self.ui.cover_cache.insert(url, CoverState::Ready(handle));
                    }
                    Err(_) => {
                        self.ui.cover_cache.insert(url, CoverState::Failed);
                    }
                },
                BgMsg::RemoteSearch { query, result } => {
                    if query == self.ui.search_query.trim() {
                        self.ui.remote_loading = false;
                        match result {
                            Ok(items) => {
                                self.ui.remote_results = items;
                                self.ui.remote_error = None;
                            }
                            Err(e) => {
                                self.ui.remote_results.clear();
                                self.ui.remote_error = Some(e);
                            }
                        }
                    }
                }
                BgMsg::Devices(result) => {
                    self.devices_fetched = true;
                    match result {
                        Ok(list) => {
                            let current_ok = self
                                .device_id
                                .as_ref()
                                .map(|id| list.iter().any(|d| &d.id == id && !d.is_restricted))
                                .unwrap_or(false);
                            if !current_ok {
                                self.device_id = list
                                    .iter()
                                    .find(|d| d.is_active && !d.is_restricted)
                                    .or_else(|| list.iter().find(|d| !d.is_restricted))
                                    .map(|d| d.id.clone());
                            }
                            self.devices = list;
                        }
                        Err(_) => {
                            self.devices.clear();
                        }
                    }
                }
                BgMsg::SoloistConnected { url, result } => {
                    self.ui.soloist_pending = false;
                    match result {
                        Ok((client, rx)) => {
                            self.attach_soloist(client, rx, None, &url, ctx);
                        }
                        Err(e) => {
                            self.ui.soloist_error = Some(e);
                        }
                    }
                }
                BgMsg::SoloistLaunched { result } => {
                    self.ui.soloist_pending = false;
                    match result {
                        Ok((process, client, rx)) => {
                            let url = self.settings.soloist_ws_url.clone();
                            self.ui.soloist_key.clear();
                            self.attach_soloist(client, rx, Some(process), &url, ctx);
                        }
                        Err(e) => {
                            self.ui.soloist_error = Some(e);
                        }
                    }
                }
            }
        }
    }

    fn attach_soloist(
        &mut self,
        client: SoloistClient,
        rx: Receiver<SoloistEvent>,
        process: Option<SoloistProcess>,
        url: &str,
        ctx: &egui::Context,
    ) {
        let _ = client.send(SoloistCommand::GetState);
        let _ = client.send(SoloistCommand::GetQueue { limit: Some(40) });
        self.soloist.client = Some(client);
        self.soloist.rx = Some(rx);
        self.soloist.process = process;
        self.soloist.connected = true;
        self.soloist.playback = None;
        self.ui.soloist_error = None;
        self.ui
            .soloist_log
            .push(format!("Connected to Soloist at {url}"));
        self.ui.modal = None;
        self.toast(
            ctx,
            "Spotify Soloist connected. Playback now runs through Soloist.",
            ToastKind::Good,
        );
    }

    // -----------------------------------------------------------------------
    // Per-frame playback + audio
    // -----------------------------------------------------------------------

    pub fn tick_playback(&mut self, dt: f32, ctx: &egui::Context) {
        let now = chrono::Utc::now().timestamp();
        if now != self.now_unix {
            self.now_unix = now;
        }

        // Drain Soloist events first so position/state is current.
        let events: Vec<SoloistEvent> = if let Some(rx) = &self.soloist.rx {
            let mut out = Vec::new();
            loop {
                match rx.try_recv() {
                    Ok(ev) => out.push(ev),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        out.push(SoloistEvent::Disconnected(
                            "Soloist event stream closed".into(),
                        ));
                        break;
                    }
                }
            }
            out
        } else {
            Vec::new()
        };
        let mut lost_soloist = false;
        for ev in events {
            match ev {
                SoloistEvent::Connected => {
                    self.soloist.connected = true;
                }
                SoloistEvent::Auth {
                    logged_in,
                    is_active,
                    device_name,
                } => {
                    self.soloist.auth = Some((logged_in, is_active, device_name.clone()));
                    self.ui.soloist_log.push(format!(
                        "Soloist device \"{device_name}\": {}",
                        if logged_in {
                            "signed in"
                        } else {
                            "not signed in"
                        }
                    ));
                }
                SoloistEvent::Playback(pb) => self.apply_soloist_playback(pb, ctx),
                SoloistEvent::PositionSync { position_ms, .. } => {
                    if self.player.playing {
                        self.player.position = position_ms as f32 / 1000.0;
                    }
                }
                SoloistEvent::Queue { .. } | SoloistEvent::CommandAccepted(_) => {}
                SoloistEvent::Error(msg) => {
                    self.ui.soloist_log.push(format!("Soloist error: {msg}"));
                    let _ = msg;
                    self.toast(
                        ctx,
                        "Soloist reported an error. Open the Soloist panel for details.",
                        ToastKind::Error,
                    );
                }
                SoloistEvent::Disconnected(reason) => {
                    self.ui
                        .soloist_log
                        .push(format!("Soloist disconnected: {reason}"));
                    self.toast(ctx, "Spotify Soloist disconnected.", ToastKind::Error);
                    lost_soloist = true;
                }
            }
        }
        if lost_soloist {
            self.soloist.connected = false;
            self.soloist.client = None;
            self.soloist.rx = None;
            self.soloist.playback = None;
        } else if self.soloist.connected {
            if let Some(client) = &self.soloist.client {
                if !client.is_connected() {
                    self.soloist.connected = false;
                    self.soloist.client = None;
                    self.soloist.rx = None;
                    self.soloist.playback = None;
                }
            }
        }

        self.player.route = self.current_route();

        // Track metadata for the local player clock.
        if let Some(tid) = self.player.current_track.clone() {
            if let Some(track) = self.library.track(&tid) {
                let dur = track.duration_ms as f32 / 1000.0;
                if dur > 0.0 {
                    self.player.duration = dur;
                }
            } else {
                self.player.current_track = None;
                self.player.playing = false;
            }
        }

        // Advance the clock. Soloist drives finishing through its Playback events;
        // Demo and Web API routes use the local clock.
        if self.player.playing {
            self.player.position += dt;
            let finished =
                self.player.duration > 0.0 && self.player.position >= self.player.duration - 0.02;
            if finished {
                if self.player.route == PlayRoute::Soloist {
                    self.player.position = self.player.duration;
                } else {
                    self.on_track_finished(ctx);
                }
            }
        }

        // Audio engine + renderer audio frame.
        let spotify_music = !self.is_demo && self.player.playing;
        let want_ambient = self.settings.ambient_audio && !spotify_music;
        if let Some(engine) = &mut self.audio_engine {
            engine.set_enabled(want_ambient);
            if want_ambient {
                if let Some(tid) = &self.player.current_track {
                    if let Some(track) = self.library.track(tid) {
                        let bpm = 70.0 + track.vibe.energy * 46.0;
                        if self.player.playing {
                            engine.set_mood(
                                track.vibe.energy * 0.72 + 0.12,
                                track.vibe.valence,
                                bpm,
                            );
                        } else {
                            engine.set_mood(0.35, track.vibe.valence * 0.5 + 0.25, 82.0);
                        }
                    }
                }
            }
        }
        let engine_frame = self
            .audio_engine
            .as_mut()
            .map(|e| e.tick(dt))
            .unwrap_or_else(galaxy_audio::AudioFrame::silence);
        let use_reactive = self.player.playing && (!self.is_demo || !self.settings.ambient_audio);
        let target = if use_reactive {
            let seed = self
                .player
                .current_track
                .as_ref()
                .and_then(|id| self.library.track(id))
                .map(|t| t.seed())
                .unwrap_or(7);
            reactive_frame_from_playback(
                true,
                self.player.position,
                self.player.bpm,
                self.player.energy,
                seed,
                dt,
            )
        } else {
            engine_frame
        };
        self.audio = if use_reactive || spotify_music {
            self.audio.smoothed_toward(&target, 0.45, 0.14)
        } else {
            target
        };
        if spotify_music && self.player.bpm > 30.0 {
            self.audio.bpm = self.player.bpm;
        }

        // Debounced work: layout rebuild after plays/favourites; library save.
        if let Some(at) = self.pending_layout_at {
            if Instant::now() >= at {
                self.pending_layout_at = None;
                self.rebuild_layout(true);
            }
        }
        if let Some(at) = self.pending_save_at {
            if Instant::now() >= at {
                self.pending_save_at = None;
                self.save_library_now(ctx);
            }
        }

        // Remote search with a short typing pause.
        if self.ui.search_open
            && self.session.is_some()
            && !self.client_id().is_empty()
            && self.library.source_label_is_spotify_library()
        {
            let q = self.ui.search_query.trim().to_string();
            if q.chars().count() >= 2
                && q != self.ui.remote_tried
                && self.ui.search_changed_at.elapsed() > Duration::from_millis(550)
            {
                if let Some(token) = self.access_token() {
                    self.ui.remote_tried = q.clone();
                    self.ui.remote_loading = true;
                    self.ui.remote_error = None;
                    spawn_remote_search(self.bg_tx.clone(), self.client_id(), token, q);
                }
            }
        }
    }

    fn apply_soloist_playback(&mut self, pb: PlaybackState, ctx: &egui::Context) {
        let playing =
            pb.status == PlaybackStatus::Playing || pb.status == PlaybackStatus::Buffering;
        self.player.playing = playing;
        self.player.position = pb.position_ms as f32 / 1000.0;
        if pb.duration_ms > 0 {
            self.player.duration = pb.duration_ms as f32 / 1000.0;
        }
        self.soloist.playback = Some(pb.clone());
        if let Some(uri) = &pb.track_uri {
            if let Some(track) = self.library.tracks.iter().find(|t| &t.uri == uri).cloned() {
                self.player.current_track = Some(track.id.clone());
                self.player.remote_now = None;
                if let Some(qi) = self.player.queue.iter().position(|id| id == &track.id) {
                    self.player.queue_index = Some(qi);
                }
                self.player.bpm = 72.0 + track.vibe.energy * 48.0;
                self.player.energy =
                    (track.vibe.energy * 0.65 + track.vibe.density * 0.25 + 0.12).clamp(0.15, 1.0);
                if playing && self.player.play_logged_for.as_deref() != Some(uri.as_str()) {
                    self.player.play_logged_for = Some(uri.clone());
                    self.library.add_play(
                        &track.id,
                        chrono::Utc::now().timestamp(),
                        Some("Soloist".into()),
                    );
                    self.after_library_mutation();
                } else if !playing {
                    self.player.play_logged_for = None;
                }
            } else if let Some(title) = &pb.title {
                let label = if pb.artist.trim().is_empty() {
                    title.clone()
                } else {
                    format!("{} — {}", title, pb.artist)
                };
                self.player.current_track = None;
                self.player.remote_now = Some(label);
                if !playing {
                    self.player.play_logged_for = None;
                }
            }
        } else if matches!(
            pb.status,
            PlaybackStatus::Idle | PlaybackStatus::Paused | PlaybackStatus::Buffering
        ) && pb.title.is_none()
        {
            self.player.current_track = None;
            self.player.remote_now = None;
            self.player.play_logged_for = None;
        }
        let _ = ctx;
    }

    pub fn after_library_mutation(&mut self) {
        if !self.is_demo {
            self.pending_save_at = Some(Instant::now() + Duration::from_millis(1200));
        }
        self.pending_layout_at = Some(Instant::now() + Duration::from_millis(450));
    }

    pub fn save_library_now(&mut self, ctx: &egui::Context) {
        if self.is_demo {
            return;
        }
        match self.store.save_library(&self.library) {
            Ok(()) => {
                self.spotify_lib = Some(self.library.clone());
            }
            Err(e) => {
                self.toast(
                    ctx,
                    format!("Could not save the library: {e}"),
                    ToastKind::Error,
                );
            }
        }
    }

    fn on_track_finished(&mut self, ctx: &egui::Context) {
        self.next_track(ctx, true);
    }

    // -----------------------------------------------------------------------
    // Transport
    // -----------------------------------------------------------------------

    pub fn play_track_list(&mut self, ids: Vec<String>, start: usize, ctx: &egui::Context) {
        let queue: Vec<String> = ids
            .into_iter()
            .filter(|id| self.library.track(id).is_some())
            .collect();
        if queue.is_empty() {
            self.toast(
                ctx,
                "There is nothing to play in this object yet.",
                ToastKind::Info,
            );
            return;
        }
        self.player.queue = queue;
        let index = start.min(self.player.queue.len().saturating_sub(1));
        self.player.queue_index = Some(index);
        self.player.play_logged_for = None;
        if !self.is_demo && self.session.is_none() && !self.soloist.connected {
            let track = self.library.track(&self.player.queue[index]).cloned();
            if let Some(t) = track {
                self.player.current_track = Some(t.id.clone());
                self.player.duration = t.duration_ms as f32 / 1000.0;
                self.player.position = 0.0;
                self.player.playing = false;
                self.player.bpm = 72.0 + t.vibe.energy * 48.0;
                self.player.energy =
                    (t.vibe.energy * 0.65 + t.vibe.density * 0.25 + 0.12).clamp(0.15, 1.0);
            }
            self.open_connect();
            self.toast(
                ctx,
                "Connect Spotify to play this track. The demo observatory plays on its own.",
                ToastKind::Info,
            );
            return;
        }
        self.play_queue_index(index, ctx);
    }

    pub fn play_default(&mut self, ctx: &egui::Context) {
        let mut ids: Vec<String> = self
            .library
            .top_tracks(30)
            .into_iter()
            .map(|t| t.id.clone())
            .collect();
        if ids.is_empty() {
            ids = self
                .library
                .tracks
                .iter()
                .take(30)
                .map(|t| t.id.clone())
                .collect();
        }
        self.play_track_list(ids, 0, ctx);
    }

    pub fn play_tour_queue(&mut self, ctx: &egui::Context) {
        let mut ids: Vec<String> = self
            .library
            .top_tracks(40)
            .into_iter()
            .map(|t| t.id.clone())
            .collect();
        if ids.is_empty() {
            ids = self
                .library
                .tracks
                .iter()
                .take(40)
                .map(|t| t.id.clone())
                .collect();
        }
        if !self.is_demo && self.session.is_none() && !self.soloist.connected {
            self.toast(ctx, "Cinematic mode is ready. Connect Spotify to add music, or press Space after connecting.", ToastKind::Info);
            return;
        }
        self.play_track_list(ids, 0, ctx);
    }

    pub fn play_queue_index(&mut self, index: usize, ctx: &egui::Context) {
        let Some(tid) = self.player.queue.get(index).cloned() else {
            return;
        };
        let Some(track) = self.library.track(&tid).cloned() else {
            return;
        };
        self.player.queue_index = Some(index);
        self.player.current_track = Some(tid.clone());
        self.player.remote_now = None;
        self.player.position = 0.0;
        self.player.duration = track.duration_ms as f32 / 1000.0;
        self.player.bpm = 72.0 + track.vibe.energy * 48.0;
        self.player.energy =
            (track.vibe.energy * 0.65 + track.vibe.density * 0.25 + 0.12).clamp(0.15, 1.0);
        self.player.play_logged_for = Some(track.uri.clone());
        let route = self.current_route();
        self.player.route = route;
        match route {
            PlayRoute::Demo => {
                self.player.playing = true;
            }
            PlayRoute::Soloist => {
                self.player.playing = true;
                self.soloist_send(
                    SoloistCommand::Play {
                        uri: Some(track.uri.clone()),
                    },
                    ctx,
                );
            }
            PlayRoute::SpotifyApi => {
                self.player.playing = true;
                self.api_play(Some(track.uri.clone()), ctx);
            }
        }
        // Local listening history/log. Queue plays are local signals even when
        // streaming runs through Spotify.
        self.library.add_play(
            &tid,
            chrono::Utc::now().timestamp(),
            Some("Music Galaxy".into()),
        );
        self.after_library_mutation();
    }

    pub fn play_node(&mut self, idx: usize, ctx: &egui::Context) {
        let Some(node) = self.library_layout_node(idx) else {
            return;
        };
        let kind = node.0;
        let entity_id = node.1;
        let label = node.2;
        let (ids, start): (Vec<String>, usize) = match kind {
            NodeKind::Galaxy => (
                self.library
                    .tracks_for_genre(&entity_id)
                    .into_iter()
                    .map(|t| t.id.clone())
                    .collect(),
                0,
            ),
            NodeKind::Artist => (
                self.library
                    .tracks_for_artist(&entity_id)
                    .into_iter()
                    .map(|t| t.id.clone())
                    .collect(),
                0,
            ),
            NodeKind::Album => {
                let mut tracks = self.library.tracks_for_album(&entity_id);
                tracks.sort_by_key(|t| (t.track_number, t.name.clone()));
                (tracks.into_iter().map(|t| t.id.clone()).collect(), 0)
            }
            NodeKind::Track => (vec![entity_id.clone()], 0),
        };
        if ids.is_empty() {
            self.toast(
                ctx,
                format!("Nothing is recorded in {label} yet."),
                ToastKind::Info,
            );
            return;
        }
        self.play_track_list(ids, start, ctx);
    }

    fn library_layout_node(&self, idx: usize) -> Option<(NodeKind, String, String)> {
        let node = self.layout.nodes.get(idx)?;
        Some((node.kind, node.entity_id.clone(), node.label.clone()))
    }

    fn api_play(&mut self, uri: Option<String>, ctx: &egui::Context) {
        let Some(session) = &self.session else {
            self.player.playing = false;
            self.open_connect();
            self.toast(ctx, "Connect Spotify to start playback.", ToastKind::Info);
            return;
        };
        let client_id = self.client_id();
        if client_id.is_empty() {
            self.player.playing = false;
            self.open_connect();
            self.ui.connect_error = Some("Enter your Spotify Client ID to play.".into());
            return;
        }
        let token = session.tokens.access_token.clone();
        let device = self.device_id.clone();
        spawn_api_play(self.bg_tx.clone(), client_id, token, uri, device);
        if !self.devices_fetched {
            self.refresh_devices();
        }
    }

    fn api_pause(&mut self, ctx: &egui::Context) {
        let Some(session) = &self.session else {
            return;
        };
        let client_id = self.client_id();
        if client_id.is_empty() {
            return;
        }
        spawn_api_pause(
            self.bg_tx.clone(),
            client_id,
            session.tokens.access_token.clone(),
        );
        let _ = ctx;
    }

    fn api_seek(&mut self, ms: u32) {
        let Some(session) = &self.session else {
            return;
        };
        let client_id = self.client_id();
        if client_id.is_empty() {
            return;
        }
        spawn_api_seek(
            self.bg_tx.clone(),
            client_id,
            session.tokens.access_token.clone(),
            ms,
        );
    }

    pub fn toggle_play(&mut self, ctx: &egui::Context) {
        if self.player.current_track.is_none() && self.player.remote_now.is_none() {
            self.play_default(ctx);
            return;
        }
        let route = self.current_route();
        if self.player.playing {
            self.player.playing = false;
            match route {
                PlayRoute::Demo => {}
                PlayRoute::Soloist => self.soloist_send(SoloistCommand::Pause, ctx),
                PlayRoute::SpotifyApi => {
                    if self.player.current_track.is_some() || self.soloist.playback.is_some() {
                        self.api_pause(ctx);
                    }
                }
            }
        } else {
            if self.player.remote_now.is_some()
                && self.player.current_track.is_none()
                && route == PlayRoute::SpotifyApi
            {
                // Remote-only track: resume through the Web API.
                self.player.playing = true;
                self.api_play(None, ctx);
                return;
            }
            self.player.playing = true;
            match route {
                PlayRoute::Demo => {}
                PlayRoute::Soloist => self.soloist_send(SoloistCommand::Play { uri: None }, ctx),
                PlayRoute::SpotifyApi => {
                    if !self.is_demo && self.session.is_none() && !self.soloist.connected {
                        self.player.playing = false;
                        self.open_connect();
                    } else if self.player.current_track.is_some() {
                        self.api_play(None, ctx);
                    }
                }
            }
        }
    }

    pub fn next_track(&mut self, ctx: &egui::Context, auto: bool) {
        if self.player.queue.is_empty() {
            if auto {
                self.player.playing = false;
            }
            return;
        }
        let len = self.player.queue.len();
        let cur = self.player.queue_index.unwrap_or(0);
        if self.player.shuffle && len > 1 {
            let next = (cur * 7 + 3 + (self.frames as usize % 5)) % len;
            let next = if next == cur { (cur + 1) % len } else { next };
            self.play_queue_index(next, ctx);
            return;
        }
        let next = cur + 1;
        if next < len {
            self.play_queue_index(next, ctx);
        } else if self.player.repeat_all {
            self.play_queue_index(0, ctx);
        } else {
            self.player.playing = false;
            self.player.position = 0.0;
        }
    }

    pub fn prev_track(&mut self, ctx: &egui::Context) {
        if self.player.position > 4.0 {
            self.seek_fraction(0.0, ctx);
            return;
        }
        if self.player.queue.is_empty() {
            return;
        }
        let len = self.player.queue.len();
        let cur = self.player.queue_index.unwrap_or(0);
        let prev = if cur == 0 { len - 1 } else { cur - 1 };
        self.play_queue_index(prev, ctx);
    }

    pub fn seek_fraction(&mut self, frac: f32, ctx: &egui::Context) {
        let frac = frac.clamp(0.0, 1.0);
        let dur = if self.player.duration > 0.0 {
            self.player.duration
        } else {
            self.soloist
                .playback
                .as_ref()
                .map(|p| p.duration_ms as f32 / 1000.0)
                .unwrap_or(0.0)
        };
        if dur <= 0.0 {
            return;
        }
        self.player.position = frac * dur;
        let ms = (self.player.position * 1000.0) as u32;
        match self.current_route() {
            PlayRoute::Demo => {}
            PlayRoute::Soloist => self.soloist_send(
                SoloistCommand::Seek {
                    position_ms: ms as u64,
                },
                ctx,
            ),
            PlayRoute::SpotifyApi => self.api_seek(ms),
        }
    }

    pub fn toggle_shuffle(&mut self, ctx: &egui::Context) {
        self.player.shuffle = !self.player.shuffle;
        if self.current_route() == PlayRoute::Soloist {
            self.soloist_send(
                SoloistCommand::SetShuffle {
                    enabled: self.player.shuffle,
                },
                ctx,
            );
        }
    }

    pub fn toggle_repeat(&mut self) {
        self.player.repeat_all = !self.player.repeat_all;
        if self.current_route() == PlayRoute::Soloist {
            let mode = if self.player.repeat_all {
                galaxy_spotify::RepeatMode::Context
            } else {
                galaxy_spotify::RepeatMode::Off
            };
            if let Some(client) = &self.soloist.client {
                let _ = client.send(SoloistCommand::SetRepeat { mode });
            }
        }
    }

    pub fn set_volume(&mut self, value: f32) {
        self.player.volume = value.clamp(0.0, 1.0);
        if self.current_route() == PlayRoute::Soloist {
            if let Some(client) = &self.soloist.client {
                let _ = client.send(SoloistCommand::SetVolume {
                    volume: (self.player.volume * 100.0).round() as u8,
                });
            }
        }
    }

    pub fn queue_add(&mut self, track_id: &str, ctx: &egui::Context) {
        let Some(track) = self.library.track(track_id).cloned() else {
            return;
        };
        self.player.queue.push(track.id.clone());
        if self.player.queue_index.is_none() {
            self.player.queue_index = Some(0);
        }
        self.toast(
            ctx,
            format!("Added “{}” to the queue.", track.name),
            ToastKind::Good,
        );
        let route = self.current_route();
        if route == PlayRoute::Soloist {
            if track.uri.starts_with("spotify:") {
                self.soloist_send(
                    SoloistCommand::AddToQueue {
                        uri: track.uri.clone(),
                    },
                    ctx,
                );
            }
        } else if route == PlayRoute::SpotifyApi && track.is_spotify() {
            if let (Some(session), false) = (&self.session, self.client_id().is_empty()) {
                spawn_api_add_queue(
                    self.bg_tx.clone(),
                    self.client_id(),
                    session.tokens.access_token.clone(),
                    track.uri.clone(),
                );
            }
        }
    }

    pub fn remove_queue_at(&mut self, index: usize) {
        if index >= self.player.queue.len() {
            return;
        }
        self.player.queue.remove(index);
        if let Some(cur) = self.player.queue_index {
            if index < cur {
                self.player.queue_index = Some(cur - 1);
            } else if index == cur {
                self.player.queue_index = if self.player.queue.is_empty() {
                    None
                } else {
                    Some(cur.min(self.player.queue.len() - 1))
                };
            }
        }
    }

    fn soloist_send(&mut self, cmd: SoloistCommand, ctx: &egui::Context) {
        let failure = self
            .soloist
            .client
            .as_ref()
            .and_then(|client| client.send(cmd).err().map(|e| (e, client.is_connected())));
        if let Some((e, still_connected)) = failure {
            self.toast(
                ctx,
                format!("Soloist command failed: {e}"),
                ToastKind::Error,
            );
            if !still_connected {
                self.soloist.connected = false;
                self.soloist.client = None;
                self.soloist.rx = None;
            }
        }
    }

    // -----------------------------------------------------------------------
    // Favourites, playlists, remote playback
    // -----------------------------------------------------------------------

    pub fn toggle_favourite(&mut self, track_id: &str, ctx: &egui::Context) {
        let Some(new_value) = self.library.toggle_favourite(track_id) else {
            return;
        };
        let track = self.library.track(track_id).cloned();
        if let Some(track) = track {
            if track.is_spotify() && !self.client_id().is_empty() {
                if let Some(token) = self.access_token() {
                    spawn_api_save_track(
                        self.bg_tx.clone(),
                        self.client_id(),
                        token,
                        track.uri.clone(),
                        new_value,
                    );
                }
            }
            self.toast(
                ctx,
                if new_value {
                    format!("“{}” is now a favourite star.", track.name)
                } else {
                    format!("Removed “{}” from favourites.", track.name)
                },
                ToastKind::Good,
            );
        }
        self.after_library_mutation();
    }

    pub fn playlist_source_ids(&self, source: usize) -> Vec<String> {
        match source {
            0 => {
                // Selected object.
                if let Some(idx) = self.selected_index() {
                    let node = &self.layout.nodes[idx];
                    match node.kind {
                        NodeKind::Track => vec![node.entity_id.clone()],
                        NodeKind::Album => self
                            .library
                            .tracks_for_album(&node.entity_id)
                            .into_iter()
                            .map(|t| t.id.clone())
                            .collect(),
                        NodeKind::Artist => self
                            .library
                            .tracks_for_artist(&node.entity_id)
                            .into_iter()
                            .map(|t| t.id.clone())
                            .collect(),
                        NodeKind::Galaxy => self
                            .library
                            .tracks_for_genre(&node.entity_id)
                            .into_iter()
                            .map(|t| t.id.clone())
                            .collect(),
                    }
                } else {
                    self.player
                        .queue
                        .iter()
                        .filter(|id| self.library.track(id).is_some())
                        .cloned()
                        .collect()
                }
            }
            1 => self
                .library
                .tracks
                .iter()
                .filter(|t| t.favourite)
                .map(|t| t.id.clone())
                .collect(),
            2 => self
                .player
                .queue
                .iter()
                .filter(|id| self.library.track(id).is_some())
                .cloned()
                .collect(),
            _ => self
                .library
                .top_tracks(30)
                .into_iter()
                .map(|t| t.id.clone())
                .collect(),
        }
    }

    pub fn open_create_playlist(&mut self, ctx: &egui::Context) {
        self.ui.playlist_name = format!("Constellation · {}", chrono::Local::now().format("%b %d"));
        self.ui.playlist_desc = String::new();
        self.ui.playlist_source = 0;
        self.ui.modal = Some(Modal::CreatePlaylist);
        let _ = ctx;
    }

    pub fn create_playlist(&mut self, ctx: &egui::Context) {
        let name = self.ui.playlist_name.trim().to_string();
        if name.is_empty() {
            self.toast(ctx, "Give the playlist a name first.", ToastKind::Info);
            return;
        }
        let ids = self.playlist_source_ids(self.ui.playlist_source);
        let desc = self.ui.playlist_desc.trim().to_string();
        let now = chrono::Utc::now().timestamp();
        let playlist_id = self.library.create_playlist(&name, &desc, &ids, now);
        // Remote save when every track is a Spotify URI and a session exists.
        if !self.is_demo && !self.client_id().is_empty() {
            let uris: Vec<String> = ids
                .iter()
                .filter_map(|id| self.library.track(id))
                .filter(|t| t.is_spotify())
                .map(|t| t.uri.clone())
                .collect();
            if uris.len() == ids.len() && !uris.is_empty() {
                if let Some(token) = self.access_token() {
                    spawn_api_create_playlist(
                        self.bg_tx.clone(),
                        self.client_id(),
                        token,
                        name.clone(),
                        desc.clone(),
                        uris,
                    );
                }
            }
        }
        self.active_constellation = Some(format!("constellation:playlist:{playlist_id}"));
        self.after_library_mutation();
        self.rebuild_layout(true);
        self.ui.modal = None;
        self.ui.section = Section::Collection;
        self.ui.collection_tab = CollectionTab::Playlists;
        self.toast(
            ctx,
            format!(
                "Created “{name}” with {} stars. Its constellation is now drawn in the sky.",
                ids.len()
            ),
            ToastKind::Good,
        );
    }

    pub fn add_to_playlist(&mut self, playlist_id: &str, track_id: &str, ctx: &egui::Context) {
        let added = self
            .library
            .add_to_playlist(playlist_id, &[track_id.to_string()]);
        if added == 0 {
            self.toast(
                ctx,
                "That track is already in this playlist.",
                ToastKind::Info,
            );
            return;
        }
        let playlist_name = self
            .library
            .playlist(playlist_id)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        let is_spotify_playlist = self
            .library
            .playlist(playlist_id)
            .map(|p| p.origin == galaxy_core::PlaylistOrigin::Spotify)
            .unwrap_or(false);
        if is_spotify_playlist && !self.is_demo && !self.client_id().is_empty() {
            if let (Some(track), Some(token)) =
                (self.library.track(track_id).cloned(), self.access_token())
            {
                if track.is_spotify() {
                    spawn_api_add_playlist_items(
                        self.bg_tx.clone(),
                        self.client_id(),
                        token,
                        playlist_id.to_string(),
                        vec![track.uri.clone()],
                    );
                }
            }
        }
        self.after_library_mutation();
        self.rebuild_layout(true);
        self.ui.modal = None;
        self.toast(
            ctx,
            format!("Added the track to “{playlist_name}”."),
            ToastKind::Good,
        );
    }

    pub fn toggle_active_constellation(&mut self, id: &str, ctx: &egui::Context) {
        if self.active_constellation.as_deref() == Some(id) {
            self.active_constellation = None;
            return;
        }
        if !self.settings.visual.constellations {
            self.settings.visual.constellations = true;
            self.settings_dirty = true;
            self.toast(ctx, "Constellation layer switched on.", ToastKind::Info);
        }
        self.active_constellation = Some(id.to_string());
        // Frame the constellation by focusing the first track's artist system.
        if let Some(c) = self.constellations.iter().find(|c| c.id == id) {
            if let Some(first) = c.node_ids.first() {
                if let Some(idx) = self.layout.node_index(first) {
                    let artist = self.layout.artist_of(idx);
                    if let Some(a_idx) = artist {
                        self.focus_node(a_idx, false);
                    }
                }
            }
        }
        self.ui.section = Section::Universe;
        self.cinematic = false;
        let _ = ctx;
    }

    /// Play a remote search result directly through the current Spotify route.
    pub fn play_remote(&mut self, item: &RemoteSearchItem, ctx: &egui::Context) {
        let title = format!("{} — {}", item.title, item.subtitle);
        let route = self.current_route();
        if self.is_demo {
            // Try to find the matching entity in the demo library first.
            if let Some(hit) = galaxy_core::search_library(&self.library, &item.title, 1).first() {
                if let Some(node_id) = &hit.node_id {
                    if let Some(idx) = self.layout.node_index(node_id) {
                        self.focus_node(idx, true);
                        self.ui.search_open = false;
                        self.play_node(idx, ctx);
                        return;
                    }
                }
            }
            self.toast(
                ctx,
                "Remote Spotify results need a connected Spotify account.",
                ToastKind::Info,
            );
            return;
        }
        match route {
            PlayRoute::Soloist => {
                self.ui.search_open = false;
                self.player.playing = true;
                self.player.current_track = None;
                self.player.remote_now = Some(title);
                self.soloist_send(
                    SoloistCommand::Play {
                        uri: Some(item.uri.clone()),
                    },
                    ctx,
                );
                self.ui.modal = None;
            }
            PlayRoute::SpotifyApi => {
                if self.session.is_none() {
                    self.open_connect();
                    return;
                }
                self.ui.search_open = false;
                self.player.playing = true;
                self.player.current_track = None;
                self.player.remote_now = Some(title);
                self.api_play(Some(item.uri.clone()), ctx);
            }
            PlayRoute::Demo => {}
        }
    }

    pub fn similar_for_selected(&self) -> Vec<galaxy_core::DiscoveryItem> {
        if let Some(idx) = self.selected_index() {
            let node = &self.layout.nodes[idx];
            match node.kind {
                NodeKind::Track => similar_tracks_to(&self.library, &node.entity_id, 6),
                NodeKind::Artist => {
                    galaxy_core::similar_artists_to(&self.library, &node.entity_id, 6)
                }
                _ => Vec::new(),
            }
        } else {
            Vec::new()
        }
    }

    /// Selected-era snapshot, if a historical month is active.
    pub fn era_snapshot(&self) -> Option<&galaxy_core::TasteSnapshot> {
        self.era
            .as_ref()
            .and_then(|p| self.library.snapshots.iter().find(|s| &s.period == p))
    }
}

trait LibrarySourceExt {
    fn source_label_is_spotify_library(&self) -> bool;
}
impl LibrarySourceExt for Library {
    fn source_label_is_spotify_library(&self) -> bool {
        !self.source.is_demo()
    }
}
