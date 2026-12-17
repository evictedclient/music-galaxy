# Music Galaxy — Progress

## 2026-12-17

- [x] Desktop UI and orchestration (`galaxy-app`): eframe/egui shell, 3D stage texture, custom title bar, rail, playback deck, queue, search palette, modals (Spotify connect, Soloist, create playlist, add to playlist), toasts, resize handles and keyboard shortcuts.
- [x] Right-hand observatory panel: universe overview, object dossier, Atlas, Frontier, Timeline with scrubbable monthly chart, Library (favourites, playlists, constellations, recent) and Settings (palette, atmosphere, light, camera, sound, account, data).
- [x] wgpu renderer (`galaxy-render`) integrated: 9 WGSL shaders, HDR bloom + ACES tonemap + grain, constellation link overlay, output texture registered in egui and refreshed on resize, `--screenshot` mode that captures the real window.
- [x] Brand assets (`assets/brand/icon.png`, `icon.ico`, `logo.svg`), window icon, MIT `LICENSE`, README with screenshots, docs, CI and release workflows, packaging script.
- [x] Clippy clean across the workspace with `-D warnings`; formatting normalised with `cargo fmt`.
- [x] First Windows release `v0.1.0` built, packaged and published.

### Verification log

- `cargo fmt --all -- --check`: pass.
- `cargo clippy --workspace --all-targets -- -D warnings`: pass.
- `cargo test --workspace`: 133 passed, 0 failed (galaxy-core 38, galaxy-generator 8, galaxy-audio 18, galaxy-spotify 44, galaxy-persistence 11, galaxy-render 4).
- `cargo build --release -p galaxy-app --locked`: pass.
- `music-galaxy.exe --screenshot ... --showcase <view>`: universe, galaxy, system, planet, atlas, discovery, frontier, timeline, collection, settings, search, queue, constellation, connect, soloist, create-playlist rendered at 1440×900 and reviewed.

## 2026-12-16

- [x] Verify Spotify Web API / Soloist capabilities and limits (docs in `docs/ARCHITECTURE.md`).
- [x] Establish Rust workspace, crate boundaries and shared interfaces.
- [x] Build `galaxy-core`: 15-galaxy genre taxonomy, vibe distance, 420-track demo observatory, semantic layout in three styles, constellations, discovery, search, monthly taste history, camera math, palettes and settings (38 tests).
- [x] Procedural generator crate (8 tests).
- [x] Audio analyser + demo soundscape crate (18 tests).
- [x] Spotify auth / sync / Soloist crate (42 tests).
- [x] Persistence crate (11 tests).
- [x] wgpu renderer crate (4 tests + preview example).

### Verification log

- `cargo test -p galaxy-core`: 38 passed, 0 failed.
