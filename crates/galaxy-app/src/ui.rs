//! Main interface shell: 3D stage, chart labels, title bar, navigation rail,
//! playback deck, queue, search palette, modals, toasts and input handling.

use std::time::Instant;

use eframe::egui::{
    self, Align, Align2, CentralPanel, Color32, CornerRadius, CursorIcon, FontId, Frame, Id, Key,
    Layout, Margin, Order, PointerButton, Pos2, Rect, RichText, ScrollArea, Sense, Stroke,
    StrokeKind, Ui, Vec2, ViewportCommand,
};
use galaxy_core::discovery::{search_library, SearchHit, SearchKind};
use galaxy_core::genres::mood_color;
use galaxy_core::NodeKind;
use galaxy_spotify::{SOLOIST_DOWNLOAD_URL, SOLOIST_KEY_URL};

use crate::app::{CollectionTab, DragKind, KeysHeld, Modal, MusicGalaxyApp, Section, ToastKind};
use crate::theme::{
    self, divider, icon_button, icon_button_state, medium, paint_icon, pill, rgb3_to_color,
    round_button, sans, section_label, semibold, serif, small_button, text_field, Icon, Theme,
};

pub(crate) fn short(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        text.to_string()
    } else {
        let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

pub(crate) fn format_time(seconds: f32) -> String {
    let s = seconds.max(0.0) as u32;
    format!("{}:{:02}", s / 60, s % 60)
}

fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

impl MusicGalaxyApp {
    // =======================================================================
    // Input (runs before the frame is rendered)
    // =======================================================================

    /// Pointer position used for hover effects. Screenshot mode ignores the
    /// real pointer so a hover card never lands in a captured image.
    fn pointer_pos(&self, ctx: &egui::Context, screen: Rect) -> Pos2 {
        if self.screenshot.is_some() {
            Pos2::new(-4000.0, -4000.0)
        } else {
            ctx.input(|i| i.pointer.latest_pos())
                .unwrap_or_else(|| screen.center())
        }
    }

    pub fn pre_frame(&mut self, ctx: &egui::Context, _dt: f32) {
        let screen = ctx.screen_rect();
        let pointer = self.pointer_pos(ctx, screen);
        self.ui.mouse = pointer;
        let blocked = self.pointer_blocked(pointer);

        let (esc, ctrl_k, slash, space, key_f, key_c, key_t) = ctx.input(|i| {
            (
                i.key_pressed(Key::Escape),
                (i.modifiers.command || i.modifiers.ctrl) && i.key_pressed(Key::K),
                i.key_pressed(Key::Slash),
                i.key_pressed(Key::Space),
                i.key_pressed(Key::F),
                i.key_pressed(Key::C),
                i.key_pressed(Key::T),
            )
        });
        if ctrl_k {
            self.toggle_search(ctx);
        }
        if esc {
            if self.ui.search_open {
                self.close_search();
            } else if self.ui.modal.is_some() {
                let busy = self.ui.connect_pending || self.ui.soloist_pending;
                if !busy {
                    self.ui.modal = None;
                }
            } else if self.cinematic {
                self.cinematic = false;
                self.stop_tour();
            } else if self.ui.section != Section::Universe {
                self.ui.section = Section::Universe;
            } else if self.active_constellation.is_some() {
                self.active_constellation = None;
            } else if self.player.queue_open {
                self.player.queue_open = false;
            } else {
                self.stop_tour();
                self.enter_overview(true);
            }
        }

        let typing = ctx.wants_keyboard_input();
        if self.ui.search_open || self.ui.modal.is_some() || typing {
            self.last_keys = KeysHeld::default();
            if self.ui.search_open || self.ui.modal.is_some() {
                self.drag = None;
            }
            let shift_mod = ctx.input(|i| i.modifiers.shift);
            if self.ui.search_open && !typing && slash {
                // "/" while the palette is open and not editing simply refocuses.
                self.ui.search_focus_pending = true;
            }
            let _ = shift_mod;
            return;
        }

        if slash {
            self.open_search(ctx);
        }
        if space {
            self.toggle_play(ctx);
        }
        if key_f {
            self.toggle_free_flight(ctx);
        }
        if key_c {
            self.toggle_cinematic(ctx);
        }
        if key_t {
            if self.tour_active {
                self.stop_tour();
            } else {
                self.tour_start(ctx);
            }
        }

        // ---------- mouse / trackpad camera control ----------
        let (
            primary_down,
            secondary_down,
            middle_down,
            primary_pressed,
            secondary_pressed,
            middle_pressed,
            delta,
            scroll,
            shift,
        ) = ctx.input(|i| {
            (
                i.pointer.button_down(PointerButton::Primary),
                i.pointer.button_down(PointerButton::Secondary),
                i.pointer.button_down(PointerButton::Middle),
                i.pointer.button_pressed(PointerButton::Primary),
                i.pointer.button_pressed(PointerButton::Secondary),
                i.pointer.button_pressed(PointerButton::Middle),
                i.pointer.delta(),
                i.smooth_scroll_delta.y,
                i.modifiers.shift,
            )
        });
        let sens = self.settings.visual.camera_sensitivity;

        if !blocked {
            if primary_pressed {
                self.drag = Some(if shift {
                    DragKind::Pan
                } else {
                    DragKind::Orbit
                });
                self.stop_tour();
            } else if secondary_pressed || middle_pressed {
                self.drag = Some(DragKind::Pan);
                self.stop_tour();
            }
        }
        if let Some(kind) = self.drag {
            let any_down = primary_down || secondary_down || middle_down;
            if !any_down {
                self.drag = None;
            } else if delta != Vec2::ZERO {
                ctx.set_cursor_icon(CursorIcon::Grabbing);
                match kind {
                    DragKind::Orbit => {
                        if self.camera.free {
                            self.camera.free_yaw -= delta.x * 0.0042 * sens;
                            self.camera.free_pitch =
                                (self.camera.free_pitch - delta.y * 0.0042 * sens).clamp(-1.5, 1.5);
                        } else {
                            self.cam_goal = None;
                            self.camera.yaw -= delta.x * 0.0052 * sens;
                            self.camera.pitch =
                                (self.camera.pitch + delta.y * 0.0042 * sens).clamp(-1.45, 1.45);
                        }
                    }
                    DragKind::Pan => {
                        if !self.camera.free {
                            self.cam_goal = None;
                            self.follow_node = None;
                            let aspect = screen.width() / screen.height().max(1.0);
                            let frame = self.camera.frame(aspect);
                            let world_per_px =
                                2.0 * self.camera.distance * (self.camera.fov_y * 0.5).tan()
                                    / screen.height().max(1.0);
                            self.camera.target += -frame.right * delta.x * world_per_px
                                + frame.up * delta.y * world_per_px;
                        }
                    }
                }
            }
        }
        if scroll != 0.0 && !blocked && self.drag.is_none() {
            if self.camera.free {
                self.stop_tour();
                self.camera.free_pos += self.camera.forward() * scroll * 0.035 * sens;
            } else {
                self.cam_goal = None;
                self.stop_tour();
                self.idle_secs = 0.0;
                let factor = (-scroll * 0.0013 * sens).exp();
                self.camera.distance = (self.camera.distance * factor).clamp(0.45, 3200.0);
            }
        }

        // ---------- free-flight held keys ----------
        self.last_keys = if self.camera.free {
            ctx.input(|i| KeysHeld {
                forward: i.key_down(Key::W) || i.key_down(Key::ArrowUp),
                back: i.key_down(Key::S) || i.key_down(Key::ArrowDown),
                left: i.key_down(Key::A) || i.key_down(Key::ArrowLeft),
                right: i.key_down(Key::D) || i.key_down(Key::ArrowRight),
                up: i.key_down(Key::E),
                down: i.key_down(Key::Q),
                boost: i.modifiers.shift,
            })
        } else {
            KeysHeld::default()
        };
    }

    pub fn toggle_free_flight(&mut self, ctx: &egui::Context) {
        if self.camera.free {
            let eye = self.camera.eye();
            let f = self.camera.forward();
            self.camera.free = false;
            self.camera.target = eye + f * 28.0;
            self.camera.distance = 28.0;
            self.camera.yaw = f.x.atan2(f.z) + std::f32::consts::PI;
            self.camera.pitch = (-self.camera.free_pitch).clamp(-1.35, 1.35);
            self.cam_goal = None;
            self.follow_node = None;
            self.toast(ctx, "Orbit camera restored.", ToastKind::Info);
        } else {
            self.camera.enter_free();
            self.cam_goal = None;
            self.follow_node = None;
            self.stop_tour();
            self.toast(
                ctx,
                "Free flight: W A S D to move, Q / E down and up, Shift to boost, drag to look.",
                ToastKind::Info,
            );
        }
    }

    pub fn open_search(&mut self, _ctx: &egui::Context) {
        self.ui.search_open = true;
        self.ui.search_focus_pending = true;
        self.ui.search_sel = 0;
        self.ui.search_changed_at = Instant::now();
        self.ui.modal = None;
    }

    pub fn close_search(&mut self) {
        self.ui.search_open = false;
        self.ui.search_focus_pending = false;
        self.ui.search_sel = 0;
        self.ui.remote_loading = false;
        self.ui.remote_results.clear();
        self.ui.remote_error = None;
        self.ui.remote_tried.clear();
    }

    pub fn toggle_search(&mut self, ctx: &egui::Context) {
        if self.ui.search_open {
            self.close_search();
        } else {
            self.open_search(ctx);
        }
    }

    pub fn request_cover(&mut self, url: &str) {
        if url.is_empty() || self.ui.cover_cache.contains_key(url) {
            return;
        }
        self.ui
            .cover_cache
            .insert(url.to_string(), crate::app::CoverState::Loading);
        crate::playback::spawn_cover(self.bg_tx.clone(), url.to_string());
    }

    // =======================================================================
    // Root UI pass
    // =======================================================================

    pub fn draw_ui(&mut self, ctx: &egui::Context) {
        let t = self.theme();
        theme::apply_style(ctx, &t);
        let screen = ctx.screen_rect();
        self.ui.block_rects.clear();
        self.ui.labels.clear();

        // First-pass hover target (uses last frame's panel rectangles).
        let pointer = self.pointer_pos(ctx, screen);
        self.ui.mouse = pointer;
        let blocked_prev = self.pointer_blocked(pointer);
        let hover_now = if blocked_prev {
            None
        } else if let Some(hit) = self.ui.labels.iter().find(|l| l.rect.contains(pointer)) {
            Some(hit.index)
        } else {
            self.pick_at(pointer, (screen.width(), screen.height()))
        };
        self.ui.hover_tooltip = hover_now;

        // ---------- 3D stage (bottom layer) ----------
        CentralPanel::default()
            .frame(Frame::new().fill(t.bg_deep))
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                let painter = ui.painter().clone();
                if let Some(tex) = self.egui_tex {
                    painter.image(
                        tex,
                        rect,
                        Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                } else {
                    painter.rect_filled(rect, CornerRadius::ZERO, t.bg_deep);
                }
                self.draw_labels(ui, rect, &t);
            });

        // ---------- chrome ----------
        self.draw_top_bar(ctx, screen, &t);
        self.draw_rail(ctx, screen, &t);
        self.draw_deck(ctx, screen, &t);
        if self.player.queue_open {
            self.draw_queue(ctx, screen, &t);
        }
        if self.ui.show_hints {
            self.draw_hints(ctx, screen, &t);
        }
        self.draw_side_panel(ctx, screen, &t);

        // ---------- overlays ----------
        if self.ui.search_open {
            self.draw_search(ctx, screen, &t);
        }
        if let Some(modal) = self.ui.modal {
            self.draw_modal(ctx, screen, &t, modal);
        }
        self.draw_toasts(ctx, screen, &t);

        // ---------- hover target with fresh panel rectangles ----------
        if self.ui.modal.is_none() && !self.ui.search_open {
            let pointer = self.pointer_pos(ctx, screen);
            self.ui.mouse = pointer;
            let hover = if self.pointer_blocked(pointer) {
                None
            } else if let Some(hit) = self.ui.labels.iter().find(|l| l.rect.contains(pointer)) {
                Some(hit.index)
            } else {
                self.pick_at(pointer, (screen.width(), screen.height()))
            };
            self.hovered = hover;
            self.ui.hover_tooltip = hover;
            if let Some(idx) = hover {
                self.draw_hover_tip(ctx, screen, &t, idx, pointer);
            } else if !self.pointer_blocked(pointer) && self.drag.is_none() {
                ctx.set_cursor_icon(CursorIcon::Crosshair);
            }
        } else {
            self.hovered = None;
            self.ui.hover_tooltip = None;
        }

        // ---------- viewport clicks ----------
        self.handle_view_clicks(ctx, screen, &t);
        self.draw_resize_handles(ctx, screen);
    }

    // =======================================================================
    // Labels
    // =======================================================================

    fn draw_labels(&mut self, ui: &mut Ui, rect: Rect, t: &Theme) {
        let w = rect.width();
        let h = rect.height();
        if w < 8.0 || h < 8.0 {
            return;
        }
        let cam = self.camera.frame(w / h);
        let positions = self.layout.positions_at(self.time);
        let selected = self.selected_index();
        let hovered = self.ui.hover_tooltip;
        let density = self.settings.visual.labels;
        let painter = ui.painter().clone();
        let eye = cam.eye;

        struct Cand {
            idx: usize,
            priority: f32,
            anchor: Pos2,
            text: String,
            font: FontId,
            color: Color32,
            emphasized: bool,
            line_end: Pos2,
        }
        let mut cands: Vec<Cand> = Vec::new();
        for (i, node) in self.layout.nodes.iter().enumerate() {
            let pos = positions[i];
            let depth = (pos - eye).dot(cam.forward);
            if depth <= 0.3 {
                continue;
            }
            let Some((p, _)) = cam.project(pos, (w, h)) else {
                continue;
            };
            if p.x < -70.0 || p.x > w + 70.0 || p.y < -50.0 || p.y > h + 70.0 {
                continue;
            }
            let is_sel = selected == Some(i);
            let is_hov = hovered == Some(i);
            let dist = eye.distance(pos);
            let offset;
            let (font, color, priority, text, base_prio);
            match node.kind {
                NodeKind::Galaxy => {
                    let px = cam.angular_size_px(node.radius, depth, h);
                    if !is_sel && !is_hov && px > h * 0.62 {
                        continue;
                    }
                    offset = (px * 0.40).clamp(8.0, 36.0) + 10.0;
                    font = if is_sel || is_hov {
                        serif(20.0)
                    } else {
                        serif(16.5)
                    };
                    color = if is_sel || is_hov {
                        t.ink
                    } else {
                        blend(t.ink, rgb3_to_color(node.color), 0.40)
                    };
                    priority = if is_sel || is_hov {
                        101.0
                    } else {
                        46.0 + node.brightness * 8.0
                    };
                    text = node.label.clone();
                    base_prio = 0.0;
                }
                NodeKind::Artist => {
                    let near = dist < node.radius * 8.5;
                    let dense_near =
                        density == galaxy_core::LabelDensity::Dense && dist < node.radius * 24.0;
                    let very_near = dist < node.radius * 4.6;
                    if !(is_sel || is_hov || near || dense_near || very_near) {
                        continue;
                    }
                    let px = cam.angular_size_px(0.30 + 0.32 * node.brightness, depth, h);
                    offset = px.max(7.0) + 12.0;
                    font = if is_sel || is_hov {
                        semibold(13.5)
                    } else {
                        medium(12.5)
                    };
                    color = if is_sel || is_hov {
                        t.ink
                    } else {
                        blend(t.ink_soft, rgb3_to_color(node.color), 0.28)
                    };
                    priority = if is_sel || is_hov {
                        101.0
                    } else if near {
                        68.0 + node.brightness * 5.0
                    } else {
                        50.0 + node.brightness * 4.0
                    };
                    text = node.label.clone();
                    base_prio = 0.0;
                }
                NodeKind::Album => {
                    let px = cam.angular_size_px(node.radius, depth, h);
                    let near = px >= 5.0 && dist < 30.0;
                    let dense = density == galaxy_core::LabelDensity::Dense && px >= 2.6;
                    if !(is_sel || is_hov || near || dense) {
                        continue;
                    }
                    offset = (px * 1.32).max(6.0) + 8.0;
                    font = if is_sel || is_hov {
                        semibold(13.0)
                    } else {
                        medium(12.0)
                    };
                    color = if is_sel || is_hov { t.ink } else { t.ink_soft };
                    priority = if is_sel || is_hov {
                        101.0
                    } else {
                        64.0 + px.min(24.0) * 0.12
                    };
                    text = node.label.clone();
                    base_prio = px;
                }
                NodeKind::Track => {
                    let px = cam.angular_size_px(node.radius, depth, h);
                    let album_idx = node.parent;
                    let focus_album = album_idx == selected;
                    let show = is_sel
                        || is_hov
                        || (density == galaxy_core::LabelDensity::Dense && px >= 2.0)
                        || (density == galaxy_core::LabelDensity::Balanced && px >= 5.5)
                        || (focus_album && px >= 2.2)
                        || (node.weight > 0.82 && px >= 3.0);
                    if !show {
                        continue;
                    }
                    offset = (px * 1.9).max(5.0) + 6.0;
                    font = if is_sel || is_hov {
                        semibold(12.0)
                    } else {
                        sans(11.5)
                    };
                    color = if is_sel || is_hov {
                        t.ink
                    } else {
                        t.ink_soft.gamma_multiply(0.9)
                    };
                    priority = if is_sel || is_hov {
                        101.0
                    } else {
                        56.0 + px.min(10.0) * 0.15 + node.weight * 2.0
                    };
                    text = node.label.clone();
                    base_prio = px;
                }
            }
            let _ = base_prio;
            let anchor = Pos2::new(p.x + 0.0, p.y + offset);
            let line_start = Pos2::new(p.x, p.y + offset * 0.42);
            let line_end = Pos2::new(p.x, anchor.y - 2.0);
            cands.push(Cand {
                idx: i,
                priority,
                anchor,
                text,
                font,
                color,
                emphasized: is_sel || is_hov,
                line_end: if line_start.distance(line_end) > 1.0 {
                    line_start
                } else {
                    anchor
                },
            });
        }
        cands.sort_by(|a, b| {
            b.priority
                .partial_cmp(&a.priority)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        let mut occupied: Vec<Rect> = Vec::new();
        let mut hits: Vec<crate::app::LabelHit> = Vec::new();
        let mut drawn = 0usize;
        for c in cands {
            if drawn >= 44 {
                break;
            }
            let text = short(&c.text, 30);
            let galley = painter.layout_no_wrap(text, c.font.clone(), c.color);
            let size = galley.size();
            let label_pos = Pos2::new(c.anchor.x, c.anchor.y);
            let text_rect = Align2::CENTER_TOP.anchor_size(label_pos, size);
            let padded = text_rect.expand2(Vec2::new(8.0, 5.0));
            if occupied.iter().any(|r| r.intersects(padded)) {
                continue;
            }
            // Keep labels inside the window when possible.
            let mut rect2 = text_rect;
            if rect2.left() < 84.0 {
                rect2 = rect2.translate(Vec2::new(84.0 - rect2.left(), 0.0));
            }
            if rect2.right() > rect.width() - 8.0 {
                rect2 = rect2.translate(Vec2::new(rect.width() - 8.0 - rect2.right(), 0.0));
            }
            if rect2.bottom() > rect.bottom() - 96.0 {
                rect2 = rect2.translate(Vec2::new(0.0, rect.bottom() - 96.0 - rect2.bottom()));
            }
            let padded2 = rect2.expand2(Vec2::new(8.0, 5.0));
            if occupied.iter().any(|r| r.intersects(padded2)) {
                continue;
            }
            if c.emphasized {
                painter.line_segment(
                    [
                        Pos2::new(rect2.center().x, c.line_end.y),
                        Pos2::new(rect2.center().x, rect2.top()),
                    ],
                    Stroke::new(1.0_f32, t.alpha(t.accent, 120)),
                );
                painter.rect_filled(
                    padded2,
                    CornerRadius::same(7),
                    Color32::from_black_alpha(165),
                );
                painter.rect_stroke(
                    padded2,
                    CornerRadius::same(7),
                    Stroke::new(1.0_f32, t.alpha(t.accent, 180)),
                    StrokeKind::Inside,
                );
                painter.galley(
                    rect2.left_top() + Vec2::new(1.0, 1.5),
                    galley.clone(),
                    Color32::from_black_alpha(230),
                );
                painter.galley(rect2.left_top(), galley, c.color);
            } else {
                painter.galley(
                    rect2.left_top() + Vec2::new(1.0, 1.5),
                    galley.clone(),
                    Color32::from_black_alpha(235),
                );
                painter.galley(rect2.left_top(), galley, c.color);
            }
            occupied.push(padded2.expand(3.0));
            hits.push(crate::app::LabelHit {
                index: c.idx,
                rect: padded2,
            });
            drawn += 1;
        }
        self.ui.labels = hits;
    }

    fn draw_hover_tip(
        &mut self,
        ctx: &egui::Context,
        screen: Rect,
        t: &Theme,
        idx: usize,
        pointer: Pos2,
    ) {
        let Some(node) = self.layout.nodes.get(idx) else {
            return;
        };
        let width = 296.0;
        let est_h = 96.0;
        let pos = {
            let mut p = pointer + Vec2::new(18.0, 22.0);
            if p.x + width > screen.right() - 10.0 {
                p.x = pointer.x - width - 16.0;
            }
            if p.y + est_h > screen.bottom() - 110.0 {
                p.y = pointer.y - est_h - 12.0;
            }
            p.clamp(
                screen.min + Vec2::new(8.0, 54.0),
                screen.max - Vec2::new(width + 8.0, est_h + 110.0),
            )
        };
        let kind_label = match node.kind {
            NodeKind::Galaxy => "GALAXY",
            NodeKind::Artist => "STAR SYSTEM",
            NodeKind::Album => "PLANET",
            NodeKind::Track => "MOON · TRACK",
        };
        let accent = rgb3_to_color(node.color);
        egui::Area::new(Id::new("mg-hover-tip"))
            .order(Order::Tooltip)
            .fixed_pos(pos)
            .interactable(false)
            .show(ctx, |ui| {
                ui.set_width(width);
                Frame::new()
                    .fill(t.panel_strong)
                    .stroke(Stroke::new(1.0_f32, t.alpha(accent, 150)))
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(Margin::same(13))
                    .show(ui, |ui| {
                        ui.set_width(width - 26.0);
                        ui.horizontal(|ui| {
                            theme::kind_dot(ui, accent, 4.0);
                            ui.label(RichText::new(kind_label).font(semibold(9.5)).color(t.muted));
                        });
                        ui.add_space(-2.0);
                        ui.label(
                            RichText::new(short(&node.label, 34))
                                .font(serif(21.0))
                                .color(t.ink),
                        );
                        ui.add_space(-4.0);
                        ui.label(
                            RichText::new(short(&node.subtitle, 52))
                                .font(sans(12.0))
                                .color(t.ink_soft),
                        );
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new("Click to inspect  ·  Double-click to play")
                                .font(medium(10.5))
                                .color(t.muted),
                        );
                    });
            });
    }

    // =======================================================================
    // Top bar
    // =======================================================================

    fn draw_top_bar(&mut self, ctx: &egui::Context, screen: Rect, t: &Theme) {
        let maxed = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        let area = egui::Area::new(Id::new("mg-top-bar"))
            .order(Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                ui.set_width(screen.width());
                Frame::new()
                    .fill(t.panel_strong)
                    .inner_margin(Margin::symmetric(8, 5))
                    .show(ui, |ui| {
                        ui.set_width(screen.width() - 16.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(7.0, 0.0);
                            // ---------- brand (drag handle) ----------
                            let (brand_rect, brand) = ui.allocate_exact_size(
                                Vec2::new(168.0, 34.0),
                                Sense::click_and_drag(),
                            );
                            paint_brand(ui.painter(), brand_rect, t);
                            if brand.drag_started_by(PointerButton::Primary) {
                                ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                            }
                            if brand.double_clicked() {
                                ctx.send_viewport_cmd(ViewportCommand::Maximized(!maxed));
                            }
                            let _ = brand.on_hover_text(
                                RichText::new("Drag to move · Double-click to maximize")
                                    .font(sans(11.5))
                                    .color(t.ink_soft),
                            );
                            // divider
                            let (d_rect, _) =
                                ui.allocate_exact_size(Vec2::new(1.0, 22.0), Sense::hover());
                            ui.painter().line_segment(
                                [d_rect.center_top(), d_rect.center_bottom()],
                                Stroke::new(1.0_f32, t.line_soft),
                            );

                            // ---------- breadcrumbs ----------
                            let root_label = if self.ui.section == Section::Universe {
                                "Universe".to_string()
                            } else {
                                self.ui.section.label().to_string()
                            };
                            let mut chain: Vec<(Option<usize>, String)> = vec![(None, root_label)];
                            if self.ui.section == Section::Universe {
                                let mut cur = self.selected_index();
                                let mut guard = 0;
                                let mut rev = Vec::new();
                                while let Some(i) = cur {
                                    let n = &self.layout.nodes[i];
                                    rev.push((Some(i), short(&n.label, 18)));
                                    cur = n.parent;
                                    guard += 1;
                                    if guard > 6 {
                                        break;
                                    }
                                }
                                rev.reverse();
                                chain.extend(rev);
                            }
                            // Limit to keep the bar clean on small windows.
                            if chain.len() > 5 {
                                let tail = chain.split_off(chain.len() - 4);
                                chain.truncate(1);
                                chain.push((None, "…".to_string()));
                                chain.extend(tail);
                            }
                            for (ci, (idx_opt, label)) in chain.iter().enumerate() {
                                let last = ci + 1 == chain.len();
                                let font = if last {
                                    serif(16.0)
                                } else {
                                    crate::theme::medium(12.0)
                                };
                                let color = if last { t.ink } else { t.muted };
                                let galley =
                                    ui.painter()
                                        .layout_no_wrap(label.clone(), font.clone(), color);
                                let size = galley.size();
                                let (r, resp) = ui.allocate_exact_size(
                                    Vec2::new(size.x + 10.0, 28.0),
                                    Sense::click(),
                                );
                                if resp.hovered() && !last {
                                    ui.painter().rect_filled(
                                        r,
                                        CornerRadius::same(7),
                                        t.alpha(t.bg_raised, 160),
                                    );
                                }
                                let c = if resp.hovered() { t.ink } else { color };
                                ui.painter().galley(
                                    Pos2::new(r.left() + 5.0, r.center().y - size.y * 0.5),
                                    ui.painter().layout_no_wrap(label.clone(), font, c),
                                    c,
                                );
                                if resp.clicked() {
                                    if let Some(idx) = idx_opt {
                                        self.focus_node(*idx, true);
                                        self.ui.section = Section::Universe;
                                    } else if label != "…" {
                                        self.stop_tour();
                                        self.enter_overview(true);
                                        self.ui.section = Section::Universe;
                                    }
                                }
                                if !last {
                                    let (cr, _) = ui
                                        .allocate_exact_size(Vec2::new(14.0, 20.0), Sense::hover());
                                    paint_icon(
                                        ui.painter(),
                                        cr.center(),
                                        11.0,
                                        Icon::ChevronRight,
                                        t.faint,
                                    );
                                }
                            }

                            // ---------- right side, laid out right to left ----------
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
                                // window controls
                                if win_button(ui, Icon::Close, t, true).clicked() {
                                    ctx.send_viewport_cmd(ViewportCommand::Close);
                                }
                                let max_icon = if maxed { Icon::Restore } else { Icon::Maximize };
                                if win_button(ui, max_icon, t, false).clicked() {
                                    ctx.send_viewport_cmd(ViewportCommand::Maximized(!maxed));
                                }
                                if win_button(ui, Icon::Minimize, t, false).clicked() {
                                    ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                                }
                                ui.add_space(8.0);

                                // Spotify / source status chip
                                let (status_text, dot_color) = if self.sync.active {
                                    ("Syncing…".to_string(), t.accent)
                                } else if self.is_demo {
                                    ("Demo observatory".to_string(), t.violet)
                                } else if self.soloist.connected {
                                    ("Soloist live".to_string(), t.good)
                                } else if self.session.is_some() {
                                    ("Spotify connected".to_string(), t.good)
                                } else {
                                    ("Spotify cached".to_string(), t.accent)
                                };
                                if status_chip(ui, &status_text, dot_color, t).clicked() {
                                    self.open_connect();
                                }
                                // Sync button
                                if self.session.is_some() || !self.is_demo {
                                    let label = if self.sync.active { "Syncing" } else { "Sync" };
                                    let btn = egui::Button::new(
                                        RichText::new(label)
                                            .font(semibold(11.5))
                                            .color(if self.sync.active { t.muted } else { t.ink }),
                                    )
                                    .fill(t.alpha(t.bg_raised, 180))
                                    .stroke(Stroke::new(1.0_f32, t.line_soft))
                                    .corner_radius(CornerRadius::same(99))
                                    .min_size(Vec2::new(52.0, 28.0));
                                    let resp = ui.add_enabled(!self.sync.active, btn);
                                    if resp
                                        .on_hover_text(
                                            RichText::new(if self.is_demo {
                                                "Connect Spotify to import your library"
                                            } else {
                                                "Refresh your Spotify library"
                                            })
                                            .font(sans(11.5))
                                            .color(t.ink_soft),
                                        )
                                        .clicked()
                                    {
                                        if self.session.is_some() {
                                            self.start_sync(ctx);
                                        } else {
                                            self.open_connect();
                                        }
                                    }
                                }
                                if icon_button(ui, Icon::Disc, 28.0, t, "Spotify Soloist").clicked()
                                {
                                    self.open_soloist();
                                }
                                ui.add_space(4.0);

                                // search pill
                                let sw = if screen.width() < 1280.0 {
                                    196.0
                                } else {
                                    264.0
                                };
                                let (srect, sresp) =
                                    ui.allocate_exact_size(Vec2::new(sw, 30.0), Sense::click());
                                let hovered = sresp.hovered();
                                ui.painter().rect_filled(
                                    srect,
                                    CornerRadius::same(15),
                                    if hovered {
                                        t.alpha(t.bg_raised, 245)
                                    } else {
                                        t.field
                                    },
                                );
                                ui.painter().rect_stroke(
                                    srect,
                                    CornerRadius::same(15),
                                    Stroke::new(
                                        1.0_f32,
                                        if hovered {
                                            t.alpha(t.accent, 170)
                                        } else {
                                            t.line_soft
                                        },
                                    ),
                                    StrokeKind::Inside,
                                );
                                paint_icon(
                                    ui.painter(),
                                    srect.left_center() + Vec2::new(16.0, 0.0),
                                    13.0,
                                    Icon::Search,
                                    t.muted,
                                );
                                ui.painter().text(
                                    srect.left_center() + Vec2::new(29.0, 0.0),
                                    Align2::LEFT_CENTER,
                                    "Search the sky…",
                                    sans(12.5),
                                    t.muted,
                                );
                                let hint_rect = Rect::from_min_size(
                                    Pos2::new(srect.right() - 46.0, srect.center().y - 9.0),
                                    Vec2::new(38.0, 18.0),
                                );
                                ui.painter().rect_filled(
                                    hint_rect,
                                    CornerRadius::same(6),
                                    t.alpha(t.line, 150),
                                );
                                ui.painter().text(
                                    hint_rect.center(),
                                    Align2::CENTER_CENTER,
                                    "Ctrl K",
                                    medium(9.0),
                                    t.ink_soft,
                                );
                                if sresp.clicked() {
                                    self.open_search(ctx);
                                }
                                if sresp.hovered() {
                                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                }
                            });
                        });
                    });
            });
        self.ui.block_rects.push(area.response.rect);
    }

    // =======================================================================
    // Left navigation rail
    // =======================================================================

    fn draw_rail(&mut self, ctx: &egui::Context, screen: Rect, t: &Theme) {
        let pos = Pos2::new(screen.left() + 12.0, screen.top() + 58.0);
        let area = egui::Area::new(Id::new("mg-rail"))
            .order(Order::Foreground)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(t.panel_soft)
                    .stroke(Stroke::new(1.0_f32, t.line_soft))
                    .corner_radius(CornerRadius::same(22))
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        ui.set_width(54.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(0.0, 4.0);
                            for section in Section::ALL {
                                let active = self.ui.section == section;
                                let (rect, resp) =
                                    ui.allocate_exact_size(Vec2::new(54.0, 48.0), Sense::click());
                                paint_rail_item(
                                    ui,
                                    rect,
                                    &resp,
                                    t,
                                    section.icon(),
                                    section.label(),
                                    active,
                                );
                                if resp.clicked() {
                                    self.ui.section = section;
                                    if section != Section::Universe {
                                        self.cinematic = false;
                                        self.stop_tour();
                                    }
                                }
                            }
                            ui.add_space(2.0);
                            divider(ui, t);
                            ui.add_space(2.0);
                            let (rect, resp) =
                                ui.allocate_exact_size(Vec2::new(54.0, 42.0), Sense::click());
                            paint_rail_item(
                                ui,
                                rect,
                                &resp,
                                t,
                                Icon::Camera,
                                "Cinema",
                                self.cinematic,
                            );
                            if resp.clicked() {
                                self.toggle_cinematic(ctx);
                            }
                            let (rect, resp) =
                                ui.allocate_exact_size(Vec2::new(54.0, 42.0), Sense::click());
                            paint_rail_item(
                                ui,
                                rect,
                                &resp,
                                t,
                                Icon::Compass,
                                "Tour",
                                self.tour_active,
                            );
                            if resp.clicked() {
                                if self.tour_active {
                                    self.stop_tour();
                                } else {
                                    self.tour_start(ctx);
                                }
                            }
                        });
                    });
            });
        self.ui.block_rects.push(area.response.rect);
    }

    // =======================================================================
    // Playback deck + queue
    // =======================================================================

    fn draw_deck(&mut self, ctx: &egui::Context, screen: Rect, t: &Theme) {
        let deck_w = (screen.width() - 150.0)
            .clamp(540.0, 860.0)
            .min(screen.width() - 20.0);
        let area = egui::Area::new(Id::new("mg-deck"))
            .order(Order::Foreground)
            .anchor(Align2::CENTER_BOTTOM, [0.0, -12.0])
            .show(ctx, |ui| {
                ui.set_width(deck_w);
                let inner_w = deck_w - 28.0;
                let frame_resp = Frame::new()
                    .fill(t.panel_strong)
                    .stroke(Stroke::new(1.0_f32, t.line_soft))
                    .corner_radius(CornerRadius::same(22))
                    .inner_margin(Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.set_width(inner_w);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(8.0, 0.0);
                            let left_w = if inner_w < 680.0 { 142.0 } else { 186.0 };
                            let right_w = if inner_w < 680.0 { 34.0 } else { 128.0 };
                            let center_w = (inner_w - left_w - right_w - 16.0).max(180.0);

                            // ---------- now playing ----------
                            ui.allocate_ui_with_layout(
                                Vec2::new(left_w, 50.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    self.deck_now_playing(ui, t, left_w);
                                },
                            );

                            // ---------- transport + progress ----------
                            ui.allocate_ui_with_layout(
                                Vec2::new(center_w, 50.0),
                                Layout::top_down(Align::Center),
                                |ui| {
                                    self.deck_transport(ui, ctx, t, center_w);
                                },
                            );

                            // ---------- extras ----------
                            ui.allocate_ui_with_layout(
                                Vec2::new(right_w, 50.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
                                    let active = self.player.queue_open;
                                    let (rect, resp) = ui
                                        .allocate_exact_size(Vec2::new(30.0, 30.0), Sense::click());
                                    if active || resp.hovered() {
                                        ui.painter().rect_filled(
                                            rect,
                                            CornerRadius::same(9),
                                            t.alpha(t.bg_raised, 220),
                                        );
                                    }
                                    paint_icon(
                                        ui.painter(),
                                        rect.center(),
                                        16.0,
                                        Icon::Queue,
                                        if active { t.accent } else { t.ink_soft },
                                    );
                                    let count_tip =
                                        format!("Queue · {} tracks", self.player.queue.len());
                                    if resp
                                        .on_hover_text(
                                            RichText::new(count_tip)
                                                .font(sans(11.5))
                                                .color(t.ink_soft),
                                        )
                                        .clicked()
                                    {
                                        self.player.queue_open = !self.player.queue_open;
                                    }
                                    if inner_w >= 680.0 {
                                        let (vr, vresp) = ui.allocate_exact_size(
                                            Vec2::new(26.0, 30.0),
                                            Sense::click(),
                                        );
                                        if vresp.hovered() {
                                            ui.painter().rect_filled(
                                                vr,
                                                CornerRadius::same(8),
                                                t.alpha(t.bg_raised, 200),
                                            );
                                        }
                                        paint_icon(
                                            ui.painter(),
                                            vr.center(),
                                            16.0,
                                            Icon::Volume,
                                            if self.player.volume <= 0.01 {
                                                t.muted
                                            } else {
                                                t.ink_soft
                                            },
                                        );
                                        if vresp.clicked() {
                                            let v =
                                                if self.player.volume > 0.01 { 0.0 } else { 0.6 };
                                            self.set_volume(v);
                                        }
                                        ui.spacing_mut().slider_width = 58.0;
                                        let mut v = self.player.volume;
                                        if ui
                                            .add(
                                                egui::Slider::new(&mut v, 0.0..=1.0)
                                                    .show_value(false),
                                            )
                                            .changed()
                                        {
                                            self.set_volume(v);
                                        }
                                    }
                                },
                            );
                        });
                    });
                self.ui.block_rects.push(frame_resp.response.rect);
            });
        let _ = area;
    }

    fn deck_now_playing(&mut self, ui: &mut Ui, t: &Theme, width: f32) {
        let track = self
            .player
            .current_track
            .as_ref()
            .and_then(|id| self.library.track(id))
            .cloned();
        let (title, artist, cover_url, color, initial) = if let Some(track) = &track {
            let album = self.library.album(&track.album_id);
            let cover = track
                .cover_url
                .clone()
                .or_else(|| album.and_then(|a| a.cover_url.clone()));
            let color = match album {
                Some(a) => rgb3_to_color(mood_color(
                    &a.vibe,
                    &a.genre_id,
                    self.settings.visual.color_mode,
                )),
                None => t.accent,
            };
            (
                track.name.clone(),
                track.artist_name.clone(),
                cover,
                color,
                track.name.chars().next().unwrap_or('•').to_string(),
            )
        } else if let Some(remote) = &self.player.remote_now {
            (
                short(remote, 40),
                "Spotify playback".to_string(),
                self.soloist
                    .playback
                    .as_ref()
                    .and_then(|p| p.cover_url.clone()),
                t.accent,
                remote.chars().next().unwrap_or('•').to_string(),
            )
        } else {
            (
                "The observatory is quiet".to_string(),
                "Press play to wake the galaxies".to_string(),
                None,
                t.accent,
                "✦".to_string(),
            )
        };
        self.draw_cover(ui, t, cover_url.as_deref(), color, &initial, 44.0);
        ui.add_space(2.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(0.0, 1.0);
            let max_chars = if width < 160.0 { 19 } else { 26 };
            ui.label(
                RichText::new(short(&title, max_chars))
                    .font(semibold(13.0))
                    .color(t.ink),
            );
            ui.label(
                RichText::new(short(&artist, max_chars + 2))
                    .font(sans(11.0))
                    .color(t.muted),
            );
            let source = if self.is_demo {
                "DEMO · GENERATIVE SOUNDSCAPE"
            } else if self.soloist.connected {
                "SPOTIFY · SOLOIST"
            } else {
                "SPOTIFY · WEB API"
            };
            ui.label(
                RichText::new(source)
                    .font(semibold(8.0))
                    .color(if self.is_demo { t.violet } else { t.ion }),
            );
        });
    }

    fn deck_transport(&mut self, ui: &mut Ui, ctx: &egui::Context, t: &Theme, width: f32) {
        let controls_w = 196.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
            let pad = ((width - controls_w) * 0.5).max(0.0);
            ui.add_space(pad);
            if icon_button_state(ui, Icon::Shuffle, 28.0, t, "Shuffle", self.player.shuffle)
                .clicked()
            {
                self.toggle_shuffle(ctx);
            }
            if icon_button(ui, Icon::Prev, 28.0, t, "Previous").clicked() {
                self.prev_track(ctx);
            }
            let play_icon = if self.player.playing {
                Icon::Pause
            } else {
                Icon::Play
            };
            if round_button(
                ui,
                play_icon,
                38.0,
                t.accent,
                t.on_accent,
                t,
                "Play / Pause  ·  Space",
            )
            .clicked()
            {
                self.toggle_play(ctx);
            }
            if icon_button(ui, Icon::Next, 28.0, t, "Next").clicked() {
                self.next_track(ctx, false);
            }
            if icon_button_state(
                ui,
                Icon::Repeat,
                28.0,
                t,
                "Repeat queue",
                self.player.repeat_all,
            )
            .clicked()
            {
                self.toggle_repeat();
            }
        });
        ui.add_space(2.0);
        let dur = if self.player.duration > 0.0 {
            self.player.duration
        } else {
            self.soloist
                .playback
                .as_ref()
                .map(|p| p.duration_ms as f32 / 1000.0)
                .unwrap_or(0.0)
        };
        let pos = self.player.position.clamp(0.0, dur.max(0.0));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 0.0);
            ui.allocate_ui_with_layout(
                Vec2::new(32.0, 14.0),
                Layout::right_to_left(Align::Center),
                |ui| {
                    ui.label(
                        RichText::new(format_time(pos))
                            .font(crate::theme::medium(10.0))
                            .color(t.muted),
                    );
                },
            );
            let bar_w = (width - 32.0 - 32.0 - 12.0 - 8.0).max(80.0);
            let (rect, resp) =
                ui.allocate_exact_size(Vec2::new(bar_w, 14.0), Sense::click_and_drag());
            let frac = if dur > 0.0 {
                (pos / dur).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let hovered = resp.hovered() || resp.dragged();
            let line_y = rect.center().y;
            ui.painter().line_segment(
                [
                    Pos2::new(rect.left(), line_y),
                    Pos2::new(rect.right(), line_y),
                ],
                Stroke::new(3.0_f32, t.alpha(t.line, 210)),
            );
            let fill_x = rect.left() + rect.width() * frac;
            ui.painter().line_segment(
                [Pos2::new(rect.left(), line_y), Pos2::new(fill_x, line_y)],
                Stroke::new(3.0_f32, t.accent),
            );
            ui.painter().circle_filled(
                Pos2::new(fill_x, line_y),
                if hovered { 5.0 } else { 3.5 },
                t.accent_hi,
            );
            if resp.clicked() || resp.dragged() {
                if let Some(p) = resp.interact_pointer_pos() {
                    let f = ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
                    self.seek_fraction(f, ctx);
                }
            }
            if resp.hovered() {
                ctx.set_cursor_icon(CursorIcon::PointingHand);
            }
            ui.label(
                RichText::new(format_time(dur))
                    .font(crate::theme::medium(10.0))
                    .color(t.muted),
            );
        });
    }

    fn draw_queue(&mut self, ctx: &egui::Context, screen: Rect, t: &Theme) {
        let width = 360.0;
        let max_h = (screen.height() * 0.48).clamp(180.0, 420.0);
        let area = egui::Area::new(Id::new("mg-queue"))
            .order(Order::Foreground)
            .anchor(Align2::RIGHT_BOTTOM, [-16.0, -102.0])
            .show(ctx, |ui| {
                ui.set_width(width);
                Frame::new()
                    .fill(t.panel_strong)
                    .stroke(Stroke::new(1.0_f32, t.line_soft))
                    .corner_radius(CornerRadius::same(16))
                    .inner_margin(Margin::same(14))
                    .show(ui, |ui| {
                        ui.set_width(width - 28.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Queue").font(serif(22.0)).color(t.ink));
                            ui.label(
                                RichText::new(format!("{} tracks", self.player.queue.len()))
                                    .font(sans(11.5))
                                    .color(t.muted),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if icon_button(ui, Icon::Close, 26.0, t, "Close queue").clicked() {
                                    self.player.queue_open = false;
                                }
                            });
                        });
                        divider(ui, t);
                        if self.player.queue.is_empty() {
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new("Nothing is queued yet. Play a galaxy, artist or album to fill the queue.")
                                    .font(sans(12.0))
                                    .color(t.muted),
                            );
                        } else {
                            let list_h = max_h - 70.0;
                            ScrollArea::vertical()
                                .max_height(list_h)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    let current_idx = self.player.queue_index;
                                    let mut jump: Option<usize> = None;
                                    let mut remove: Option<usize> = None;
                                    for (qi, tid) in self.player.queue.iter().enumerate() {
                                        let Some(track) = self.library.track(tid) else { continue };
                                        let is_current = current_idx == Some(qi);
                                        let (rect, resp) = ui.allocate_exact_size(
                                            Vec2::new(ui.available_width(), 40.0),
                                            Sense::click(),
                                        );
                                        if resp.hovered() {
                                            ui.painter().rect_filled(rect, CornerRadius::same(8), t.alpha(t.bg_raised, 180));
                                        }
                                        if is_current {
                                            ui.painter().rect_filled(rect, CornerRadius::same(8), t.alpha(t.accent, 26));
                                            ui.painter().circle_filled(rect.left_center() + Vec2::new(9.0, 0.0), 3.0, t.accent);
                                        } else {
                                            ui.painter().text(
                                                rect.left_center() + Vec2::new(9.0, 0.0),
                                                Align2::CENTER_CENTER,
                                                format!("{}", qi + 1),
                                                crate::theme::medium(10.0),
                                                t.faint,
                                            );
                                        }
                                        ui.painter().text(
                                            rect.left_center() + Vec2::new(24.0, -7.5),
                                            Align2::LEFT_CENTER,
                                            short(&track.name, 32),
                                            semibold(12.0),
                                            if is_current { t.ink } else { t.ink_soft },
                                        );
                                        ui.painter().text(
                                            rect.left_center() + Vec2::new(24.0, 8.0),
                                            Align2::LEFT_CENTER,
                                            short(&track.artist_name, 34),
                                            sans(10.5),
                                            t.muted,
                                        );
                                        let xr = Rect::from_center_size(rect.right_center() - Vec2::new(14.0, 0.0), Vec2::splat(24.0));
                                        let xresp = ui.interact(xr, Id::new(("queue-remove", qi)), Sense::click());
                                        if xresp.hovered() {
                                            ui.painter().rect_filled(xr, CornerRadius::same(6), t.alpha(t.danger, 32));
                                        }
                                        paint_icon(ui.painter(), xr.center(), 11.0, Icon::Close, if xresp.hovered() { t.danger } else { t.faint });
                                        if resp.clicked() {
                                            jump = Some(qi);
                                        }
                                        if xresp.clicked() {
                                            remove = Some(qi);
                                        }
                                    }
                                    if let Some(j) = jump {
                                        self.play_queue_index(j, ctx);
                                    }
                                    if let Some(r) = remove {
                                        self.remove_queue_at(r);
                                    }
                                });
                        }
                    });
            });
        self.ui.block_rects.push(area.response.rect);
    }

    fn draw_hints(&mut self, ctx: &egui::Context, screen: Rect, t: &Theme) {
        let area = egui::Area::new(Id::new("mg-hints"))
            .order(Order::Foreground)
            .anchor(Align2::LEFT_BOTTOM, [92.0, -104.0])
            .show(ctx, |ui| {
                ui.set_width(296.0);
                Frame::new()
                    .fill(t.panel_strong)
                    .stroke(Stroke::new(1.0_f32, t.line_soft))
                    .corner_radius(CornerRadius::same(16))
                    .inner_margin(Margin::same(14))
                    .show(ui, |ui| {
                        ui.set_width(268.0);
                        ui.horizontal(|ui| {
                            paint_icon(ui.painter(), ui.cursor().left_center() + Vec2::new(8.0, 8.0), 15.0, Icon::Info, t.accent);
                            ui.add_space(14.0);
                            ui.label(RichText::new("Welcome to the observatory").font(serif(19.0)).color(t.ink));
                        });
                        ui.label(
                            RichText::new("Drag to orbit · scroll to zoom · click an object to inspect it · double-click to play it.")
                                .font(sans(12.0))
                                .color(t.ink_soft),
                        );
                        ui.label(
                            RichText::new("This is a demo universe. Connect Spotify in Settings to chart your own library.")
                                .font(sans(11.5))
                                .color(t.muted),
                        );
                        ui.horizontal(|ui| {
                            if small_button(ui, t, "Got it").clicked() {
                                self.ui.show_hints = false;
                                self.settings.seeing_hints = false;
                                self.settings_dirty = true;
                            }
                            if small_button(ui, t, "Connect Spotify").clicked() {
                                self.ui.show_hints = false;
                                self.settings.seeing_hints = false;
                                self.settings_dirty = true;
                                self.open_connect();
                            }
                        });
                    });
            });
        self.ui.block_rects.push(area.response.rect);
        let _ = screen;
    }

    // =======================================================================
    // Search palette
    // =======================================================================

    fn draw_search(&mut self, ctx: &egui::Context, screen: Rect, t: &Theme) {
        // Dim backdrop, click outside closes.
        egui::Area::new(Id::new("mg-search-backdrop"))
            .order(Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter()
                    .rect_filled(rect, CornerRadius::ZERO, Color32::from_black_alpha(120));
                if resp.clicked() {
                    self.close_search();
                }
            });
        let width = (screen.width() - 40.0).min(640.0);
        let pos = Pos2::new(screen.center().x - width * 0.5, screen.top() + 70.0);
        let area = egui::Area::new(Id::new("mg-search"))
            .order(Order::Foreground)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                ui.set_width(width);
                Frame::new()
                    .fill(t.panel_strong)
                    .stroke(Stroke::new(1.0_f32, t.alpha(t.accent, 90)))
                    .corner_radius(CornerRadius::same(18))
                    .inner_margin(Margin::same(14))
                    .show(ui, |ui| {
                        ui.set_width(width - 28.0);
                        // Input row
                        ui.horizontal(|ui| {
                            let (ir, _) = ui.allocate_exact_size(Vec2::new(22.0, 26.0), Sense::hover());
                            paint_icon(ui.painter(), ir.center(), 16.0, Icon::Search, t.accent);
                            let edit = ui.add(
                                egui::TextEdit::singleline(&mut self.ui.search_query)
                                    .hint_text(RichText::new("Search tracks, artists, albums, galaxies…").font(sans(16.0)).color(t.muted))
                                    .font(sans(17.0))
                                    .text_color(t.ink)
                                    .frame(false)
                                    .desired_width((width - 28.0 - 22.0 - 54.0 - 8.0).max(120.0)),
                            );
                            if self.ui.search_focus_pending {
                                edit.request_focus();
                                self.ui.search_focus_pending = false;
                            }
                            if edit.changed() {
                                self.ui.search_sel = 0;
                                self.ui.search_changed_at = Instant::now();
                                if self.ui.search_query.trim() != self.ui.remote_tried {
                                    self.ui.remote_error = None;
                                    self.ui.remote_loading = false;
                                }
                            }
                            let (kr, _) = ui.allocate_exact_size(Vec2::new(42.0, 20.0), Sense::hover());
                            ui.painter().rect_filled(kr, CornerRadius::same(6), t.alpha(t.line, 140));
                            ui.painter().text(kr.center(), Align2::CENTER_CENTER, "Esc", crate::theme::medium(9.0), t.ink_soft);
                        });
                        divider(ui, t);

                        // Keyboard navigation
                        let local_hits: Vec<SearchHit> =
                            search_library(&self.library, &self.ui.search_query, 14);
                        let remote_count = if self.ui.remote_loading || !self.ui.remote_results.is_empty() {
                            self.ui.remote_results.len()
                        } else {
                            0
                        };
                        let total = local_hits.len() + remote_count;
                        let (down, up, enter) = ctx.input(|i| {
                            (i.key_pressed(Key::ArrowDown), i.key_pressed(Key::ArrowUp), i.key_pressed(Key::Enter))
                        });
                        if down && total > 0 {
                            self.ui.search_sel = (self.ui.search_sel + 1) % total;
                        }
                        if up && total > 0 {
                            self.ui.search_sel = if self.ui.search_sel == 0 { total - 1 } else { self.ui.search_sel - 1 };
                        }
                        if self.ui.search_sel >= total {
                            self.ui.search_sel = 0;
                        }

                        let mut activate: Option<usize> = None;
                        let mut remote_activate: Option<usize> = None;

                        ScrollArea::vertical()
                            .max_height(400.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                if self.ui.search_query.trim().is_empty() {
                                    ui.add_space(8.0);
                                    ui.label(
                                        RichText::new("Start typing to chart a course. Try a mood, a galaxy, an artist or a track.")
                                            .font(sans(12.5))
                                            .color(t.muted),
                                    );
                                    ui.add_space(6.0);
                                    ui.horizontal_wrapped(|ui| {
                                        section_label(ui, t, "Jump to a galaxy");
                                        let galaxies: Vec<(String, String)> = self
                                            .layout
                                            .galaxies()
                                            .take(6)
                                            .map(|(_, n)| (n.entity_id.clone(), n.label.clone()))
                                            .collect();
                                        for (gid, name) in galaxies {
                                            if crate::theme::small_button(ui, t, &name).clicked() {
                                                if let Some(idx) = self.layout.node_index(&format!("galaxy:{gid}")) {
                                                    self.focus_node(idx, true);
                                                    self.ui.section = Section::Universe;
                                                    self.close_search();
                                                }
                                            }
                                        }
                                    });
                                } else if local_hits.is_empty() {
                                    ui.add_space(8.0);
                                    ui.label(
                                        RichText::new(format!("No objects named “{}” in your library.", short(self.ui.search_query.trim(), 30)))
                                            .font(sans(12.5))
                                            .color(t.muted),
                                    );
                                } else {
                                    ui.add_space(4.0);
                                    section_label(ui, t, "In your universe");
                                }
                                for (hi, hit) in local_hits.iter().enumerate() {
                                    let selected = self.ui.search_sel == hi;
                                    if search_row(ui, t, hit, selected).clicked() {
                                        activate = Some(hi);
                                    }
                                }

                                // Spotify remote results
                                if self.session.is_some() && !self.library.source.is_demo() && self.ui.search_query.trim().chars().count() >= 2 {
                                    ui.add_space(8.0);
                                    divider(ui, t);
                                    ui.add_space(4.0);
                                    ui.horizontal(|ui| {
                                        section_label(ui, t, "Search Spotify");
                                        if self.ui.remote_loading {
                                            ui.label(RichText::new("Searching…").font(sans(11.0)).color(t.muted));
                                        }
                                    });
                                    if let Some(err) = &self.ui.remote_error {
                                        ui.label(RichText::new(short(err, 80)).font(sans(11.5)).color(t.danger));
                                    }
                                    if self.ui.remote_results.is_empty() && !self.ui.remote_loading && self.ui.remote_error.is_none() {
                                        ui.label(
                                            RichText::new("Spotify results appear here after you pause typing.")
                                                .font(sans(11.5))
                                                .color(t.muted),
                                        );
                                    }
                                    for (ri, item) in self.ui.remote_results.iter().enumerate() {
                                        let selected = self.ui.search_sel == local_hits.len() + ri;
                                        if remote_row(ui, t, item, selected).clicked() {
                                            remote_activate = Some(ri);
                                        }
                                    }
                                }
                                ui.add_space(4.0);
                            });

                        // Footer hints
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Arrows to move  ·  Enter to open  ·  Esc to close").font(sans(10.5)).color(t.faint));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(RichText::new(format!("{} objects", self.library.tracks.len())).font(sans(10.5)).color(t.faint));
                            });
                        });

                        if let Some(ri) = remote_activate {
                            if let Some(item) = self.ui.remote_results.get(ri).cloned() {
                                self.play_remote(&item, ctx);
                            }
                        }
                        if let Some(hi) = activate.or(if enter && total > 0 { Some(self.ui.search_sel) } else { None }) {
                            if hi < local_hits.len() {
                                self.activate_search_hit(&local_hits[hi], ctx);
                            } else {
                                let ri = hi - local_hits.len();
                                if let Some(item) = self.ui.remote_results.get(ri).cloned() {
                                    self.play_remote(&item, ctx);
                                }
                            }
                        }
                    });
            });
        self.ui.block_rects.push(area.response.rect);
        // Full-screen modal-like backdrop blocks viewport clicks.
        self.ui.block_rects.push(screen);
    }

    fn activate_search_hit(&mut self, hit: &SearchHit, ctx: &egui::Context) {
        match hit.kind {
            SearchKind::Playlist => {
                let cid = format!("constellation:playlist:{}", hit.entity_id);
                self.close_search();
                self.ui.section = Section::Collection;
                self.ui.collection_tab = CollectionTab::Playlists;
                if self.constellations.iter().any(|c| c.id == cid) {
                    self.active_constellation = Some(cid);
                }
            }
            _ => {
                if let Some(node_id) = &hit.node_id {
                    self.close_search();
                    self.ui.section = Section::Universe;
                    self.stop_tour();
                    if self.focus_on_node_id(node_id, true) {
                        ctx.request_repaint();
                    }
                } else {
                    self.close_search();
                    self.toast(
                        ctx,
                        "That object is not in the current sky.",
                        ToastKind::Info,
                    );
                }
            }
        }
    }

    // =======================================================================
    // Modals
    // =======================================================================

    fn draw_modal(&mut self, ctx: &egui::Context, screen: Rect, t: &Theme, modal: Modal) {
        egui::Area::new(Id::new("mg-modal-backdrop"))
            .order(Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter()
                    .rect_filled(rect, CornerRadius::ZERO, Color32::from_black_alpha(158));
            });
        self.ui.block_rects.push(screen);

        let mw = (screen.width() - 48.0).min(540.0);
        let area = egui::Area::new(Id::new("mg-modal"))
            .order(Order::Foreground)
            .anchor(Align2::CENTER_CENTER, [0.0, -8.0])
            .show(ctx, |ui| {
                ui.set_width(mw);
                Frame::new()
                    .fill(t.panel_strong)
                    .stroke(Stroke::new(1.0_f32, t.line))
                    .corner_radius(CornerRadius::same(20))
                    .inner_margin(Margin::same(20))
                    .show(ui, |ui| {
                        ui.set_width(mw - 40.0);
                        match modal {
                            Modal::Connect => self.modal_connect(ui, ctx, t),
                            Modal::Soloist => self.modal_soloist(ui, ctx, t),
                            Modal::CreatePlaylist => self.modal_create_playlist(ui, ctx, t),
                            Modal::AddToPlaylist => self.modal_add_to_playlist(ui, ctx, t),
                        }
                    });
            });
        self.ui.block_rects.push(area.response.rect);
    }

    fn modal_header(&mut self, ui: &mut Ui, t: &Theme, title: &str, subtitle: &str, busy: bool) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new(title).font(serif(27.0)).color(t.ink));
                if !subtitle.is_empty() {
                    ui.add_space(-3.0);
                    ui.label(RichText::new(subtitle).font(sans(12.0)).color(t.muted));
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let resp = ui
                    .add_enabled_ui(!busy, |ui| icon_button(ui, Icon::Close, 28.0, t, "Close"))
                    .inner;
                if resp.clicked() {
                    self.ui.modal = None;
                }
            });
        });
        ui.add_space(4.0);
    }

    fn modal_connect(&mut self, ui: &mut Ui, ctx: &egui::Context, t: &Theme) {
        let busy = self.ui.connect_pending;
        self.modal_header(
            ui,
            t,
            "Connect Spotify",
            "Bring your own library into orbit with Spotify's Web API.",
            busy,
        );
        if let Some(session) = &self.session {
            Frame::new()
                .fill(t.alpha(t.good, 20))
                .stroke(Stroke::new(1.0_f32, t.alpha(t.good, 90)))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                        ui.painter().circle_filled(r.center(), 4.0, t.good);
                        ui.label(
                            RichText::new(format!(
                                "Signed in as {}",
                                session
                                    .display_name
                                    .clone()
                                    .unwrap_or_else(|| "Spotify listener".into())
                            ))
                            .font(semibold(13.0))
                            .color(t.ink),
                        );
                    });
                    if let Some(product) = &session.product {
                        ui.label(
                            RichText::new(format!("Account: {product}"))
                                .font(sans(11.5))
                                .color(t.muted),
                        );
                    }
                    ui.label(
                        RichText::new(format!(
                            "Client ID: {}",
                            short(&self.settings.spotify_client_id, 26)
                        ))
                        .font(sans(11.5))
                        .color(t.muted),
                    );
                });
            ui.add_space(6.0);
            ui.label(
                RichText::new("Sync reads your saved tracks, saved albums, owned playlists, top artists and tracks, and recent plays. Spotify development-mode rules apply: only allowlisted accounts can sign in.")
                    .font(sans(12.0))
                    .color(t.ink_soft),
            );
            ui.add_space(4.0);
            self.connection_controls(ui, ctx, t);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let sync_label = if self.sync.active {
                    "Syncing…"
                } else {
                    "Sync library"
                };
                if ui
                    .add_enabled(
                        !self.sync.active,
                        egui::Button::new(
                            RichText::new(sync_label)
                                .font(semibold(13.0))
                                .color(t.on_accent),
                        )
                        .fill(t.accent)
                        .corner_radius(CornerRadius::same(99))
                        .min_size(Vec2::new(128.0, 34.0)),
                    )
                    .clicked()
                {
                    self.start_sync(ctx);
                }
                if small_button(ui, t, "Refresh audio devices").clicked() {
                    self.devices_fetched = false;
                    self.refresh_devices();
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if small_button(ui, t, "Use demo observatory").clicked() {
                        self.use_demo(ctx);
                    }
                });
            });
            if let Some(err) = &self.ui.connect_error {
                ui.label(RichText::new(err).font(sans(12.0)).color(t.danger));
            }
            ui.add_space(2.0);
            if small_button(ui, t, "Sign out of Spotify").clicked() {
                self.sign_out(ctx);
            }
        } else {
            ui.label(
                RichText::new("1. Create a free app in the Spotify Developer Dashboard.\n2. Add the redirect URI below to that app.\n3. Add your Spotify account under User Management (up to 5 people in development mode).\n4. Paste the app's Client ID here. Music Galaxy uses PKCE, so no client secret is stored.")
                    .font(sans(12.5))
                    .color(t.ink_soft),
            );
            ui.add_space(6.0);
            section_label(ui, t, "Client ID");
            text_field(
                ui,
                t,
                &mut self.ui.connect_client_id,
                "Paste your Spotify Client ID",
                false,
            );
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    section_label(ui, t, "Redirect port");
                    ui.allocate_ui(Vec2::new(96.0, 34.0), |ui| {
                        text_field(ui, t, &mut self.ui.connect_port, "8888", false);
                    });
                });
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    section_label(ui, t, "Redirect URI");
                    let port = self.ui.connect_port.trim().parse::<u16>().unwrap_or(8888);
                    let uri = format!("http://127.0.0.1:{port}/callback");
                    Frame::new()
                        .fill(t.field)
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(uri)
                                    .font(crate::theme::medium(12.5))
                                    .color(t.accent_hi),
                            );
                        });
                });
            });
            if let Some(err) = &self.ui.connect_error {
                ui.add_space(2.0);
                ui.label(RichText::new(err).font(sans(12.0)).color(t.danger));
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let label = if busy {
                    "Waiting for browser…"
                } else {
                    "Connect with Spotify"
                };
                if ui
                    .add_enabled(
                        !busy,
                        egui::Button::new(
                            RichText::new(label).font(semibold(13.5)).color(t.on_accent),
                        )
                        .fill(t.accent)
                        .corner_radius(CornerRadius::same(99))
                        .min_size(Vec2::new(176.0, 36.0)),
                    )
                    .clicked()
                {
                    self.start_connect(ctx);
                }
                if small_button(ui, t, "Spotify dashboard").clicked() {
                    let _ = webbrowser::open("https://developer.spotify.com/dashboard");
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if small_button(ui, t, "Keep exploring demo").clicked() {
                        self.ui.modal = None;
                    }
                });
            });
            if busy {
                ui.add_space(2.0);
                ui.label(
                    RichText::new("Finish signing in in your browser. This window continues automatically when Spotify replies.")
                        .font(sans(11.5))
                        .color(t.muted),
                );
            }
            ui.add_space(4.0);
            ui.label(
                RichText::new("Playback needs Spotify Premium. For the full desktop experience, connect Spotify Soloist from the Soloist panel.")
                    .font(sans(11.0))
                    .color(t.faint),
            );
        }
        if self.sync.active {
            ui.add_space(6.0);
            ui.label(
                RichText::new(short(&self.sync.detail, 76))
                    .font(sans(11.5))
                    .color(t.muted),
            );
            let frac = match self.sync.total {
                Some(total) if total > 0 => (self.sync.done as f32 / total as f32).clamp(0.0, 1.0),
                _ => 0.0,
            };
            ui.add(
                egui::ProgressBar::new(frac)
                    .desired_width(ui.available_width())
                    .fill(t.accent)
                    .corner_radius(CornerRadius::same(4)),
            );
        }
    }

    fn connection_controls(&mut self, ui: &mut Ui, _ctx: &egui::Context, t: &Theme) {
        ui.horizontal(|ui| {
            let soloist_label = if self.soloist.connected {
                "Soloist connected"
            } else {
                "Spotify Soloist…"
            };
            if small_button(ui, t, soloist_label).clicked() {
                self.ui.modal = Some(Modal::Soloist);
            }
            if self.session.is_some() {
                if let Some(dev) = &self.device_id {
                    let name = self
                        .devices
                        .iter()
                        .find(|d| &d.id == dev)
                        .map(|d| d.name.clone())
                        .unwrap_or_else(|| "Spotify device".into());
                    pill(
                        ui,
                        &format!("Playback: {}", short(&name, 22)),
                        t.ink_soft,
                        t.alpha(t.bg_raised, 200),
                    );
                } else if !self.devices.is_empty() {
                    pill(
                        ui,
                        "Playback: choose a device",
                        t.ink_soft,
                        t.alpha(t.bg_raised, 200),
                    );
                }
            }
        });
    }

    fn modal_soloist(&mut self, ui: &mut Ui, ctx: &egui::Context, t: &Theme) {
        let busy = self.ui.soloist_pending;
        self.modal_header(
            ui,
            t,
            "Spotify Soloist",
            "Play Spotify through Spotify's own desktop player, controlled from Music Galaxy.",
            busy,
        );
        ui.label(
            RichText::new("Soloist runs as a separate Spotify Connect player with a local WebSocket. Connect to a copy that is already running, or point Music Galaxy at soloist.exe and an API key to launch it. The API key is used once and is never saved or logged.")
                .font(sans(12.0))
                .color(t.ink_soft),
        );
        ui.add_space(6.0);
        if self.soloist.connected {
            Frame::new()
                .fill(t.alpha(t.good, 20))
                .stroke(Stroke::new(1.0_f32, t.alpha(t.good, 90)))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new("Connected to Soloist")
                            .font(semibold(13.0))
                            .color(t.ink),
                    );
                    if let Some((logged_in, is_active, name)) = &self.soloist.auth {
                        ui.label(
                            RichText::new(format!(
                                "Device “{name}” · {} · {}",
                                if *logged_in {
                                    "signed in"
                                } else {
                                    "not signed in"
                                },
                                if *is_active { "active" } else { "idle" }
                            ))
                            .font(sans(11.5))
                            .color(t.muted),
                        );
                    }
                    if let Some(pb) = &self.soloist.playback {
                        let title = pb.title.clone().unwrap_or_else(|| "Nothing playing".into());
                        ui.label(
                            RichText::new(short(&format!("{title} — {}", pb.artist), 54))
                                .font(sans(12.0))
                                .color(t.ink_soft),
                        );
                    }
                });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if small_button(ui, t, "Disconnect Soloist").clicked() {
                    self.disconnect_soloist_state();
                    self.player.playing = false;
                    self.toast(ctx, "Soloist disconnected.", ToastKind::Info);
                }
                if small_button(ui, t, "Refresh Soloist").clicked() {
                    let url = self.ui.soloist_url.trim().to_string();
                    self.ui.soloist_pending = true;
                    crate::playback::spawn_soloist_connect(self.bg_tx.clone(), url);
                }
            });
            if !self.ui.soloist_log.is_empty() {
                ui.add_space(4.0);
                for line in self.ui.soloist_log.iter().rev().take(4) {
                    ui.label(
                        RichText::new(short(line, 88))
                            .font(sans(10.5))
                            .color(t.faint),
                    );
                }
            }
            return;
        }

        section_label(ui, t, "Soloist WebSocket");
        text_field(
            ui,
            t,
            &mut self.ui.soloist_url,
            "ws://127.0.0.1:9090",
            false,
        );
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            if small_button(ui, t, "Get Soloist").clicked() {
                let _ = webbrowser::open(SOLOIST_DOWNLOAD_URL);
            }
            if small_button(ui, t, "Get an API key").clicked() {
                let _ = webbrowser::open(SOLOIST_KEY_URL);
            }
        });
        ui.add_space(4.0);
        divider(ui, t);
        ui.add_space(4.0);
        section_label(ui, t, "Launch soloist.exe (optional)");
        ui.label(
            RichText::new("Path to soloist.exe")
                .font(sans(11.5))
                .color(t.muted),
        );
        text_field(
            ui,
            t,
            &mut self.ui.soloist_path,
            "C:\\Tools\\soloist\\soloist.exe",
            false,
        );
        ui.add_space(2.0);
        let cols_w = ui.available_width();
        let col_w = ((cols_w - 8.0) * 0.5).max(120.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 0.0);
            ui.allocate_ui_with_layout(
                Vec2::new(col_w, 56.0),
                Layout::top_down(Align::LEFT),
                |ui| {
                    ui.set_width(col_w);
                    ui.label(RichText::new("Device name").font(sans(11.5)).color(t.muted));
                    text_field(ui, t, &mut self.ui.soloist_device, "Music Galaxy", false);
                },
            );
            ui.allocate_ui_with_layout(
                Vec2::new(col_w, 56.0),
                Layout::top_down(Align::LEFT),
                |ui| {
                    ui.set_width(col_w);
                    ui.label(
                        RichText::new("API key (not saved)")
                            .font(sans(11.5))
                            .color(t.muted),
                    );
                    text_field(
                        ui,
                        t,
                        &mut self.ui.soloist_key,
                        "Paste Soloist API key",
                        true,
                    );
                },
            );
        });
        if let Some(err) = &self.ui.soloist_error {
            ui.add_space(2.0);
            ui.label(RichText::new(err).font(sans(12.0)).color(t.danger));
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let label = if busy {
                "Working…"
            } else {
                "Launch & connect"
            };
            if ui
                .add_enabled(
                    !busy,
                    egui::Button::new(RichText::new(label).font(semibold(13.0)).color(t.on_accent))
                        .fill(t.accent)
                        .corner_radius(CornerRadius::same(99))
                        .min_size(Vec2::new(150.0, 34.0)),
                )
                .clicked()
            {
                self.start_soloist_launch(ctx);
            }
            if ui
                .add_enabled(
                    !busy,
                    egui::Button::new(
                        RichText::new("Connect to running Soloist")
                            .font(semibold(12.5))
                            .color(t.ink),
                    )
                    .fill(t.alpha(t.bg_raised, 220))
                    .stroke(Stroke::new(1.0_f32, t.line))
                    .corner_radius(CornerRadius::same(99))
                    .min_size(Vec2::new(170.0, 34.0)),
                )
                .clicked()
            {
                self.start_soloist_connect(ctx);
            }
        });
        if busy {
            ui.add_space(2.0);
            ui.label(
                RichText::new("Waiting for Soloist's local socket…")
                    .font(sans(11.5))
                    .color(t.muted),
            );
        }
        if !self.ui.soloist_log.is_empty() {
            ui.add_space(4.0);
            for line in self.ui.soloist_log.iter().rev().take(3) {
                ui.label(
                    RichText::new(short(line, 88))
                        .font(sans(10.5))
                        .color(t.faint),
                );
            }
        }
    }

    fn modal_create_playlist(&mut self, ui: &mut Ui, ctx: &egui::Context, t: &Theme) {
        self.modal_header(
            ui,
            t,
            "Chart a constellation",
            "A playlist becomes a line of light between its stars.",
            false,
        );
        section_label(ui, t, "Name");
        text_field(ui, t, &mut self.ui.playlist_name, "Playlist name", false);
        ui.add_space(2.0);
        section_label(ui, t, "Description");
        text_field(
            ui,
            t,
            &mut self.ui.playlist_desc,
            "A short note for future you",
            false,
        );
        ui.add_space(4.0);
        section_label(ui, t, "Stars to include");
        let sources = [
            (
                "Selected object",
                "The focused track, album, artist or galaxy",
            ),
            ("Favourites", "Every track you marked as a favourite"),
            ("Current queue", "Everything waiting in the queue"),
            ("Top tracks", "Your 30 most-listened tracks"),
        ];
        for (si, (name, hint)) in sources.iter().enumerate() {
            let count = self.playlist_source_ids(si).len();
            let selected = self.ui.playlist_source == si;
            let (rect, resp) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::click());
            if selected {
                ui.painter()
                    .rect_filled(rect, CornerRadius::same(10), t.alpha(t.accent, 26));
                ui.painter().rect_stroke(
                    rect,
                    CornerRadius::same(10),
                    Stroke::new(1.0_f32, t.alpha(t.accent, 130)),
                    StrokeKind::Inside,
                );
            } else if resp.hovered() {
                ui.painter()
                    .rect_filled(rect, CornerRadius::same(10), t.alpha(t.bg_raised, 160));
            }
            let c = if selected { t.accent } else { t.line_soft };
            ui.painter().circle_stroke(
                rect.left_center() + Vec2::new(16.0, 0.0),
                6.0,
                Stroke::new(1.5_f32, c),
            );
            if selected {
                ui.painter().circle_filled(
                    rect.left_center() + Vec2::new(16.0, 0.0),
                    3.0,
                    t.accent,
                );
            }
            ui.painter().text(
                rect.left_center() + Vec2::new(30.0, -6.0),
                Align2::LEFT_CENTER,
                *name,
                semibold(12.5),
                t.ink,
            );
            ui.painter().text(
                rect.left_center() + Vec2::new(30.0, 8.0),
                Align2::LEFT_CENTER,
                *hint,
                sans(10.5),
                t.muted,
            );
            ui.painter().text(
                rect.right_center() + Vec2::new(-12.0, 0.0),
                Align2::RIGHT_CENTER,
                format!("{count}"),
                crate::theme::medium(11.5),
                t.ink_soft,
            );
            if resp.clicked() {
                self.ui.playlist_source = si;
            }
        }
        ui.add_space(4.0);
        ui.label(
            RichText::new(if self.is_demo {
                "Local playlists live in the demo observatory. Connect Spotify to save them to your account."
            } else if self.session.is_some() {
                "This playlist is saved locally and sent to Spotify when its tracks have Spotify URIs."
            } else {
                "Saved locally. Sign in to Spotify to also save it to your account."
            })
            .font(sans(11.0))
            .color(t.muted),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui
                .add(
                    egui::Button::new(
                        RichText::new("Create playlist")
                            .font(semibold(13.0))
                            .color(t.on_accent),
                    )
                    .fill(t.accent)
                    .corner_radius(CornerRadius::same(99))
                    .min_size(Vec2::new(140.0, 34.0)),
                )
                .clicked()
            {
                self.create_playlist(ctx);
            }
            if small_button(ui, t, "Cancel").clicked() {
                self.ui.modal = None;
            }
        });
    }

    fn modal_add_to_playlist(&mut self, ui: &mut Ui, ctx: &egui::Context, t: &Theme) {
        self.modal_header(
            ui,
            t,
            "Add to playlist",
            "Choose a constellation to extend.",
            false,
        );
        let track_id = self.ui.add_playlist_track.clone().unwrap_or_default();
        let track_name = self
            .library
            .track(&track_id)
            .map(|t| t.name.clone())
            .unwrap_or_default();
        ui.label(
            RichText::new(format!("“{}”", short(&track_name, 42)))
                .font(serif(18.0))
                .color(t.accent_hi),
        );
        ui.add_space(4.0);
        if self.library.playlists.is_empty() {
            ui.label(
                RichText::new("No playlists exist yet. Create one in Library > Playlists.")
                    .font(sans(12.5))
                    .color(t.muted),
            );
            ui.add_space(6.0);
            if small_button(ui, t, "Close").clicked() {
                self.ui.modal = None;
            }
            return;
        }
        let playlists: Vec<(String, String, usize, bool)> = self
            .library
            .playlists
            .iter()
            .map(|p| {
                (
                    p.id.clone(),
                    p.name.clone(),
                    p.track_ids.len(),
                    p.origin == galaxy_core::PlaylistOrigin::Spotify,
                )
            })
            .collect();
        let mut pick: Option<String> = None;
        ScrollArea::vertical()
            .max_height(280.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for (pid, name, count, spotify) in playlists {
                    let (rect, resp) = ui
                        .allocate_exact_size(Vec2::new(ui.available_width(), 42.0), Sense::click());
                    if resp.hovered() {
                        ui.painter().rect_filled(
                            rect,
                            CornerRadius::same(10),
                            t.alpha(t.bg_raised, 190),
                        );
                    }
                    ui.painter().circle_filled(
                        rect.left_center() + Vec2::new(12.0, 0.0),
                        3.5,
                        if spotify { t.good } else { t.accent },
                    );
                    ui.painter().text(
                        rect.left_center() + Vec2::new(24.0, -7.0),
                        Align2::LEFT_CENTER,
                        short(&name, 34),
                        semibold(12.5),
                        t.ink,
                    );
                    ui.painter().text(
                        rect.left_center() + Vec2::new(24.0, 8.0),
                        Align2::LEFT_CENTER,
                        format!(
                            "{count} tracks · {}",
                            if spotify { "Spotify" } else { "Local" }
                        ),
                        sans(10.5),
                        t.muted,
                    );
                    if resp.clicked() {
                        pick = Some(pid);
                    }
                }
            });
        if let Some(pid) = pick {
            self.add_to_playlist(&pid, &track_id, ctx);
        }
        ui.add_space(4.0);
        if small_button(ui, t, "Cancel").clicked() {
            self.ui.modal = None;
        }
    }

    // =======================================================================
    // Cover art (procedural fallback + async remote covers)
    // =======================================================================

    pub fn draw_cover(
        &mut self,
        ui: &mut Ui,
        t: &Theme,
        url: Option<&str>,
        color: Color32,
        initial: &str,
        size: f32,
    ) {
        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
        let painter = ui.painter().clone();
        let mut drew_remote = false;
        if let Some(url) = url.filter(|u| !u.is_empty()) {
            self.request_cover(url);
            if let Some(crate::app::CoverState::Ready(handle)) = self.ui.cover_cache.get(url) {
                painter.rect_filled(rect, CornerRadius::same(8), t.bg_deep);
                painter.image(
                    handle.id(),
                    rect.shrink(1.0),
                    Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
                painter.rect_stroke(
                    rect,
                    CornerRadius::same(8),
                    Stroke::new(1.0_f32, t.alpha(t.ink, 44)),
                    StrokeKind::Inside,
                );
                drew_remote = true;
            }
        }
        if !drew_remote {
            paint_procedural_cover(&painter, rect, t, color, initial);
        }
        let _ = resp;
    }

    // =======================================================================
    // Toasts
    // =======================================================================

    fn draw_toasts(&mut self, ctx: &egui::Context, screen: Rect, t: &Theme) {
        let now = self.now_seconds(ctx);
        self.ui.toasts.retain(|toast| now - toast.born < 5.2);
        if self.ui.toasts.is_empty() {
            return;
        }
        let toasts: Vec<(String, u8, f32)> = self
            .ui
            .toasts
            .iter()
            .map(|toast| {
                let age = (now - toast.born) as f32;
                let alpha = if age > 4.4 {
                    ((5.2 - age) / 0.8).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let code = match toast.kind {
                    ToastKind::Info => 0u8,
                    ToastKind::Good => 1u8,
                    ToastKind::Error => 2u8,
                };
                (toast.text.clone(), code, alpha)
            })
            .collect();
        let _ = screen;
        egui::Area::new(Id::new("mg-toasts"))
            .order(Order::Foreground)
            .anchor(Align2::RIGHT_BOTTOM, [-16.0, -104.0])
            .interactable(false)
            .show(ctx, |ui| {
                ui.set_width(336.0);
                ui.with_layout(Layout::bottom_up(Align::RIGHT), |ui| {
                    for (text, code, alpha) in toasts {
                        let (color, icon) = match code {
                            1 => (t.good, Icon::Check),
                            2 => (t.danger, Icon::Info),
                            _ => (t.accent, Icon::Info),
                        };
                        Frame::new()
                            .fill(t.panel_strong)
                            .stroke(Stroke::new(1.0_f32, t.alpha(color, (140.0 * alpha) as u8)))
                            .corner_radius(CornerRadius::same(12))
                            .inner_margin(Margin::symmetric(12, 9))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let (r, _) =
                                        ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                                    paint_icon(
                                        ui.painter(),
                                        r.center(),
                                        14.0,
                                        icon,
                                        t.alpha(color, (255.0 * alpha) as u8),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(text)
                                                .font(sans(12.0))
                                                .color(t.alpha(t.ink, (255.0 * alpha) as u8)),
                                        )
                                        .wrap(),
                                    );
                                });
                            });
                        ui.add_space(4.0);
                    }
                });
            });
    }

    // =======================================================================
    // Viewport clicks & window resize edges
    // =======================================================================

    fn handle_view_clicks(&mut self, ctx: &egui::Context, screen: Rect, _t: &Theme) {
        if self.ui.modal.is_some() || self.ui.search_open {
            return;
        }
        let (double, single, pointer) = ctx.input(|i| {
            (
                i.pointer.button_double_clicked(PointerButton::Primary),
                i.pointer.button_clicked(PointerButton::Primary),
                i.pointer.interact_pos(),
            )
        });
        let Some(pointer) = pointer else { return };
        if self.pointer_blocked(pointer) {
            return;
        }
        // Prefer labels, then bodies.
        let label_hit = self
            .ui
            .labels
            .iter()
            .find(|l| l.rect.contains(pointer))
            .map(|l| l.index);
        let target = label_hit.or_else(|| self.pick_at(pointer, (screen.width(), screen.height())));
        if double {
            if let Some(idx) = target {
                self.stop_tour();
                self.focus_node(idx, true);
                self.ui.section = Section::Universe;
                self.play_node(idx, ctx);
            }
            return;
        }
        if single {
            if let Some(idx) = target {
                self.stop_tour();
                self.focus_node(idx, true);
                self.ui.section = Section::Universe;
            } else if self.cinematic {
                // Keep cinematic immersion; ignore stray clicks on space.
            } else {
                self.selected_node = None;
                self.hovered = None;
                self.follow_node = None;
                self.cam_goal = None;
            }
        }
    }

    fn draw_resize_handles(&mut self, ctx: &egui::Context, screen: Rect) {
        let maxed = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        if maxed {
            return;
        }
        #[derive(Clone, Copy)]
        enum Edge {
            W,
            E,
            N,
            S,
            NW,
            NE,
            SW,
            SE,
        }
        let dir_for = |edge: Edge| match edge {
            Edge::W => egui::ResizeDirection::West,
            Edge::E => egui::ResizeDirection::East,
            Edge::N => egui::ResizeDirection::North,
            Edge::S => egui::ResizeDirection::South,
            Edge::NW => egui::ResizeDirection::NorthWest,
            Edge::NE => egui::ResizeDirection::NorthEast,
            Edge::SW => egui::ResizeDirection::SouthWest,
            Edge::SE => egui::ResizeDirection::SouthEast,
        };
        let b = 5.0;
        let c = 10.0;
        let handles: [(Edge, Rect, CursorIcon); 8] = [
            (
                Edge::N,
                Rect::from_min_max(
                    Pos2::new(screen.left() + c, screen.top()),
                    Pos2::new(screen.right() - c, screen.top() + b),
                ),
                CursorIcon::ResizeVertical,
            ),
            (
                Edge::S,
                Rect::from_min_max(
                    Pos2::new(screen.left() + c, screen.bottom() - b),
                    Pos2::new(screen.right() - c, screen.bottom()),
                ),
                CursorIcon::ResizeVertical,
            ),
            (
                Edge::W,
                Rect::from_min_max(
                    Pos2::new(screen.left(), screen.top() + c),
                    Pos2::new(screen.left() + b, screen.bottom() - c),
                ),
                CursorIcon::ResizeHorizontal,
            ),
            (
                Edge::E,
                Rect::from_min_max(
                    Pos2::new(screen.right() - b, screen.top() + c),
                    Pos2::new(screen.right(), screen.bottom() - c),
                ),
                CursorIcon::ResizeHorizontal,
            ),
            (
                Edge::NW,
                Rect::from_min_max(screen.left_top(), screen.left_top() + Vec2::splat(c)),
                CursorIcon::ResizeNwSe,
            ),
            (
                Edge::NE,
                Rect::from_min_max(
                    Pos2::new(screen.right() - c, screen.top()),
                    Pos2::new(screen.right(), screen.top() + c),
                ),
                CursorIcon::ResizeNeSw,
            ),
            (
                Edge::SW,
                Rect::from_min_max(
                    Pos2::new(screen.left(), screen.bottom() - c),
                    Pos2::new(screen.left() + c, screen.bottom()),
                ),
                CursorIcon::ResizeNeSw,
            ),
            (
                Edge::SE,
                Rect::from_min_max(
                    screen.right_bottom() - Vec2::splat(c),
                    screen.right_bottom(),
                ),
                CursorIcon::ResizeNwSe,
            ),
        ];
        egui::Area::new(Id::new("mg-resize-handles"))
            .order(Order::Foreground)
            .fixed_pos(screen.left_top())
            .interactable(true)
            .show(ctx, |ui| {
                ui.set_min_size(screen.size());
                for (i, (edge, rect, cursor)) in handles.iter().enumerate() {
                    let resp =
                        ui.interact(*rect, Id::new(("mg-resize", i)), Sense::click_and_drag());
                    if resp.hovered() || resp.dragged() {
                        ui.ctx().set_cursor_icon(*cursor);
                    }
                    if resp.drag_started_by(PointerButton::Primary) {
                        ui.ctx()
                            .send_viewport_cmd(ViewportCommand::BeginResize(dir_for(*edge)));
                    }
                }
            });
    }
}

