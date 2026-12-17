//! Visual language for Music Galaxy: bundled fonts, palette-derived colors,
//! hand-drawn icons and small reusable widgets. The target is an observatory
//! instrument: glass panels, brass accents, serif display type and fine ticks.

use std::sync::Arc;

use egui::{
    self, Align, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Layout,
    Margin, Painter, Pos2, Rect, Response, RichText, Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
};
use galaxy_core::palette::PaletteSpec;

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub accent: Color32,
    pub accent_hi: Color32,
    pub on_accent: Color32,
    pub ion: Color32,
    pub violet: Color32,
    pub rose: Color32,
    pub bg_deep: Color32,
    pub bg_raised: Color32,
    pub panel_soft: Color32,
    pub panel_strong: Color32,
    pub field: Color32,
    pub ink: Color32,
    pub ink_soft: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub line: Color32,
    pub line_soft: Color32,
    pub danger: Color32,
    pub good: Color32,
}

impl Theme {
    pub fn from_palette(pal: &PaletteSpec) -> Self {
        let c = |a: [u8; 3]| Color32::from_rgb(a[0], a[1], a[2]);
        let accent = c(pal.accent);
        let bg_deep = c(pal.bg_deep);
        let line = c(pal.line);
        Self {
            accent,
            accent_hi: c(pal.accent_hi),
            on_accent: Color32::from_rgb(16, 14, 10),
            ion: c(pal.ion),
            violet: c(pal.violet),
            rose: c(pal.rose),
            bg_deep,
            bg_raised: c(pal.bg_raised),
            // Actual glass fills with alpha are built below from the palette bytes.
            panel_soft: Color32::from_rgba_unmultiplied(
                pal.bg_panel[0],
                pal.bg_panel[1],
                pal.bg_panel[2],
                214,
            ),
            panel_strong: Color32::from_rgba_unmultiplied(
                pal.bg_panel[0],
                pal.bg_panel[1],
                pal.bg_panel[2],
                242,
            ),
            field: Color32::from_rgba_unmultiplied(
                pal.bg_deep[0],
                pal.bg_deep[1],
                pal.bg_deep[2],
                230,
            ),
            ink: c(pal.ink),
            ink_soft: c(pal.ink_soft),
            muted: c(pal.muted),
            faint: Color32::from_rgba_unmultiplied(pal.muted[0], pal.muted[1], pal.muted[2], 140),
            line,
            line_soft: Color32::from_rgba_unmultiplied(pal.line[0], pal.line[1], pal.line[2], 150),
            danger: Color32::from_rgb(255, 120, 110),
            good: Color32::from_rgb(122, 226, 168),
        }
    }

    pub fn alpha(&self, color: Color32, alpha: u8) -> Color32 {
        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
    }

    pub fn card_frame(&self) -> egui::Frame {
        egui::Frame::new()
            .fill(self.alpha(self.bg_raised, 150))
            .stroke(Stroke::new(1.0_f32, self.line_soft))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(12))
    }
}

pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let add = |fonts: &mut FontDefinitions, key: &str, bytes: &'static [u8]| {
        fonts
            .font_data
            .insert(key.to_owned(), Arc::new(FontData::from_static(bytes)));
    };
    add(
        &mut fonts,
        "Barlow Regular",
        include_bytes!("../../../assets/fonts/Barlow-Regular.ttf"),
    );
    add(
        &mut fonts,
        "Barlow Italic",
        include_bytes!("../../../assets/fonts/Barlow-Italic.ttf"),
    );
    add(
        &mut fonts,
        "Barlow Medium",
        include_bytes!("../../../assets/fonts/Barlow-Medium.ttf"),
    );
    add(
        &mut fonts,
        "Barlow SemiBold",
        include_bytes!("../../../assets/fonts/Barlow-SemiBold.ttf"),
    );
    add(
        &mut fonts,
        "Instrument Serif",
        include_bytes!("../../../assets/fonts/InstrumentSerif-Regular.ttf"),
    );
    add(
        &mut fonts,
        "Instrument Serif Italic",
        include_bytes!("../../../assets/fonts/InstrumentSerif-Italic.ttf"),
    );

    let fallback = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();

    let mut family = |name: FontFamily, primary: &[&str], fb: bool| {
        let mut list: Vec<String> = primary.iter().map(|s| s.to_string()).collect();
        if fb {
            list.extend(fallback.iter().cloned());
        }
        fonts.families.insert(name, list);
    };
    family(FontFamily::Proportional, &["Barlow Regular"], true);
    family(
        FontFamily::Name("sans_italic".into()),
        &["Barlow Italic"],
        true,
    );
    family(FontFamily::Name("medium".into()), &["Barlow Medium"], true);
    family(
        FontFamily::Name("semibold".into()),
        &["Barlow SemiBold"],
        true,
    );
    family(
        FontFamily::Name("serif".into()),
        &["Instrument Serif"],
        true,
    );
    family(
        FontFamily::Name("serif_italic".into()),
        &["Instrument Serif Italic"],
        true,
    );
    ctx.set_fonts(fonts);
}

pub fn sans(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}
pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("medium".into()))
}
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}
pub fn serif(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("serif".into()))
}
pub fn serif_italic(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("serif_italic".into()))
}

/// Apply palette-derived visuals and spacing to the context. Cheap enough to
/// call each frame; keeps live palette changes instant.
pub fn apply_style(ctx: &egui::Context, t: &Theme) {
    let mut v = egui::Visuals::dark();
    v.dark_mode = true;
    v.override_text_color = Some(t.ink);
    v.panel_fill = Color32::TRANSPARENT;
    v.window_fill = t.panel_strong;
    v.window_stroke = Stroke::new(1.0_f32, t.line);
    v.window_corner_radius = CornerRadius::same(16);
    v.menu_corner_radius = CornerRadius::same(12);
    v.extreme_bg_color = t.field;
    v.faint_bg_color = t.alpha(t.bg_raised, 110);
    v.hyperlink_color = t.accent;
    v.selection.bg_fill = t.alpha(t.accent, 64);
    v.selection.stroke = Stroke::new(1.0_f32, t.accent);
    v.warn_fg_color = t.danger;
    v.error_fg_color = t.danger;

    let r = CornerRadius::same(10);
    v.widgets.noninteractive.bg_fill = t.alpha(t.bg_raised, 120);
    v.widgets.noninteractive.weak_bg_fill = t.alpha(t.bg_raised, 80);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, t.line_soft);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, t.ink_soft);
    v.widgets.noninteractive.corner_radius = r;

    v.widgets.inactive.bg_fill = t.alpha(t.bg_raised, 190);
    v.widgets.inactive.weak_bg_fill = t.alpha(t.bg_raised, 120);
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, t.line_soft);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, t.ink_soft);
    v.widgets.inactive.corner_radius = r;

    v.widgets.hovered.bg_fill = t.alpha(t.bg_raised, 255);
    v.widgets.hovered.weak_bg_fill = t.alpha(t.line, 190);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, t.accent);
    v.widgets.hovered.fg_stroke = Stroke::new(1.5_f32, t.ink);
    v.widgets.hovered.corner_radius = r;

    v.widgets.active.bg_fill = t.alpha(t.accent, 44);
    v.widgets.active.weak_bg_fill = t.alpha(t.accent, 36);
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, t.accent);
    v.widgets.active.fg_stroke = Stroke::new(1.5_f32, t.ink);
    v.widgets.active.corner_radius = r;

    v.widgets.open.bg_fill = t.alpha(t.bg_raised, 240);
    v.widgets.open.weak_bg_fill = t.alpha(t.bg_raised, 200);
    v.widgets.open.bg_stroke = Stroke::new(1.0_f32, t.accent);
    v.widgets.open.fg_stroke = Stroke::new(1.0_f32, t.ink);
    v.widgets.open.corner_radius = r;

    let mut style = (*ctx.style()).clone();
    style.visuals = v;
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    style.spacing.button_padding = Vec2::new(12.0, 6.0);
    style.spacing.interact_size = Vec2::new(34.0, 30.0);
    style.spacing.slider_width = 160.0;
    style.spacing.scroll.bar_width = 6.0;
    style.spacing.scroll.floating = true;
    style.text_styles.insert(egui::TextStyle::Body, sans(14.0));
    style
        .text_styles
        .insert(egui::TextStyle::Button, medium(13.5));
    style.text_styles.insert(egui::TextStyle::Small, sans(11.5));
    style
        .text_styles
        .insert(egui::TextStyle::Heading, serif(28.0));
    ctx.set_style(style);
}

