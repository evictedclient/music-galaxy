# Components

| Crate | Status | Main entry points | Notes |
| --- | --- | --- | --- |
| `galaxy-core` | built | `demo::demo_library`, `UniverseLayout::build`, `build_discovery`, `build_constellations`, `search_library`, `OrbitCamera` | 38 unit tests pass |
| `galaxy-generator` | in progress | procedural universe data | owned by generator workstream |
| `galaxy-audio` | in progress | `Analyzer`, demo synth, reactive frame | owned by audio workstream |
| `galaxy-spotify` | in progress | PKCE auth, Web API, sync, Soloist WS | owned by Spotify workstream |
| `galaxy-persistence` | in progress | atomic JSON store | owned by persistence workstream |
| `galaxy-render` | in progress | `UniverseRenderer` | main workstream |
| `galaxy-app` | in progress | `music-galaxy` binary | main workstream |

## Shared interface contracts

- `galaxy-core::Library` is the single music model. Spotify sync returns one; the app
  swaps it in and rebuilds layout, discovery and constellations.
- `galaxy-core::UniverseLayout::positions_at(time)` resolves every node position in
  parent-first order. The renderer, labels, picking and constellations all use it.
- `VisualSettings` (in `galaxy-core::settings`) drives layout, palette, colour mode,
  effects and camera pace. `PaletteId` selects the UI + space palette.
- Audio feeds visuals as `galaxy_audio::AudioFrame { bands: [f32; 32], rms, bass, mid,
  treble, beat, onset, bpm }`.
- Playback is routed through `galaxy_spotify` Soloist when connected, otherwise
  Web API playback, otherwise the demo soundscape in demo mode.
