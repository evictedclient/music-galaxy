//! Music Galaxy desktop entry point.
//!
//! Starts the eframe/wgpu window, drives the 3D universe renderer into an egui
//! texture, and supports a deterministic `--screenshot` mode that renders one
//! frame to a PNG and exits (used for visual checks and documentation).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod playback;
mod theme;
mod ui;
mod ui_panels;

use std::path::PathBuf;

use eframe::egui;
use galaxy_core::constellations::constellation_segments;
use galaxy_render::{ConstellationLine, SceneInput, UniverseRenderer};

use crate::app::{AppCli, MusicGalaxyApp};

const APP_TITLE: &str = "Music Galaxy";
const SCREENSHOT_SETTLE_FRAMES: u64 = 36;

fn print_help() {
    println!(
        "Music Galaxy {}\n\n\
         USAGE:\n    music-galaxy [OPTIONS]\n\n\
         OPTIONS:\n    \
         --screenshot <PATH>   Render one frame to a PNG file and exit\n    \
         --showcase <NAME>     Starting view for screenshots: universe, galaxy, system,\n                          \
                               planet, discovery, timeline, collection, atlas, settings,\n                          \
                               search, queue, connect, soloist, constellation, create-playlist,\n                          \
                               frontier\n    \
         -V, --version         Print the version\n    \
         -h, --help            Print this help\n\n\
         ENVIRONMENT:\n    \
         MUSIC_GALAXY_DATA_DIR  Override the local data folder\n",
        env!("CARGO_PKG_VERSION")
    );
}

fn parse_cli() -> AppCli {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut cli = AppCli {
        screenshot: None,
        showcase: "universe".into(),
    };
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-V" | "--version" => {
                println!("Music Galaxy {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0);
            }
            "-h" | "--help" => {
                print_help();
                std::process::exit(0);
            }
            "--screenshot" => match args.get(i + 1) {
                Some(path) => {
                    cli.screenshot = Some(PathBuf::from(path));
                    i += 1;
                }
                None => {
                    eprintln!("--screenshot needs an output path");
                    std::process::exit(2);
                }
            },
            "--showcase" => match args.get(i + 1) {
                Some(name) => {
                    cli.showcase = name.to_ascii_lowercase();
                    i += 1;
                }
                None => {
                    eprintln!("--showcase needs a view name");
                    std::process::exit(2);
                }
            },
            other => {
                eprintln!("Unknown argument: {other} (try --help)");
                std::process::exit(2);
            }
        }
        i += 1;
    }
    cli
}

fn load_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!("../../../assets/brand/icon.png");
    let image = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (width, height) = image.dimensions();
    Some(egui::IconData {
        rgba: image.into_raw(),
        width,
        height,
    })
}

fn main() -> eframe::Result<()> {
    let cli = parse_cli();
    if let Some(path) = &cli.screenshot {
        // Screenshot mode must never touch the user's real library or tokens.
        if std::env::var_os(galaxy_persistence::DATA_DIR_ENV).is_none() {
            let dir = std::env::temp_dir().join("music-galaxy-screenshot-data");
            std::env::set_var(galaxy_persistence::DATA_DIR_ENV, dir);
        }
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = std::fs::create_dir_all(parent);
            }
        }
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_decorations(false)
        .with_resizable(true)
        .with_inner_size([1440.0, 900.0])
        .with_min_inner_size([1120.0, 700.0])
        .with_title(APP_TITLE)
        .with_app_id("music.galaxy.observatory");
    if let Some(icon) = load_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Wgpu,
        vsync: true,
        centered: true,
        ..Default::default()
    };

    eframe::run_native(
        APP_TITLE,
        options,
        Box::new(move |cc| Ok(Box::new(MusicGalaxyApp::new(cc, cli)))),
    )
}

impl eframe::App for MusicGalaxyApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let dt = (self.last_frame.elapsed().as_secs_f32()).clamp(0.0, 0.1);
        self.last_frame = std::time::Instant::now();
        self.time += dt;
        self.frames = self.frames.wrapping_add(1);
        ctx.request_repaint();

        self.ingest_bg(ctx);
        self.pre_frame(ctx, dt);

        // Let the window settle before preparing a scripted showcase view.
        if !self.ready && self.frames >= 3 {
            self.showcase_prepare();
            if self.screenshot.is_some() && self.player.current_track.is_none() {
                self.play_default(ctx);
            }
            self.ready = true;
        }

        self.tick_playback(dt, ctx);
        self.tick_tour(dt);
        self.tick_camera(dt);

        // ---------- 3D stage ----------
        if self.renderer.is_none() {
            if let Some(rs) = frame.wgpu_render_state() {
                self.renderer = Some(UniverseRenderer::new(&rs.device, &rs.queue));
            }
        }
        self.render_stage(ctx, frame);

        self.draw_ui(ctx);

        // ---------- persistence ----------
        if self.settings_dirty {
            self.settings_dirty = false;
            let _ = self.store.save_settings(&self.settings);
        }
        if let Some(at) = self.pending_save_at {
            if std::time::Instant::now() >= at {
                self.pending_save_at = None;
                self.save_library_now(ctx);
            }
        }

        // ---------- one-frame screenshot mode ----------
        if self.screenshot.is_some() && self.ready {
            self.screenshot_tick(ctx);
        }
    }

    fn on_exit(&mut self) {
        if self.screenshot.is_none() {
            let _ = self.store.save_settings(&self.settings);
            if self.spotify_lib.is_some() {
                let _ = self.store.save_library(&self.library);
            }
        }
        if let Some(proc) = self.soloist.process.as_mut() {
            proc.stop();
        }
    }
}

