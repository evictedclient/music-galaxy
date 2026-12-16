# Music Galaxy — Progress

## 2026-12-16

- [x] Verify Spotify Web API / Soloist capabilities and limits (docs in `docs/ARCHITECTURE.md`).
- [x] Establish Rust workspace, crate boundaries and shared interfaces.
- [x] Build `galaxy-core`: 15-galaxy genre taxonomy, vibe distance, 420-track demo
      observatory, semantic layout in three styles, constellations, discovery,
      search, monthly taste history, camera math, palettes and settings.
- [ ] Procedural generator crate (workstream).
- [ ] Audio analyser + demo soundscape crate (workstream).
- [ ] Spotify auth / sync / Soloist crate (workstream).
- [ ] Persistence crate (workstream).
- [ ] wgpu renderer.
- [ ] Desktop UI + orchestration.
- [ ] CI, Windows release workflow and first tagged release.
- [ ] Visual review, audit fixes and final docs/vault updates.

### Verification log

- `cargo test -p galaxy-core`: 38 passed, 0 failed.
