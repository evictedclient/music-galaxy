//! Spotify Soloist local WebSocket integration.
//!
//! Soloist is a separate Spotify Connect client from Spotify for Developers. It
//! plays audio on the user's device and exposes playback state and controls on
//! a loopback-only WebSocket (`--ws 127.0.0.1:9090`). This module is a thin,
//! defensive client: every JSON frame is parsed without panicking, tokens/API
//! keys are never logged, and the optional process launcher passes the API key
//! only as a process argument (never persisted here).

use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::{json, Value};
use tungstenite::{Message, WebSocket};

use crate::error::SpotifyError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaybackStatus {
    Idle,
    Playing,
    Paused,
    Buffering,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepeatMode {
    Off,
    Context,
    Track,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct QueueEntry {
    pub uri: String,
    pub title: String,
    pub artist: String,
    pub cover_url: Option<String>,
    pub duration_ms: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlaybackState {
    pub status: PlaybackStatus,
    pub track_uri: Option<String>,
    pub title: Option<String>,
    pub artist: String,
    pub album: Option<String>,
    pub cover_url: Option<String>,
    pub duration_ms: u64,
    pub position_ms: u64,
    pub timestamp_ms: u64,
    pub volume: u8,
    pub is_active: bool,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub context_uri: Option<String>,
}

impl Default for PlaybackState {
    fn default() -> Self {
        Self {
            status: PlaybackStatus::Idle,
            track_uri: None,
            title: None,
            artist: String::new(),
            album: None,
            cover_url: None,
            duration_ms: 0,
            position_ms: 0,
            timestamp_ms: 0,
            volume: 50,
            is_active: false,
            shuffle: false,
            repeat: RepeatMode::Off,
            context_uri: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SoloistEvent {
    Connected,
    Auth {
        logged_in: bool,
        is_active: bool,
        device_name: String,
    },
    Playback(PlaybackState),
    PositionSync {
        position_ms: u64,
        timestamp_ms: u64,
        speed: f32,
    },
    Queue {
        previous: Vec<QueueEntry>,
        upcoming: Vec<QueueEntry>,
    },
    CommandAccepted(String),
    Error(String),
    Disconnected(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum SoloistCommand {
    Play { uri: Option<String> },
    Pause,
    SkipNext,
    SkipPrev,
    Seek { position_ms: u64 },
    SetVolume { volume: u8 },
    SetShuffle { enabled: bool },
    SetRepeat { mode: RepeatMode },
    AddToQueue { uri: String },
    Activate,
    Deactivate,
    GetState,
    GetQueue { limit: Option<u32> },
}

impl SoloistCommand {
    /// Wire messages for this command. Most commands produce one message;
    /// `SetRepeat` produces two coordinated messages as Soloist's raw protocol
    /// requires (`set_repeat_track`/`set_repeat_context` in the documented order).
    pub fn command_messages(&self) -> Vec<String> {
        let one = |value: Value| vec![value.to_string()];
        match self {
            SoloistCommand::Play { uri: Some(uri) } if !uri.is_empty() => {
                one(json!({"type": "command", "command": "play", "uri": uri}))
            }
            SoloistCommand::Play { .. } => one(json!({"type": "command", "command": "play"})),
            SoloistCommand::Pause => one(json!({"type": "command", "command": "pause"})),
            SoloistCommand::SkipNext => one(json!({"type": "command", "command": "skip_next"})),
            SoloistCommand::SkipPrev => one(json!({"type": "command", "command": "skip_prev"})),
            SoloistCommand::Seek { position_ms } => {
                one(json!({"type": "command", "command": "seek", "position_ms": position_ms}))
            }
            SoloistCommand::SetVolume { volume } => one(json!({
                "type": "command",
                "command": "set_volume",
                "volume": (*volume).min(100)
            })),
            SoloistCommand::SetShuffle { enabled } => one(json!({
                "type": "command",
                "command": "set_shuffle",
                "enabled": enabled
            })),
            SoloistCommand::SetRepeat { mode } => {
                let (first, second) = match mode {
                    RepeatMode::Off => (
                        json!({"type": "command", "command": "set_repeat_track", "enabled": false}),
                        json!({"type": "command", "command": "set_repeat_context", "enabled": false}),
                    ),
                    RepeatMode::Context => (
                        json!({"type": "command", "command": "set_repeat_track", "enabled": false}),
                        json!({"type": "command", "command": "set_repeat_context", "enabled": true}),
                    ),
                    RepeatMode::Track => (
                        json!({"type": "command", "command": "set_repeat_context", "enabled": false}),
                        json!({"type": "command", "command": "set_repeat_track", "enabled": true}),
                    ),
                };
                vec![first.to_string(), second.to_string()]
            }
            SoloistCommand::AddToQueue { uri } => one(json!({
                "type": "command",
                "command": "add_to_queue",
                "uri": uri
            })),
            SoloistCommand::Activate => one(json!({"type": "command", "command": "activate"})),
            SoloistCommand::Deactivate => one(json!({"type": "command", "command": "deactivate"})),
            SoloistCommand::GetState => one(json!({"type": "command", "command": "get_state"})),
            SoloistCommand::GetQueue { limit } => match limit {
                Some(limit) => {
                    one(json!({"type": "command", "command": "get_queue", "limit": limit}))
                }
                None => one(json!({"type": "command", "command": "get_queue"})),
            },
        }
    }

    /// First wire message for this command as compact JSON. For `SetRepeat`
    /// use `command_messages()` (or `SoloistClient::send`) so both coordinated
    /// messages are sent.
    pub fn to_json(&self) -> String {
        self.command_messages()
            .into_iter()
            .next()
            .unwrap_or_else(|| "{}".to_string())
    }
}

// ---------------------------------------------------------------------------
// Wire parsing
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
struct EntityFields {
    uri: Option<String>,
    title: Option<String>,
    artist: String,
    album: Option<String>,
    cover_url: Option<String>,
    duration_ms: u64,
}

impl EntityFields {
    fn from_entity(entity: &Value) -> Self {
        let dec = entity.get("decorations");
        let uri = entity
            .get("uri")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let title = dec
            .and_then(|d| d.pointer("/identity/name"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        // creators: [{ entity: { decorations: { identity: { name } } } }]
        let mut artists: Vec<String> = Vec::new();
        if let Some(creators) = dec
            .and_then(|d| d.get("creators"))
            .and_then(|c| c.as_array())
        {
            for creator in creators {
                let nested = creator.get("entity").unwrap_or(creator);
                let name = nested
                    .pointer("/decorations/identity/name")
                    .or_else(|| creator.pointer("/identity/name"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty());
                if let Some(name) = name {
                    if !artists.iter().any(|a| a == name) {
                        artists.push(name.to_string());
                    }
                }
            }
        }
        let artist = artists.join(", ");

        let album = dec
            .and_then(|d| d.pointer("/parent/entity/decorations/identity/name"))
            .or_else(|| dec.and_then(|d| d.pointer("/parent/entity/identity/name")))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        // cover: prefer xlarge > large > default > small > thumb.
        let mut cover_url: Option<String> = None;
        if let Some(covers) = dec
            .and_then(|d| d.pointer("/visual_identity/cover"))
            .and_then(|c| c.as_array())
        {
            let rank = |size: &str| match size {
                "xlarge" => 5,
                "large" => 4,
                "default" => 3,
                "small" => 2,
                "thumb" => 1,
                _ => 0,
            };
            let mut best = (0i32, None::<String>);
            for c in covers {
                let size = c.get("size").and_then(|v| v.as_str()).unwrap_or("");
                let url = c
                    .get("url")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty());
                if let (Some(url), true) = (url, rank(size) >= best.0) {
                    if rank(size) > best.0 || best.1.is_none() {
                        best = (rank(size), Some(url.to_string()));
                    }
                }
            }
            cover_url = best.1;
        }

        let duration_ms = dec
            .and_then(|d| d.pointer("/playback/duration_ms"))
            .or_else(|| entity.get("duration_ms"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0);

        Self {
            uri,
            title,
            artist,
            album,
            cover_url,
            duration_ms,
        }
    }

    fn apply_to(&self, state: &mut PlaybackState) {
        state.track_uri = self.uri.clone();
        state.title = self.title.clone();
        state.artist = self.artist.clone();
        state.album = self.album.clone();
        state.cover_url = self.cover_url.clone();
        state.duration_ms = self.duration_ms;
    }

    fn clear_from(state: &mut PlaybackState) {
        state.track_uri = None;
        state.title = None;
        state.artist.clear();
        state.album = None;
        state.cover_url = None;
        state.duration_ms = 0;
    }
}

fn parse_status(text: &str) -> PlaybackStatus {
    match text.to_ascii_lowercase().as_str() {
        "playing" => PlaybackStatus::Playing,
        "paused" => PlaybackStatus::Paused,
        "buffering" => PlaybackStatus::Buffering,
        _ => PlaybackStatus::Idle,
    }
}

fn parse_repeat(options: &Value) -> RepeatMode {
    match options.get("repeat").and_then(|v| v.as_str()) {
        Some("context") => RepeatMode::Context,
        Some("track") => RepeatMode::Track,
        Some("off") => RepeatMode::Off,
        _ => {
            if options
                .get("repeat_track")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                RepeatMode::Track
            } else if options
                .get("repeat_context")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                RepeatMode::Context
            } else {
                RepeatMode::Off
            }
        }
    }
}

fn parse_position(value: &Value) -> (u64, u64, f32) {
    let p = value.get("position").unwrap_or(value);
    let position_ms = p.get("position_ms").and_then(|v| v.as_u64()).unwrap_or(0);
    let timestamp_ms = p.get("timestamp_ms").and_then(|v| v.as_u64()).unwrap_or(0);
    let speed = p
        .get("speed")
        .and_then(|v| v.as_f64())
        .map(|s| s as f32)
        .unwrap_or(0.0);
    (position_ms, timestamp_ms, speed)
}

fn parse_playback_state(value: &Value) -> PlaybackState {
    let entity = EntityFields::from_entity(value.get("item").unwrap_or(&Value::Null));
    let (position_ms, timestamp_ms, _speed) = parse_position(value);
    let volume = value
        .get("volume")
        .and_then(|v| v.as_u64())
        .map(|v| v.min(100) as u8)
        .unwrap_or(0);
    let options = value.get("options").cloned().unwrap_or(Value::Null);
    let shuffle = options
        .get("shuffle")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let repeat = parse_repeat(&options);
    let context_uri = value
        .get("context")
        .and_then(|c| c.get("uri"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    PlaybackState {
        status: parse_status(
            value
                .get("status")
                .and_then(|v| v.as_str())
                .unwrap_or("idle"),
        ),
        track_uri: entity.uri,
        title: entity.title,
        artist: entity.artist,
        album: entity.album,
        cover_url: entity.cover_url,
        duration_ms: entity.duration_ms,
        position_ms,
        timestamp_ms,
        volume,
        is_active: value
            .get("is_active")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        shuffle,
        repeat,
        context_uri,
    }
}

fn parse_queue_entry(entry: &Value) -> Option<QueueEntry> {
    let item = entry.get("item").unwrap_or(entry);
    if item.is_null() {
        return None;
    }
    let f = EntityFields::from_entity(item);
    let uri = f
        .uri
        .or_else(|| {
            entry
                .get("uid")
                .and_then(|v| v.as_str())
                .map(str::to_string)
        })
        .unwrap_or_default();
    Some(QueueEntry {
        uri,
        title: f.title.unwrap_or_default(),
        artist: f.artist,
        cover_url: f.cover_url,
        duration_ms: f.duration_ms,
    })
}

fn parse_queue(value: &Value) -> (Vec<QueueEntry>, Vec<QueueEntry>) {
    let parse = |key: &str| -> Vec<QueueEntry> {
        value
            .get(key)
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(parse_queue_entry).collect())
            .unwrap_or_default()
    };
    (parse("previous"), parse("upcoming"))
}

#[derive(Clone, Debug, PartialEq)]
enum Wire {
    Auth {
        logged_in: bool,
        is_active: bool,
        device_name: String,
    },
    Playback(PlaybackState),
    TrackChanged(Option<EntityFields>),
    Status(PlaybackStatus),
    Volume(u8),
    Device {
        is_active: bool,
        device_name: Option<String>,
    },
    Context(Option<String>),
    Options {
        shuffle: bool,
        repeat: RepeatMode,
    },
    Position {
        position_ms: u64,
        timestamp_ms: u64,
        speed: f32,
    },
    Queue {
        previous: Vec<QueueEntry>,
        upcoming: Vec<QueueEntry>,
    },
    CommandResult(String),
    Error(String),
    Unknown,
}

fn parse_wire(text: &str) -> Wire {
    let value: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(_) => return Wire::Error("Soloist sent a message that was not valid JSON".into()),
    };
    let Some(kind) = value.get("type").and_then(|v| v.as_str()) else {
        return Wire::Error("Soloist sent a message without a type".into());
    };
    match kind {
        "auth_state" => Wire::Auth {
            logged_in: value
                .get("logged_in")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            is_active: value
                .get("is_active")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            device_name: value
                .get("device_name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
        },
        "playback_state" => Wire::Playback(parse_playback_state(&value)),
        "track_changed" => {
            let fields = value
                .get("item")
                .filter(|v| !v.is_null())
                .map(EntityFields::from_entity);
            Wire::TrackChanged(fields)
        }
        "playback_changed" => Wire::Status(parse_status(
            value
                .get("status")
                .and_then(|v| v.as_str())
                .unwrap_or("idle"),
        )),
        "volume_changed" => Wire::Volume(
            value
                .get("volume")
                .and_then(|v| v.as_u64())
                .map(|v| v.min(100) as u8)
                .unwrap_or(0),
        ),
        "device_changed" => Wire::Device {
            is_active: value
                .get("is_active")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            device_name: value
                .get("device_name")
                .and_then(|v| v.as_str())
                .map(str::to_string),
        },
        "context_changed" => {
            let ctx = value
                .get("context")
                .and_then(|c| c.get("uri"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            Wire::Context(ctx)
        }
        "options_changed" => {
            let options = value.get("options").cloned().unwrap_or(Value::Null);
            Wire::Options {
                shuffle: options
                    .get("shuffle")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                repeat: parse_repeat(&options),
            }
        }
        "position_sync" => {
            let (position_ms, timestamp_ms, speed) = parse_position(&value);
            Wire::Position {
                position_ms,
                timestamp_ms,
                speed,
            }
        }
        "queue_changed" => {
            let (previous, upcoming) = parse_queue(&value);
            Wire::Queue { previous, upcoming }
        }
        "command_result" => Wire::CommandResult(
            value
                .get("command")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
        ),
        "error" => Wire::Error(
            value
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("Soloist reported an error")
                .to_string(),
        ),
        _ => Wire::Unknown,
    }
}

/// Stateless translation of one Soloist JSON text frame into events.
///
/// Full `playback_state` frames become complete `Playback` events. Granular
/// frames (`track_changed`, `playback_changed`, `volume_changed`, ...) produce
/// partial `Playback` states carrying the fields they contain; use
/// [`SoloistState`] when you need those merged into a complete snapshot. The
/// [`SoloistClient`] reader thread does that merging for you.
pub fn parse_soloist_event(text: &str) -> Vec<SoloistEvent> {
    match parse_wire(text) {
        Wire::Auth {
            logged_in,
            is_active,
            device_name,
        } => vec![SoloistEvent::Auth {
            logged_in,
            is_active,
            device_name,
        }],
        Wire::Playback(state) => vec![SoloistEvent::Playback(state)],
        Wire::TrackChanged(fields) => {
            let mut state = PlaybackState::default();
            match fields {
                Some(f) => f.apply_to(&mut state),
                None => EntityFields::clear_from(&mut state),
            }
            vec![SoloistEvent::Playback(state)]
        }
        Wire::Status(status) => vec![SoloistEvent::Playback(PlaybackState {
            status,
            ..Default::default()
        })],
        Wire::Volume(volume) => vec![SoloistEvent::Playback(PlaybackState {
            volume,
            ..Default::default()
        })],
        Wire::Device { is_active, .. } => vec![SoloistEvent::Playback(PlaybackState {
            is_active,
            ..Default::default()
        })],
        Wire::Context(context_uri) => vec![SoloistEvent::Playback(PlaybackState {
            context_uri,
            ..Default::default()
        })],
        Wire::Options { shuffle, repeat } => vec![SoloistEvent::Playback(PlaybackState {
            shuffle,
            repeat,
            ..Default::default()
        })],
        Wire::Position {
            position_ms,
            timestamp_ms,
            speed,
        } => vec![SoloistEvent::PositionSync {
            position_ms,
            timestamp_ms,
            speed,
        }],
        Wire::Queue { previous, upcoming } => vec![SoloistEvent::Queue { previous, upcoming }],
        Wire::CommandResult(command) => vec![SoloistEvent::CommandAccepted(command)],
        Wire::Error(message) => vec![SoloistEvent::Error(message)],
        Wire::Unknown => Vec::new(),
    }
}

/// Stateful Soloist message reducer. It turns full snapshots and granular
/// updates into consistent, complete `Playback` events plus `PositionSync`.
#[derive(Clone, Debug, Default)]
pub struct SoloistState {
    playback: PlaybackState,
    has_playback: bool,
    auth: Option<(bool, bool, String)>,
}

impl SoloistState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn playback(&self) -> &PlaybackState {
        &self.playback
    }

    pub fn has_playback(&self) -> bool {
        self.has_playback
    }

    pub fn auth(&self) -> Option<(bool, bool, &str)> {
        self.auth
            .as_ref()
            .map(|(logged_in, is_active, name)| (*logged_in, *is_active, name.as_str()))
    }

    pub fn apply_message(&mut self, text: &str) -> Vec<SoloistEvent> {
        match parse_wire(text) {
            Wire::Auth {
                logged_in,
                is_active,
                device_name,
            } => {
                self.auth = Some((logged_in, is_active, device_name.clone()));
                vec![SoloistEvent::Auth {
                    logged_in,
                    is_active,
                    device_name,
                }]
            }
            Wire::Playback(state) => {
                self.playback = state.clone();
                self.has_playback = true;
                vec![SoloistEvent::Playback(state)]
            }
            Wire::TrackChanged(fields) => {
                match fields {
                    Some(f) => f.apply_to(&mut self.playback),
                    None => {
                        EntityFields::clear_from(&mut self.playback);
                        self.playback.status = PlaybackStatus::Idle;
                    }
                }
                self.has_playback = true;
                vec![SoloistEvent::Playback(self.playback.clone())]
            }
            Wire::Status(status) => {
                self.playback.status = status;
                self.has_playback = true;
                vec![SoloistEvent::Playback(self.playback.clone())]
            }
            Wire::Volume(volume) => {
                self.playback.volume = volume;
                vec![SoloistEvent::Playback(self.playback.clone())]
            }
            Wire::Device {
                is_active,
                device_name,
            } => {
                self.playback.is_active = is_active;
                if let Some((_, active, name)) = &mut self.auth {
                    *active = is_active;
                    if let Some(dn) = device_name {
                        *name = dn;
                    }
                }
                vec![SoloistEvent::Playback(self.playback.clone())]
            }
            Wire::Context(context_uri) => {
                self.playback.context_uri = context_uri;
                vec![SoloistEvent::Playback(self.playback.clone())]
            }
            Wire::Options { shuffle, repeat } => {
                self.playback.shuffle = shuffle;
                self.playback.repeat = repeat;
                vec![SoloistEvent::Playback(self.playback.clone())]
            }
            Wire::Position {
                position_ms,
                timestamp_ms,
                speed,
            } => {
                self.playback.position_ms = position_ms;
                self.playback.timestamp_ms = timestamp_ms;
                vec![SoloistEvent::PositionSync {
                    position_ms,
                    timestamp_ms,
                    speed,
                }]
            }
            Wire::Queue { previous, upcoming } => vec![SoloistEvent::Queue { previous, upcoming }],
            Wire::CommandResult(command) => vec![SoloistEvent::CommandAccepted(command)],
            Wire::Error(message) => vec![SoloistEvent::Error(message)],
            Wire::Unknown => Vec::new(),
        }
    }
}

// ---------------------------------------------------------------------------
// Client
// ---------------------------------------------------------------------------

fn parse_ws_endpoint(ws_url: &str) -> Result<(String, u16, String), SpotifyError> {
    let url = ws_url.trim();
    let rest = url
        .strip_prefix("ws://")
        .ok_or_else(|| SpotifyError::WebSocket("Soloist URL must start with ws://".into()))?;
    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], rest[idx..].to_string()),
        None => (rest, "/".to_string()),
    };
    if authority.is_empty() {
        return Err(SpotifyError::WebSocket("Soloist URL has no host".into()));
    }
    let (host, port_str) = if let Some(stripped) = authority.strip_prefix('[') {
        // Bracketed IPv6 literal: [::1]:9090
        let Some(end) = stripped.find(']') else {
            return Err(SpotifyError::WebSocket(
                "Soloist URL has an invalid IPv6 host".into(),
            ));
        };
        let host = &stripped[..end];
        let after = &stripped[end + 1..];
        let port = after.strip_prefix(':').unwrap_or("80");
        (host.to_string(), port.to_string())
    } else if let Some((host, port)) = authority.rsplit_once(':') {
        (host.to_string(), port.to_string())
    } else {
        (authority.to_string(), "80".to_string())
    };
    if host.is_empty() {
        return Err(SpotifyError::WebSocket("Soloist URL has no host".into()));
    }
    let port: u16 = port_str
        .parse()
        .ok()
        .filter(|p| *p > 0)
        .ok_or_else(|| SpotifyError::WebSocket("Soloist URL has an invalid port".into()))?;
    Ok((host, port, path))
}

/// Connected Soloist WebSocket client.
///
/// The reader thread turns the wire protocol into merged events and pushes
/// them to the receiver returned by [`SoloistClient::take_events`]. Commands can
/// be sent from any thread holding `&SoloistClient`.
pub struct SoloistClient {
    writer: Arc<Mutex<WebSocket<TcpStream>>>,
    events: Option<Receiver<SoloistEvent>>,
    connected: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    reader: Option<JoinHandle<()>>,
}

impl SoloistClient {
    pub fn connect(ws_url: &str) -> Result<Self, SpotifyError> {
        let (host, port, path) = parse_ws_endpoint(ws_url)?;
        let address = format!("{host}:{port}");
        let resolved = address
            .to_socket_addrs()
            .map_err(|e| {
                SpotifyError::WebSocket(format!("Could not resolve Soloist address: {e}"))
            })?
            .next()
            .ok_or_else(|| SpotifyError::WebSocket("Soloist address did not resolve".into()))?;
        let stream =
            TcpStream::connect_timeout(&resolved, Duration::from_secs(2)).map_err(|e| {
                SpotifyError::WebSocket(format!(
                    "Could not reach Spotify Soloist at ws://{host}:{port} ({e})"
                ))
            })?;
        let _ = stream.set_nodelay(true);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));

        let host_header = if host.contains(':') {
            format!("[{host}]:{port}")
        } else {
            format!("{host}:{port}")
        };
        let request_url = format!("ws://{host_header}{path}");
        let (mut socket, _response) = tungstenite::client(request_url.as_str(), stream)
            .map_err(|e| SpotifyError::WebSocket(format!("Soloist handshake failed: {e}")))?;
        let _ = socket
            .get_mut()
            .set_read_timeout(Some(Duration::from_millis(120)));
        let _ = socket
            .get_mut()
            .set_write_timeout(Some(Duration::from_secs(2)));

        let writer = Arc::new(Mutex::new(socket));
        let connected = Arc::new(AtomicBool::new(true));
        let shutdown = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel::<SoloistEvent>();
        let _ = tx.send(SoloistEvent::Connected);

        // Ask for auth and current state immediately after connecting.
        {
            let mut guard = writer
                .lock()
                .map_err(|_| SpotifyError::WebSocket("Soloist connection lock failed".into()))?;
            let initial = [
                r#"{"type":"command","command":"get_auth_state"}"#,
                r#"{"type":"command","command":"get_state"}"#,
            ];
            for msg in initial {
                guard.send(Message::Text(msg.to_string())).map_err(|e| {
                    SpotifyError::WebSocket(format!("Could not initialize Soloist: {e}"))
                })?;
            }
            let _ = guard.flush();
        }

        let writer_c = writer.clone();
        let connected_c = connected.clone();
        let shutdown_c = shutdown.clone();
        let reader = thread::Builder::new()
            .name("soloist-ws".into())
            .spawn(move || {
                let mut state = SoloistState::new();
                loop {
                    if shutdown_c.load(Ordering::Relaxed) {
                        break;
                    }
                    let read_result = {
                        let mut guard = match writer_c.lock() {
                            Ok(g) => g,
                            Err(poisoned) => poisoned.into_inner(),
                        };
                        guard.read()
                    };
                    match read_result {
                        Ok(Message::Text(text)) => {
                            for event in state.apply_message(&text) {
                                if tx.send(event).is_err() {
                                    shutdown_c.store(true, Ordering::Relaxed);
                                    break;
                                }
                            }
                        }
                        Ok(Message::Binary(_)) | Ok(Message::Pong(_)) | Ok(Message::Frame(_)) => {}
                        Ok(Message::Ping(_)) => {
                            // tungstenite queues the pong internally; flush it.
                            if let Ok(mut guard) = writer_c.lock() {
                                let _ = guard.flush();
                            }
                        }
                        Ok(Message::Close(_)) => {
                            if !shutdown_c.load(Ordering::Relaxed) {
                                connected_c.store(false, Ordering::Relaxed);
                                let _ = tx.send(SoloistEvent::Disconnected(
                                    "Soloist closed the connection".into(),
                                ));
                            }
                            break;
                        }
                        Err(tungstenite::Error::Io(e))
                            if matches!(
                                e.kind(),
                                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                            ) =>
                        {
                            continue;
                        }
                        Err(tungstenite::Error::ConnectionClosed)
                        | Err(tungstenite::Error::AlreadyClosed) => {
                            if !shutdown_c.load(Ordering::Relaxed) {
                                connected_c.store(false, Ordering::Relaxed);
                                let _ = tx.send(SoloistEvent::Disconnected(
                                    "Soloist connection closed".into(),
                                ));
                            }
                            break;
                        }
                        Err(e) => {
                            if !shutdown_c.load(Ordering::Relaxed) {
                                connected_c.store(false, Ordering::Relaxed);
                                let _ = tx.send(SoloistEvent::Disconnected(format!(
                                    "Soloist connection ended: {e}"
                                )));
                            }
                            break;
                        }
                    }
                }
            })
            .map_err(|e| SpotifyError::WebSocket(format!("Could not start Soloist reader: {e}")))?;

        Ok(Self {
            writer,
            events: Some(rx),
            connected,
            shutdown,
            reader: Some(reader),
        })
    }

    /// Take the event receiver. Can be called once; further calls return `None`.
    pub fn take_events(&mut self) -> Option<Receiver<SoloistEvent>> {
        self.events.take()
    }

    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
    }

    /// Send a command. `SetRepeat` is sent as the two coordinated Soloist
    /// repeat commands. Returns an error if the connection is closed.
    pub fn send(&self, cmd: SoloistCommand) -> Result<(), SpotifyError> {
        if !self.is_connected() {
            return Err(SpotifyError::WebSocket(
                "Spotify Soloist is not connected".into(),
            ));
        }
        let messages = cmd.command_messages();
        let mut guard = self
            .writer
            .lock()
            .map_err(|_| SpotifyError::WebSocket("Soloist connection lock failed".into()))?;
        for msg in messages {
            guard.send(Message::Text(msg)).map_err(|e| {
                self.connected.store(false, Ordering::Relaxed);
                SpotifyError::WebSocket(format!("Could not send a command to Soloist: {e}"))
            })?;
        }
        guard.flush().map_err(|e| {
            self.connected.store(false, Ordering::Relaxed);
            SpotifyError::WebSocket(format!("Could not flush a command to Soloist: {e}"))
        })
    }
}

impl std::fmt::Debug for SoloistClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SoloistClient")
            .field("connected", &self.is_connected())
            .finish()
    }
}

impl Drop for SoloistClient {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        if let Some(handle) = self.reader.take() {
            let _ = handle.join();
        }
    }
}

// ---------------------------------------------------------------------------
// Discovery + process launching
// ---------------------------------------------------------------------------

fn default_soloist_data_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("soloist").join("data"))
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME").map(|p| {
            PathBuf::from(p)
                .join(".local")
                .join("share")
                .join("soloist")
        })
    }
}

