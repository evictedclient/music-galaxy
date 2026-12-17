# Music Galaxy — Architecture

## Product shape

Music Galaxy is a native Windows desktop application written in Rust. It turns a
Spotify library (or the built-in demo observatory) into a single continuous 3D
map of music:

| Music object | Celestial object | Spatial rule |
| --- | --- | --- |
| Genre family | Galaxy | Mood coordinates (energy, valence, organic, density) with soft repulsion |
| Artist | Star system | Placed on semantic spiral arms / rings / drift field inside its galaxy |
| Album | Planet | Orbits its artist star; radius scales with body size and popularity |
| Track | Moon | Orbits its album; size, colour and brightness follow vibe, plays and favourites |
| Playlist / era | Constellation | Lines drawn between member objects, selectable in the atlas |

The universe is deterministic: the same library, settings and era always give the
same sky. It evolves when listening history, favourites or library contents change,
and the timeline can rebuild the sky for any past monthly snapshot.

## Workspace

```
crates/
  galaxy-core/         Domain model, vibe/similarity, demo library, discovery,
                       layout, constellations, history, camera + projection, settings
  galaxy-generator/    Procedural star field, galaxy dust, nebula puffs, surface
                       parameters, rings and seeds (pure data, deterministic)
  galaxy-audio/        FFT spectrum analyser, onset/BPM/beat detection, generative
                       demo soundscape, reactive frame for Spotify playback
  galaxy-spotify/      PKCE OAuth with loopback callback, token refresh, Web API
                       client, library sync → galaxy-core::Library, Soloist WS client
                       and optional Soloist process supervisor
  galaxy-persistence/  Atomic local JSON store for settings, library cache and session
  galaxy-render/       wgpu renderer: instanced star field, planets, orbits, lines,
                       additive sprites/nebulae, HDR bloom + tonemap, picking support
  galaxy-app/          Binary `music-galaxy`: eframe/egui UI, orchestration, workers
```

## Ownership rules

- `galaxy-core` owns shared types. Other crates depend on it; it depends on none of them.
- Renderer code never talks to Spotify. It receives a `UniverseLayout`, frame
  state, visual settings and an `AudioFrame`.
- Spotify code produces a `galaxy-core::Library`; it never renders or owns UI state.
- The app crate owns threads, channels, OAuth token storage and playback routing.
- Tokens live only in `%APPDATA%\MusicGalaxy\session.json` (never in git, logs or the vault).

## Rendering pipeline (galaxy-render)

1. **Sky** full-screen pass: ray-direction gradient, milky band, palette-tinted
   fbm clouds; bass-reactive.
2. **Opaque bodies** instanced UV-sphere pass: procedural planet/moon/star shading,
   optional planet rings, fresnel atmospheres and rim light.
3. **Lines** depth-tested additive passes: instanced orbit circles and CPU-built
   constellation segments with soft glow.
4. **Star field** one instanced draw of 140k stars (quad billboards, varying size by
   magnitude, colour by temperature, twinkle by phase; shader-side visibility/LOD).
5. **Additive sprites**: galaxy nebulae, star glows, galaxy cores, selection rings
   and dust particles; instanced, depth-tested against opaque bodies.
6. **Bloom + post**: bright pass, separable blur at half/quarter resolution,
   composite with ACES tonemap, vignette, palette grade and optional film grain.
7. Output goes to a registered `Rgba8UnormSrgb` texture shown behind the egui UI.

Spatial work is done on the CPU per frame: the layout is already a parent-first
tree (O(n) positions), galaxy members are partitioned by galaxy, and the UI
performs LOD-driven label selection and screen-space picking.

## Audio reactivity

- Demo mode: a built-in generative ambient soundscape is synthesised on the audio
  device (or virtually when no device exists). The same PCM feeds a 2048-point FFT
  analyser that produces 32 log bands, RMS, bass/mid/treble and beat pulses.
- Spotify mode: Soloist plays audio on its own engine. The analyser falls back to a
  beat-phase "pulse sync" driven by tempo/energy metadata so visuals stay alive
  while Spotify plays; playback commands still go to Soloist.

## Spotify constraints (verified December 2026)

- OAuth: Authorization Code + PKCE, loopback redirect (`http://127.0.0.1:8888/callback`).
  Development-mode apps require the app owner to have Spotify Premium.