// ===========================================================================
// Painted chrome helpers
// ===========================================================================

fn paint_brand(painter: &egui::Painter, rect: Rect, t: &Theme) {
    let c = rect.left_center() + Vec2::new(16.0, 0.0);
    // Instrument mark: orbit ellipse + bright core + chart tick.
    let mut orbit = Vec::with_capacity(33);
    for i in 0..=32 {
        let a = i as f32 / 32.0 * std::f32::consts::TAU;
        let x = a.cos() * 11.5;
        let y = a.sin() * 4.6;
        let (s, co) = 0.62f32.sin_cos();
        let (xr, yr) = (x * co - y * s, x * s + y * co);
        orbit.push(c + Vec2::new(xr, yr));
    }
    painter.add(egui::Shape::line(
        orbit,
        Stroke::new(1.2_f32, t.alpha(t.accent, 190)),
    ));
    painter.circle_filled(c, 3.4, t.accent);
    painter.circle_filled(c + Vec2::new(8.5, -5.2), 1.5, t.accent_hi);
    painter.text(
        Pos2::new(rect.left() + 36.0, rect.center().y - 4.0),
        Align2::LEFT_CENTER,
        "Music Galaxy",
        serif(19.5),
        t.ink,
    );
    painter.text(
        Pos2::new(rect.left() + 37.0, rect.center().y + 10.5),
        Align2::LEFT_CENTER,
        "O B S E R V A T O R Y",
        semibold(6.8),
        t.muted,
    );
}