/// Read `ws.addr` and `ws.port` from Soloist's data directory (or the default
/// Windows `%LOCALAPPDATA%\soloist\data`) and build a `ws://` URL.
pub fn discover_soloist_ws(data_dir: Option<&Path>) -> Option<String> {
    let dir = match data_dir {
        Some(d) => d.to_path_buf(),
        None => default_soloist_data_dir()?,
    };
    let addr = std::fs::read_to_string(dir.join("ws.addr")).ok()?;
    let port = std::fs::read_to_string(dir.join("ws.port")).ok()?;
    let addr = addr.trim();
    let port: u16 = port.trim().parse().ok()?;
    if port == 0 {
        return None;
    }
    let addr = if addr.is_empty() { "127.0.0.1" } else { addr };
    if addr.contains(':') && !addr.starts_with('[') {
        Some(format!("ws://[{addr}]:{port}"))
    } else {
        Some(format!("ws://{addr}:{port}"))
    }
}

/// A launched Spotify Soloist helper process. It is intentionally not killed on
/// drop: Soloist is a playback device and may keep playing. Call [`stop`] to end it.
pub struct SoloistProcess {
    child: Child,
    pid: u32,
}

impl std::fmt::Debug for SoloistProcess {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SoloistProcess")
            .field("pid", &self.pid)
            .finish()
    }
}