// ===========================================================================
// Icons (hand drawn, resolution independent)
// ===========================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Universe,
    Atlas,
    Sparkle,
    Timeline,
    Collection,
    Settings,
    Play,
    Pause,
    Next,
    Prev,
    Heart,
    HeartFilled,
    Search,
    Plus,
    Close,
    Check,
    ChevronRight,
    Shuffle,
    Repeat,
    Volume,
    Camera,
    Compass,
    Queue,
    Minimize,
    Maximize,
    Restore,
    Info,
    Disc,
    Star,
    Link,
}

pub fn paint_icon(painter: &Painter, center: Pos2, size: f32, icon: Icon, color: Color32) {
    let s = size * 0.5;
    let pt = |x: f32, y: f32| center + Vec2::new(x, y) * s;
    let w = (size * 0.085).max(1.25);
    let stroke = Stroke::new(w, color);
    let thin = Stroke::new((w * 0.78).max(1.0), color);
    let line = |a: (f32, f32), b: (f32, f32)| {
        painter.line_segment([pt(a.0, a.1), pt(b.0, b.1)], stroke);
    };
    let poly = |pts: &[(f32, f32)], closed: bool, st: Stroke| {
        let mut v: Vec<Pos2> = pts.iter().map(|(x, y)| pt(*x, *y)).collect();
        if closed {
            v.push(v[0]);
        }
        painter.add(Shape::line(v, st));
    };
    let fill = |pts: &[(f32, f32)]| {
        painter.add(Shape::convex_polygon(
            pts.iter().map(|(x, y)| pt(*x, *y)).collect(),
            color,
            Stroke::NONE,
        ));
    };
    let ring = |x: f32, y: f32, r: f32, st: Stroke| {
        painter.circle_stroke(pt(x, y), r * s, st);
    };
    let dot = |x: f32, y: f32, r: f32| {
        painter.circle_filled(pt(x, y), r * s, color);
    };
    let bar = |x0: f32, y0: f32, x1: f32, y1: f32, radius: i32| {
        let r = Rect::from_two_pos(pt(x0, y0), pt(x1, y1));
        painter.rect_filled(r, CornerRadius::same(radius.clamp(0, 255) as u8), color);
    };
    let arc = |cx: f32, cy: f32, rx: f32, ry: f32, a0: f32, a1: f32, steps: usize, st: Stroke| {
        let mut pts = Vec::with_capacity(steps + 1);
        for i in 0..=steps {
            let a = a0 + (a1 - a0) * (i as f32 / steps as f32);
            pts.push(pt(cx + rx * a.cos(), cy + ry * a.sin()));
        }
        painter.add(Shape::line(pts, st));
    };

    match icon {
        Icon::Universe => {
            arc(0.0, 0.0, 0.96, 0.40, 0.0, std::f32::consts::TAU, 32, thin);
            // Rotate the orbit visually by compositing a tilted dot and core.
            dot(0.0, 0.0, 0.32);
            dot(0.72, -0.34, 0.13);
        }
        Icon::Atlas => {
            ring(0.0, 0.0, 0.78, stroke);
            line((-0.85, 0.0), (0.85, 0.0));
            line((0.0, -0.85), (0.0, 0.85));
            ring(0.0, 0.0, 0.26, thin);
        }
        Icon::Sparkle => {
            fill(&[
                (0.0, -1.0),
                (0.2, -0.2),
                (1.0, 0.0),
                (0.2, 0.2),
                (0.0, 1.0),
                (-0.2, 0.2),
                (-1.0, 0.0),
                (-0.2, -0.2),
            ]);
            dot(0.62, -0.62, 0.1);
            dot(-0.62, 0.6, 0.08);
        }
        Icon::Timeline => {
            line((-0.82, 0.74), (0.86, 0.74));
            line((-0.82, 0.74), (-0.82, -0.8));
            bar(-0.55, 0.1, -0.3, 0.74, 2);
            bar(-0.16, -0.35, 0.09, 0.74, 2);
            bar(0.23, -0.68, 0.48, 0.74, 2);
            dot(0.66, -0.22, 0.1);
        }
        Icon::Collection => {
            bar(-0.85, -0.68, 0.85, -0.46, 2);
            bar(-0.85, -0.11, 0.62, 0.11, 2);
            bar(-0.85, 0.46, 0.85, 0.68, 2);
            dot(-0.6, -0.22, 0.0);
        }
        Icon::Settings => {
            line((-0.85, -0.5), (0.85, -0.5));
            line((-0.85, 0.0), (0.85, 0.0));
            line((-0.85, 0.5), (0.85, 0.5));
            dot(0.3, -0.5, 0.2);
            dot(-0.35, 0.0, 0.2);
            dot(0.5, 0.5, 0.2);
        }
        Icon::Play => fill(&[(-0.5, -0.76), (0.8, 0.0), (-0.5, 0.76)]),
        Icon::Pause => {
            bar(-0.56, -0.72, -0.22, 0.72, 2);
            bar(0.22, -0.72, 0.56, 0.72, 2);
        }
        Icon::Next => {
            fill(&[(-0.8, -0.62), (0.2, 0.0), (-0.8, 0.62)]);
            bar(0.48, -0.68, 0.74, 0.68, 2);
        }
        Icon::Prev => {
            fill(&[(0.8, -0.62), (-0.2, 0.0), (0.8, 0.62)]);
            bar(-0.74, -0.68, -0.48, 0.68, 2);
        }
        Icon::HeartFilled | Icon::Heart => {
            let filled = icon == Icon::HeartFilled;
            if filled {
                dot(-0.36, -0.2, 0.37);
                dot(0.36, -0.2, 0.37);
                fill(&[(-0.69, -0.02), (0.69, -0.02), (0.0, 0.86)]);
            } else {
                ring(-0.36, -0.2, 0.36, stroke);
                ring(0.36, -0.2, 0.36, stroke);
                line((-0.69, -0.03), (0.0, 0.86));
                line((0.69, -0.03), (0.0, 0.86));
            }
        }
        Icon::Search => {
            ring(-0.16, -0.16, 0.54, stroke);
            painter.line_segment(
                [pt(0.26, 0.26), pt(0.88, 0.88)],
                Stroke::new(w * 1.15, color),
            );
        }
        Icon::Plus => {
            line((-0.72, 0.0), (0.72, 0.0));
            line((0.0, -0.72), (0.0, 0.72));
        }
        Icon::Close => {
            line((-0.68, -0.68), (0.68, 0.68));
            line((0.68, -0.68), (-0.68, 0.68));
        }
        Icon::Check => {
            poly(&[(-0.76, 0.06), (-0.22, 0.6), (0.82, -0.58)], false, stroke);
        }
        Icon::ChevronRight => {
            poly(&[(-0.34, -0.66), (0.36, 0.0), (-0.34, 0.66)], false, stroke);
        }
        Icon::Shuffle => {
            poly(
                &[(-0.85, -0.5), (-0.3, -0.5), (0.32, 0.5), (0.74, 0.5)],
                false,
                thin,
            );
            poly(&[(-0.85, 0.5), (-0.32, 0.5), (-0.04, 0.1)], false, thin);
            poly(&[(0.52, 0.22), (0.8, 0.5), (0.52, 0.78)], false, thin);
            poly(&[(0.52, -0.78), (0.8, -0.5), (0.52, -0.22)], false, thin);
        }
        Icon::Repeat => {
            poly(&[(-0.6, -0.42), (0.56, -0.42)], false, thin);
            poly(&[(0.32, -0.72), (0.64, -0.42), (0.32, -0.12)], false, thin);
            poly(&[(0.6, 0.42), (-0.56, 0.42)], false, thin);
            poly(&[(-0.32, 0.12), (-0.64, 0.42), (-0.32, 0.72)], false, thin);
        }
        Icon::Volume => {
            fill(&[
                (-0.86, -0.24),
                (-0.48, -0.24),
                (-0.08, -0.62),
                (-0.08, 0.62),
                (-0.48, 0.24),
                (-0.86, 0.24),
            ]);
            arc(0.0, 0.0, 0.46, 0.46, -0.72, 0.72, 10, thin);
            arc(0.0, 0.0, 0.82, 0.82, -0.7, 0.7, 12, thin);
        }
        Icon::Camera => {
            let r = Rect::from_two_pos(pt(-0.86, -0.56), pt(0.86, 0.62));
            painter.rect_stroke(r, CornerRadius::same(4), stroke, StrokeKind::Inside);
            ring(0.0, 0.03, 0.3, thin);
            dot(0.0, 0.03, 0.1);
            line((-0.35, -0.56), (-0.2, -0.76));
            line((-0.2, -0.76), (0.2, -0.76));
            line((0.2, -0.76), (0.35, -0.56));
        }
        Icon::Compass => {
            ring(0.0, 0.0, 0.8, stroke);
            fill(&[(0.62, -0.62), (-0.12, -0.12), (0.12, 0.12)]);
            let dim = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 130);
            let dim_stroke = Stroke::new(w * 0.8, dim);
            poly(
                &[(-0.62, 0.62), (-0.12, 0.12), (0.12, -0.12)],
                true,
                dim_stroke,
            );
        }
        Icon::Queue => {
            bar(-0.82, -0.6, 0.34, -0.44, 2);
            bar(-0.82, -0.08, 0.34, 0.08, 2);
            bar(-0.82, 0.44, 0.08, 0.6, 2);
            fill(&[(0.36, 0.12), (0.86, 0.48), (0.36, 0.84)]);
        }
        Icon::Minimize => {
            painter.line_segment(
                [pt(-0.62, 0.28), pt(0.62, 0.28)],
                Stroke::new(w * 0.9, color),
            );
        }
        Icon::Maximize => {
            let r = Rect::from_two_pos(pt(-0.58, -0.58), pt(0.58, 0.58));
            painter.rect_stroke(
                r,
                CornerRadius::same(2),
                Stroke::new(w * 0.8, color),
                StrokeKind::Inside,
            );
        }
        Icon::Restore => {
            let r = Rect::from_two_pos(pt(-0.62, -0.22), pt(0.3, 0.64));
            painter.rect_stroke(
                r,
                CornerRadius::same(2),
                Stroke::new(w * 0.75, color),
                StrokeKind::Inside,
            );
            poly(
                &[(-0.38, 0.06), (-0.38, -0.64), (0.38, -0.64), (0.38, -0.22)],
                false,
                Stroke::new(w * 0.75, color),
            );
        }
        Icon::Info => {
            ring(0.0, 0.0, 0.8, stroke);
            dot(0.0, -0.42, 0.1);
            line((0.0, -0.12), (0.0, 0.46));
        }
        Icon::Disc => {
            ring(0.0, 0.0, 0.82, stroke);
            dot(0.0, 0.0, 0.2);
            ring(0.0, 0.0, 0.5, thin);
        }
        Icon::Star => {
            let mut pts = Vec::new();
            for i in 0..10 {
                let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
                let r = if i % 2 == 0 { 0.92 } else { 0.38 };
                pts.push(pt(a.cos() * r, a.sin() * r));
            }
            painter.add(Shape::convex_polygon(pts, color, Stroke::NONE));
        }
        Icon::Link => {
            let r = Stroke::new(w * 0.9, color);
            arc(-0.28, 0.0, 0.46, 0.36, 2.2, 5.6, 12, r);
            arc(0.28, 0.0, 0.46, 0.36, -0.94, 2.46, 12, r);
            line((-0.35, 0.0), (0.35, 0.0));
        }
    }
}