fn win_button(ui: &mut Ui, icon: Icon, t: &Theme, danger: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(36.0, 28.0), Sense::click());
    if resp.hovered() {
        let fill = if danger {
            Color32::from_rgba_unmultiplied(210, 70, 70, 220)
        } else {
            t.alpha(t.bg_raised, 235)
        };
        ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
    }
    let color = if resp.hovered() { t.ink } else { t.ink_soft };
    paint_icon(ui.painter(), rect.center(), 13.0, icon, color);
    resp
}

fn status_chip(ui: &mut Ui, label: &str, dot: Color32, t: &Theme) -> egui::Response {
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), semibold(11.5), t.ink);
    let w = galley.size().x + 34.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 28.0), Sense::click());
    let bg = if resp.hovered() {
        t.alpha(t.bg_raised, 240)
    } else {
        t.alpha(t.bg_raised, 150)
    };
    ui.painter().rect_filled(rect, CornerRadius::same(14), bg);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(14),
        Stroke::new(1.0_f32, t.line_soft),
        StrokeKind::Inside,
    );
    ui.painter()
        .circle_filled(rect.left_center() + Vec2::new(13.0, 0.0), 3.5, dot);
    ui.painter().galley(
        Pos2::new(rect.left() + 22.0, rect.center().y - galley.size().y * 0.5),
        galley,
        t.ink,
    );
    resp
}

