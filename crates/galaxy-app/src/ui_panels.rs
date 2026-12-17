//! Right-hand observatory panel: object dossier, atlas, frontier (discovery),
//! listening timeline, library collections and settings.

use std::collections::HashMap;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Frame, Id, Layout, Margin, Order, Pos2, Rect,
    RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2,
};
use galaxy_core::genres::genre_color;
use galaxy_core::layout::{album_node_id, artist_node_id, galaxy_node_id, track_node_id};
use galaxy_core::palette::{palette, palette_ids};
use galaxy_core::settings::{ColorMode, LabelDensity, LayoutStyle, VisualSettings};
use galaxy_core::{DiscoveryItem, DiscoveryKind, NodeKind, PlaylistOrigin};
use galaxy_spotify::SOLOIST_DOWNLOAD_URL;

use crate::app::{CollectionTab, Modal, MusicGalaxyApp, Section};
use crate::theme::{
    self, medium, paint_icon, paint_kind_glyph, rgb3_to_color, sans, section_label, semibold,
    serif, serif_italic, slider_row, small_button, text_button, toggle_row, Icon, Theme,
};
use crate::ui::{format_time, paint_procedural_cover, short};

const GITHUB_URL: &str = "https://github.com/evictedclient/music-galaxy";

#[derive(Clone, Copy)]
enum RowSub {
    ArtistAlbum,
    ArtistOnly,
    TrackMeta,
    Relative(i64),
}

// ===========================================================================
// Small painted helpers
// ===========================================================================

fn panel_heading(ui: &mut Ui, t: &Theme, kicker: &str, title: &str, blurb: &str) {
    section_label(ui, t, kicker);
    ui.add_space(1.0);
    ui.label(RichText::new(title).font(serif(27.0)).color(t.ink));
    if !blurb.is_empty() {
        ui.add_space(-4.0);
        ui.label(RichText::new(blurb).font(sans(12.0)).color(t.muted));
    }
    ui.add_space(2.0);
}

fn choice_chip(ui: &mut Ui, t: &Theme, label: &str, selected: bool) -> egui::Response {
    let fg = if selected { t.on_accent } else { t.ink_soft };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), semibold(11.5), fg);
    let size = Vec2::new(galley.size().x + 22.0, 28.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let bg = if selected {
        t.accent
    } else if resp.hovered() {
        t.alpha(t.bg_raised, 245)
    } else {
        t.alpha(t.bg_raised, 170)
    };
    ui.painter().rect_filled(rect, CornerRadius::same(99), bg);
    if !selected {
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(99),
            Stroke::new(1.0_f32, t.line_soft),
            StrokeKind::Inside,
        );
    }
    let pos = rect.center() - galley.size() * 0.5;
    ui.painter().galley(pos, galley, fg);
    resp
}

fn stat_pair(ui: &mut Ui, t: &Theme, a: (&str, &str), b: (&str, &str)) {
    let total = ui.available_width();
    let gap = 8.0;
    let w = ((total - gap) * 0.5).max(60.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(gap, 0.0);
        for (value, label) in [a, b] {
            Frame::new()
                .fill(t.alpha(t.bg_raised, 120))
                .stroke(Stroke::new(1.0_f32, t.line_soft))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_width(w - 20.0);
                    ui.set_min_height(50.0);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(RichText::new(value).font(serif(22.0)).color(t.ink));
                    ui.label(
                        RichText::new(label.to_uppercase())
                            .font(semibold(9.0))
                            .color(t.muted),
                    );
                });
        }
    });
}

fn link_row(
    ui: &mut Ui,
    t: &Theme,
    title: &str,
    subtitle: &str,
    color: Color32,
    trailing: Option<&str>,
) -> bool {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 40.0), Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(10), t.alpha(t.bg_raised, 170));
    }
    p.circle_filled(Pos2::new(rect.left() + 12.0, rect.center().y), 3.5, color);
    let right = if trailing.is_some() { 68.0 } else { 8.0 };
    let max_chars = (((rect.width() - 28.0 - right) / 6.4).max(8.0)) as usize;
    p.text(
        Pos2::new(rect.left() + 24.0, rect.center().y - 7.0),
        Align2::LEFT_CENTER,
        short(title, max_chars),
        semibold(12.5),
        t.ink,
    );
    p.text(
        Pos2::new(rect.left() + 24.0, rect.center().y + 8.0),
        Align2::LEFT_CENTER,
        short(subtitle, max_chars + 8),
        sans(10.5),
        t.muted,
    );
    if let Some(tr) = trailing {
        p.text(
            Pos2::new(rect.right() - 10.0, rect.center().y),
            Align2::RIGHT_CENTER,
            tr,
            medium(11.0),
            t.muted,
        );
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}

fn month_label(period: &str) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let mut parts = period.split('-');
    let year = parts.next().and_then(|s| s.parse::<i32>().ok());
    let month = parts.next().and_then(|s| s.parse::<usize>().ok());
    match (year, month) {
        (Some(y), Some(m)) if (1..=12).contains(&m) => format!("{} {}", MONTHS[m - 1], y),
        _ => period.to_string(),
    }
}

fn relative_time(ts: i64, now: i64) -> String {
    let delta = (now - ts).max(0);
    if delta < 60 {
        "just now".to_string()
    } else if delta < 3600 {
        format!("{}m ago", delta / 60)
    } else if delta < 86_400 {
        format!("{}h ago", delta / 3600)
    } else if delta < 7 * 86_400 {
        format!("{}d ago", delta / 86_400)
    } else {
        chrono::DateTime::from_timestamp(ts, 0)
            .map(|d| d.format("%b %d").to_string())
            .unwrap_or_else(|| "earlier".to_string())
    }
}

fn open_folder(path: &std::path::Path) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer").arg(path).spawn();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = webbrowser::open(&path.to_string_lossy());
    }
}

fn kind_glyph(kind: NodeKind) -> Icon {
    match kind {
        NodeKind::Galaxy => Icon::Universe,
        NodeKind::Artist => Icon::Star,
        NodeKind::Album => Icon::Disc,
        NodeKind::Track => Icon::Sparkle,
    }
}

fn kind_label(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::Galaxy => "Galaxy",
        NodeKind::Artist => "Star system",
        NodeKind::Album => "Planet",
        NodeKind::Track => "Moon",
    }
}

// ===========================================================================
// Panel shell
// ===========================================================================