// ===========================================================================
// Widgets
// ===========================================================================

pub fn icon_button(ui: &mut Ui, icon: Icon, size: f32, theme: &Theme, tip: &str) -> Response {
    icon_button_state(ui, icon, size, theme, tip, false)
}

/// Icon button with an on/off state. Active buttons get a clear accent tint
/// so toggles such as shuffle and repeat show their state at a glance.
pub fn icon_button_state(
    ui: &mut Ui,
    icon: Icon,
    size: f32,
    theme: &Theme,
    tip: &str,
    active: bool,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let painter = ui.painter();
    if resp.hovered() {
        painter.rect_filled(
            rect,
            CornerRadius::same(9),
            theme.alpha(theme.bg_raised, 210),
        );
    }
    if resp.is_pointer_button_down_on() {
        painter.rect_filled(rect, CornerRadius::same(9), theme.alpha(theme.accent, 36));
    }
    if active {
        painter.rect_filled(rect, CornerRadius::same(9), theme.alpha(theme.accent, 46));
        painter.rect_stroke(
            rect,
            CornerRadius::same(9),
            Stroke::new(1.0_f32, theme.alpha(theme.accent, 180)),
            StrokeKind::Inside,
        );
    }
    let color = if active {
        theme.accent_hi
    } else if resp.hovered() {
        theme.ink
    } else {
        theme.ink_soft
    };
    paint_icon(painter, rect.center(), size * 0.46, icon, color);
    resp.on_hover_text(RichText::new(tip).font(sans(12.0)).color(theme.ink_soft))
}

