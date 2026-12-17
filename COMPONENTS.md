# Components

| Crate | Status | Main entry points | Notes |
| --- | --- | --- | --- |
| `galaxy-core` | built | `demo::demo_library`, `UniverseLayout::build`, `build_discovery`, `build_constellations`, `search_library`, `OrbitCamera` | 38 unit tests |
| `galaxy-generator` | built | `starfield`, `galaxy_dust`, `nebula_cloud`, `surface_parameters`, `ring_system` | 8 unit tests; deterministic, pure data |
| `galaxy-audio` | built | `Analyzer`, `DemoAudioEngine`, `reactive_frame_from_playback` | 18 unit tests; real FFT on the demo soundscape |
| `galaxy-spotify` | built | `login_interactive`, `refresh_access_token`, `SpotifyApi`, `sync_library`, `SoloistClient`, `start_soloist_process` | 44 unit tests; PKCE + 2026 endpoints + Soloist WS protocol |
| `galaxy-persistence` | built | `Store::{discover, load_settings, save_settings, load_library, save_library, load_session_json, save_session_json, clear_session}` | 11 unit tests; atomic writes, backup rotation, opaque session |
| `galaxy-render` | built | `UniverseRenderer::{new, prepare_scene, render_to_texture, output_view, output_generation}` | 4 unit tests; 9 WGSL shaders + headless `preview` example |
| `galaxy-app` | built | binary `music-galaxy` (`src/main.rs`, `app.rs`, `playback.rs`, `theme.rs`, `ui.rs`, `ui_panels.rs`) | drives UI, renderer, workers, CLI and screenshot mode |

## App modules (`crates/galaxy-app/src`)

| File | Role |
| --- | --- |
| `main.rs` | CLI (`--screenshot`, `--showcase`, `--version`, `--help`), eframe/wgpu startup, window icon, frame loop: world tick → 3D stage → UI → persistence → screenshot capture |
| `app.rs` | `MusicGalaxyApp` state, UI state enums (`Section`, `Modal`, `CollectionTab`), picking, camera goals, free-flight/cinematic/tour logic, showcase preparation for screenshots |
| `playback.rs` | Background workers over `mpsc` (login, refresh, sync, devices, remote search, covers, Soloist connect/launch, API play/pause/seek/save/queue/playlist), message handling, playback clock, queue, favourites, playlist build, constellation toggling |
| `theme.rs` | Bundled fonts (Barlow, Instrument Serif), palette-derived `Theme`, hand-drawn `Icon` set and painter helpers, shared widgets (buttons, pills, toggles, sliders, text fields) |
| `ui.rs` | Stage texture, LOD labels, hover card, custom title bar with breadcrumbs, navigation rail, playback deck, queue, hints, search palette, modals, toasts, resize handles, input handling |
| `ui_panels.rs` | Right observatory panel: universe overview, object dossier (galaxy / artist / album / track), Atlas, Frontier, Timeline, Library tabs, Settings |

## Shared interface contracts

- `galaxy-core::Library` is the single music model. Spotify sync returns one; the app swaps it in and rebuilds layout, discovery and constellations.
- `galaxy-core::UniverseLayout::positions_at(time)` resolves every node position in parent-first order. The renderer, labels, picking and constellations all use it.
- `VisualSettings` (in `galaxy-core::settings`) drives layout, palette, colour mode, effects and camera pace. `PaletteId` selects the UI + space palette.
- Audio feeds visuals as `galaxy_audio::AudioFrame { bands: [f32; 32], rms, bass, mid, treble, beat, onset, bpm }`.
- Playback is routed through `galaxy_spotify` Soloist when connected, otherwise Web API playback, otherwise the demo soundscape in demo mode.
- `galaxy_render::SceneInput` is the only renderer input: layout, visual settings, camera frame, time, audio frame, selected/hovered node, constellation lines and target size. Output is an `Rgba8UnormSrgb` texture registered with egui as a native texture.