- Available for new dev-mode apps: current user's saved tracks/albums, own
  playlists and their `/items`, top artists/tracks, recently played, search
  (limit ≤ 10), single-item metadata, library save/remove via `PUT/DELETE /me/library`,
  playlist creation via `POST /me/playlists`, new playlist items via
  `POST /playlists/{id}/items`, and playback control on Premium.
- Not available to new apps: audio features, audio analysis, recommendations,
  related artists, batch fetches, browse/new releases, top tracks per artist,
  other users' playlists, and `popularity` / `followers` fields. Music Galaxy infers
  vibe coordinates from genre tags and listening signals and discovers similar
  music from metadata, neighbours and unexplored regions.
- Soloist: a separate Spotify Connect client available from Spotify for Developers.
  Music Galaxy connects to its local WebSocket API (`--ws 127.0.0.1:9090`) for
  play/pause/seek/volume/queue/shuffle/repeat and state events. The user's API key
  is typed into a masked field and passed at runtime only, as `--api-key` on the
  launched Soloist process command line (or the user starts Soloist and the app only
  connects over WebSocket). It is visible to local processes while Soloist runs and
  is never saved in settings or logs. Soloist builds expire after 90 days and must
  be updated by the user;
  the app links to Spotify's download page and does not redistribute Soloist.

## Threading

- UI + render loop on the main thread (wgpu submission is asynchronous to the GPU).
- Async workers own Spotify login/sync, Soloist WebSocket, cover-art fetch and
  optional Soloist process; they report through `std::sync::mpsc` channels.
- Audio callbacks only write samples and lock-free/shared state snapshots.

## Application layer (galaxy-app)

- `main.rs` parses the CLI, creates the eframe window with the wgpu backend and the
  brand icon, and runs one ordered update per frame:
  1. `ingest_bg` drains worker messages (login, sync progress, covers, devices,
     Soloist events, API results).
  2. `pre_frame` handles keyboard shortcuts and camera input (orbit, pan, zoom,
     free flight).
  3. `tick_playback` drains Soloist events, advances the local clock, updates the
     audio or playback-reactive frame, and runs debounced layout rebuilds and saves.
  4. `render_stage` uploads the current layout on change, renders the universe into
     an internal `Rgba8UnormSrgb` texture at `render_scale` of the window, and
     registers or updates that texture with `egui_wgpu::Renderer`.
  5. `draw_ui` paints the stage texture behind the egui chrome and panels, then
     processes viewport clicks against the same rectangles.
  6. Settings with `settings_dirty` are written atomically; screenshot mode captures
     the window after the scene has settled and closes.
- The right-hand panel is one scrollable glass area that switches between the
  universe overview, an object dossier and the five tool sections (Atlas, Frontier,
  Timeline, Library, Settings). All work in the panel calls the same playback and
  navigation methods as the 3D view.
- Sections and overlays are plain enums (`Section`, `Modal`, `CollectionTab`) so the
  whole shell state is serialisable-by-inspection and has no hidden routes.

### Screenshot and showcase mode

`--screenshot <path> --showcase <view>` starts the normal application against a
temporary data folder, prepares the demo observatory for the requested view on the
first frames, plays the default demo queue so the deck is live, and after 36 frames
asks the viewport for a screenshot. The captured `ColorImage` is saved as a PNG and
the app exits. This exercises the real renderer and UI without touching user data,
and it produced the images in `docs/screenshots/`.

## Data layout

```
%APPDATA%\MusicGalaxy\
  settings.json          AppSettings: visual settings, client id, redirect port,
                         Soloist endpoint/path/device, audio and hint toggles
  library.json           Cached Library: source, genres, artists, albums, tracks,
  library.backup.json    playlists, recent plays, monthly snapshots (one backup)
  session.json           Opaque OAuth session written only after sign-in
```

`MUSIC_GALAXY_DATA_DIR` overrides the root. The Soloist API key is never written to
any file. `--screenshot` forces a temporary root.

## Continuous integration and releases

- `.github/workflows/ci.yml` runs on `windows-latest` for pushes to `main` and pull
  requests: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace`, and a locked release build of `galaxy-app`.
- `.github/workflows/release.yml` runs on `v*` tags: tests, locked release build,
  `scripts/package-release.ps1` (exe, README, LICENSE, fonts licences, icon,
  architecture note, screenshot, SHA256SUMS.txt) and publishes a GitHub Release with
  the zip and checksum.
- Release profile: `opt-level = 3`, `lto = "thin"`, `codegen-units = 4`,
  `panic = "abort"`, `strip = true`. The release binary uses the Windows subsystem
  (no console window).