pub fn round_button(
    ui: &mut Ui,
    icon: Icon,
    diameter: f32,
    fill: Color32,
    icon_color: Color32,
    theme: &Theme,
    tip: &str,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(diameter), Sense::click());
    let painter = ui.painter();
    let fill = if resp.hovered() {
        fill.gamma_multiply(1.12)
    } else {
        fill
    };
    painter.circle_filled(rect.center(), diameter * 0.5 - 0.5, fill);
    if resp.hovered() {
        painter.circle_stroke(
            rect.center(),
            diameter * 0.5 - 0.5,
            Stroke::new(1.0_f32, theme.accent_hi),
        );
    }
    paint_icon(
        painter,
        rect.center() + Vec2::new(0.0, if icon == Icon::Play { 1.0 } else { 0.0 }),
        diameter * 0.46,
        icon,
        icon_color,
    );
    resp.on_hover_text(RichText::new(tip).font(sans(12.0)).color(theme.ink_soft))
}

pub fn text_button(ui: &mut Ui, theme: &Theme, label: &str, primary: bool) -> Response {
    let (fg, bg, stroke) = if primary {
        (theme.on_accent, theme.accent, theme.accent)
    } else {
        (theme.ink, theme.alpha(theme.bg_raised, 220), theme.line)
    };
    let btn = egui::Button::new(RichText::new(label).font(semibold(13.0)).color(fg))
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, stroke))
        .corner_radius(CornerRadius::same(99))
        .min_size(Vec2::new(0.0, 34.0));
    ui.add(btn)
}