impl MusicGalaxyApp {
    fn render_stage(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let Some(rs) = frame.wgpu_render_state().cloned() else {
            return;
        };
        if self.renderer.is_none() {
            return;
        }
        if self.prepared_epoch != self.layout_epoch {
            let Self {
                renderer, layout, ..
            } = &mut *self;
            if let Some(r) = renderer.as_mut() {
                r.prepare_scene(layout);
            }
            self.prepared_epoch = self.layout_epoch;
        }

        let screen = ctx.screen_rect();
        let ppp = ctx.pixels_per_point();
        let scale = self.settings.visual.render_scale.clamp(0.6, 1.0);
        let tw = ((screen.width() * ppp * scale).round() as u32).clamp(64, 3840);
        let th = ((screen.height() * ppp * scale).round() as u32).clamp(64, 2160);
        let target_size = [tw, th];
        let camera = self.camera.frame(tw as f32 / th as f32);

        // Constellation figure for the active playlist / north stars / period.
        let mut lines: Vec<ConstellationLine> = Vec::new();
        if self.settings.visual.constellations {
            if let Some(cid) = &self.active_constellation {
                if let Some(c) = self.constellations.iter().find(|c| &c.id == cid) {
                    let positions = self.layout.positions_at(self.time);
                    let color = [
                        c.color[0] as f32 / 255.0,
                        c.color[1] as f32 / 255.0,
                        c.color[2] as f32 / 255.0,
                    ];
                    for (a, b) in constellation_segments(&self.layout, c, &positions) {
                        lines.push(ConstellationLine { a, b, color });
                    }
                }
            }
        }

        let selected = self.selected_index();
        let hovered = self.hovered;
        let time = self.time;
        let Self {
            renderer,
            layout,
            settings,
            audio,
            egui_tex,
            egui_tex_gen,
            ..
        } = &mut *self;
        let Some(renderer) = renderer.as_mut() else {
            return;
        };
        let input = SceneInput {
            layout,
            settings: &settings.visual,
            camera,
            time,
            audio,
            selected,
            hovered,
            constellation_lines: &lines,
            target_size,
        };
        renderer.render_to_texture(&rs.device, &rs.queue, &input);

        // Publish the fresh output texture to egui (re-register on resize).
        if let Some(view) = renderer.output_view() {
            let generation = renderer.output_generation();
            let mut egui_renderer = rs.renderer.write();
            match *egui_tex {
                Some(id) if *egui_tex_gen == generation => {
                    egui_renderer.update_egui_texture_from_wgpu_texture(
                        &rs.device,
                        view,
                        wgpu::FilterMode::Linear,
                        id,
                    );
                }
                _ => {
                    if let Some(old) = *egui_tex {
                        egui_renderer.free_texture(&old);
                    }
                    let id = egui_renderer.register_native_texture(
                        &rs.device,
                        view,
                        wgpu::FilterMode::Linear,
                    );
                    *egui_tex = Some(id);
                    *egui_tex_gen = generation;
                }
            }
        }
    }

    fn screenshot_tick(&mut self, ctx: &egui::Context) {
        let Some(path) = self.screenshot.clone() else {
            return;
        };
        // Catch the captured frame first.
        let shot = ctx.input(|i| {
            i.events.iter().find_map(|ev| match ev {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(image) = shot {
            let (w, h) = (image.size[0] as u32, image.size[1] as u32);
            let saved = image::save_buffer(&path, image.as_raw(), w, h, image::ColorType::Rgba8);
            match saved {
                Ok(()) => eprintln!("screenshot saved: {} ({w}x{h})", path.display()),
                Err(err) => eprintln!("screenshot failed: {err}"),
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if !self.screenshot_requested && self.frames >= SCREENSHOT_SETTLE_FRAMES {
            self.screenshot_requested = true;
            self.screenshot_frames = 0;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        } else if self.screenshot_requested {
            self.screenshot_frames += 1;
            if self.screenshot_frames > 600 {
                eprintln!("screenshot failed: timed out waiting for the frame capture");
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}
