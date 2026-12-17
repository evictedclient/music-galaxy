//! Headless visual preview for the wgpu renderer. Renders three PNG frames into
//! an output folder so the look can be inspected without starting the full app.
//!
//! Usage: cargo run -p galaxy-render --example preview -- <output-dir>

use std::path::PathBuf;

use galaxy_audio::AudioFrame;
use galaxy_core::camera::OrbitCamera;
use galaxy_core::demo::demo_library;
use galaxy_core::settings::VisualSettings;
use galaxy_core::UniverseLayout;
use galaxy_render::{create_headless_device, SceneInput, UniverseRenderer};
use glam::Vec3;

fn main() {
    let out_dir = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("music-galaxy-preview"));
    std::fs::create_dir_all(&out_dir).expect("create preview folder");

    let lib = demo_library(1_797_000_000);
    let settings = VisualSettings::default();
    let layout = UniverseLayout::build(&lib, &settings, None);
    let (device, queue) = create_headless_device().expect("headless wgpu device");
    let mut renderer = UniverseRenderer::new(&device, &queue);
    renderer.prepare_scene(&layout);
    println!(
        "prepared: stars={} nebulae={} dust={}",
        renderer.star_count(),
        renderer.nebula_count(),
        renderer.dust_count()
    );

    let time = 18.0f32;
    let positions = layout.positions_at(time);
    let mut audio = AudioFrame::silence();
    audio.rms = 0.55;
    audio.bass = 0.78;
    audio.mid = 0.5;
    audio.treble = 0.42;
    audio.beat = 0.72;
    audio.onset = 0.4;
    for (i, b) in audio.bands.iter_mut().enumerate() {
        *b = (0.35 + 0.5 * ((i as f32 * 0.37).sin() * 0.5 + 0.5)).clamp(0.0, 1.0);
    }

    let size = [1600u32, 900u32];
    let aspect = size[0] as f32 / size[1] as f32;

    // --- 1. Universe overview ---
    let mut cam = OrbitCamera {
        target: layout.center + Vec3::new(0.0, 4.0, 0.0),
        distance: (layout.extent * 1.32).clamp(340.0, 900.0),
        yaw: 0.58,
        pitch: 0.44,
        ..Default::default()
    };
    let target = cam.target;
    let frame = cam.frame(aspect);
    let _ = target;
    let mut out = out_dir.join("universe.png");
    let input = SceneInput {
        layout: &layout,
        settings: &settings,
        camera: frame,
        time,
        audio: &audio,
        selected: None,
        hovered: None,
        constellation_lines: &[],
        target_size: size,
    };
    renderer
        .render_and_save_png(&device, &queue, &input, &out)
        .expect("render universe");
    println!("wrote {}", out.display());

    // --- 2. Artist system ---
    let artist_idx = layout
        .artists()
        .find(|(_, n)| n.child_count >= 20)
        .or_else(|| layout.artists().next())
        .map(|(i, _)| i)
        .expect("artist node");
    let artist_node = &layout.nodes[artist_idx];
    let artist_pos = positions[artist_idx];
    let sys_extent = artist_node.radius;
    cam = OrbitCamera {
        target: artist_pos,
        distance: sys_extent * 2.35,
        yaw: 0.9,
        pitch: 0.46,
        ..Default::default()
    };
    let frame = cam.frame(aspect);
    out = out_dir.join("system.png");
    let input = SceneInput {
        layout: &layout,
        settings: &settings,
        camera: frame,
        time,
        audio: &audio,
        selected: Some(artist_idx),
        hovered: None,
        constellation_lines: &[],
        target_size: size,
    };
    renderer
        .render_and_save_png(&device, &queue, &input, &out)
        .expect("render system");
    println!("wrote {} ({})", out.display(), artist_node.label);

    // --- 3. Album planet close-up ---
    let album_idx = layout
        .albums()
        .find(|(_, n)| n.parent == Some(artist_idx))
        .map(|(i, _)| i)
        .expect("album of artist");
    let album_node = &layout.nodes[album_idx];
    let album_pos = positions[album_idx];
    cam = OrbitCamera {
        target: album_pos,
        distance: album_node.radius * 6.4,
        yaw: 2.1,
        pitch: 0.28,
        ..Default::default()
    };
    let frame = cam.frame(aspect);
    out = out_dir.join("planet.png");
    let input = SceneInput {
        layout: &layout,
        settings: &settings,
        camera: frame,
        time,
        audio: &audio,
        selected: Some(album_idx),
        hovered: None,
        constellation_lines: &[],
        target_size: size,
    };
    renderer
        .render_and_save_png(&device, &queue, &input, &out)
        .expect("render planet");
    println!("wrote {} ({})", out.display(), album_node.label);
}
