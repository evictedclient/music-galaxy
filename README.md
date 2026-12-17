<p align="center">
  <img src="assets/brand/icon.png" width="112" alt="Music Galaxy icon" />
</p>

<h1 align="center">Music Galaxy</h1>

<p align="center">
  An observatory for your Spotify library. Genres become galaxies, artists become
  star systems, albums become planets, and songs become moons. Fly through your
  listening history in 3D.
</p>

Music Galaxy is a native Windows desktop app written in Rust. It renders your
library as one continuous, music-reactive universe on the GPU (`wgpu`), wrapped in
an instrument-style interface (`egui` / `eframe`). It syncs your library through
the Spotify Web API (Authorization Code with PKCE) and plays music through
[Spotify Soloist](https://developer.spotify.com/) or Web API playback control.

![Music Galaxy — the universe view](docs/screenshots/universe.jpg)

| Artist system | Album close-up |
| --- | --- |
| ![Artist system](docs/screenshots/system.jpg) | ![Album planet](docs/screenshots/planet.jpg) |
| **Listening timeline** | **Frontier (discovery)** |
| ![Timeline](docs/screenshots/timeline.jpg) | ![Frontier](docs/screenshots/discovery.jpg) |
| **Library** | **Settings** |
| ![Library](docs/screenshots/collection.jpg) | ![Settings](docs/screenshots/settings.jpg) |

## What it does

| Music object | Celestial object | How it is placed |
| --- | --- | --- |
| Genre family | Galaxy | Mood coordinates (energy, valence, organic, density) with soft repulsion |
| Artist | Star system | On semantic spiral arms, concentric rings or a mood drift field inside its galaxy |
| Album | Planet | Orbits its artist star; size follows popularity and listening weight |
| Track | Moon | Orbits its album; size, colour and glow follow vibe, plays and favourites |
| Playlist, top artists, month | Constellation | Lines of light joined across the sky |

- **Live 3D universe** — instanced star field, procedural planets with atmospheres and rings, nebulae, dust, orbit lines, HDR bloom and film grain. It reacts to audio and to play/pause state.
- **Explore** — click any body for a dossier (coordinates, stats, top stars, track list, similar orbits). Double-click to play. Search with `Ctrl+K` / `/`.
- **Camera** — orbit, pan and zoom; free flight (`F`); cinematic mode (`C`) and a guided tour (`T`) with curated stops.
- **Discovery ("Frontier")** — nearby moons (similar tracks), neighbouring stars (similar artists) and uncharted arms (low-share galaxies with high affinity), each with a plain-language reason. Built from metadata and listening signals, so it works without Spotify's removed recommendation endpoints.
- **Timeline** — a stacked monthly share chart of your galaxies. Click a month (or a column) to rebuild the whole sky for that listening era; play the month's headline tracks.
- **Library** — favourites, playlists (local or synced from Spotify), traced constellations and recent plays. Create playlists from the selected object, favourites, the queue or your top tracks; add tracks to any playlist.
- **Atlas** — counts, totals, galaxy share bars, brightest stars and map notes.
- **Playback deck** — play/pause, seek, previous/next, shuffle, repeat, volume, queue editor, favourites. Demo mode plays a built-in generative soundscape; Spotify Playlists and Constellations. Soloist mode plays through Spotify on your PC.
- **Customisation** — four palettes (Observatory, Aurora, Ember, Celadon), colour-by-feeling or colour-by-genre, three layout styles, label density, spacing, nebula, glow, bloom, star density, render scale, camera sensitivity, cinema pace, reactivity, ambient soundscape and control hints. Settings save automatically.
- **Offline first** — first launch opens with a 420-track demo observatory so every feature works without an account. Your Spotify library is cached locally and loads on the next start without a network call.

## Download and run

1. Download `music-galaxy-v0.1.0-windows-x64.zip` from the [Releases page](https://github.com/evictedclient/music-galaxy/releases).
2. Unzip it anywhere and run `music-galaxy.exe`. Windows 10 or 11 (x64) and a DirectX 12 / Vulkan capable GPU are required.
3. On first start you are in the **demo observatory**. Press **Play the observatory** in the right panel or the play button in the bottom deck to start the built-in soundscape.

The release zip is not code-signed, so Windows SmartScreen may ask for confirmation the first time.

### Controls

| Input | Action |
| --- | --- |
| Left-drag | Orbit the camera |
| Shift + left-drag / right-drag / middle-drag | Pan across the map |
| Scroll wheel | Zoom toward or away from a body |
| Click a body or label | Select it and open its dossier |
| Double-click a body | Fly to it and play it |
| `Ctrl+K` or `/` | Open search |
| `Space` | Play / pause |
| `F` | Toggle free flight (`WASD` or arrow keys move, `Q`/`E` down/up, `Shift` boost) |
| `C` | Toggle cinematic mode |
| `T` | Start / stop the guided tour |
| `Esc` | Close overlay, clear selection or return to the universe |

## Connect Spotify

Music Galaxy uses Spotify's Authorization Code flow with PKCE and a loopback
redirect. No client secret is stored or needed.

1. Open the [Spotify Developer Dashboard](https://developer.spotify.com/dashboard) and create an app (free).
2. In the app settings, add this **Redirect URI**: `http://127.0.0.1:8888/callback` (the port must match the Redirect port field in the app if you change it).
3. Under **User Management**, add the Spotify account you will sign in with. Development-mode apps allow up to 5 listed accounts, and the app owner needs Spotify Premium.
4. In Music Galaxy open **Settings → Connect Spotify** (or click the source chip in the title bar). Paste your app's **Client ID**, then click **Connect with Spotify**. Your browser opens the Spotify consent page; after you approve, the tab shows a confirmation and you can return to the app.
5. Click **Sync** in the title bar. The app fetches your saved tracks, albums, playlists (with items), top artists/tracks and recently played items, then rebuilds the universe and the timeline.

**What a development-mode app can use (2026):** your saved tracks and albums, your own playlists and their items, top artists/tracks, recently played, search, single-item metadata, library save/remove, playlist creation and adding items, and playback control on Premium.

**What it cannot use:** audio features, audio analysis, recommendations, related artists, batch endpoints, browse/new releases, per-artist top tracks, other users' playlists, and the `popularity` / `followers` fields. Music Galaxy works without them: vibe coordinates are inferred from genre tags and listening history, and discovery is computed locally.

**Playback routes**

- **Demo observatory** — built-in generative soundscape and a sample library. Always available.
- **Spotify Web API** — with a signed-in session, playing a track sends it to an active Spotify device and the deck controls pause, seek, queue and library saves. Requires Premium. If nothing plays, open Spotify on a phone or desktop to make it the active device.
- **Spotify Soloist** — recommended for the full experience. Soloist is a separate desktop Spotify Connect player from Spotify for Developers with a local WebSocket API. Open **Settings → Soloist playback** (or the Soloist button in the title bar):
  1. Download Soloist and get an API key from the links in the dialog.
  2. Either start Soloist yourself (default WebSocket `ws://127.0.0.1:9090`), then click **Connect to running Soloist**.
  3. Or enter the path to `soloist.exe`, a device name and your API key, then click **Launch & connect**. Music Galaxy starts Soloist with `--device-name`, `--ws` and `--api-key` on its command line.
  The API key is kept in memory for that launch only and is never saved to disk or logs. While Soloist runs, local processes can see the key as a command-line argument, as with any desktop app that starts a child process. Soloist builds expire after 90 days and are not bundled with Music Galaxy.

## Your data and privacy

| Path | Contents |
| --- | --- |
| `%APPDATA%\MusicGalaxy\settings.json` | Visual, camera and account preferences (never tokens) |
| `%APPDATA%\MusicGalaxy\library.json` | Cached library, playlists and monthly snapshots (one backup kept as `library.backup.json`) |
| `%APPDATA%\MusicGalaxy\session.json` | Spotify OAuth tokens, written only after sign-in and cleared on sign-out |

- Set `MUSIC_GALAXY_DATA_DIR` to use a different data folder (portable installs, testing).
- Music Galaxy sends no telemetry. Network requests go only to Spotify accounts/API endpoints, Spotify CDNs for cover art, and GitHub if you click a documentation link.
- All writes are atomic (temp file + rename). The cached library is sanitised on load, and a damaged cache falls back to its backup or the demo observatory.

## Command line

```text
music-galaxy [OPTIONS]

  --screenshot <PATH>   Render one frame to a PNG file and exit (uses a temporary
                        data folder, never touches your library or tokens)
  --showcase <NAME>     View for screenshots: universe, galaxy, system, planet,
                        discovery, frontier, timeline, collection, atlas, settings,
                        search, queue, connect, soloist, constellation, create-playlist
  -V, --version         Print the version
  -h, --help            Print help
```

`--screenshot` drives the full application (wgpu renderer, UI, demo library, playback state) for 36 frames, captures the real window contents and exits. The images in `docs/screenshots/` were produced with it.

## Build from source

Requirements: Rust 1.87 or newer (stable), Git, Windows 10/11 x64 with DirectX 12 or Vulkan drivers.

```powershell
cargo run --release -p galaxy-app          # build and start Music Galaxy
cargo test --workspace                     # 133 unit tests
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
cargo build --release -p galaxy-app --locked
./scripts/package-release.ps1 -Version v0.1.0   # dist/music-galaxy-v0.1.0-windows-x64.zip + SHA256SUMS.txt
```

Headless renderer preview (writes `universe.png`, `system.png`, `planet.png`):

```powershell
cargo run -p galaxy-render --example preview -- "$env:TEMP\music-galaxy-preview"
```

Continuous integration (`.github/workflows/ci.yml`) runs formatting, Clippy with `-D warnings`, the workspace tests and a release build on `windows-latest` for every push and pull request. Pushing a `v*` tag runs `.github/workflows/release.yml`, which tests, builds, packages and attaches the zip and checksum to a GitHub Release.

## Project layout

| Crate | Responsibility |
| --- | --- |
| `galaxy-core` | Domain model, genre taxonomy and vibe space, demo observatory, discovery, search, semantic layout, constellations, monthly history, camera math, palettes and settings |
| `galaxy-generator` | Deterministic procedural star field, galaxy dust, nebula puffs, planet surface parameters and rings |
| `galaxy-audio` | Real-time FFT spectrum analyser, beat/onset detection, generative demo soundscape and playback-driven reactive frames |
| `galaxy-spotify` | PKCE OAuth with loopback listener, token refresh, Web API client, sync to `Library`, Soloist WebSocket client and process launcher |
| `galaxy-persistence` | Atomic JSON store for settings, library cache with backup rotation and opaque session storage |
| `galaxy-render` | wgpu 24 renderer: sky pass, instanced stars and bodies, rings, orbits, constellation links, additive sprites, HDR bloom, ACES tonemap and grain |
| `galaxy-app` | The `music-galaxy` binary: eframe/egui interface, orchestrator, background workers, playback routing and screenshot mode |

More detail: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), [COMPONENTS.md](COMPONENTS.md), [PROGRESS.md](PROGRESS.md).

## Verification status

- Automated: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` (133 tests) and `cargo build --release -p galaxy-app --locked` pass locally on Windows.
- Visual: every main view and modal was rendered in screenshot mode and reviewed during development.
- Not verified live: real Spotify sign-in, library sync, Web API playback and Soloist playback were not exercised end-to-end because no Spotify client credentials or Soloist key were available. Those paths are covered by unit tests, compile-time checks and the protocol documentation, but treat the first live run as a test.

## Credits and licence

- Code: [MIT](LICENSE).
- Bundled fonts: Barlow (SIL Open Font License 1.1) and Instrument Serif (SIL Open Font License 1.1); licence texts are in `assets/fonts/`.
- Spotify, Spotify Soloist and the Spotify logo are trademarks of Spotify AB. Music Galaxy is an independent project and is not affiliated with or endorsed by Spotify.