impl MusicGalaxyApp {
    pub(crate) fn draw_side_panel(&mut self, ctx: &egui::Context, screen: Rect, t: &Theme) {
        let show_dossier = self.ui.section == Section::Universe && self.selected_node.is_some();
        let width: f32 = match self.ui.section {
            Section::Universe => {
                if show_dossier {
                    348.0
                } else {
                    322.0
                }
            }
            Section::Settings => 430.0,
            _ => 396.0,
        };
        let width = width.min((screen.width() - 104.0).max(280.0));
        let top = screen.top() + 62.0;
        let bottom = screen.bottom() - 104.0;
        let max_h = (bottom - top).max(220.0);
        let pos = Pos2::new(screen.right() - width - 12.0, top);
        let scroll_salt: u32 = match self.ui.section {
            Section::Universe => {
                if show_dossier {
                    1
                } else {
                    0
                }
            }
            Section::Atlas => 2,
            Section::Discovery => 3,
            Section::Timeline => 4,
            Section::Collection => 10 + self.ui.collection_tab as u32,
            Section::Settings => 6,
        };

        let mut block = None;
        let _area = egui::Area::new(Id::new("mg-side-panel"))
            .order(Order::Foreground)
            .fixed_pos(pos)
            .default_size(Vec2::new(width, max_h))
            .show(ctx, |ui| {
                ui.set_width(width);
                let outer = Frame::new()
                    .fill(t.panel_soft)
                    .stroke(Stroke::new(1.0_f32, t.line_soft))
                    .corner_radius(CornerRadius::same(20))
                    .inner_margin(Margin::symmetric(14, 12))
                    .show(ui, |ui| {
                        ui.set_width(width - 28.0);
                        ui.set_min_height(max_h - 24.0);
                        ScrollArea::vertical()
                            .id_salt(("mg-side-scroll", scroll_salt))
                            .max_height(max_h - 24.0)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.set_width(width - 28.0 - 8.0);
                                ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                                if show_dossier {
                                    self.draw_dossier(ui, ctx, t);
                                } else {
                                    match self.ui.section {
                                        Section::Universe => {
                                            self.draw_universe_overview(ui, ctx, t)
                                        }
                                        Section::Atlas => self.draw_atlas(ui, ctx, t),
                                        Section::Discovery => self.draw_discovery(ui, ctx, t),
                                        Section::Timeline => self.draw_timeline(ui, ctx, t),
                                        Section::Collection => self.draw_collection(ui, ctx, t),
                                        Section::Settings => self.draw_settings(ui, ctx, t),
                                    }
                                }
                            });
                    });
                block = Some(outer.response.rect);
            });
        if let Some(rect) = block {
            self.ui.block_rects.push(rect);
        }
    }

    // =======================================================================
    // Universe overview (nothing selected)
    // =======================================================================

    fn draw_universe_overview(&mut self, ui: &mut Ui, ctx: &egui::Context, t: &Theme) {
        let era_note = if let Some(s) = self.era_snapshot() {
            format!("Viewing {}", month_label(&s.period))
        } else if self.cinematic {
            "Cinematic mode".to_string()
        } else {
            self.library.source.label()
        };
        panel_heading(ui, t, "Universe", "The night sky", &era_note);

        // ---------- active constellation card ----------
        if let Some(cid) = self.active_constellation.clone() {
            if let Some(c) = self.constellations.iter().find(|c| c.id == cid).cloned() {
                let col = Color32::from_rgb(c.color[0], c.color[1], c.color[2]);
                Frame::new()
                    .fill(t.alpha(t.bg_raised, 140))
                    .stroke(Stroke::new(1.0_f32, t.alpha(col, 150)))
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (r, _) =
                                ui.allocate_exact_size(Vec2::new(14.0, 16.0), Sense::hover());
                            paint_icon(ui.painter(), r.center(), 11.0, Icon::Link, col);
                            ui.label(
                                RichText::new(
                                    format!("{} constellation", c.kind.label()).to_uppercase(),
                                )
                                .font(semibold(9.5))
                                .color(col),
                            );
                        });
                        ui.label(
                            RichText::new(short(&c.name, 30))
                                .font(serif(23.0))
                                .color(t.ink),
                        );
                        ui.add_space(-4.0);
                        ui.label(
                            RichText::new(&c.description)
                                .font(sans(11.5))
                                .color(t.ink_soft),
                        );
                        let track_ids: Vec<String> = c
                            .node_ids
                            .iter()
                            .filter_map(|nid| nid.strip_prefix("track:").map(|s| s.to_string()))
                            .filter(|id| self.library.track(id).is_some())
                            .collect();
                        ui.label(
                            RichText::new(format!(
                                "{} stars joined across the sky",
                                track_ids.len()
                            ))
                            .font(sans(10.5))
                            .color(t.muted),
                        );
                        ui.add_space(2.0);
                        ui.horizontal(|ui| {
                            if !track_ids.is_empty()
                                && text_button(ui, t, "Play constellation", true).clicked()
                            {
                                self.play_track_list(track_ids.clone(), 0, ctx);
                            }
                            if small_button(ui, t, "Dissolve").clicked() {
                                self.active_constellation = None;
                            }
                        });
                    });
            }
        }

        // ---------- what am I looking at ----------
        let stats = self.library.stats();
        stat_pair(
            ui,
            t,
            (&stats.track_count.to_string(), "moons"),
            (&stats.artist_count.to_string(), "star systems"),
        );
        ui.add_space(2.0);
        let mut intro = format!(
            "{} galaxies hold {} moons across {} albums. ",
            stats.genre_count, stats.track_count, stats.album_count
        );
        if let Some(top) = &stats.top_genre_name {
            intro.push_str(&format!("Your listening gathers most in {top}."));
        }
        ui.label(RichText::new(intro).font(sans(12.5)).color(t.ink_soft));

        ui.add_space(2.0);
        ui.horizontal(|ui| {
            if text_button(ui, t, "Play the observatory", true).clicked() {
                self.play_default(ctx);
            }
            if small_button(
                ui,
                t,
                if self.tour_active {
                    "Stop tour"
                } else {
                    "Cinematic tour"
                },
            )
            .clicked()
            {
                if self.tour_active {
                    self.stop_tour();
                } else {
                    self.tour_start(ctx);
                }
            }
        });

        ui.add_space(4.0);
        section_label(ui, t, "How to read the sky");
        let legend: [(Icon, &str, &str); 4] = [
            (
                Icon::Universe,
                "Galaxy",
                "A genre family, bright with how much you listen.",
            ),
            (
                Icon::Star,
                "Star system",
                "An artist at the heart of its albums.",
            ),
            (
                Icon::Disc,
                "Planet",
                "An album on its orbit around the artist.",
            ),
            (
                Icon::Sparkle,
                "Moon",
                "A track; its glow follows your plays.",
            ),
        ];
        for (icon, name, text) in legend {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::new(26.0, 30.0), Sense::hover());
                paint_kind_glyph(ui.painter(), r.center(), 11.0, icon, t.accent);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.label(RichText::new(name).font(semibold(12.5)).color(t.ink));
                    ui.label(RichText::new(text).font(sans(11.0)).color(t.muted));
                });
            });
        }

        ui.add_space(4.0);
        section_label(ui, t, "Controls");
        let keys: [(&str, &str); 5] = [
            ("Drag", "Orbit the camera"),
            ("Scroll", "Zoom toward a body"),
            ("Right-drag", "Pan across the map"),
            ("F", "Toggle free flight (WASD, Q/E)"),
            ("C / T", "Cinema mode / guided tour"),
        ];
        for (key, what) in keys {
            ui.horizontal(|ui| {
                let galley =
                    ui.painter()
                        .layout_no_wrap(key.to_string(), semibold(10.5), t.ink_soft);
                let (rect, _) = ui.allocate_exact_size(
                    Vec2::new((galley.size().x + 16.0).max(44.0), 22.0),
                    Sense::hover(),
                );
                ui.painter()
                    .rect_filled(rect, CornerRadius::same(6), t.alpha(t.bg_raised, 200));
                ui.painter().rect_stroke(
                    rect,
                    CornerRadius::same(6),
                    Stroke::new(1.0_f32, t.line_soft),
                    StrokeKind::Inside,
                );
                ui.painter()
                    .galley(rect.center() - galley.size() * 0.5, galley, t.ink_soft);
                ui.label(RichText::new(what).font(sans(11.5)).color(t.muted));
            });
        }
    }

    // =======================================================================
    // Dossier for a selected object
    // =======================================================================

    fn draw_dossier(&mut self, ui: &mut Ui, ctx: &egui::Context, t: &Theme) {
        let Some(idx) = self.selected_index() else {
            return;
        };
        let node = self.layout.nodes[idx].clone();
        let gc = rgb3_to_color(node.color);

        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::new(24.0, 24.0), Sense::hover());
            paint_kind_glyph(ui.painter(), r.center(), 11.0, kind_glyph(node.kind), gc);
            ui.label(
                RichText::new(kind_label(node.kind).to_uppercase())
                    .font(semibold(10.5))
                    .color(t.muted),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if crate::theme::icon_button(ui, Icon::Close, 26.0, t, "Clear selection").clicked()
                {
                    self.selected_node = None;
                    self.follow_node = None;
                }
                if crate::theme::icon_button(ui, Icon::Compass, 26.0, t, "Centre camera").clicked()
                {
                    self.stop_tour();
                    self.focus_node(idx, true);
                }
            });
        });
        let world = self
            .layout
            .position_of(&node.id, self.time)
            .unwrap_or(node.position);
        let ra = (world.x.atan2(world.z).to_degrees() + 360.0) % 360.0;
        let dec = (world.y / world.length().max(0.001))
            .clamp(-1.0, 1.0)
            .asin()
            .to_degrees();
        let dist = world.distance(self.layout.center);
        ui.add_space(-4.0);
        ui.label(
            RichText::new(format!(
                "RA {:05.1}° · DEC {:+05.1}° · {:.0} ly from barycentre",
                ra, dec, dist
            ))
            .font(sans(10.0))
            .color(t.muted),
        );
        ui.add_space(2.0);

        match node.kind {
            NodeKind::Galaxy => self.dossier_galaxy(ui, ctx, t, &node, gc),
            NodeKind::Artist => self.dossier_artist(ui, ctx, t, &node, gc),
            NodeKind::Album => self.dossier_album(ui, ctx, t, &node, gc),
            NodeKind::Track => self.dossier_track(ui, ctx, t, &node, gc),
        }
    }

    fn dossier_galaxy(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        t: &Theme,
        node: &galaxy_core::LayoutNode,
        gc: Color32,
    ) {
        let gid = node.entity_id.clone();
        let genre = self.library.genre(&gid).cloned();
        let weights = self.library.genre_weights();
        let share = weights.get(&gid).copied().unwrap_or(0.0);
        let tracks = self.library.tracks_for_genre(&gid);
        let track_ids: Vec<String> = tracks.iter().map(|t| t.id.clone()).collect();

        let mut plays_by_artist: HashMap<String, u32> = HashMap::new();
        let mut artist_ids: HashMap<String, String> = HashMap::new();
        for tr in &tracks {
            *plays_by_artist.entry(tr.artist_name.clone()).or_insert(0) += tr.play_count + 1;
            if let Some(aid) = tr.artist_ids.first() {
                if self.library.artist(aid).is_some() {
                    artist_ids
                        .entry(tr.artist_name.clone())
                        .or_insert_with(|| aid.clone());
                }
            }
        }
        let mut artists: Vec<(String, String, u32)> = plays_by_artist
            .into_iter()
            .filter_map(|(name, plays)| {
                artist_ids
                    .get(&name)
                    .map(|aid| (name.clone(), aid.clone(), plays))
            })
            .collect();
        artists.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
        let artist_count = artists.len();
        artists.truncate(5);

        ui.label(
            RichText::new(short(&node.label, 26))
                .font(serif(29.0))
                .color(t.ink),
        );
        if let Some(g) = &genre {
            ui.add_space(-4.0);
            ui.label(
                RichText::new(&g.tagline)
                    .font(serif_italic(15.0))
                    .color(t.accent_hi),
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new(&g.description)
                    .font(sans(12.0))
                    .color(t.ink_soft),
            );
        }
        ui.add_space(4.0);
        stat_pair(
            ui,
            t,
            (&track_ids.len().to_string(), "moons"),
            (&format!("{:.0}%", share * 100.0), "of listening"),
        );
        ui.label(
            RichText::new(format!("{} star systems · {} albums", artist_count, {
                let mut albums: Vec<&str> = tracks.iter().map(|t| t.album_id.as_str()).collect();
                albums.sort_unstable();
                albums.dedup();
                albums.len()
            }))
            .font(sans(11.5))
            .color(t.muted),
        );
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            if text_button(ui, t, "Play galaxy", true).clicked() {
                self.play_track_list(track_ids.clone(), 0, ctx);
            }
            if small_button(ui, t, "Fly closer").clicked() {
                self.stop_tour();
                self.focus_on_node_id(&node.id, true);
            }
        });

        if !artists.is_empty() {
            ui.add_space(4.0);
            section_label(ui, t, "Leading stars");
            for (name, aid, plays) in &artists {
                let nid = artist_node_id(aid);
                if link_row(ui, t, name, "Star system", gc, Some(&format!("{plays}"))) {
                    self.stop_tour();
                    self.focus_on_node_id(&nid, true);
                }
            }
        }
        if !track_ids.is_empty() {
            ui.add_space(4.0);
            section_label(ui, t, "Bright moons");
            for (i, tid) in track_ids.iter().take(5).enumerate() {
                self.track_row(ui, ctx, t, tid, &track_ids, i, RowSub::ArtistAlbum, false);
            }
        }
    }

    fn dossier_artist(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        t: &Theme,
        node: &galaxy_core::LayoutNode,
        gc: Color32,
    ) {
        let aid = node.entity_id.clone();
        let artist = self.library.artist(&aid).cloned();
        let mut tracks = self.library.tracks_for_artist(&aid);
        tracks.sort_by(|a, b| {
            b.play_count
                .cmp(&a.play_count)
                .then_with(|| a.name.cmp(&b.name))
        });
        let track_ids: Vec<String> = tracks.iter().map(|t| t.id.clone()).collect();
        let plays: u32 = tracks.iter().map(|t| t.play_count).sum();
        let albums: Vec<(String, String, u32)> = {
            let mut list = self.library.albums_for_artist(&aid);
            list.sort_by(|a, b| b.year.cmp(&a.year).then_with(|| a.name.cmp(&b.name)));
            list.into_iter()
                .map(|a| (a.id.clone(), a.name.clone(), a.year.max(0) as u32))
                .collect()
        };
        let genre_name = artist
            .as_ref()
            .map(|a| self.library.genre_name(&a.genre_id))
            .unwrap_or_default();
        let tags: Vec<String> = artist
            .as_ref()
            .map(|a| a.genres.iter().take(4).cloned().collect())
            .unwrap_or_default();
        let image = artist.as_ref().and_then(|a| a.image_url.clone());
        let initial = node
            .label
            .chars()
            .next()
            .map(|c| c.to_string())
            .unwrap_or_default();

        ui.horizontal(|ui| {
            self.draw_cover(ui, t, image.as_deref(), gc, &initial, 86.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(
                    RichText::new(short(&node.label, 22))
                        .font(serif(27.0))
                        .color(t.ink),
                );
                ui.label(
                    RichText::new(format!("Star system · {genre_name}"))
                        .font(serif_italic(14.5))
                        .color(t.accent_hi),
                );
                ui.add_space(2.0);
                ui.label(
                    RichText::new(format!(
                        "{} moons · {} planets",
                        track_ids.len(),
                        albums.len()
                    ))
                    .font(sans(11.5))
                    .color(t.muted),
                );
                ui.label(
                    RichText::new(format!(
                        "{plays} plays · {:.0}% listening weight",
                        node.weight * 100.0
                    ))
                    .font(sans(11.5))
                    .color(t.muted),
                );
            });
        });
        if !tags.is_empty() {
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                for tag in &tags {
                    theme::pill(ui, tag, t.ink_soft, t.alpha(t.bg_raised, 190));
                }
            });
        }
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            if text_button(ui, t, "Play artist", true).clicked() {
                self.play_track_list(track_ids.clone(), 0, ctx);
            }
            if small_button(ui, t, "Fly closer").clicked() {
                self.stop_tour();
                self.focus_on_node_id(&node.id, true);
            }
        });

        if !albums.is_empty() {
            ui.add_space(4.0);
            section_label(ui, t, "Planets · albums");
            for (alid, name, year) in &albums {
                let nid = album_node_id(alid);
                if link_row(ui, t, name, "Album", gc, Some(&year.to_string())) {
                    self.stop_tour();
                    self.focus_on_node_id(&nid, true);
                }
            }
        }
        if !track_ids.is_empty() {
            ui.add_space(4.0);
            section_label(ui, t, "Most played moons");
            for (i, tid) in track_ids.iter().take(6).enumerate() {
                self.track_row(ui, ctx, t, tid, &track_ids, i, RowSub::ArtistAlbum, false);
            }
        }
    }

    fn dossier_album(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        t: &Theme,
        node: &galaxy_core::LayoutNode,
        gc: Color32,
    ) {
        let alid = node.entity_id.clone();
        let album = self.library.album(&alid).cloned();
        let tracks = self.library.tracks_for_album(&alid);
        let track_ids: Vec<String> = tracks.iter().map(|t| t.id.clone()).collect();
        let plays: u32 = tracks.iter().map(|t| t.play_count).sum();
        let favs = tracks.iter().filter(|t| t.favourite).count();
        let cover = album.as_ref().and_then(|a| a.cover_url.clone());
        let initial = node
            .label
            .chars()
            .next()
            .map(|c| c.to_string())
            .unwrap_or_default();
        let artist_name = album
            .as_ref()
            .map(|a| a.artist_name.clone())
            .unwrap_or_default();
        let year = album.as_ref().map(|a| a.year).unwrap_or(0);
        let genre_name = album
            .as_ref()
            .map(|a| self.library.genre_name(&a.genre_id))
            .unwrap_or_default();
        let artist_id = album
            .as_ref()
            .and_then(|a| a.artist_ids.first().cloned())
            .filter(|id| self.library.artist(id).is_some());

        ui.horizontal(|ui| {
            self.draw_cover(ui, t, cover.as_deref(), gc, &initial, 104.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(
                    RichText::new(short(&node.label, 19))
                        .font(serif(25.0))
                        .color(t.ink),
                );
                ui.label(
                    RichText::new(short(&artist_name, 24))
                        .font(serif_italic(15.0))
                        .color(t.accent_hi),
                );
                ui.add_space(2.0);
                ui.label(
                    RichText::new(format!("{year} · {genre_name}"))
                        .font(sans(11.5))
                        .color(t.muted),
                );
                ui.label(
                    RichText::new(format!("{} moons · {plays} plays", track_ids.len()))
                        .font(sans(11.5))
                        .color(t.muted),
                );
                if favs > 0 {
                    ui.label(
                        RichText::new(format!("{favs} favourited"))
                            .font(sans(11.0))
                            .color(t.rose),
                    );
                }
            });
        });
        ui.add_space(2.0);
        ui.horizontal_wrapped(|ui| {
            if text_button(ui, t, "Play album", true).clicked() {
                self.play_track_list(track_ids.clone(), 0, ctx);
            }
            if let Some(aid) = &artist_id {
                if small_button(ui, t, "Open artist").clicked() {
                    self.stop_tour();
                    self.focus_on_node_id(&artist_node_id(aid), true);
                }
            }
            if small_button(ui, t, "Fly closer").clicked() {
                self.stop_tour();
                self.focus_on_node_id(&node.id, true);
            }
        });

        ui.add_space(4.0);
        section_label(ui, t, "Moons · track list");
        if track_ids.is_empty() {
            ui.label(
                RichText::new("No tracks from this album are in your library.")
                    .font(sans(11.5))
                    .color(t.muted),
            );
        }
        for (i, tid) in track_ids.iter().enumerate() {
            self.track_row(ui, ctx, t, tid, &track_ids, i, RowSub::TrackMeta, false);
        }
    }

    fn dossier_track(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        t: &Theme,
        node: &galaxy_core::LayoutNode,
        gc: Color32,
    ) {
        let tid = node.entity_id.clone();
        let Some(track) = self.library.track(&tid).cloned() else {
            return;
        };
        let initial = track
            .name
            .chars()
            .next()
            .map(|c| c.to_string())
            .unwrap_or_default();
        let playing_now = self.player.current_track.as_deref() == Some(tid.as_str());

        ui.horizontal(|ui| {
            self.draw_cover(ui, t, track.cover_url.as_deref(), gc, &initial, 86.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(
                    RichText::new(short(&track.name, 21))
                        .font(serif(25.0))
                        .color(t.ink),
                );
                ui.label(
                    RichText::new(short(&track.artist_name, 24))
                        .font(serif_italic(15.0))
                        .color(t.accent_hi),
                );
                ui.add_space(2.0);
                ui.label(
                    RichText::new(short(&track.album_name, 26))
                        .font(sans(11.5))
                        .color(t.ink_soft),
                );
                ui.label(
                    RichText::new(format!(
                        "{} · {} plays{}",
                        track.duration_label(),
                        track.play_count,
                        if playing_now { " · on stage" } else { "" }
                    ))
                    .font(sans(11.0))
                    .color(if playing_now { t.accent } else { t.muted }),
                );
            });
        });

        ui.add_space(2.0);
        ui.horizontal_wrapped(|ui| {
            if text_button(
                ui,
                t,
                if playing_now && self.player.playing {
                    "Pause"
                } else {
                    "Play moon"
                },
                true,
            )
            .clicked()
            {
                if playing_now {
                    self.toggle_play(ctx);
                } else {
                    self.play_track_list(vec![tid.clone()], 0, ctx);
                }
            }
            let fav_label = if track.favourite {
                "Favourited"
            } else {
                "Favourite"
            };
            if small_button(ui, t, fav_label).clicked() {
                self.toggle_favourite(&tid, ctx);
            }
            if small_button(ui, t, "Add to queue").clicked() {
                self.queue_add(&tid, ctx);
            }
            if small_button(ui, t, "Add to playlist").clicked() {
                self.ui.add_playlist_track = Some(tid.clone());
                self.ui.modal = Some(Modal::AddToPlaylist);
            }
        });
        ui.horizontal_wrapped(|ui| {
            let album_nid = album_node_id(&track.album_id);
            if self.layout.node(&album_nid).is_some()
                && small_button(ui, t, "Open planet").clicked()
            {
                self.stop_tour();
                self.focus_on_node_id(&album_nid, true);
            }
            if let Some(aid) = track.artist_ids.first() {
                let artist_nid = artist_node_id(aid);
                if self.layout.node(&artist_nid).is_some()
                    && small_button(ui, t, "Open star system").clicked()
                {
                    self.stop_tour();
                    self.focus_on_node_id(&artist_nid, true);
                }
            }
            if small_button(ui, t, "Fly closer").clicked() {
                self.stop_tour();
                self.focus_on_node_id(&node.id, true);
            }
        });

        // Mood read-out for the moon.
        ui.add_space(4.0);
        section_label(ui, t, "Vibe");
        let (m1, m2) = track.vibe.mood_words();
        ui.label(
            RichText::new(format!("{m1} · {m2}"))
                .font(serif_italic(15.0))
                .color(t.ink_soft),
        );
        ui.horizontal_wrapped(|ui| {
            theme::pill(
                ui,
                &format!("energy {:.0}%", track.vibe.energy * 100.0),
                t.ink_soft,
                t.alpha(t.bg_raised, 190),
            );
            theme::pill(
                ui,
                &format!("valence {:.0}%", track.vibe.valence * 100.0),
                t.ink_soft,
                t.alpha(t.bg_raised, 190),
            );
            theme::pill(
                ui,
                &format!("{:.0} bpm", track.vibe.tempo),
                t.ink_soft,
                t.alpha(t.bg_raised, 190),
            );
        });

        let similar = self.similar_for_selected();
        if !similar.is_empty() {
            ui.add_space(4.0);
            section_label(ui, t, "Similar orbits");
            for item in &similar {
                self.discovery_row(ui, ctx, t, item);
            }
        }
    }

    // =======================================================================
    // Discovery rows
    // =======================================================================

    fn discovery_row(&mut self, ui: &mut Ui, ctx: &egui::Context, t: &Theme, item: &DiscoveryItem) {
        let color = rgb3_to_color(genre_color(&item.genre_id));
        Frame::new()
            .fill(t.alpha(t.bg_raised, 110))
            .stroke(Stroke::new(1.0_f32, t.line_soft))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 3.0);
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(10.0, 18.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 3.5, color);
                    ui.label(
                        RichText::new(short(&item.title, 32))
                            .font(semibold(12.5))
                            .color(t.ink),
                    );
                });
                ui.label(
                    RichText::new(short(&item.subtitle, 46))
                        .font(sans(10.5))
                        .color(t.muted),
                );
                ui.label(
                    RichText::new(&item.reason)
                        .font(serif_italic(13.0))
                        .color(t.ink_soft),
                );
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    if small_button(ui, t, "Visit").clicked() {
                        if let Some(nid) = &item.node_id {
                            self.stop_tour();
                            self.focus_on_node_id(nid, true);
                            self.ui.section = Section::Universe;
                        }
                    }
                    if small_button(ui, t, "Play").clicked() {
                        let ids: Vec<String> = match item.kind {
                            DiscoveryKind::NearbyArtist => self
                                .library
                                .tracks_for_artist(&item.entity_id)
                                .into_iter()
                                .map(|t| t.id.clone())
                                .collect(),
                            _ => vec![item.entity_id.clone()],
                        };
                        self.play_track_list(ids, 0, ctx);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("{:.0}% fit", item.score * 100.0))
                                .font(medium(10.0))
                                .color(t.muted),
                        );
                    });
                });
            });
    }

    // =======================================================================
    // Track rows
    // =======================================================================

    #[allow(clippy::too_many_arguments)]
    fn track_row(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        t: &Theme,
        track_id: &str,
        list: &[String],
        index: usize,
        sub: RowSub,
        focus: bool,
    ) {
        let Some(track) = self.library.track(track_id).cloned() else {
            return;
        };
        let w = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 46.0), Sense::click());
        let painter = ui.painter().clone();
        let playing = self.player.current_track.as_deref() == Some(track.id.as_str());
        if playing {
            painter.rect_filled(rect, CornerRadius::same(10), t.alpha(t.accent, 18));
            painter.rect_stroke(
                rect,
                CornerRadius::same(10),
                Stroke::new(1.0_f32, t.alpha(t.accent, 90)),
                StrokeKind::Inside,
            );
        } else if resp.hovered() {
            painter.rect_filled(rect, CornerRadius::same(10), t.alpha(t.bg_raised, 160));
        }

        // Cover thumbnail (procedural, or cached remote art when available).
        let cover = Rect::from_min_size(
            Pos2::new(rect.left() + 6.0, rect.center().y - 16.0),
            Vec2::splat(32.0),
        );
        let color = rgb3_to_color(genre_color(&track.genre_id));
        let initial = track
            .name
            .chars()
            .next()
            .map(|c| c.to_string())
            .unwrap_or_default();
        paint_procedural_cover(&painter, cover, t, color, &initial);
        if let Some(url) = track.cover_url.as_deref() {
            if let Some(crate::app::CoverState::Ready(handle)) = self.ui.cover_cache.get(url) {
                painter.image(
                    handle.id(),
                    cover.shrink(1.0),
                    Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
        }

        // Action hit zones on the right.
        let fav_rect = Rect::from_center_size(
            Pos2::new(rect.right() - 17.0, rect.center().y),
            Vec2::splat(28.0),
        );
        let plus_rect = Rect::from_center_size(
            Pos2::new(rect.right() - 43.0, rect.center().y),
            Vec2::splat(28.0),
        );
        let sub_kind: u8 = match sub {
            RowSub::ArtistAlbum => 0,
            RowSub::ArtistOnly => 1,
            RowSub::TrackMeta => 2,
            RowSub::Relative(_) => 3,
        };
        let salt = (sub_kind, list.len() as u16, index as u16);
        let fav_resp = ui.interact(
            fav_rect,
            ui.id().with(("mg-row-fav", track.id.as_str(), salt)),
            Sense::click(),
        );
        let plus_resp = ui.interact(
            plus_rect,
            ui.id().with(("mg-row-plus", track.id.as_str(), salt)),
            Sense::click(),
        );

        let text_left = cover.right() + 10.0;
        let text_w = (rect.right() - 60.0 - text_left).max(40.0);
        let max_chars = ((text_w / 6.5).max(8.0)) as usize;
        let title_color = if playing { t.accent_hi } else { t.ink };
        painter.text(
            Pos2::new(text_left, rect.center().y - 8.0),
            Align2::LEFT_CENTER,
            short(&track.name, max_chars),
            semibold(12.5),
            title_color,
        );
        let sub_text = match sub {
            RowSub::ArtistAlbum => format!("{} · {}", track.artist_name, track.album_name),
            RowSub::ArtistOnly => track.artist_name.clone(),
            RowSub::TrackMeta => format!(
                "Track {} · {}",
                track.track_number,
                format_time(track.duration_ms as f32 / 1000.0)
            ),
            RowSub::Relative(ts) => format!(
                "{} · {}",
                relative_time(ts, self.now_unix),
                track.artist_name
            ),
        };
        painter.text(
            Pos2::new(text_left, rect.center().y + 8.0),
            Align2::LEFT_CENTER,
            short(&sub_text, max_chars + 8),
            sans(10.5),
            t.muted,
        );

        // Heart.
        let heart_color = if track.favourite {
            t.rose
        } else if fav_resp.hovered() {
            t.ink
        } else {
            t.alpha(t.muted, 200)
        };
        if fav_resp.hovered() {
            painter.circle_filled(fav_rect.center(), 12.0, t.alpha(t.bg_raised, 220));
        }
        paint_icon(
            &painter,
            fav_rect.center(),
            15.0,
            if track.favourite {
                Icon::HeartFilled
            } else {
                Icon::Heart
            },
            heart_color,
        );
        // Add to queue.
        if plus_resp.hovered() {
            painter.circle_filled(plus_rect.center(), 12.0, t.alpha(t.bg_raised, 220));
        }
        paint_icon(
            &painter,
            plus_rect.center(),
            14.0,
            Icon::Plus,
            if plus_resp.hovered() {
                t.ink
            } else {
                t.alpha(t.muted, 200)
            },
        );

        if fav_resp.clicked() {
            self.toggle_favourite(track_id, ctx);
        } else if plus_resp.clicked() {
            self.queue_add(track_id, ctx);
        } else if resp.clicked() {
            let ids: Vec<String> = if list.is_empty() {
                vec![track.id.clone()]
            } else {
                list.to_vec()
            };
            let start = if list.is_empty() {
                0
            } else {
                index.min(ids.len().saturating_sub(1))
            };
            if focus {
                self.focus_on_node_id(&track_node_id(&track.id), false);
            }
            self.play_track_list(ids, start, ctx);
        }
    }

    // =======================================================================
    // Atlas
    // =======================================================================

    fn draw_atlas(&mut self, ui: &mut Ui, ctx: &egui::Context, t: &Theme) {
        let _ = ctx;
        panel_heading(
            ui,
            t,
            "Atlas",
            "Chart of the observatory",
            "Every galaxy, star and total in your current sky.",
        );
        let stats = self.library.stats();
        stat_pair(
            ui,
            t,
            (&stats.track_count.to_string(), "moons"),
            (&stats.artist_count.to_string(), "star systems"),
        );
        stat_pair(
            ui,
            t,
            (&stats.album_count.to_string(), "planets"),
            (&stats.genre_count.to_string(), "galaxies"),
        );
        stat_pair(
            ui,
            t,
            (
                &format!(
                    "{}h {:02}m",
                    stats.listening_minutes / 60,
                    stats.listening_minutes % 60
                ),
                "listening time",
            ),
            (&stats.total_plays.to_string(), "logged plays"),
        );
        stat_pair(
            ui,
            t,
            (&stats.favourite_count.to_string(), "favourites"),
            (&stats.playlist_count.to_string(), "playlists"),
        );

        // ---------- galaxies ----------
        ui.add_space(4.0);
        section_label(ui, t, "Galaxies by share");
        let weights = self.library.genre_weights();
        let mut galaxies: Vec<(String, String, f32, usize, String)> = self
            .library
            .genres
            .iter()
            .filter_map(|g| {
                let count = self.library.tracks_for_genre(&g.id).len();
                if count == 0 {
                    return None;
                }
                Some((
                    g.id.clone(),
                    g.name.clone(),
                    weights.get(&g.id).copied().unwrap_or(0.0),
                    count,
                    g.tagline.clone(),
                ))
            })
            .collect();
        galaxies.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
        for (gid, name, share, count, tagline) in &galaxies {
            let (rect, resp) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 46.0), Sense::click());
            let p = ui.painter();
            if resp.hovered() {
                p.rect_filled(rect, CornerRadius::same(10), t.alpha(t.bg_raised, 170));
            }
            let col = rgb3_to_color(genre_color(gid));
            p.circle_filled(
                Pos2::new(rect.left() + 12.0, rect.center().y - 4.0),
                4.5,
                col,
            );
            p.text(
                Pos2::new(rect.left() + 24.0, rect.center().y - 11.0),
                Align2::LEFT_CENTER,
                short(name, 26),
                semibold(12.5),
                t.ink,
            );
            p.text(
                Pos2::new(rect.right() - 10.0, rect.center().y - 11.0),
                Align2::RIGHT_CENTER,
                format!("{:.0}% · {count}", share * 100.0),
                medium(11.0),
                t.ink_soft,
            );
            // Share bar.
            let bar = Rect::from_min_max(
                Pos2::new(rect.left() + 24.0, rect.center().y + 7.0),
                Pos2::new(rect.right() - 10.0, rect.center().y + 12.0),
            );
            p.rect_filled(bar, CornerRadius::same(3), t.alpha(t.line, 110));
            let mut fill = bar;
            fill.set_width((bar.width() * share.max(0.02)).clamp(3.0, bar.width()));
            p.rect_filled(fill, CornerRadius::same(3), col);
            let _ = tagline;
            if resp.clicked() {
                self.stop_tour();
                self.focus_on_node_id(&galaxy_node_id(gid), true);
                self.ui.section = Section::Universe;
            }
        }

        // ---------- brightest stars ----------
        ui.add_space(4.0);
        section_label(ui, t, "Brightest stars");
        let index = self.library.index();
        let top: Vec<(String, String, String, f32)> = self
            .library
            .artist_scores()
            .into_iter()
            .take(6)
            .filter_map(|(aid, score)| {
                let a = index.artists.get(aid.as_str())?;
                Some((
                    aid.clone(),
                    a.name.clone(),
                    self.library.genre_name(&a.genre_id),
                    score,
                ))
            })
            .collect();
        for (aid, name, genre, score) in &top {
            let col = rgb3_to_color(genre_color(
                self.library
                    .artist(aid)
                    .map(|a| a.genre_id.as_str())
                    .unwrap_or("eclectic"),
            ));
            if link_row(
                ui,
                t,
                name,
                genre.as_str(),
                col,
                Some(&format!("{score:.0}")),
            ) {
                self.stop_tour();
                self.focus_on_node_id(&artist_node_id(aid), true);
                self.ui.section = Section::Universe;
            }
        }

        // ---------- map notes ----------
        ui.add_space(4.0);
        section_label(ui, t, "Map notes");
        let notes = [
            ("Layout", self.settings.visual.layout.label().to_string()),
            (
                "Era",
                match &self.era {
                    Some(p) => month_label(p),
                    None => "Live sky".to_string(),
                },
            ),
            (
                "Constellations",
                format!("{} traced", self.constellations.len()),
            ),
            (
                "Source",
                if self.is_demo {
                    "Demo library".to_string()
                } else {
                    "Spotify library".to_string()
                },
            ),
        ];
        for (k, v) in notes {
            ui.horizontal(|ui| {
                ui.label(RichText::new(k).font(medium(11.5)).color(t.muted));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(v).font(medium(11.5)).color(t.ink_soft));
                });
            });
        }
    }

    // =======================================================================
    // Frontier (discovery)
    // =======================================================================

    fn draw_discovery(&mut self, ui: &mut Ui, ctx: &egui::Context, t: &Theme) {
        panel_heading(
            ui,
            t,
            "Frontier",
            "Just past the map's edge",
            "Listening suggestions computed from mood, genre and play history.",
        );

        let similar = self.similar_for_selected();
        if !similar.is_empty() {
            let label = self
                .selected_index()
                .map(|i| short(&self.layout.nodes[i].label, 22))
                .unwrap_or_default();
            section_label(ui, t, &format!("Around “{label}”"));
            for item in &similar {
                self.discovery_row(ui, ctx, t, item);
            }
            ui.add_space(4.0);
        }

        let set = self.discovery.clone();
        let groups: [(&str, &[DiscoveryItem]); 3] = [
            ("Nearby moons", &set.similar_tracks),
            ("Neighbouring stars", &set.nearby_artists),
            ("Uncharted arms", &set.unexplored),
        ];
        let any = groups.iter().any(|(_, items)| !items.is_empty());
        if !any {
            ui.label(
                RichText::new(
                    "Listen to a few tracks and the frontier will fill with suggestions.",
                )
                .font(sans(12.0))
                .color(t.muted),
            );
        }
        for (title, items) in groups {
            if items.is_empty() {
                continue;
            }
            section_label(ui, t, title);
            let limit = if title == "Nearby moons" { 6 } else { 4 };
            for item in items.iter().take(limit) {
                self.discovery_row(ui, ctx, t, item);
            }
            ui.add_space(2.0);
        }
    }

    // =======================================================================
    // Timeline
    // =======================================================================

    fn draw_timeline(&mut self, ui: &mut Ui, ctx: &egui::Context, t: &Theme) {
        panel_heading(
            ui,
            t,
            "Timeline",
            "The shifting sky",
            "Each column is a month of listening, stacked by galaxy share.",
        );
        let snaps = self.library.snapshots.clone();
        if snaps.is_empty() {
            ui.label(
                RichText::new(
                    "No monthly snapshots yet. They are captured as you listen and sync.",
                )
                .font(sans(12.0))
                .color(t.muted),
            );
            return;
        }

        // ---------- stacked chart ----------
        let chart_w = ui.available_width();
        let chart_h = 156.0;
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(chart_w, chart_h), Sense::click());
        let painter = ui.painter().clone();
        painter.rect_filled(rect, CornerRadius::same(12), t.alpha(t.bg_deep, 150));
        painter.rect_stroke(
            rect,
            CornerRadius::same(12),
            Stroke::new(1.0_f32, t.line_soft),
            StrokeKind::Inside,
        );
        let top_pad = 12.0;
        let bottom_pad = 22.0;
        let plot = Rect::from_min_max(
            Pos2::new(rect.left() + 10.0, rect.top() + top_pad),
            Pos2::new(rect.right() - 10.0, rect.bottom() - bottom_pad),
        );
        let n = snaps.len();
        let slot = plot.width() / n as f32;
        let bar_w = (slot * 0.62).clamp(6.0, 34.0);
        let genre_order: Vec<String> = self.library.genres.iter().map(|g| g.id.clone()).collect();
        let mut bars: Vec<(Rect, String)> = Vec::new();
        for (i, snap) in snaps.iter().enumerate() {
            let cx = plot.left() + slot * (i as f32 + 0.5);
            let mut y = plot.bottom();
            let selected = self.era.as_deref() == Some(snap.period.as_str());
            let mut ids: Vec<&String> = snap.genre_weights.keys().collect();
            ids.sort_by_key(|id| {
                genre_order
                    .iter()
                    .position(|g| g == *id)
                    .unwrap_or(usize::MAX)
            });
            for gid in ids {
                let w = snap.genre_weights.get(gid).copied().unwrap_or(0.0);
                if w <= 0.0005 {
                    continue;
                }
                let h = (w * plot.height()).max(1.0);
                let seg = Rect::from_min_max(
                    Pos2::new(cx - bar_w * 0.5, y - h),
                    Pos2::new(cx + bar_w * 0.5, y),
                );
                let col = rgb3_to_color(genre_color(gid));
                let col = if selected {
                    col
                } else {
                    Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 205)
                };
                painter.rect_filled(seg, CornerRadius::same(1), col);
                y -= h;
            }
            let bar_rect = Rect::from_min_max(
                Pos2::new(cx - slot * 0.5, plot.top()),
                Pos2::new(cx + slot * 0.5, plot.bottom()),
            );
            if selected {
                painter.rect_stroke(
                    bar_rect.shrink(1.0),
                    CornerRadius::same(6),
                    Stroke::new(1.0_f32, t.accent_hi),
                    StrokeKind::Inside,
                );
            } else if resp.hovered() && resp.hover_pos().is_some_and(|p| bar_rect.contains(p)) {
                painter.rect_filled(
                    bar_rect.shrink(1.0),
                    CornerRadius::same(6),
                    t.alpha(t.ink, 16),
                );
            }
            bars.push((bar_rect, snap.period.clone()));
            // Month labels, thinned out when there are many.
            let step = (n / 6).max(1);
            if i % step == 0 || i == n - 1 {
                let label = month_label(&snap.period);
                let short_label = label.split_whitespace().next().unwrap_or("").to_string();
                let label = if n > 7 { short_label } else { label };
                painter.text(
                    Pos2::new(cx, rect.bottom() - 10.0),
                    Align2::CENTER_CENTER,
                    label,
                    medium(9.5),
                    if selected { t.accent_hi } else { t.muted },
                );
            }
        }
        if resp.clicked() {
            if let Some(p) = resp.interact_pointer_pos() {
                if let Some((_, period)) = bars.iter().find(|(r, _)| r.contains(p)) {
                    let period = period.clone();
                    if self.era.as_deref() == Some(period.as_str()) {
                        self.era = None;
                    } else {
                        self.era = Some(period);
                    }
                    self.rebuild_layout(true);
                    self.enter_overview(true);
                    self.cinematic = false;
                    self.stop_tour();
                }
            }
        }

        // ---------- month scrubber ----------
        ui.add_space(2.0);
        ui.horizontal_wrapped(|ui| {
            if choice_chip(ui, t, "Live", self.era.is_none()).clicked() && self.era.is_some() {
                self.era = None;
                self.rebuild_layout(true);
                self.enter_overview(true);
            }
            for snap in snaps.iter().rev().take(12) {
                let selected = self.era.as_deref() == Some(snap.period.as_str());
                if choice_chip(ui, t, &month_label(&snap.period), selected).clicked() && !selected {
                    self.era = Some(snap.period.clone());
                    self.rebuild_layout(true);
                    self.enter_overview(true);
                    self.cinematic = false;
                    self.stop_tour();
                }
            }
        });

        // ---------- details for the active period ----------
        ui.add_space(4.0);
        if let Some(snap) = self.era_snapshot().cloned() {
            let label = month_label(&snap.period);
            t.card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                section_label(ui, t, "Selected month");
                ui.label(RichText::new(&label).font(serif(25.0)).color(t.ink));
                let top_genre = snap
                    .genre_weights
                    .iter()
                    .filter(|(_, w)| **w > 0.0)
                    .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
                    .map(|(id, w)| format!("{} ({:.0}%)", self.library.genre_name(id), w * 100.0))
                    .unwrap_or_else(|| "No plays".to_string());
                ui.label(
                    RichText::new(format!(
                        "{} plays · {} tracks in library · {} favourites",
                        snap.total_plays, snap.library_size, snap.favourite_count
                    ))
                    .font(sans(11.5))
                    .color(t.ink_soft),
                );
                ui.label(
                    RichText::new(format!("Leading galaxy: {top_genre}"))
                        .font(sans(11.5))
                        .color(t.muted),
                );
                let artists: Vec<String> = snap
                    .top_artist_ids
                    .iter()
                    .take(4)
                    .filter_map(|id| self.library.artist(id).map(|a| a.name.clone()))
                    .collect();
                if !artists.is_empty() {
                    ui.label(
                        RichText::new(format!("Top stars: {}", artists.join(", ")))
                            .font(serif_italic(13.5))
                            .color(t.accent_hi),
                    );
                }
                let ids: Vec<String> = snap
                    .top_track_ids
                    .iter()
                    .filter(|id| self.library.track(id).is_some())
                    .cloned()
                    .collect();
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    if !ids.is_empty() && text_button(ui, t, "Play this month", true).clicked() {
                        self.play_track_list(ids.clone(), 0, ctx);
                    }
                    if small_button(ui, t, "Return to live").clicked() {
                        self.era = None;
                        self.rebuild_layout(true);
                        self.enter_overview(true);
                    }
                });
            });
        } else {
            t.card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                section_label(ui, t, "Selected month");
                ui.label(RichText::new("Live sky").font(serif(25.0)).color(t.ink));
                let weights = self.library.genre_weights();
                let mut top: Vec<(String, f32)> = weights
                    .iter()
                    .filter(|(_, w)| **w > 0.0)
                    .map(|(id, w)| (self.library.genre_name(id), *w))
                    .collect();
                top.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
                top.truncate(4);
                let list = top
                    .iter()
                    .map(|(name, share)| format!("{name} {:.0}%", share * 100.0))
                    .collect::<Vec<_>>()
                    .join(" · ");
                ui.label(
                    RichText::new(if list.is_empty() {
                        "No listening history yet.".to_string()
                    } else {
                        list
                    })
                    .font(sans(11.5))
                    .color(t.ink_soft),
                );
                ui.label(
                    RichText::new(
                        "Pick a month above or a column in the chart to travel back to that sky.",
                    )
                    .font(sans(11.0))
                    .color(t.muted),
                );
            });
        }
    }

    // =======================================================================
    // Library (collection)
    // =======================================================================

    fn draw_collection(&mut self, ui: &mut Ui, ctx: &egui::Context, t: &Theme) {
        panel_heading(
            ui,
            t,
            "Library",
            "Keepsakes of the sky",
            "Favourites, playlists, constellations and recent plays.",
        );
        ui.horizontal_wrapped(|ui| {
            for tab in CollectionTab::ALL {
                let selected = self.ui.collection_tab == tab;
                if choice_chip(ui, t, tab.label(), selected).clicked() {
                    self.ui.collection_tab = tab;
                }
            }
        });
        ui.add_space(4.0);
        match self.ui.collection_tab {
            CollectionTab::Favourites => self.collection_favourites(ui, ctx, t),
            CollectionTab::Playlists => self.collection_playlists(ui, ctx, t),
            CollectionTab::Constellations => self.collection_constellations(ui, ctx, t),
            CollectionTab::Recent => self.collection_recent(ui, ctx, t),
        }
    }

    fn collection_favourites(&mut self, ui: &mut Ui, ctx: &egui::Context, t: &Theme) {
        let mut tracks: Vec<&galaxy_core::Track> =
            self.library.tracks.iter().filter(|t| t.favourite).collect();
        tracks.sort_by(|a, b| {
            b.play_count
                .cmp(&a.play_count)
                .then_with(|| a.name.cmp(&b.name))
        });
        let ids: Vec<String> = tracks.iter().take(80).map(|t| t.id.clone()).collect();
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("{} favourited moons", ids.len()))
                    .font(medium(12.0))
                    .color(t.muted),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if !ids.is_empty() && text_button(ui, t, "Play all", true).clicked() {
                    self.play_track_list(ids.clone(), 0, ctx);
                }
            });
        });
        if ids.is_empty() {
            ui.add_space(6.0);
            ui.label(
                RichText::new("Tap the heart on any moon, or in the player deck, to keep it here.")
                    .font(sans(12.0))
                    .color(t.muted),
            );
            return;
        }
        for (i, tid) in ids.iter().enumerate() {
            self.track_row(ui, ctx, t, tid, &ids, i, RowSub::ArtistAlbum, false);
        }
    }

    fn collection_playlists(&mut self, ui: &mut Ui, ctx: &egui::Context, t: &Theme) {
        let selected_track: Option<String> = self.selected_index().and_then(|idx| {
            let node = &self.layout.nodes[idx];
            (node.kind == NodeKind::Track).then(|| node.entity_id.clone())
        });
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("{} playlists", self.library.playlists.len()))
                    .font(medium(12.0))
                    .color(t.muted),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if text_button(ui, t, "New playlist", true).clicked() {
                    self.open_create_playlist(ctx);
                }
            });
        });
        let playlists: Vec<(String, String, String, bool, Vec<String>)> = self
            .library
            .playlists
            .iter()
            .map(|p| {
                let ids: Vec<String> = p
                    .track_ids
                    .iter()
                    .filter(|id| self.library.track(id).is_some())
                    .cloned()
                    .collect();
                (
                    p.id.clone(),
                    p.name.clone(),
                    p.description.clone(),
                    p.origin == PlaylistOrigin::Spotify,
                    ids,
                )
            })
            .collect();
        if playlists.is_empty() {
            ui.add_space(6.0);
            ui.label(
                RichText::new("No playlists yet. Chart a constellation from your favourites, your queue or the selected object.")
                    .font(sans(12.0))
                    .color(t.muted),
            );
            return;
        }
        for (pid, name, desc, spotify, ids) in playlists {
            let cid = format!("constellation:playlist:{pid}");
            let has_constellation = self.constellations.iter().any(|c| c.id == cid);
            let active = self.active_constellation.as_deref() == Some(cid.as_str());
            let can_add = selected_track
                .as_ref()
                .is_some_and(|tid| !ids.contains(tid));
            t.card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 5.0);
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(12.0, 18.0), Sense::hover());
                    ui.painter().circle_filled(
                        r.center(),
                        4.0,
                        if spotify { t.good } else { t.accent },
                    );
                    ui.label(
                        RichText::new(short(&name, 24))
                            .font(serif(21.0))
                            .color(t.ink),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        theme::pill(
                            ui,
                            if spotify { "SPOTIFY" } else { "LOCAL" },
                            if spotify { t.good } else { t.accent },
                            t.alpha(if spotify { t.good } else { t.accent }, 26),
                        );
                    });
                });
                if !desc.trim().is_empty() {
                    ui.label(
                        RichText::new(short(&desc, 90))
                            .font(sans(11.0))
                            .color(t.muted),
                    );
                }
                ui.horizontal_wrapped(|ui| {
                    if !ids.is_empty() && small_button(ui, t, "Play").clicked() {
                        self.play_track_list(ids.clone(), 0, ctx);
                    }
                    if has_constellation {
                        let label = if active {
                            "Hide in sky"
                        } else {
                            "Trace in sky"
                        };
                        if small_button(ui, t, label).clicked() {
                            self.toggle_active_constellation(&cid, ctx);
                        }
                    }
                    if can_add && small_button(ui, t, "Add selected").clicked() {
                        if let Some(tid) = &selected_track {
                            self.add_to_playlist(&pid, tid, ctx);
                        }
                    }
                });
                for (i, tid) in ids.iter().take(5).enumerate() {
                    self.track_row(ui, ctx, t, tid, &ids, i, RowSub::ArtistOnly, false);
                }
                if ids.len() > 5 {
                    ui.label(
                        RichText::new(format!(
                            "+ {} more moons in this constellation",
                            ids.len() - 5
                        ))
                        .font(sans(10.5))
                        .color(t.muted),
                    );
                }
            });
        }
    }

    fn collection_constellations(&mut self, ui: &mut Ui, ctx: &egui::Context, t: &Theme) {
        let list = self.constellations.clone();
        ui.label(
            RichText::new(format!("{} figures traced between your stars", list.len()))
                .font(medium(12.0))
                .color(t.muted),
        );
        for c in list {
            let col = Color32::from_rgb(c.color[0], c.color[1], c.color[2]);
            let active = self.active_constellation.as_deref() == Some(c.id.as_str());
            let playlist_tracks: Vec<String> = c
                .playlist_id
                .as_ref()
                .map(|pid| {
                    self.library
                        .playlist_tracks(pid)
                        .into_iter()
                        .map(|t| t.id.clone())
                        .collect()
                })
                .unwrap_or_default();
            let playable_tracks: Vec<String> = if !playlist_tracks.is_empty() {
                playlist_tracks
            } else {
                c.node_ids
                    .iter()
                    .filter_map(|nid| nid.strip_prefix("track:").map(|s| s.to_string()))
                    .filter(|id| self.library.track(id).is_some())
                    .collect()
            };
            t.card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 5.0);
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(12.0, 18.0), Sense::hover());
                    paint_icon(ui.painter(), r.center(), 12.0, Icon::Link, col);
                    ui.label(
                        RichText::new(short(&c.name, 24))
                            .font(serif(20.0))
                            .color(t.ink),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        theme::pill(ui, &c.kind.label().to_uppercase(), col, t.alpha(col, 26));
                    });
                });
                ui.label(
                    RichText::new(short(&c.description, 110))
                        .font(sans(11.0))
                        .color(t.ink_soft),
                );
                ui.label(
                    RichText::new(format!("{} stars joined", c.node_ids.len()))
                        .font(sans(10.5))
                        .color(t.muted),
                );
                ui.horizontal_wrapped(|ui| {
                    let label = if active { "Hide in sky" } else { "Show in sky" };
                    if small_button(ui, t, label).clicked() {
                        self.toggle_active_constellation(&c.id, ctx);
                    }
                    if !playable_tracks.is_empty() && small_button(ui, t, "Play").clicked() {
                        self.play_track_list(playable_tracks.clone(), 0, ctx);
                    }
                    if let Some(period) = &c.period {
                        if small_button(ui, t, "View month").clicked() {
                            self.era = Some(period.clone());
                            self.rebuild_layout(true);
                            self.enter_overview(true);
                            self.ui.section = Section::Timeline;
                        }
                    }
                });
            });
        }
    }

    fn collection_recent(&mut self, ui: &mut Ui, ctx: &egui::Context, t: &Theme) {
        let recent: Vec<(String, i64)> = self
            .library
            .recent
            .iter()
            .take(40)
            .map(|e| (e.track_id.clone(), e.played_at))
            .collect();
        if recent.is_empty() {
            ui.add_space(6.0);
            ui.label(
                RichText::new("Nothing logged yet. Tracks you play appear here, newest first.")
                    .font(sans(12.0))
                    .color(t.muted),
            );
            return;
        }
        ui.label(
            RichText::new("Newest plays first")
                .font(medium(12.0))
                .color(t.muted),
        );
        for (tid, at) in &recent {
            self.track_row(ui, ctx, t, tid, &[], 0, RowSub::Relative(*at), true);
        }
    }

    // =======================================================================
    // Settings
    // =======================================================================

    fn draw_settings(&mut self, ui: &mut Ui, ctx: &egui::Context, t: &Theme) {
        panel_heading(
            ui,
            t,
            "Settings",
            "Calibrate the instrument",
            "Look, motion, sound and account. Changes save automatically.",
        );
        let inner_w = ui.available_width();

        // ---------- palettes ----------
        section_label(ui, t, "Palette");
        let card_w = ((inner_w - 8.0) * 0.5).floor();
        let palette_list = palette_ids();
        let mut palette_pick = None;
        // Two explicit rows keep the grid stable inside the scroll area.
        for row in palette_list.chunks(2) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                for id in row {
                    let spec = palette(*id);
                    let selected = self.settings.visual.palette == *id;
                    let (rect, resp) =
                        ui.allocate_exact_size(Vec2::new(card_w, 58.0), Sense::click());
                    let p = ui.painter();
                    let bg =
                        Color32::from_rgb(spec.bg_panel[0], spec.bg_panel[1], spec.bg_panel[2]);
                    p.rect_filled(rect, CornerRadius::same(12), bg);
                    p.rect_stroke(
                        rect,
                        CornerRadius::same(12),
                        Stroke::new(
                            if selected { 1.6 } else { 1.0_f32 },
                            if selected {
                                Color32::from_rgb(spec.accent[0], spec.accent[1], spec.accent[2])
                            } else if resp.hovered() {
                                t.line
                            } else {
                                t.line_soft
                            },
                        ),
                        StrokeKind::Inside,
                    );
                    p.text(
                        Pos2::new(rect.left() + 12.0, rect.top() + 17.0),
                        Align2::LEFT_CENTER,
                        spec.name,
                        semibold(12.5),
                        Color32::from_rgb(spec.ink[0], spec.ink[1], spec.ink[2]),
                    );
                    for (di, col) in [spec.accent, spec.ion, spec.violet, spec.rose]
                        .iter()
                        .enumerate()
                    {
                        p.circle_filled(
                            Pos2::new(rect.left() + 17.0 + di as f32 * 14.0, rect.bottom() - 15.0),
                            4.5,
                            Color32::from_rgb(col[0], col[1], col[2]),
                        );
                    }
                    if selected {
                        paint_icon(
                            p,
                            Pos2::new(rect.right() - 16.0, rect.top() + 16.0),
                            13.0,
                            Icon::Check,
                            Color32::from_rgb(spec.accent[0], spec.accent[1], spec.accent[2]),
                        );
                    }
                    if resp.clicked() {
                        palette_pick = Some(*id);
                    }
                }
            });
        }
        if let Some(id) = palette_pick {
            if self.settings.visual.palette != id {
                self.settings.visual.palette = id;
                self.settings_dirty = true;
            }
        }
        ui.label(
            RichText::new(self.palette_spec().blurb)
                .font(serif_italic(13.5))
                .color(t.ink_soft),
        );

        // ---------- atmosphere ----------
        ui.add_space(4.0);
        section_label(ui, t, "Atmosphere");
        ui.label(
            RichText::new("Colour mode")
                .font(medium(12.0))
                .color(t.muted),
        );
        ui.horizontal_wrapped(|ui| {
            for mode in ColorMode::ALL {
                let selected = self.settings.visual.color_mode == mode;
                if choice_chip(ui, t, mode.label(), selected).clicked() && !selected {
                    self.settings.visual.color_mode = mode;
                    self.settings_dirty = true;
                    self.rebuild_layout(true);
                }
            }
        });
        ui.label(
            RichText::new("Label density")
                .font(medium(12.0))
                .color(t.muted),
        );
        ui.horizontal_wrapped(|ui| {
            for density in LabelDensity::ALL {
                let selected = self.settings.visual.labels == density;
                if choice_chip(ui, t, density.label(), selected).clicked() && !selected {
                    self.settings.visual.labels = density;
                    self.settings_dirty = true;
                }
            }
        });
        ui.label(
            RichText::new("Layout style")
                .font(medium(12.0))
                .color(t.muted),
        );
        let mut style_pick = None;
        for style in LayoutStyle::ALL {
            let selected = self.settings.visual.layout == style;
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(inner_w, 44.0), Sense::click());
            let p = ui.painter();
            let fill = if selected {
                t.alpha(t.accent, 22)
            } else if resp.hovered() {
                t.alpha(t.bg_raised, 180)
            } else {
                t.alpha(t.bg_raised, 100)
            };
            p.rect_filled(rect, CornerRadius::same(11), fill);
            p.rect_stroke(
                rect,
                CornerRadius::same(11),
                Stroke::new(
                    1.0_f32,
                    if selected {
                        t.alpha(t.accent, 160)
                    } else {
                        t.line_soft
                    },
                ),
                StrokeKind::Inside,
            );
            p.circle_stroke(
                Pos2::new(rect.left() + 18.0, rect.center().y),
                6.5,
                Stroke::new(1.5_f32, if selected { t.accent } else { t.muted }),
            );
            if selected {
                p.circle_filled(
                    Pos2::new(rect.left() + 18.0, rect.center().y),
                    3.2,
                    t.accent,
                );
            }
            p.text(
                Pos2::new(rect.left() + 34.0, rect.center().y - 8.0),
                Align2::LEFT_CENTER,
                style.label(),
                semibold(12.5),
                t.ink,
            );
            p.text(
                Pos2::new(rect.left() + 34.0, rect.center().y + 8.0),
                Align2::LEFT_CENTER,
                style.blurb(),
                sans(10.5),
                t.muted,
            );
            if resp.clicked() && !selected {
                style_pick = Some(style);
            }
        }
        if let Some(style) = style_pick {
            self.settings.visual.layout = style;
            self.settings_dirty = true;
            self.rebuild_layout(true);
        }
        if slider_row(
            ui,
            t,
            "Galaxy spacing",
            &mut self.settings.visual.spacing,
            0.72..=1.35,
            |v| format!("{v:.2}×"),
        ) {
            self.settings_dirty = true;
            self.rebuild_layout(true);
        }

        // ---------- light & dust ----------
        ui.add_space(4.0);
        section_label(ui, t, "Light & dust");
        let mut changed = false;
        changed |= slider_row(
            ui,
            t,
            "Nebula density",
            &mut self.settings.visual.nebula,
            0.0..=1.5,
            |v| format!("{:.0}%", v * 100.0),
        );
        changed |= slider_row(
            ui,
            t,
            "Glow",
            &mut self.settings.visual.glow,
            0.3..=1.8,
            |v| format!("{v:.2}×"),
        );
        changed |= slider_row(
            ui,
            t,
            "Bloom",
            &mut self.settings.visual.bloom,
            0.0..=2.0,
            |v| format!("{v:.2}×"),
        );
        changed |= slider_row(
            ui,
            t,
            "Star field",
            &mut self.settings.visual.star_density,
            0.25..=1.5,
            |v| format!("{v:.2}×"),
        );
        changed |= toggle_row(
            ui,
            t,
            "Orbit lines",
            "Fine rings around every star",
            &mut self.settings.visual.orbits,
        );
        changed |= toggle_row(
            ui,
            t,
            "Constellations",
            "Playlist and north-star figures",
            &mut self.settings.visual.constellations,
        );
        changed |= toggle_row(
            ui,
            t,
            "Film grain",
            "Soft grain over the final image",
            &mut self.settings.visual.grain,
        );
        if changed {
            self.settings_dirty = true;
        }

        // ---------- camera & sound ----------
        ui.add_space(4.0);
        section_label(ui, t, "Camera & sound");
        let mut changed = false;
        changed |= slider_row(
            ui,
            t,
            "Render scale",
            &mut self.settings.visual.render_scale,
            0.6..=1.0,
            |v| format!("{:.0}%", v * 100.0),
        );
        changed |= slider_row(
            ui,
            t,
            "Camera sensitivity",
            &mut self.settings.visual.camera_sensitivity,
            0.4..=2.0,
            |v| format!("{v:.2}×"),
        );
        changed |= slider_row(
            ui,
            t,
            "Cinema pace",
            &mut self.settings.visual.cinematic_pace,
            0.5..=1.8,
            |v| format!("{v:.2}×"),
        );
        changed |= slider_row(
            ui,
            t,
            "Audio reactivity",
            &mut self.settings.visual.reactivity,
            0.0..=1.5,
            |v| format!("{v:.2}×"),
        );
        changed |= toggle_row(
            ui,
            t,
            "Ambient soundscape",
            "Generative audio in demo mode",
            &mut self.settings.ambient_audio,
        );
        changed |= toggle_row(
            ui,
            t,
            "Cinematic idle",
            "Slow drift when you stop moving",
            &mut self.settings.cinematic_idle,
        );
        if changed {
            self.settings_dirty = true;
        }
        if toggle_row(
            ui,
            t,
            "Show controls",
            "On-screen hints and shortcuts",
            &mut self.settings.seeing_hints,
        ) {
            self.settings_dirty = true;
            self.ui.show_hints = self.settings.seeing_hints;
        }

        // ---------- Spotify & Soloist ----------
        ui.add_space(4.0);
        section_label(ui, t, "Spotify & Soloist");
        t.card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            let (dot, status) = if self.soloist.connected {
                (
                    t.good,
                    "Soloist connected · playback runs on this PC".to_string(),
                )
            } else if self.is_demo {
                (
                    t.accent,
                    "Demo observatory · built-in sample library".to_string(),
                )
            } else if let Some(s) = &self.session {
                (
                    t.good,
                    format!(
                        "Signed in as {}",
                        s.display_name
                            .clone()
                            .unwrap_or_else(|| "Spotify listener".into())
                    ),
                )
            } else {
                (
                    t.muted,
                    "Spotify library cached · sign in to refresh or play".to_string(),
                )
            };
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::new(12.0, 18.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 4.0, dot);
                ui.label(RichText::new(status).font(sans(11.5)).color(t.ink_soft));
            });
            if self.sync.active {
                ui.label(
                    RichText::new(if self.sync.detail.is_empty() {
                        "Syncing your Spotify library…".to_string()
                    } else {
                        self.sync.detail.clone()
                    })
                    .font(sans(11.0))
                    .color(t.accent_hi),
                );
            }
            ui.horizontal_wrapped(|ui| {
                if self.session.is_some() {
                    if text_button(ui, t, "Sync now", true).clicked() {
                        self.start_sync(ctx);
                    }
                    if small_button(ui, t, "Sign out").clicked() {
                        self.sign_out(ctx);
                    }
                } else if text_button(ui, t, "Connect Spotify", true).clicked() {
                    self.open_connect();
                }
                if small_button(ui, t, "Soloist playback").clicked() {
                    self.open_soloist();
                }
                if !self.is_demo && small_button(ui, t, "Use demo library").clicked() {
                    self.use_demo(ctx);
                }
            });
            if !self.is_demo && self.session.is_some() {
                ui.label(
                    RichText::new(format!(
                        "{} · {} tracks cached",
                        self.library.source.label(),
                        self.library.tracks.len()
                    ))
                    .font(sans(10.5))
                    .color(t.muted),
                );
            }
        });

        // ---------- data & about ----------
        ui.add_space(4.0);
        section_label(ui, t, "Data & about");
        let root = self.store.root().display().to_string();
        ui.label(
            RichText::new(short(&root, 52))
                .font(sans(11.0))
                .color(t.muted),
        );
        ui.horizontal_wrapped(|ui| {
            if small_button(ui, t, "Open data folder").clicked() {
                open_folder(self.store.root());
            }
            if small_button(ui, t, "Reset visuals").clicked() {
                let palette_id = self.settings.visual.palette;
                self.settings.visual = VisualSettings {
                    palette: palette_id,
                    ..VisualSettings::default()
                };
                self.settings_dirty = true;
                self.rebuild_layout(true);
                self.toast(
                    ctx,
                    "Visual settings restored to defaults.",
                    crate::app::ToastKind::Info,
                );
            }
            if small_button(ui, t, "GitHub").clicked() {
                let _ = webbrowser::open(GITHUB_URL);
            }
            if small_button(ui, t, "Soloist download").clicked() {
                let _ = webbrowser::open(SOLOIST_DOWNLOAD_URL);
            }
        });
        ui.label(
            RichText::new(format!(
                "Music Galaxy {} · tokens stay on this PC · no telemetry",
                env!("CARGO_PKG_VERSION")
            ))
            .font(sans(10.5))
            .color(t.muted),
        );
    }
}