fn paint_rail_item(
    ui: &Ui,
    rect: Rect,
    resp: &egui::Response,
    t: &Theme,
    icon: Icon,
    label: &str,
    active: bool,
) {
    let p = ui.painter();
    if active {
        p.rect_filled(rect, CornerRadius::same(14), t.alpha(t.accent, 28));
        let bar = Rect::from_center_size(
            Pos2::new(rect.left() + 1.5, rect.center().y),
            Vec2::new(3.0, 22.0),
        );
        p.rect_filled(bar, CornerRadius::same(2), t.accent);
    } else if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(14), t.alpha(t.bg_raised, 200));
    }
    let color = if active {
        t.accent_hi
    } else if resp.hovered() {
        t.ink
    } else {
        t.ink_soft.gamma_multiply(0.78)
    };
    let icon_center = Pos2::new(
        rect.center().x,
        rect.center().y - 8.0 + if label.len() > 6 { -1.0 } else { 0.0 },
    );
    paint_icon(p, icon_center, 20.0, icon, color);
    p.text(
        Pos2::new(rect.center().x, rect.bottom() - 9.0),
        Align2::CENTER_CENTER,
        label.to_uppercase(),
        semibold(6.8),
        if active { t.accent_hi } else { t.muted },
    );
}

fn search_row(ui: &mut Ui, t: &Theme, hit: &SearchHit, selected: bool) -> egui::Response {
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 48.0), Sense::click());
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, CornerRadius::same(10), t.alpha(t.accent, 26));
        p.rect_stroke(
            rect,
            CornerRadius::same(10),
            Stroke::new(1.0_f32, t.alpha(t.accent, 110)),
            StrokeKind::Inside,
        );
    } else if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(10), t.alpha(t.bg_raised, 170));
    }
    let (icon, color) = match hit.kind {
        SearchKind::Track => (Icon::Play, t.ion),
        SearchKind::Artist => (Icon::Star, t.accent),
        SearchKind::Album => (Icon::Disc, t.violet),
        SearchKind::Playlist => (Icon::Sparkle, t.rose),
        SearchKind::Galaxy => (Icon::Universe, t.accent_hi),
    };
    crate::theme::paint_kind_glyph(
        p,
        rect.left_center() + Vec2::new(24.0, 0.0),
        14.0,
        icon,
        color,
    );
    p.text(
        rect.left_center() + Vec2::new(48.0, -8.0),
        Align2::LEFT_CENTER,
        short(&hit.title, 40),
        semibold(13.0),
        t.ink,
    );
    p.text(
        rect.left_center() + Vec2::new(48.0, 9.0),
        Align2::LEFT_CENTER,
        short(&hit.subtitle, 50),
        sans(11.0),
        t.muted,
    );
    p.text(
        rect.right_center() + Vec2::new(-12.0, 0.0),
        Align2::RIGHT_CENTER,
        hit.kind.label().to_uppercase(),
        semibold(8.5),
        t.faint,
    );
    resp
}

