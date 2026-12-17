//! Application state and world-level logic for Music Galaxy.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Instant;

use eframe::egui::{self, TextureHandle, TextureId};
use galaxy_audio::{AudioFrame, DemoAudioEngine};
use galaxy_core::camera::{angle_delta, CameraFrame, OrbitCamera};
use galaxy_core::constellations::{build_constellations, Constellation};
use galaxy_core::demo::demo_library;
use galaxy_core::discovery::{build_discovery, DiscoverySet};
use galaxy_core::model::Library;
use galaxy_core::palette::{palette, PaletteSpec};
use galaxy_core::settings::AppSettings;
use galaxy_core::UniverseLayout;
use galaxy_persistence::Store;
use galaxy_render::UniverseRenderer;
use galaxy_spotify::{
    PlaybackState, RemoteDevice, RemoteSearchItem, SoloistClient, SoloistEvent, SoloistProcess,
    SyncProgress, TokenSet,
};
use glam::Vec3;

use crate::theme::{Icon, Theme};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Section {
    Universe,
    Atlas,
    Discovery,
    Timeline,
    Collection,
    Settings,
}

impl Section {
    pub const ALL: [Section; 6] = [
        Section::Universe,
        Section::Atlas,
        Section::Discovery,
        Section::Timeline,
        Section::Collection,
        Section::Settings,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Section::Universe => "Universe",
            Section::Atlas => "Atlas",
            Section::Discovery => "Frontier",
            Section::Timeline => "Timeline",
            Section::Collection => "Library",
            Section::Settings => "Settings",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Section::Universe => Icon::Universe,
            Section::Atlas => Icon::Atlas,
            Section::Discovery => Icon::Sparkle,
            Section::Timeline => Icon::Timeline,
            Section::Collection => Icon::Collection,
            Section::Settings => Icon::Settings,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Modal {
    Connect,
    Soloist,
    CreatePlaylist,
    AddToPlaylist,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CollectionTab {
    Favourites,
    Playlists,
    Constellations,
    Recent,
}

impl CollectionTab {
    pub const ALL: [CollectionTab; 4] = [
        CollectionTab::Favourites,
        CollectionTab::Playlists,
        CollectionTab::Constellations,
        CollectionTab::Recent,
    ];
    pub fn label(self) -> &'static str {
        match self {
            CollectionTab::Favourites => "Favourites",
            CollectionTab::Playlists => "Playlists",
            CollectionTab::Constellations => "Constellations",
            CollectionTab::Recent => "Recent",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PlayRoute {
    Demo,
    SpotifyApi,
    Soloist,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CameraGoal {
    pub target: Vec3,
    pub distance: f32,
    pub yaw: f32,
    pub pitch: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum DragKind {
    Orbit,
    Pan,
}

pub(crate) struct PlayerState {
    pub playing: bool,
    pub current_track: Option<String>,
    /// Seconds into the current track.
    pub position: f32,
    pub duration: f32,
    pub volume: f32,
    pub shuffle: bool,
    pub repeat_all: bool,
    pub route: PlayRoute,
    pub queue: Vec<String>,
    pub queue_index: Option<usize>,
    pub queue_open: bool,
    /// Title/artist reported by Soloist for a track that is not in the library.
    pub remote_now: Option<String>,
    pub bpm: f32,
    pub energy: f32,
    /// Last time a Soloist/Sync state was applied, used to avoid double counting.
    pub play_logged_for: Option<String>,
}

impl Default for PlayerState {
    fn default() -> Self {
        Self {
            playing: false,
            current_track: None,
            position: 0.0,
            duration: 0.0,
            volume: 0.55,
            shuffle: false,
            repeat_all: true,
            route: PlayRoute::Demo,
            queue: Vec::new(),
            queue_index: None,
            queue_open: false,
            remote_now: None,
            bpm: 92.0,
            energy: 0.5,
            play_logged_for: None,
        }
    }
}

pub(crate) struct SpotifySession {
    pub tokens: TokenSet,
    pub display_name: Option<String>,
    pub product: Option<String>,
}

#[derive(Default)]
pub(crate) struct SoloistUi {
    pub client: Option<SoloistClient>,
    pub rx: Option<Receiver<SoloistEvent>>,
    pub playback: Option<PlaybackState>,
    pub auth: Option<(bool, bool, String)>,
    pub process: Option<SoloistProcess>,
    pub connected: bool,
}

#[derive(Default)]
pub(crate) struct SyncUi {
    pub active: bool,
    pub detail: String,
    pub done: usize,
    pub total: Option<usize>,
    /// A sync was cancelled by sign-out or by switching to the demo library;
    /// late messages from that run must be dropped.
    pub discard: bool,
}

pub(crate) enum BgMsg {
    Login(Result<TokenSet, String>),
    TokensUpdated {
        tokens: TokenSet,
        context: String,
    },
    RefreshFailed {
        context: String,
        error: String,
    },
    SyncProgress(SyncProgress),
    SyncDone(Result<Library, String>),
    ApiResult {
        label: String,
        error: Option<String>,
    },
    Cover {
        url: String,
        result: Result<egui::ColorImage, String>,
    },
    RemoteSearch {
        query: String,
        result: Result<Vec<RemoteSearchItem>, String>,
    },
    Devices(Result<Vec<RemoteDevice>, String>),
    SoloistConnected {
        url: String,
        result: Result<(SoloistClient, Receiver<SoloistEvent>), String>,
    },
    SoloistLaunched {
        result: Result<(SoloistProcess, SoloistClient, Receiver<SoloistEvent>), String>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToastKind {
    Info,
    Good,
    Error,
}

pub(crate) struct Toast {
    pub text: String,
    pub kind: ToastKind,
    pub born: f64,
}

pub(crate) enum CoverState {
    Loading,
    Ready(TextureHandle),
    Failed,
}

#[derive(Clone)]
pub(crate) struct LabelHit {
    pub index: usize,
    pub rect: egui::Rect,
}

pub(crate) struct UiState {
    pub section: Section,
    pub collection_tab: CollectionTab,
    pub modal: Option<Modal>,
    pub search_open: bool,
    pub search_query: String,
    pub search_sel: usize,
    pub search_focus_pending: bool,
    pub search_changed_at: Instant,
    pub remote_results: Vec<RemoteSearchItem>,
    pub remote_loading: bool,
    pub remote_error: Option<String>,
    pub remote_tried: String,
    pub connect_client_id: String,
    pub connect_port: String,
    pub connect_error: Option<String>,
    pub connect_pending: bool,
    pub soloist_url: String,
    pub soloist_path: String,
    pub soloist_device: String,
    pub soloist_key: String,
    pub soloist_error: Option<String>,
    pub soloist_pending: bool,
    pub soloist_log: Vec<String>,
    pub playlist_name: String,
    pub playlist_desc: String,
    pub playlist_source: usize,
    pub add_playlist_track: Option<String>,
    pub toasts: Vec<Toast>,
    pub labels: Vec<LabelHit>,
    pub block_rects: Vec<egui::Rect>,
    pub hover_tooltip: Option<usize>,
    pub cover_cache: HashMap<String, CoverState>,
    pub show_hints: bool,
    pub mouse: egui::Pos2,
}

pub struct AppCli {
    pub screenshot: Option<PathBuf>,
    pub showcase: String,
}

pub struct MusicGalaxyApp {
    pub(crate) store: Store,
    pub(crate) settings: AppSettings,
    pub(crate) settings_dirty: bool,
    pub(crate) library: Library,
    pub(crate) spotify_lib: Option<Library>,
    pub(crate) is_demo: bool,
    pub(crate) layout: UniverseLayout,
    pub(crate) constellations: Vec<Constellation>,
    pub(crate) discovery: DiscoverySet,
    pub(crate) active_constellation: Option<String>,
    pub(crate) era: Option<String>,
    pub(crate) selected_node: Option<String>,
    pub(crate) hovered: Option<usize>,
    pub(crate) camera: OrbitCamera,
    pub(crate) cam_goal: Option<CameraGoal>,
    /// Seconds spent in a quiet, settled view; drives the optional idle drift.
    pub(crate) idle_secs: f32,
    pub(crate) follow_node: Option<String>,
    pub(crate) follow_prev: Vec3,
    pub(crate) last_keys: KeysHeld,
    pub(crate) drag: Option<DragKind>,
    pub(crate) time: f32,
    pub(crate) last_frame: Instant,
    pub(crate) player: PlayerState,
    pub(crate) session: Option<SpotifySession>,
    pub(crate) soloist: SoloistUi,
    pub(crate) sync: SyncUi,
    pub(crate) devices: Vec<RemoteDevice>,
    pub(crate) device_id: Option<String>,
    pub(crate) devices_fetched: bool,
    pub(crate) audio_engine: Option<DemoAudioEngine>,
    pub(crate) audio: AudioFrame,
    pub(crate) renderer: Option<UniverseRenderer>,
    pub(crate) egui_tex: Option<TextureId>,
    pub(crate) egui_tex_gen: u64,
    pub(crate) layout_epoch: u64,
    pub(crate) prepared_epoch: u64,
    pub(crate) bg_tx: Sender<BgMsg>,
    pub(crate) bg_rx: Receiver<BgMsg>,
    pub(crate) ui: UiState,
    pub(crate) now_unix: i64,
    pub(crate) pending_layout_at: Option<Instant>,
    pub(crate) pending_save_at: Option<Instant>,
    pub(crate) tour_active: bool,
    pub(crate) tour_timer: f32,
    pub(crate) tour_index: usize,
    pub(crate) tour_drift: f32,
    pub(crate) tour_stops: Vec<usize>,
    pub(crate) cinematic: bool,
    pub(crate) screenshot: Option<PathBuf>,
    pub(crate) screenshot_frames: u32,
    pub(crate) screenshot_requested: bool,
    pub(crate) showcase: String,
    pub(crate) frames: u64,
    pub(crate) last_camera_frame: Option<CameraFrame>,
    pub(crate) ready: bool,
}

impl MusicGalaxyApp {
    pub fn new(cc: &eframe::CreationContext<'_>, cli: AppCli) -> Self {
        crate::theme::install_fonts(&cc.egui_ctx);
        let now = chrono::Utc::now().timestamp();
        let store = Store::discover();
        let _ = store.ensure_root();
        let mut settings = store.load_settings();
        // Sanitise ranges in case a settings file was hand edited.
        settings.visual.spacing = settings.visual.spacing.clamp(0.72, 1.35);
        settings.visual.render_scale = settings.visual.render_scale.clamp(0.6, 1.0);
        settings.visual.nebula = settings.visual.nebula.clamp(0.0, 1.5);
        settings.visual.glow = settings.visual.glow.clamp(0.3, 1.8);
        settings.visual.bloom = settings.visual.bloom.clamp(0.0, 2.0);
        settings.visual.star_density = settings.visual.star_density.clamp(0.25, 1.5);
        settings.visual.reactivity = settings.visual.reactivity.clamp(0.0, 1.5);
        settings.visual.camera_sensitivity = settings.visual.camera_sensitivity.clamp(0.4, 2.0);
        settings.visual.cinematic_pace = settings.visual.cinematic_pace.clamp(0.5, 1.8);

        let force_demo = cli.screenshot.is_some();
        let cached = if force_demo {
            None
        } else {
            store.load_library()
        };
        let (library, spotify_lib, is_demo) = match cached {
            Some(lib) if !lib.tracks.is_empty() && !lib.source.is_demo() => {
                (lib.clone(), Some(lib), false)
            }
            _ => {
                let demo = demo_library(now);
                (demo, None, true)
            }
        };

        let layout = UniverseLayout::build(&library, &settings.visual, None);
        let constellations = build_constellations(&library, &layout);
        let discovery = build_discovery(&library);
        let tour_stops = build_tour_stops(&layout);
        let follow_prev = layout.center;
        let camera = OrbitCamera {
            target: layout.center + Vec3::new(0.0, 4.0, 0.0),
            distance: (layout.extent * 1.32).clamp(180.0, 1400.0),
            yaw: 0.58,
            pitch: 0.40,
            ..Default::default()
        };

        let (bg_tx, bg_rx) = mpsc::channel();

        let session = if force_demo {
            None
        } else {
            store
                .load_session_json()
                .and_then(|raw| serde_json::from_str::<TokenSet>(&raw).ok())
                .map(|tokens| SpotifySession {
                    tokens,
                    display_name: Some(library.owner_name.clone()),
                    product: None,
                })
        };

        let audio_engine = if force_demo {
            None
        } else {
            let mut engine = DemoAudioEngine::start(0x004D_4741_5544_494F);
            engine.set_enabled(settings.ambient_audio);
            Some(engine)
        };

        let show_hints = settings.seeing_hints && !force_demo;
        let ui = UiState {
            section: Section::Universe,
            collection_tab: CollectionTab::Favourites,
            modal: None,
            search_open: false,
            search_query: String::new(),
            search_sel: 0,
            search_focus_pending: false,
            search_changed_at: Instant::now(),
            remote_results: Vec::new(),
            remote_loading: false,
            remote_error: None,
            remote_tried: String::new(),
            connect_client_id: settings.spotify_client_id.clone(),
            connect_port: settings.spotify_redirect_port.to_string(),
            connect_error: None,
            connect_pending: false,
            soloist_url: settings.soloist_ws_url.clone(),
            soloist_path: settings.soloist_path.clone(),
            soloist_device: settings.soloist_device_name.clone(),
            soloist_key: String::new(),
            soloist_error: None,
            soloist_pending: false,
            soloist_log: Vec::new(),
            playlist_name: String::new(),
            playlist_desc: String::new(),
            playlist_source: 0,
            add_playlist_track: None,
            toasts: Vec::new(),
            labels: Vec::new(),
            block_rects: Vec::new(),
            hover_tooltip: None,
            cover_cache: HashMap::new(),
            show_hints,
            mouse: egui::Pos2::ZERO,
        };

        let mut app = Self {
            store,
            settings,
            settings_dirty: false,
            library,
            spotify_lib,
            is_demo,
            layout,
            constellations,
            discovery,
            active_constellation: None,
            era: None,
            selected_node: None,
            hovered: None,
            camera,
            cam_goal: None,
            idle_secs: 0.0,
            follow_node: None,
            follow_prev,
            last_keys: KeysHeld::default(),
            drag: None,
            time: 0.0,
            last_frame: Instant::now(),
            player: PlayerState::default(),
            session,
            soloist: SoloistUi::default(),
            sync: SyncUi::default(),
            devices: Vec::new(),
            device_id: None,
            devices_fetched: false,
            audio_engine,
            audio: AudioFrame::silence(),
            renderer: None,
            egui_tex: None,
            egui_tex_gen: 0,
            layout_epoch: 1,
            prepared_epoch: 0,
            bg_tx,
            bg_rx,
            ui: UiState { ..ui },
            now_unix: now,
            pending_layout_at: None,
            pending_save_at: None,
            tour_active: false,
            tour_timer: 0.0,
            tour_index: 0,
            tour_drift: 0.35,
            tour_stops,
            cinematic: false,
            screenshot: cli.screenshot,
            screenshot_frames: 0,
            screenshot_requested: false,
            showcase: cli.showcase,
            frames: 0,
            last_camera_frame: None,
            ready: false,
        };

        // If a stored session is near expiry, refresh it quietly.
        if !force_demo {
            if let Some(session) = &app.session {
                let client_id = app.settings.spotify_client_id.clone();
                if session.tokens.expires_soon(now) && !client_id.trim().is_empty() {
                    crate::playback::spawn_refresh(
                        app.bg_tx.clone(),
                        client_id,
                        session.tokens.clone(),
                        "session".into(),
                    );
                }
            }
        }
        app.last_camera_frame = None;
        app
    }

    pub fn theme(&self) -> Theme {
        Theme::from_palette(palette(self.settings.visual.palette))
    }

    pub fn palette_spec(&self) -> &'static PaletteSpec {
        palette(self.settings.visual.palette)
    }

    pub fn now_seconds(&self, ctx: &egui::Context) -> f64 {
        ctx.input(|i| i.time)
    }

    pub fn toast(&mut self, ctx: &egui::Context, text: impl Into<String>, kind: ToastKind) {
        let now = self.now_seconds(ctx);
        self.ui.toasts.push(Toast {
            text: text.into(),
            kind,
            born: now,
        });
        if self.ui.toasts.len() > 6 {
            let excess = self.ui.toasts.len() - 6;
            self.ui.toasts.drain(0..excess);
        }
    }

    pub fn selected_index(&self) -> Option<usize> {
        self.selected_node
            .as_ref()
            .and_then(|id| self.layout.node_index(id))
    }

    /// Rebuild layout, constellations, discovery and tour after the library,
    /// era or visual layout settings change.
    pub fn rebuild_layout(&mut self, keep_focus: bool) {
        let era_snapshot = self.era.as_ref().and_then(|period| {
            self.library
                .snapshots
                .iter()
                .find(|s| &s.period == period)
                .cloned()
        });
        let layout =
            UniverseLayout::build(&self.library, &self.settings.visual, era_snapshot.as_ref());
        self.layout = layout;
        self.layout_epoch = self.layout_epoch.wrapping_add(1);
        self.constellations = build_constellations(&self.library, &self.layout);
        self.discovery = build_discovery(&self.library);
        self.tour_stops = build_tour_stops(&self.layout);
        if let Some(sel) = &self.selected_node {
            if self.layout.node(sel).is_none() {
                self.selected_node = None;
            }
        }
        if let Some(cid) = &self.active_constellation {
            if !self.constellations.iter().any(|c| &c.id == cid) {
                self.active_constellation = None;
            }
        }
        if keep_focus {
            if let Some(id) = self.follow_node.clone() {
                if let Some(pos) = self.layout.position_of(&id, self.time) {
                    self.follow_prev = pos;
                    if let Some(goal) = &mut self.cam_goal {
                        goal.target = pos;
                    } else {
                        self.camera.target = pos;
                    }
                } else {
                    self.follow_node = None;
                }
            }
        }
    }

    pub fn enter_overview(&mut self, clear_selection: bool) {
        let target = self.layout.center + Vec3::new(0.0, 4.0, 0.0);
        let distance = (self.layout.extent * 1.32).clamp(180.0, 1400.0);
        self.camera.free = false;
        self.cam_goal = Some(CameraGoal {
            target,
            distance,
            yaw: self.camera.yaw + 0.18,
            pitch: 0.40,
        });
        self.follow_node = None;
        if clear_selection {
            self.selected_node = None;
            self.hovered = None;
        }
    }

    pub fn focus_node(&mut self, idx: usize, select: bool) {
        let Some(node) = self.layout.nodes.get(idx) else {
            return;
        };
        let Some(pos) = self.layout.position_of(&node.id, self.time) else {
            return;
        };
        let (dist, pitch, yaw_off) = match node.kind {
            galaxy_core::NodeKind::Galaxy => (node.radius * 4.9, 0.38, 0.52),
            galaxy_core::NodeKind::Artist => (node.radius * 2.75, 0.37, 0.66),
            galaxy_core::NodeKind::Album => (node.radius * 6.8, 0.26, 0.34),
            galaxy_core::NodeKind::Track => ((node.radius * 9.6).max(1.35), 0.24, 0.44),
        };
        let yaw = if self.camera.free {
            let f = self.camera.forward();
            f.x.atan2(f.z) + std::f32::consts::PI + yaw_off
        } else {
            self.camera.yaw + yaw_off
        };
        self.camera.free = false;
        self.cam_goal = Some(CameraGoal {
            target: pos,
            distance: dist.clamp(0.55, 2600.0),
            yaw,
            pitch,
        });
        self.follow_node = Some(node.id.clone());
        self.follow_prev = pos;
        if select {
            self.selected_node = Some(node.id.clone());
        }
        self.drag = None;
    }

    pub fn focus_on_node_id(&mut self, node_id: &str, select: bool) -> bool {
        if let Some(idx) = self.layout.node_index(node_id) {
            self.focus_node(idx, select);
            true
        } else {
            false
        }
    }

    /// Screen-space picking against projected celestial bodies. Bodies are
    /// matched by approximate screen radius with kind-specific minimum hit
    /// targets. Galaxies only pick near their core so they do not swallow stars.
    pub fn pick_at(&self, pointer: egui::Pos2, viewport: (f32, f32)) -> Option<usize> {
        if viewport.0 <= 1.0 || viewport.1 <= 1.0 {
            return None;
        }
        let cam = self.camera.frame(viewport.0 / viewport.1);
        let positions = self.layout.positions_at(self.time);
        let mut best: Option<(usize, f32)> = None;
        for (i, node) in self.layout.nodes.iter().enumerate() {
            let pos = positions[i];
            let depth = (pos - cam.eye).dot(cam.forward);
            if depth <= 0.25 {
                continue;
            }
            let Some((p, _)) = cam.project(pos, viewport) else {
                continue;
            };
            let d = ((p.x - pointer.x).powi(2) + (p.y - pointer.y).powi(2)).sqrt();
            if d > 96.0 {
                continue;
            }
            let px = match node.kind {
                galaxy_core::NodeKind::Galaxy => {
                    cam.angular_size_px(node.radius, depth, viewport.1)
                }
                galaxy_core::NodeKind::Artist => {
                    cam.angular_size_px(0.30 + 0.32 * node.brightness, depth, viewport.1)
                }
                galaxy_core::NodeKind::Album => cam.angular_size_px(node.radius, depth, viewport.1),
                galaxy_core::NodeKind::Track => cam.angular_size_px(node.radius, depth, viewport.1),
            };
            let (r, bias) = match node.kind {
                galaxy_core::NodeKind::Galaxy => ((px * 0.36).max(15.0), 1.0),
                galaxy_core::NodeKind::Artist => ((px * 1.2).max(12.0), 1.08),
                galaxy_core::NodeKind::Album => {
                    if px < 1.2 {
                        continue;
                    }
                    ((px * 1.3).max(8.5), 0.92)
                }
                galaxy_core::NodeKind::Track => {
                    if px < 0.7 {
                        continue;
                    }
                    ((px * 1.8).max(6.5), 0.82)
                }
            };
            if d <= r {
                let score = d / r / bias;
                let better = match best {
                    None => true,
                    Some((_, s)) => score < s,
                };
                if better {
                    best = Some((i, score));
                }
            }
        }
        best.map(|(i, _)| i)
    }

    pub fn pointer_blocked(&self, pointer: egui::Pos2) -> bool {
        if self.ui.search_open || self.ui.modal.is_some() {
            return true;
        }
        self.ui.block_rects.iter().any(|r| r.contains(pointer))
    }

    /// Advance world time, camera smoothing, tour and follow behaviour.
    pub fn tick_camera(&mut self, dt: f32) {
        let dt = dt.clamp(0.0, 0.1) * self.settings.visual.camera_sensitivity.max(0.2);
        // Follow the target node (planets and moons keep moving along orbits).
        if let Some(id) = self.follow_node.clone() {
            if let Some(pos) = self.layout.position_of(&id, self.time) {
                let delta = pos - self.follow_prev;
                if let Some(goal) = &mut self.cam_goal {
                    goal.target = pos;
                } else if !self.camera.free {
                    self.camera.target += delta;
                }
                self.follow_prev = pos;
            }
        }
        if self.camera.free {
            // Free-flight keyboard movement.
            let keys = self.last_keys;
            let fwd = self.camera.forward();
            let right = fwd.cross(Vec3::Y);
            let right = if right.length_squared() > 1e-6 {
                right.normalize()
            } else {
                Vec3::X
            };
            let mut mv = Vec3::ZERO;
            if keys.forward {
                mv += fwd;
            }
            if keys.back {
                mv -= fwd;
            }
            if keys.right {
                mv += right;
            }
            if keys.left {
                mv -= right;
            }
            if keys.up {
                mv += Vec3::Y;
            }
            if keys.down {
                mv -= Vec3::Y;
            }
            if mv.length_squared() > 0.0 {
                let speed = 18.0
                    * self.settings.visual.camera_sensitivity
                    * if keys.boost { 3.2 } else { 1.0 };
                self.camera.free_pos += mv.normalize() * speed * dt;
                if self.tour_active {
                    self.stop_tour();
                }
            }
            return;
        }
        let pace = self.settings.visual.cinematic_pace;
        if let Some(goal) = self.cam_goal {
            let lambda = if self.cinematic { 1.15 * pace } else { 2.5 };
            let k = 1.0 - (-lambda * dt).exp();
            self.camera.target = self.camera.target.lerp(goal.target, k);
            let dlog = self.camera.distance.max(0.01).ln()
                + (goal.distance.max(0.01).ln() - self.camera.distance.max(0.01).ln()) * k;
            self.camera.distance = dlog.exp();
            self.camera.yaw += angle_delta(self.camera.yaw, goal.yaw) * k;
            self.camera.pitch += (goal.pitch - self.camera.pitch) * k;
            let close = self.camera.target.distance(goal.target) < 0.01 + goal.distance * 0.0015
                && (self.camera.distance - goal.distance).abs() < 0.01 + goal.distance * 0.01
                && angle_delta(self.camera.yaw, goal.yaw).abs() < 0.002
                && (self.camera.pitch - goal.pitch).abs() < 0.002;
            if close {
                self.camera.target = goal.target;
                self.camera.distance = goal.distance;
                self.camera.yaw = goal.yaw;
                self.camera.pitch = goal.pitch;
                self.cam_goal = None;
            }
        }
        // Cinematic drift: keep orbiting slowly once a stop settles.
        if self.cinematic && self.cam_goal.is_none() && self.drag.is_none() {
            self.camera.yaw += dt * 0.02 * pace * self.tour_drift;
        }
        // Cinematic idle: after a quiet spell the view drifts slowly, unless
        // the user turned this option off in Settings.
        if self.drag.is_some() || self.cam_goal.is_some() || self.cinematic {
            self.idle_secs = 0.0;
        } else if self.settings.cinematic_idle {
            self.idle_secs += dt;
            if self.idle_secs > 14.0 {
                self.camera.yaw += dt * 0.012 * pace;
            }
        } else {
            self.idle_secs = 0.0;
        }
        // Clamp pitch softly.
        self.camera.pitch = self.camera.pitch.clamp(-1.45, 1.45);
        self.camera.distance = self.camera.distance.clamp(0.45, 3200.0);
    }

    pub fn stop_tour(&mut self) {
        if self.tour_active {
            self.tour_active = false;
            self.tour_timer = 0.0;
        }
    }

    pub fn tour_start(&mut self, ctx: &egui::Context) {
        if self.tour_stops.is_empty() {
            self.toast(
                ctx,
                "There are no star systems to tour yet.",
                ToastKind::Info,
            );
            return;
        }
        self.tour_active = true;
        self.tour_timer = 0.0;
        self.tour_index = 0;
        self.tour_drift = 0.35;
        self.ui.section = Section::Universe;
        self.ui.modal = None;
        if !self.player.playing {
            self.play_tour_queue(ctx);
        }
        self.tour_next_stop();
    }

    pub fn tour_next_stop(&mut self) {
        if self.tour_stops.is_empty() {
            self.tour_active = false;
            return;
        }
        let idx = self.tour_stops[self.tour_index % self.tour_stops.len()];
        self.tour_index = self.tour_index.wrapping_add(1);
        self.tour_drift = if self.tour_drift >= 0.0 { -0.38 } else { 0.38 };
        self.focus_node(idx, true);
        self.tour_timer = 0.0;
    }

    pub fn tick_tour(&mut self, dt: f32) {
        if !self.tour_active || self.tour_stops.is_empty() {
            return;
        }
        self.tour_timer += dt;
        let pace = self.settings.visual.cinematic_pace.clamp(0.5, 1.8);
        let duration = if self.cinematic { 11.0 } else { 9.0 } / pace;
        // Pause the timer a little longer on the first stop while flying in.
        if self.tour_timer >= duration && self.drag.is_none() {
            self.tour_next_stop();
        }
    }

    pub fn toggle_cinematic(&mut self, ctx: &egui::Context) {
        self.cinematic = !self.cinematic;
        if self.cinematic {
            self.ui.section = Section::Universe;
            self.ui.modal = None;
            self.tour_start(ctx);
        } else {
            self.stop_tour();
        }
    }

    pub fn showcase_prepare(&mut self) {
        self.time = 18.0;
        let what = self.showcase.clone();
        // Pick a well-connected showcase object from the demo data.
        match what.as_str() {
            "system" | "artist" => {
                if let Some((idx, _)) = self
                    .layout
                    .artists()
                    .find(|(_, n)| n.child_count >= 20)
                    .or_else(|| self.layout.artists().next())
                {
                    if let Some(node) = self.layout.nodes.get(idx) {
                        let id = node.id.clone();
                        self.selected_node = Some(id.clone());
                        if let Some(pos) = self.layout.position_of(&id, self.time) {
                            self.follow_prev = pos;
                            self.follow_node = Some(id);
                            self.camera.target = pos;
                            self.camera.distance = node.radius * 2.35;
                            self.camera.yaw = 0.9;
                            self.camera.pitch = 0.46;
                            self.cam_goal = None;
                        }
                    }
                }
            }
            "planet" | "album" => {
                let artist_idx = self
                    .layout
                    .artists()
                    .find(|(_, n)| n.child_count >= 20)
                    .map(|(i, _)| i);
                if let Some((idx, _)) = self
                    .layout
                    .albums()
                    .find(|(_, n)| n.parent == artist_idx)
                    .or_else(|| self.layout.albums().next())
                {
                    if let Some(node) = self.layout.nodes.get(idx) {
                        let id = node.id.clone();
                        self.selected_node = Some(id.clone());
                        if let Some(pos) = self.layout.position_of(&id, self.time) {
                            self.follow_prev = pos;
                            self.follow_node = Some(id);
                            self.camera.target = pos;
                            self.camera.distance = node.radius * 6.4;
                            self.camera.yaw = 2.1;
                            self.camera.pitch = 0.28;
                            self.cam_goal = None;
                        }
                    }
                }
            }
            "galaxy" => {
                if let Some((idx, _)) = self.layout.galaxies().max_by(|a, b| {
                    a.1.brightness
                        .partial_cmp(&b.1.brightness)
                        .unwrap_or(std::cmp::Ordering::Equal)
                }) {
                    if let Some(node) = self.layout.nodes.get(idx) {
                        let id = node.id.clone();
                        self.selected_node = Some(id.clone());
                        let pos = self
                            .layout
                            .position_of(&id, self.time)
                            .unwrap_or(node.position);
                        self.follow_prev = pos;
                        self.follow_node = Some(id);
                        self.camera.target = pos;
                        self.camera.distance = node.radius * 4.4;
                        self.camera.yaw = 0.95;
                        self.camera.pitch = 0.42;
                        self.cam_goal = None;
                    }
                }
            }
            "collection" => {
                self.ui.section = Section::Collection;
                self.ui.collection_tab = CollectionTab::Playlists;
            }
            "timeline" => {
                self.ui.section = Section::Timeline;
            }
            "discovery" | "frontier" => {
                self.ui.section = Section::Discovery;
            }
            "atlas" => {
                self.ui.section = Section::Atlas;
            }
            "settings" => {
                self.ui.section = Section::Settings;
            }
            "queue" => {
                self.player.queue_open = true;
            }
            "connect" => {
                self.ui.modal = Some(Modal::Connect);
            }
            "soloist" => {
                self.ui.modal = Some(Modal::Soloist);
            }
            "create-playlist" => {
                self.ui.section = Section::Collection;
                self.ui.collection_tab = CollectionTab::Playlists;
                self.open_create_playlist(&egui::Context::default());
            }
            "constellation" => {
                if let Some(c) = self.constellations.first() {
                    let id = c.id.clone();
                    self.active_constellation = Some(id);
                }
            }
            "search" => {
                self.ui.search_open = true;
                self.ui.search_query = "lumen".into();
                self.ui.search_sel = 0;
            }
            _ => {}
        }
    }
}

/// Keys currently held for free flight, refreshed by the input handler.
#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct KeysHeld {
    pub forward: bool,
    pub back: bool,
    pub left: bool,
    pub right: bool,
    pub up: bool,
    pub down: bool,
    pub boost: bool,
}

/// Build a curated tour route: bright galaxies, their leading artist system,
/// one planet and one favourite moon where available.
pub fn build_tour_stops(layout: &UniverseLayout) -> Vec<usize> {
    let mut galaxies: Vec<(usize, f32)> =
        layout.galaxies().map(|(i, n)| (i, n.brightness)).collect();
    galaxies.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let mut stops = Vec::new();
    for (gi, _) in galaxies.into_iter().take(10) {
        stops.push(gi);
        let artist = layout
            .artists()
            .filter(|(i, _)| layout.galaxy_of(*i) == Some(gi))
            .max_by(|a, b| {
                a.1.brightness
                    .partial_cmp(&b.1.brightness)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        if let Some((ai, _)) = artist {
            stops.push(ai);
            if let Some((ali, _)) = layout
                .albums()
                .filter(|(_, n)| n.parent == Some(ai))
                .max_by(|a, b| {
                    a.1.weight
                        .partial_cmp(&b.1.weight)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
            {
                stops.push(ali);
                if let Some((ti, _)) = layout
                    .tracks()
                    .filter(|(_, n)| n.parent == Some(ali))
                    .max_by(|a, b| {
                        a.1.weight
                            .partial_cmp(&b.1.weight)
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                {
                    stops.push(ti);
                }
            }
        }
    }
    stops
}