pub fn small_button(ui: &mut Ui, theme: &Theme, label: &str) -> Response {
    let btn = egui::Button::new(RichText::new(label).font(medium(12.0)).color(theme.ink))
        .fill(theme.alpha(theme.bg_raised, 180))
        .stroke(Stroke::new(1.0_f32, theme.line_soft))
        .corner_radius(CornerRadius::same(99))
        .min_size(Vec2::new(0.0, 28.0));
    ui.add(btn)
}

pub fn pill(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) {
    egui::Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(99))
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).font(semibold(10.0)).color(fg));
        });
}

pub fn section_label(ui: &mut Ui, theme: &Theme, text: &str) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::new(14.0, 10.0), Sense::hover());
        let p = ui.painter();
        p.line_segment(
            [r.left_center(), r.right_center()],
            Stroke::new(1.5_f32, theme.accent),
        );
        ui.label(
            RichText::new(text.to_uppercase())
                .font(semibold(10.5))
                .color(theme.muted),
        );
    });
}

pub fn toggle_switch(ui: &mut Ui, value: &mut bool, theme: &Theme) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(38.0, 22.0), Sense::click());
    if resp.clicked() {
        *value = !*value;
        resp.mark_changed();
    }
    let p = ui.painter();
    let track = if *value {
        theme.accent
    } else if resp.hovered() {
        theme.alpha(theme.line, 220)
    } else {
        theme.alpha(theme.line, 160)
    };
    p.rect_filled(rect, CornerRadius::same(11), track);
    let cx = if *value {
        rect.right() - 11.0
    } else {
        rect.left() + 11.0
    };
    p.circle_filled(
        Pos2::new(cx, rect.center().y),
        7.5,
        if *value {
            theme.on_accent
        } else {
            theme.ink_soft
        },
    );
    resp
}