fn remote_row(
    ui: &mut Ui,
    t: &Theme,
    item: &galaxy_spotify::RemoteSearchItem,
    selected: bool,
) -> egui::Response {
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 48.0), Sense::click());
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, CornerRadius::same(10), t.alpha(t.ion, 24));
        p.rect_stroke(
            rect,
            CornerRadius::same(10),
            Stroke::new(1.0_f32, t.alpha(t.ion, 110)),
            StrokeKind::Inside,
        );
    } else if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(10), t.alpha(t.bg_raised, 170));
    }
    let (icon, color) = match item.kind.as_str() {
        "artist" => (Icon::Star, t.accent),
        "album" => (Icon::Disc, t.violet),
        _ => (Icon::Play, t.ion),
    };
    crate::theme::paint_kind_glyph(
        p,
        rect.left_center() + Vec2::new(24.0, 0.0),
        14.0,
        icon,
        color,
    );
    p.text(
        rect.left_center() + Vec2::new(48.0, -8.0),
        Align2::LEFT_CENTER,
        short(&item.title, 40),
        semibold(13.0),
        t.ink,
    );
    p.text(
        rect.left_center() + Vec2::new(48.0, 9.0),
        Align2::LEFT_CENTER,
        short(&item.subtitle, 50),
        sans(11.0),
        t.muted,
    );
    p.text(
        rect.right_center() + Vec2::new(-12.0, 0.0),
        Align2::RIGHT_CENTER,
        "PLAY",
        semibold(8.5),
        t.ion,
    );
    resp
}