impl SoloistProcess {
    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Spawn Spotify Soloist with the local WebSocket API enabled.
///
/// The API key is passed as a child-process argument (Soloist requires it) and
/// is never logged, stored or returned. Stdout/stderr are suppressed. On Windows
/// the child is created without a console window.
pub fn start_soloist_process(
    path: &str,
    device_name: &str,
    ws_addr: &str,
    api_key: &str,
    data_dir: Option<&Path>,
) -> Result<SoloistProcess, SpotifyError> {
    let path = path.trim();
    if path.is_empty() {
        return Err(SpotifyError::Config(
            "Set the path to soloist.exe before starting Spotify Soloist".into(),
        ));
    }
    if device_name.trim().is_empty() {
        return Err(SpotifyError::Config(
            "A device name is needed for Spotify Soloist".into(),
        ));
    }
    if ws_addr.trim().is_empty() {
        return Err(SpotifyError::Config(
            "A WebSocket address is needed for Spotify Soloist".into(),
        ));
    }
    if api_key.trim().is_empty() {
        return Err(SpotifyError::Config(
            "A Spotify Soloist API key is needed to start the player".into(),
        ));
    }
    let looks_like_path = path.contains('/') || path.contains('\\');
    if looks_like_path && !Path::new(path).exists() {
        return Err(SpotifyError::Process(format!(
            "Spotify Soloist was not found at {path}"
        )));
    }
    let mut cmd = Command::new(path);
    cmd.arg("--device-name")
        .arg(device_name.trim())
        .arg("--api-key")
        .arg(api_key)
        .arg("--ws")
        .arg(ws_addr.trim());
    if let Some(dir) = data_dir {
        cmd.arg("--data-dir").arg(dir);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let child = cmd.spawn().map_err(|e| {
        // Do not include command arguments in the error (the API key is one).
        SpotifyError::Process(format!("Could not start Spotify Soloist at {path}: {e}"))
    })?;
    let pid = child.id();
    Ok(SoloistProcess { child, pid })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::atomic::AtomicUsize;

    fn entity(uri: &str, title: &str, artist: &str, album: &str, duration: u64) -> Value {
        json!({
            "uri": uri,
            "entity_type": "track",
            "decorations": {
                "identity": {"name": title},
                "visual_identity": {"cover": [
                    {"url": "https://i/small.jpg", "size": "small"},
                    {"url": "https://i/xlarge.jpg", "size": "xlarge"},
                    {"url": "https://i/large.jpg", "size": "large"}
                ]},
                "parent": {"entity": {
                    "uri": "spotify:album:al1",
                    "decorations": {"identity": {"name": album}}
                }},
                "creators": [{"entity": {"uri": "spotify:artist:a1", "decorations": {"identity": {"name": artist}}}}],
                "playback": {"duration_ms": duration}
            }
        })
    }

    #[test]
    fn command_json_matches_soloist_protocol() {
        let parse = |s: &str| serde_json::from_str::<Value>(s).unwrap();
        assert_eq!(
            parse(&SoloistCommand::Play { uri: None }.to_json()),
            json!({"type": "command", "command": "play"})
        );
        assert_eq!(
            parse(
                &SoloistCommand::Play {
                    uri: Some("spotify:track:t1".into())
                }
                .to_json()
            ),
            json!({"type": "command", "command": "play", "uri": "spotify:track:t1"})
        );
        assert_eq!(parse(&SoloistCommand::Pause.to_json())["command"], "pause");
        assert_eq!(
            parse(&SoloistCommand::SkipNext.to_json())["command"],
            "skip_next"
        );
        assert_eq!(
            parse(&SoloistCommand::SkipPrev.to_json())["command"],
            "skip_prev"
        );
        assert_eq!(
            parse(&SoloistCommand::Seek { position_ms: 1234 }.to_json()),
            json!({"type": "command", "command": "seek", "position_ms": 1234})
        );
        // Volume is clamped.
        assert_eq!(
            parse(&SoloistCommand::SetVolume { volume: 250 }.to_json())["volume"],
            100
        );
        assert_eq!(
            parse(&SoloistCommand::SetShuffle { enabled: true }.to_json()),
            json!({"type": "command", "command": "set_shuffle", "enabled": true})
        );
        assert_eq!(
            parse(
                &SoloistCommand::AddToQueue {
                    uri: "spotify:track:t2".into()
                }
                .to_json()
            ),
            json!({"type": "command", "command": "add_to_queue", "uri": "spotify:track:t2"})
        );
        assert_eq!(
            parse(&SoloistCommand::Activate.to_json())["command"],
            "activate"
        );
        assert_eq!(
            parse(&SoloistCommand::Deactivate.to_json())["command"],
            "deactivate"
        );
        assert_eq!(
            parse(&SoloistCommand::GetState.to_json())["command"],
            "get_state"
        );
        assert_eq!(
            parse(&SoloistCommand::GetQueue { limit: Some(10) }.to_json()),
            json!({"type": "command", "command": "get_queue", "limit": 10})
        );
        assert_eq!(
            parse(&SoloistCommand::GetQueue { limit: None }.to_json()),
            json!({"type": "command", "command": "get_queue"})
        );
    }

    #[test]
    fn repeat_mode_sends_two_coordinated_commands() {
        let messages = |mode| -> Vec<Value> {
            SoloistCommand::SetRepeat { mode }
                .command_messages()
                .into_iter()
                .map(|s| serde_json::from_str(&s).unwrap())
                .collect()
        };
        let off = messages(RepeatMode::Off);
        assert_eq!(off.len(), 2);
        assert_eq!(
            off[0],
            json!({"type": "command", "command": "set_repeat_track", "enabled": false})
        );
        assert_eq!(
            off[1],
            json!({"type": "command", "command": "set_repeat_context", "enabled": false})
        );

        let ctx = messages(RepeatMode::Context);
        assert_eq!(ctx[0]["command"], "set_repeat_track");
        assert_eq!(ctx[0]["enabled"], false);
        assert_eq!(ctx[1]["command"], "set_repeat_context");
        assert_eq!(ctx[1]["enabled"], true);

        let track = messages(RepeatMode::Track);
        assert_eq!(track[0]["command"], "set_repeat_context");
        assert_eq!(track[0]["enabled"], false);
        assert_eq!(track[1]["command"], "set_repeat_track");
        assert_eq!(track[1]["enabled"], true);
    }

    #[test]
    fn parses_auth_and_full_playback_state() {
        let auth = parse_soloist_event(
            r#"{"type":"auth_state","logged_in":true,"is_active":true,"device_name":"Music Galaxy"}"#,
        );
        assert_eq!(
            auth,
            vec![SoloistEvent::Auth {
                logged_in: true,
                is_active: true,
                device_name: "Music Galaxy".into()
            }]
        );

        let text = json!({
            "type": "playback_state",
            "status": "playing",
            "item": entity("spotify:track:t1", "My Song", "The Artist", "The Album", 210000),
            "context": {"uri": "spotify:playlist:p1", "decorations": {"identity": {"name": "Mix"}}},
            "position": {"position_ms": 45000, "timestamp_ms": 1747654321000u64, "speed": 1.0},
            "volume": 65,
            "is_active": true,
            "options": {"shuffle": true, "repeat": "context", "playback_speed": 1.0, "modes": {}},
            "available_actions": {"pause": {}}
        })
        .to_string();
        let events = parse_soloist_event(&text);
        assert_eq!(events.len(), 1);
        let SoloistEvent::Playback(s) = &events[0] else {
            panic!("expected playback")
        };
        assert_eq!(s.status, PlaybackStatus::Playing);
        assert_eq!(s.track_uri.as_deref(), Some("spotify:track:t1"));
        assert_eq!(s.title.as_deref(), Some("My Song"));
        assert_eq!(s.artist, "The Artist");
        assert_eq!(s.album.as_deref(), Some("The Album"));
        assert_eq!(s.cover_url.as_deref(), Some("https://i/xlarge.jpg"));
        assert_eq!(s.duration_ms, 210_000);
        assert_eq!(s.position_ms, 45_000);
        assert_eq!(s.timestamp_ms, 1_747_654_321_000);
        assert_eq!(s.volume, 65);
        assert!(s.is_active);
        assert!(s.shuffle);
        assert_eq!(s.repeat, RepeatMode::Context);
        assert_eq!(s.context_uri.as_deref(), Some("spotify:playlist:p1"));
    }

    #[test]
    fn parses_idle_state_without_item_or_options() {
        let ev = parse_soloist_event(
            r#"{"type":"playback_state","status":"idle","item":null,"volume":0}"#,
        );
        let SoloistEvent::Playback(s) = &ev[0] else {
            panic!()
        };
        assert_eq!(s.status, PlaybackStatus::Idle);
        assert!(s.track_uri.is_none());
        assert!(s.title.is_none());
        assert_eq!(s.repeat, RepeatMode::Off);
        assert_eq!(s.volume, 0);
        assert!(!s.shuffle);
    }

    #[test]
    fn granular_events_parse_statelessly() {
        let track = entity(
            "spotify:track:t2",
            "Next Song",
            "Artist Two",
            "Album Two",
            180000,
        );
        let ev = parse_soloist_event(&json!({"type": "track_changed", "item": track}).to_string());
        let SoloistEvent::Playback(s) = &ev[0] else {
            panic!()
        };
        assert_eq!(s.title.as_deref(), Some("Next Song"));
        assert_eq!(s.artist, "Artist Two");

        let ev = parse_soloist_event(r#"{"type":"playback_changed","status":"paused"}"#);
        let SoloistEvent::Playback(s) = &ev[0] else {
            panic!()
        };
        assert_eq!(s.status, PlaybackStatus::Paused);

        let ev = parse_soloist_event(r#"{"type":"volume_changed","volume":42}"#);
        let SoloistEvent::Playback(s) = &ev[0] else {
            panic!()
        };
        assert_eq!(s.volume, 42);

        let ev = parse_soloist_event(
            r#"{"type":"options_changed","options":{"shuffle":false,"repeat":"track","playback_speed":1.0}}"#,
        );
        let SoloistEvent::Playback(s) = &ev[0] else {
            panic!()
        };
        assert!(!s.shuffle);
        assert_eq!(s.repeat, RepeatMode::Track);

        assert_eq!(
            parse_soloist_event(
                r#"{"type":"position_sync","position":{"position_ms":9000,"timestamp_ms":1000,"speed":1.0}}"#
            ),
            vec![SoloistEvent::PositionSync {
                position_ms: 9000,
                timestamp_ms: 1000,
                speed: 1.0
            }]
        );
        assert_eq!(
            parse_soloist_event(r#"{"type":"command_result","command":"pause"}"#),
            vec![SoloistEvent::CommandAccepted("pause".into())]
        );
        assert_eq!(
            parse_soloist_event(r#"{"type":"error","message":"command requires authentication"}"#),
            vec![SoloistEvent::Error(
                "command requires authentication".into()
            )]
        );
        assert!(parse_soloist_event(r#"{"type":"unknown_future_event","x":1}"#).is_empty());
        let bad = parse_soloist_event("not json");
        assert!(matches!(&bad[0], SoloistEvent::Error(_)));
    }

    #[test]
    fn parses_queue_changed_with_previous_and_upcoming() {
        let text = json!({
            "type": "queue_changed",
            "previous": [
                {"uid": "u0", "source": "context", "item": {"uri": "spotify:track:old", "decorations": {}}}
            ],
            "upcoming": [
                {"uid": "spotify:track:t9", "source": "queue",
                 "item": entity("spotify:track:t9", "Next Song", "Next Artist", "Next Album", 201000)}
            ]
        })
        .to_string();
        let ev = parse_soloist_event(&text);
        let SoloistEvent::Queue { previous, upcoming } = &ev[0] else {
            panic!()
        };
        assert_eq!(previous.len(), 1);
        assert_eq!(previous[0].uri, "spotify:track:old");
        assert_eq!(upcoming.len(), 1);
        assert_eq!(upcoming[0].uri, "spotify:track:t9");
        assert_eq!(upcoming[0].title, "Next Song");
        assert_eq!(upcoming[0].artist, "Next Artist");
        assert_eq!(
            upcoming[0].cover_url.as_deref(),
            Some("https://i/xlarge.jpg")
        );
        assert_eq!(upcoming[0].duration_ms, 201_000);
    }

    #[test]
    fn stateful_reducer_merges_granular_updates_without_losing_fields() {
        let mut st = SoloistState::new();
        assert!(!st.has_playback());
        let full = json!({
            "type": "playback_state",
            "status": "playing",
            "item": entity("spotify:track:t1", "One", "Artist", "Album", 200000),
            "position": {"position_ms": 1000, "timestamp_ms": 100, "speed": 1.0},
            "volume": 70,
            "is_active": true,
            "options": {"shuffle": false, "repeat": "off"}
        })
        .to_string();
        st.apply_message(&full);
        assert!(st.has_playback());
        assert_eq!(st.playback().status, PlaybackStatus::Playing);

        // track_changed must keep volume/options/status and swap track fields.
        let changed = json!({"type":"track_changed","item": entity("spotify:track:t2", "Two", "Artist B", "Album B", 222000)}).to_string();
        let ev = st.apply_message(&changed);
        let SoloistEvent::Playback(s) = &ev[0] else {
            panic!()
        };
        assert_eq!(s.title.as_deref(), Some("Two"));
        assert_eq!(s.status, PlaybackStatus::Playing);
        assert_eq!(s.volume, 70);
        assert_eq!(s.duration_ms, 222_000);
        assert!(s.is_active);

        st.apply_message(r#"{"type":"volume_changed","volume":35}"#);
        st.apply_message(
            r#"{"type":"options_changed","options":{"shuffle":true,"repeat":"track"}}"#,
        );
        st.apply_message(r#"{"type":"device_changed","is_active":false,"device_name":"Kitchen"}"#);
        st.apply_message(r#"{"type":"playback_changed","status":"paused"}"#);
        assert_eq!(st.playback().volume, 35);
        assert!(st.playback().shuffle);
        assert_eq!(st.playback().repeat, RepeatMode::Track);
        assert!(!st.playback().is_active);
        assert_eq!(st.playback().status, PlaybackStatus::Paused);
        assert_eq!(st.playback().title.as_deref(), Some("Two"));

        // Position sync updates position and emits only a PositionSync event.
        let ev = st.apply_message(r#"{"type":"position_sync","position":{"position_ms":55000,"timestamp_ms":999,"speed":1.0}}"#);
        assert_eq!(
            ev,
            vec![SoloistEvent::PositionSync {
                position_ms: 55000,
                timestamp_ms: 999,
                speed: 1.0
            }]
        );
        assert_eq!(st.playback().position_ms, 55_000);
        assert_eq!(st.playback().timestamp_ms, 999);

        // Track becoming null clears the track and goes idle.
        st.apply_message(r#"{"type":"track_changed","item":null}"#);
        assert!(st.playback().title.is_none());
        assert_eq!(st.playback().status, PlaybackStatus::Idle);

        // Auth tracked separately.
        let ev = st.apply_message(r#"{"type":"auth_state","logged_in":true,"is_active":true,"device_name":"Music Galaxy"}"#);
        assert!(matches!(
            ev[0],
            SoloistEvent::Auth {
                logged_in: true,
                ..
            }
        ));
        assert_eq!(st.auth(), Some((true, true, "Music Galaxy")));
    }

    #[test]
    fn endpoint_parser_accepts_valid_and_rejects_invalid_urls() {
        assert_eq!(
            parse_ws_endpoint("ws://127.0.0.1:9090").unwrap(),
            ("127.0.0.1".into(), 9090, "/".into())
        );
        assert_eq!(
            parse_ws_endpoint("ws://localhost:9090/ws?x=1").unwrap(),
            ("localhost".into(), 9090, "/ws?x=1".into())
        );
        assert_eq!(
            parse_ws_endpoint("ws://[::1]:9090").unwrap(),
            ("::1".into(), 9090, "/".into())
        );
        assert!(parse_ws_endpoint("wss://example.com:443").is_err());
        assert!(parse_ws_endpoint("ws://host:notaport").is_err());
        assert!(parse_ws_endpoint("ws://:9090").is_err());
    }

    #[test]
    fn connect_rejects_wrong_scheme_and_unreachable_port_quickly() {
        assert!(matches!(
            SoloistClient::connect("http://127.0.0.1:1"),
            Err(SpotifyError::WebSocket(_))
        ));
        // Reserve a port, then release it so nothing is listening there.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let start = std::time::Instant::now();
        let err = SoloistClient::connect(&format!("ws://127.0.0.1:{port}")).unwrap_err();
        assert!(matches!(err, SpotifyError::WebSocket(_)));
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn local_websocket_round_trip_emits_events_and_sends_commands() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let received_commands: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
        let received_c = received_commands.clone();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
            let mut ws = tungstenite::accept(stream).unwrap();
            // Read the two initial queries.
            let mut queries = 0;
            while queries < 2 {
                match ws.read() {
                    Ok(Message::Text(t)) => {
                        let v: Value = serde_json::from_str(&t).unwrap();
                        if v["command"] == "get_auth_state" || v["command"] == "get_state" {
                            queries += 1;
                        }
                        received_c.lock().unwrap().push(v);
                    }
                    _ => break,
                }
            }
            let _ = ws.send(Message::Text(json!({"type":"auth_state","logged_in":true,"is_active":true,"device_name":"Music Galaxy"}).to_string()));
            let _ = ws.send(Message::Text(json!({
                "type": "playback_state", "status": "paused",
                "item": entity("spotify:track:t1", "Round Trip", "Test Artist", "Test Album", 180000),
                "position": {"position_ms": 0, "timestamp_ms": 1, "speed": 0.0},
                "volume": 55, "is_active": true,
                "options": {"shuffle": false, "repeat": "off"}
            }).to_string()));
            // Wait for a pause command, then emit granular updates and close.
            while let Ok(Message::Text(t)) = ws.read() {
                let v: Value = serde_json::from_str(&t).unwrap();
                let is_pause = v["command"] == "pause";
                received_c.lock().unwrap().push(v);
                if is_pause {
                    let _ = ws.send(Message::Text(
                        json!({"type":"playback_changed","status":"playing"}).to_string(),
                    ));
                    let _ = ws.send(Message::Text(json!({"type":"track_changed","item": entity("spotify:track:t2", "Second", "Other Artist", "Other Album", 200000)}).to_string()));
                    break;
                }
            }
        });

        let mut client = SoloistClient::connect(&format!("ws://{addr}")).unwrap();
        assert!(client.is_connected());
        let rx = client.take_events().expect("events receiver");
        assert!(client.take_events().is_none());
        let mut seen_auth = false;
        let mut seen_full = false;
        let deadline = std::time::Instant::now() + Duration::from_secs(4);
        while std::time::Instant::now() < deadline && !(seen_auth && seen_full) {
            let Ok(ev) = rx.recv_timeout(Duration::from_millis(500)) else {
                continue;
            };
            match ev {
                SoloistEvent::Auth {
                    logged_in,
                    device_name,
                    ..
                } => {
                    assert!(logged_in);
                    assert_eq!(device_name, "Music Galaxy");
                    seen_auth = true;
                }
                SoloistEvent::Playback(s) if s.title.as_deref() == Some("Round Trip") => {
                    assert_eq!(s.volume, 55);
                    assert_eq!(s.artist, "Test Artist");
                    seen_full = true;
                }
                _ => {}
            }
        }
        assert!(
            seen_auth && seen_full,
            "initial auth and full snapshot should arrive"
        );

        // The server only sends the granular updates after receiving `pause`.
        client.send(SoloistCommand::Pause).unwrap();
        let mut seen_updated = false;
        let mut seen_track_change = false;
        let deadline = std::time::Instant::now() + Duration::from_secs(4);
        while std::time::Instant::now() < deadline && !(seen_updated && seen_track_change) {
            let Ok(ev) = rx.recv_timeout(Duration::from_millis(500)) else {
                continue;
            };
            match ev {
                SoloistEvent::Playback(s)
                    if s.status == PlaybackStatus::Playing
                        && s.title.as_deref() == Some("Round Trip") =>
                {
                    // Merged granular status keeps the full snapshot.
                    assert_eq!(s.volume, 55);
                    seen_updated = true;
                }
                SoloistEvent::Playback(s) if s.title.as_deref() == Some("Second") => {
                    assert_eq!(s.status, PlaybackStatus::Playing);
                    assert_eq!(s.artist, "Other Artist");
                    seen_track_change = true;
                }
                _ => {}
            }
        }
        assert!(
            seen_updated && seen_track_change,
            "merged granular updates should arrive"
        );

        // Closing from the server side should flip the connected flag.
        let wait_until = std::time::Instant::now() + Duration::from_secs(2);
        while client.is_connected() && std::time::Instant::now() < wait_until {
            thread::sleep(Duration::from_millis(20));
        }
        drop(client);
        server.join().unwrap();
        let cmds = received_commands.lock().unwrap().clone();
        assert!(cmds.iter().any(|c| c["command"] == "get_auth_state"));
        assert!(cmds.iter().any(|c| c["command"] == "get_state"));
        assert!(cmds.iter().any(|c| c["command"] == "pause"));
    }

    #[test]
    fn discover_soloist_ws_reads_runtime_files() {
        let dir = std::env::temp_dir().join(format!("mg-soloist-disc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Missing files → None.
        assert_eq!(discover_soloist_ws(Some(&dir)), None);
        std::fs::write(dir.join("ws.addr"), "127.0.0.1\n").unwrap();
        std::fs::write(dir.join("ws.port"), "9090\n").unwrap();
        assert_eq!(
            discover_soloist_ws(Some(&dir)).as_deref(),
            Some("ws://127.0.0.1:9090")
        );
        std::fs::write(dir.join("ws.addr"), "").unwrap();
        assert_eq!(
            discover_soloist_ws(Some(&dir)).as_deref(),
            Some("ws://127.0.0.1:9090")
        );
        std::fs::write(dir.join("ws.addr"), "127.0.0.1").unwrap();
        std::fs::write(dir.join("ws.port"), "0").unwrap();
        assert_eq!(discover_soloist_ws(Some(&dir)), None);
        std::fs::write(dir.join("ws.port"), "nope").unwrap();
        assert_eq!(discover_soloist_ws(Some(&dir)), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn start_soloist_process_validates_inputs_without_leaking_the_key() {
        let secret = "super-secret-soloist-key";
        let err = start_soloist_process(
            "C:/definitely/missing/soloist.exe",
            "Music Galaxy",
            "127.0.0.1:9090",
            secret,
            None,
        )
        .unwrap_err();
        assert!(matches!(err, SpotifyError::Process(_)));
        assert!(!err.to_string().contains(secret));

        let err =
            start_soloist_process("", "Music Galaxy", "127.0.0.1:9090", secret, None).unwrap_err();
        assert!(matches!(err, SpotifyError::Config(_)));
        let err = start_soloist_process("/missing/soloist", "", "127.0.0.1:9090", secret, None)
            .unwrap_err();
        assert!(matches!(err, SpotifyError::Config(_)));
        let err = start_soloist_process(
            "/missing/soloist",
            "Music Galaxy",
            "127.0.0.1:9090",
            "",
            None,
        )
        .unwrap_err();
        assert!(matches!(err, SpotifyError::Config(_)));
        assert!(!err.to_string().contains(secret));
    }

    #[test]
    fn unsupported_or_empty_messages_produce_safe_errors() {
        let counter = AtomicUsize::new(0);
        counter.fetch_add(1, Ordering::Relaxed);
        for bad in ["", "[]", "{}", "null", "{\"type\":5}", "\"just a string\""] {
            let ev = parse_soloist_event(bad);
            assert!(
                ev.iter().any(|e| matches!(e, SoloistEvent::Error(_))),
                "bad message should become an error event: {bad}"
            );
        }
        let mut st = SoloistState::new();
        let ev = st.apply_message("garbage");
        assert!(matches!(&ev[0], SoloistEvent::Error(_)));
        assert!(!st.has_playback());
    }
}