/// A labelled slider row with a right-aligned value readout.
pub fn slider_row(
    ui: &mut Ui,
    theme: &Theme,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    format: impl Fn(f32) -> String,
) -> bool {
    let before = *value;
    ui.vertical(|ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(label)
                    .font(medium(12.5))
                    .color(theme.ink_soft),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format(*value))
                        .font(medium(11.5))
                        .color(theme.muted),
                );
            });
        });
        ui.add(
            egui::Slider::new(value, range)
                .show_value(false)
                .trailing_fill(true),
        );
    });
    (*value - before).abs() > f32::EPSILON
}

pub fn toggle_row(ui: &mut Ui, theme: &Theme, label: &str, hint: &str, value: &mut bool) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new(label).font(medium(13.0)).color(theme.ink));
            if !hint.is_empty() {
                ui.add_space(-3.0);
                ui.label(RichText::new(hint).font(sans(11.0)).color(theme.muted));
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if toggle_switch(ui, value, theme).changed() {
                changed = true;
            }
        });
    });
    changed
}

pub fn text_field(
    ui: &mut Ui,
    theme: &Theme,
    value: &mut String,
    hint: &str,
    password: bool,
) -> Response {
    let resp = egui::Frame::new()
        .fill(theme.field)
        .stroke(Stroke::new(1.0_f32, theme.line_soft))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.add(
                egui::TextEdit::singleline(value)
                    .hint_text(RichText::new(hint).font(sans(13.0)).color(theme.muted))
                    .font(sans(13.5))
                    .text_color(theme.ink)
                    .password(password)
                    .frame(false)
                    .desired_width(f32::INFINITY),
            )
        })
        .inner;
    resp
}

pub fn divider(ui: &mut Ui, theme: &Theme) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::ZERO, theme.line_soft);
}

/// A small colored dot used for kinds and galaxies.
pub fn kind_dot(ui: &mut Ui, color: Color32, radius: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(radius * 2.0 + 4.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), radius, color);
}

pub fn rgb3_to_color(rgb: [f32; 3]) -> Color32 {
    Color32::from_rgb(
        (rgb[0].clamp(0.0, 1.0) * 255.0) as u8,
        (rgb[1].clamp(0.0, 1.0) * 255.0) as u8,
        (rgb[2].clamp(0.0, 1.0) * 255.0) as u8,
    )
}

/// Tiny painted glyph for object kinds (used in cards and search results).
pub fn paint_kind_glyph(painter: &Painter, center: Pos2, radius: f32, icon: Icon, color: Color32) {
    painter.circle_filled(
        center,
        radius,
        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 36),
    );
    painter.circle_stroke(
        center,
        radius,
        Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 150),
        ),
    );
    paint_icon(painter, center, radius * 1.15, icon, color);
}