pub(crate) fn paint_procedural_cover(
    painter: &egui::Painter,
    rect: Rect,
    t: &Theme,
    color: Color32,
    initial: &str,
) {
    let base = blend(color, t.bg_deep, 0.52);
    painter.rect_filled(rect, CornerRadius::same(8), base);
    painter.rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(1.0_f32, t.alpha(t.ink, 34)),
        StrokeKind::Inside,
    );
    let seed = initial.chars().next().map(|c| c as u32).unwrap_or(7);
    let center = rect.center()
        + Vec2::new(
            ((seed % 5) as f32 - 2.0) * rect.width() * 0.035,
            ((seed % 3) as f32 - 1.0) * rect.height() * 0.04,
        );
    // Soft glow disc and rings.
    painter.circle_filled(
        center,
        rect.width() * 0.36,
        t.alpha(blend(color, t.ink, 0.22), 110),
    );
    painter.circle_filled(
        center,
        rect.width() * 0.22,
        t.alpha(blend(color, t.ink, 0.42), 130),
    );
    for (i, scale) in [0.32f32, 0.46, 0.58].iter().enumerate() {
        let ring = Rect::from_center_size(
            center,
            Vec2::new(rect.width() * scale * 1.35, rect.height() * scale * 0.62),
        );
        let _ = ring;
        let mut pts = Vec::with_capacity(28);
        let ang = 0.4 + i as f32 * 0.55 + (seed % 7) as f32 * 0.08;
        for k in 0..=24 {
            let a = k as f32 / 24.0 * std::f32::consts::TAU;
            let x = a.cos() * rect.width() * scale * 0.88;
            let y = a.sin() * rect.width() * scale * 0.36;
            pts.push(
                center + Vec2::new(x * ang.cos() - y * ang.sin(), x * ang.sin() + y * ang.cos()),
            );
        }
        painter.add(egui::Shape::line(
            pts,
            Stroke::new(1.0_f32, t.alpha(t.ink, 50 + i as u8 * 16)),
        ));
    }
    let letter = initial
        .chars()
        .next()
        .unwrap_or('•')
        .to_uppercase()
        .to_string();
    painter.text(
        center,
        Align2::CENTER_CENTER,
        letter,
        serif(rect.width() * 0.40),
        t.alpha(t.ink, 235),
    );
}
