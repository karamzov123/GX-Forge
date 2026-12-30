//! GX Forge visual design system:
//! - Default theme: **Editorial Black** (recreating the user's music library app
//!   `ipod-prep-gtk` `site_css()` — `#000000` canvas, `#eeeeee` text, `#d6774e`
//!   terracotta headings/accents, 0px sharp square geometry, outlined buttons
//!   that invert on hover, monospace body typography).
//! - Second option: **Slate Studio** (cool dark slate surfaces with subtle rounded corners).

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Stroke, StrokeKind, Vec2};
use serde::{Deserialize, Serialize};

pub const THEME_PREF: crate::settings::Pref =
    crate::settings::Pref { name: "ui_theme", legacy: "gx_ui_theme" };

/// Selectable application theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppTheme {
    /// Music library app look: pure `#000000`, `#d6774e` terracotta accent, 0px square borders, inverted hover.
    #[default]
    EditorialBlack,
    /// Cool dark slate studio look with subtle rounded corners.
    SlateStudio,
}

impl AppTheme {
    pub const ALL: [AppTheme; 2] = [AppTheme::EditorialBlack, AppTheme::SlateStudio];

    pub const fn label(self) -> &'static str {
        match self {
            AppTheme::EditorialBlack => "Editorial Black",
            AppTheme::SlateStudio => "Slate Studio",
        }
    }
}

/// Active theme color & geometry tokens.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub bg: Color32,
    pub panel: Color32,
    pub bar: Color32,
    pub widget: Color32,
    pub widget_hover: Color32,
    pub widget_active: Color32,
    pub border: Color32,
    pub accent: Color32,
    pub accent_fill: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub amber: Color32,
    /// Something to look at; something wrong; something done.
    pub warn: Color32,
    pub bad: Color32,
    pub good: Color32,
    /// The fill of the one button that goes on (Build & Test, Play).
    pub go: Color32,
    /// Drawn over the 3D view: the thing in hand, and the box behind words.
    pub lit: Color32,
    pub shade: Color32,
    pub radius: u8,
}

impl Palette {
    /// Corners of a box in a panel.
    pub fn corners(&self) -> CornerRadius {
        CornerRadius::same(self.radius)
    }
}

/// Something wrong, in either theme.
pub const BAD: Color32 = Color32::from_rgb(255, 110, 100);

pub const EDITORIAL: Palette = Palette {
    bg: Color32::from_rgb(0, 0, 0),
    panel: Color32::from_rgb(0, 0, 0),
    bar: Color32::from_rgb(0, 0, 0),
    widget: Color32::from_rgb(0, 0, 0),
    widget_hover: Color32::from_rgb(25, 25, 25),
    widget_active: Color32::from_rgb(42, 42, 46),
    border: Color32::from_rgb(56, 56, 56),
    accent: Color32::from_rgb(214, 119, 78),       // #d6774e
    accent_fill: Color32::from_rgb(100, 55, 35),   // #643723
    text: Color32::from_rgb(238, 238, 238),        // #eeeeee
    muted: Color32::from_rgb(170, 170, 170),       // #aaaaaa
    amber: Color32::from_rgb(214, 119, 78),        // #d6774e
    warn: Color32::from_rgb(240, 190, 60),
    bad: BAD,
    good: Color32::from_rgb(110, 210, 135),
    go: Color32::from_rgb(40, 90, 60),
    lit: Color32::from_rgb(120, 220, 255),
    shade: Color32::from_rgba_premultiplied(0, 0, 0, 230),
    radius: 0,
};

pub const SLATE: Palette = Palette {
    bg: Color32::from_rgb(15, 18, 25),
    panel: Color32::from_rgb(20, 24, 33),
    bar: Color32::from_rgb(17, 21, 29),
    widget: Color32::from_rgb(28, 34, 46),
    widget_hover: Color32::from_rgb(38, 46, 62),
    widget_active: Color32::from_rgb(48, 60, 82),
    border: Color32::from_rgb(42, 50, 66),
    accent: Color32::from_rgb(86, 168, 255),
    accent_fill: Color32::from_rgba_premultiplied(24, 48, 76, 255),
    text: Color32::from_rgb(232, 238, 248),
    muted: Color32::from_rgb(142, 154, 176),
    amber: Color32::from_rgb(245, 190, 75),
    warn: Color32::from_rgb(240, 190, 60),
    bad: BAD,
    good: Color32::from_rgb(110, 210, 135),
    go: Color32::from_rgb(40, 90, 60),
    lit: Color32::from_rgb(120, 220, 255),
    shade: Color32::from_rgba_premultiplied(18, 20, 25, 230),
    radius: 5,
};

/// Return the currently selected theme from settings (defaults to `EditorialBlack`).
pub fn current(ctx: &egui::Context) -> AppTheme {
    crate::settings::get::<AppTheme>(ctx, THEME_PREF).unwrap_or(AppTheme::EditorialBlack)
}

/// Return the active [`Palette`] for `ctx`.
pub fn palette(ctx: &egui::Context) -> Palette {
    match current(ctx) {
        AppTheme::EditorialBlack => EDITORIAL,
        AppTheme::SlateStudio => SLATE,
    }
}

/// Words painted by hand, in the theme's own text sizes.
pub fn words(ctx: &egui::Context) -> FontId {
    egui::TextStyle::Body.resolve(&ctx.style())
}

/// [`words`], small: numbers on a ruler, letters in a marker.
pub fn small(ctx: &egui::Context) -> FontId {
    egui::TextStyle::Small.resolve(&ctx.style())
}

/// Persist `theme` and apply it immediately to `ctx`.
pub fn set_theme(ctx: &egui::Context, theme: AppTheme) {
    let _ = crate::settings::set(ctx, THEME_PREF, theme);
    apply_theme(ctx, theme);
}

/// The fonts the editor carries; the plain text one falls back on the
/// monospaced one, which has the arrows.
pub fn fonts() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    let more = fonts.families.get(&egui::FontFamily::Monospace).cloned().unwrap_or_default();
    let plain = fonts.families.entry(egui::FontFamily::Proportional).or_default();
    for name in more {
        if !plain.contains(&name) {
            plain.push(name);
        }
    }
    fonts
}

/// Load the saved theme (or default `EditorialBlack`) and apply it to `ctx`.
pub fn apply(ctx: &egui::Context) {
    apply_theme(ctx, current(ctx));
}

/// Apply `theme` directly to `ctx`.
pub fn apply_theme(ctx: &egui::Context, theme: AppTheme) {
    // Both are dark, also where the desktop is light (egui follows it).
    ctx.set_theme(egui::ThemePreference::Dark);
    let mut style = (*ctx.style()).clone();
    match theme {
        AppTheme::EditorialBlack => {
            style.spacing.item_spacing = Vec2::new(6.0, 4.0);
            style.spacing.button_padding = Vec2::new(8.0, 3.0);
            style.spacing.window_margin = egui::Margin::same(10);
            style.spacing.indent = 12.0;

            // Unified monospace typography across every style (matching ipod-prep-gtk).
            style.text_styles.insert(egui::TextStyle::Heading, FontId::new(16.0, FontFamily::Monospace));
            style.text_styles.insert(egui::TextStyle::Body, FontId::new(13.0, FontFamily::Monospace));
            style.text_styles.insert(egui::TextStyle::Button, FontId::new(12.5, FontFamily::Monospace));
            style.text_styles.insert(egui::TextStyle::Small, FontId::new(11.0, FontFamily::Monospace));
            style.text_styles.insert(egui::TextStyle::Monospace, FontId::new(12.0, FontFamily::Monospace));

            let mut v = egui::Visuals::dark();
            v.window_fill = Color32::BLACK;
            v.panel_fill = Color32::BLACK;
            v.faint_bg_color = Color32::from_rgb(14, 14, 14);
            v.extreme_bg_color = Color32::BLACK;
            v.code_bg_color = Color32::from_rgb(16, 16, 16);
            // Keep override_text_color = None so widget hover states can invert text to black!
            v.override_text_color = None;
            v.window_stroke = Stroke::new(1.0_f32, EDITORIAL.text);
            v.window_corner_radius = CornerRadius::ZERO;
            v.menu_corner_radius = CornerRadius::ZERO;
            v.selection.bg_fill = EDITORIAL.accent_fill;
            // (The accent on its own fill is 3.1 : 1, too close to read.)
            v.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);
            v.slider_trailing_fill = true;

            // Normal text & static frames: pure black, sharp corners, crisp white text.
            v.widgets.noninteractive.bg_fill = Color32::BLACK;
            v.widgets.noninteractive.weak_bg_fill = Color32::BLACK;
            v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(72, 72, 72));
            v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, EDITORIAL.text);
            v.widgets.noninteractive.corner_radius = CornerRadius::ZERO;

            // Interactive boxes/buttons: black fill, crisp 1px white border, white text.
            // (Also the rail of a slider: black on black, a slider in the middle looks full.)
            v.widgets.inactive.bg_fill = Color32::from_rgb(52, 52, 52);
            v.widgets.inactive.weak_bg_fill = Color32::BLACK;
            v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, EDITORIAL.text);
            v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, EDITORIAL.text);
            v.widgets.inactive.corner_radius = CornerRadius::ZERO;

            // Hover: signature music-library inversion (white fill, black text).
            v.widgets.hovered.bg_fill = EDITORIAL.text;
            v.widgets.hovered.weak_bg_fill = EDITORIAL.text;
            v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, EDITORIAL.text);
            v.widgets.hovered.fg_stroke = Stroke::new(1.2_f32, Color32::BLACK);
            v.widgets.hovered.corner_radius = CornerRadius::ZERO;

            // Active & strong_text_color(): pure white text on terracotta fill/outline!
            v.widgets.active.bg_fill = EDITORIAL.accent_fill;
            v.widgets.active.weak_bg_fill = EDITORIAL.accent_fill;
            v.widgets.active.bg_stroke = Stroke::new(1.0_f32, EDITORIAL.accent);
            v.widgets.active.fg_stroke = Stroke::new(1.4_f32, Color32::WHITE);
            v.widgets.active.corner_radius = CornerRadius::ZERO;

            v.widgets.open.bg_fill = Color32::from_rgb(20, 20, 20);
            v.widgets.open.weak_bg_fill = Color32::from_rgb(20, 20, 20);
            v.widgets.open.bg_stroke = Stroke::new(1.0_f32, EDITORIAL.accent);
            v.widgets.open.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
            v.widgets.open.corner_radius = CornerRadius::ZERO;

            style.visuals = v;
        }
        AppTheme::SlateStudio => {
            style.spacing.item_spacing = Vec2::new(6.0, 5.0);
            style.spacing.button_padding = Vec2::new(8.0, 4.0);
            style.spacing.window_margin = egui::Margin::same(10);
            style.spacing.indent = 14.0;

            style.text_styles.insert(egui::TextStyle::Heading, FontId::proportional(17.0));
            style.text_styles.insert(egui::TextStyle::Body, FontId::proportional(13.0));
            style.text_styles.insert(egui::TextStyle::Button, FontId::proportional(12.5));
            style.text_styles.insert(egui::TextStyle::Small, FontId::proportional(11.0));
            style.text_styles.insert(egui::TextStyle::Monospace, FontId::monospace(12.0));

            let mut v = egui::Visuals::dark();
            v.window_fill = SLATE.panel;
            v.panel_fill = SLATE.bg;
            v.faint_bg_color = Color32::from_rgb(22, 27, 37);
            v.extreme_bg_color = Color32::from_rgb(11, 14, 20);
            v.code_bg_color = Color32::from_rgb(22, 27, 37);
            v.override_text_color = Some(SLATE.text);
            v.window_stroke = Stroke::new(1.0_f32, SLATE.border);
            v.window_corner_radius = CornerRadius::same(7);
            v.menu_corner_radius = CornerRadius::same(6);
            v.selection.bg_fill = Color32::from_rgba_unmultiplied(86, 168, 255, 62);
            v.selection.stroke = Stroke::new(1.0_f32, SLATE.accent);

            v.widgets.noninteractive.bg_fill = SLATE.panel;
            v.widgets.noninteractive.weak_bg_fill = SLATE.bar;
            v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, SLATE.border);
            v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, SLATE.muted);
            v.widgets.noninteractive.corner_radius = CornerRadius::same(5);

            v.widgets.inactive.bg_fill = SLATE.widget;
            v.widgets.inactive.weak_bg_fill = Color32::from_rgb(24, 29, 40);
            v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(46, 55, 72));
            v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, SLATE.text);
            v.widgets.inactive.corner_radius = CornerRadius::same(5);

            v.widgets.hovered.bg_fill = SLATE.widget_hover;
            v.widgets.hovered.weak_bg_fill = SLATE.widget_hover;
            v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(82, 108, 148));
            v.widgets.hovered.fg_stroke = Stroke::new(1.2_f32, Color32::WHITE);
            v.widgets.hovered.corner_radius = CornerRadius::same(5);

            v.widgets.active.bg_fill = SLATE.widget_active;
            v.widgets.active.weak_bg_fill = SLATE.widget_active;
            v.widgets.active.bg_stroke = Stroke::new(1.2_f32, SLATE.accent);
            v.widgets.active.fg_stroke = Stroke::new(1.4_f32, Color32::WHITE);
            v.widgets.active.corner_radius = CornerRadius::same(5);

            style.visuals = v;
        }
    }
    ctx.set_style(style);
}

/// Procedural vector icons drawn with `egui::Painter` for crisp chrome controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Undo,
    Redo,
    Save,
    Gear,
    Search,
    Help,
}

/// Paint a crisp procedural vector `icon` centered in `rect`.
pub fn paint_icon(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    let c = rect.center();
    let r = rect.width().min(rect.height()) * 0.36;
    let stroke = Stroke::new(1.6_f32, color);
    match icon {
        Icon::Undo => {
            let pts = [
                Pos2::new(c.x + r * 0.75, c.y + r * 0.55),
                Pos2::new(c.x + r * 0.75, c.y - r * 0.15),
                Pos2::new(c.x + r * 0.2, c.y - r * 0.45),
                Pos2::new(c.x - r * 0.65, c.y - r * 0.45),
            ];
            painter.add(egui::Shape::line(pts.to_vec(), stroke));
            let tip = pts[3];
            painter.line_segment([tip, Pos2::new(tip.x + r * 0.45, tip.y - r * 0.35)], stroke);
            painter.line_segment([tip, Pos2::new(tip.x + r * 0.45, tip.y + r * 0.35)], stroke);
        }
        Icon::Redo => {
            let pts = [
                Pos2::new(c.x - r * 0.75, c.y + r * 0.55),
                Pos2::new(c.x - r * 0.75, c.y - r * 0.15),
                Pos2::new(c.x - r * 0.2, c.y - r * 0.45),
                Pos2::new(c.x + r * 0.65, c.y - r * 0.45),
            ];
            painter.add(egui::Shape::line(pts.to_vec(), stroke));
            let tip = pts[3];
            painter.line_segment([tip, Pos2::new(tip.x - r * 0.45, tip.y - r * 0.35)], stroke);
            painter.line_segment([tip, Pos2::new(tip.x - r * 0.45, tip.y + r * 0.35)], stroke);
        }
        Icon::Save => {
            let box_r = Rect::from_center_size(c, Vec2::splat(r * 1.8));
            painter.rect_stroke(box_r, CornerRadius::ZERO, stroke, StrokeKind::Inside);
            let top = Rect::from_min_max(
                Pos2::new(box_r.left() + r * 0.35, box_r.top()),
                Pos2::new(box_r.right() - r * 0.35, box_r.top() + r * 0.65),
            );
            painter.rect_stroke(top, CornerRadius::ZERO, Stroke::new(1.2_f32, color), StrokeKind::Inside);
        }
        Icon::Gear => {
            painter.circle_stroke(c, r * 0.55, stroke);
            for i in 0..6 {
                let a = std::f32::consts::TAU * i as f32 / 6.0;
                let p0 = Pos2::new(c.x + a.cos() * r * 0.65, c.y + a.sin() * r * 0.65);
                let p1 = Pos2::new(c.x + a.cos() * r * 1.0, c.y + a.sin() * r * 1.0);
                painter.line_segment([p0, p1], stroke);
            }
        }
        Icon::Search => {
            let lens = Pos2::new(c.x - r * 0.18, c.y - r * 0.18);
            painter.circle_stroke(lens, r * 0.55, stroke);
            painter.line_segment(
                [Pos2::new(lens.x + r * 0.38, lens.y + r * 0.38), Pos2::new(c.x + r * 0.85, c.y + r * 0.85)],
                stroke,
            );
        }
        Icon::Help => {
            painter.circle_stroke(c, r * 0.85, Stroke::new(1.3_f32, color));
            painter.text(c, egui::Align2::CENTER_CENTER, "?", FontId::proportional(11.0), color);
        }
    }
}

/// A compact flush toolbar icon button (no top/bottom border; relies on the thin
/// bar's top/bottom edges and vertical left/right dividers).
pub fn icon_button(
    ui: &mut egui::Ui,
    icon: Icon,
    enabled: bool,
    accent: Option<Color32>,
    tip: &str,
) -> egui::Response {
    let pal = palette(ui.ctx());
    let editorial = current(ui.ctx()) == AppTheme::EditorialBlack;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(24.0, 22.0), if enabled { egui::Sense::click() } else { egui::Sense::hover() });
    let fill = if !enabled {
        Color32::TRANSPARENT
    } else if resp.is_pointer_button_down_on() {
        pal.widget_active
    } else if resp.hovered() {
        if editorial { pal.text } else { pal.widget_hover }
    } else if let Some(ac) = accent {
        Color32::from_rgba_unmultiplied(ac.r(), ac.g(), ac.b(), 40)
    } else {
        Color32::TRANSPARENT
    };
    if fill != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, CornerRadius::ZERO, fill);
    }
    let fg = if !enabled {
        Color32::from_gray(120)
    } else if resp.hovered() && editorial {
        Color32::BLACK
    } else if let Some(ac) = accent {
        ac
    } else if resp.hovered() {
        Color32::WHITE
    } else {
        pal.text
    };
    paint_icon(ui.painter(), rect, icon, fg);
    resp.on_hover_text(tip)
}

/// Crisp full-height 1px vertical divider for the thin toolbar strip.
pub fn bar_divider(ui: &mut egui::Ui) {
    let pal = palette(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(Vec2::new(1.0, 22.0), egui::Sense::hover());
    ui.painter().line_segment(
        [Pos2::new(rect.center().x, rect.top()), Pos2::new(rect.center().x, rect.bottom())],
        Stroke::new(1.0_f32, pal.border),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far apart two colours are in lightness (WCAG: 4.5 for text).
    fn contrast(a: Color32, b: Color32) -> f32 {
        let light = |c: Color32| {
            let part = |v: u8| {
                let v = f32::from(v) / 255.0;
                if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * part(c.r()) + 0.7152 * part(c.g()) + 0.0722 * part(c.b())
        };
        let (a, b) = (light(a), light(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn words_can_be_read_in_both_themes() {
        for theme in AppTheme::ALL {
            let ctx = egui::Context::default();
            set_theme(&ctx, theme);
            let (pal, visuals) = (palette(&ctx), ctx.style().visuals.clone());
            // (A see-through fill lies on the panel.)
            let fill = visuals.selection.bg_fill;
            let over = |a: u8, b: u8| (f32::from(a) + f32::from(b) * (1.0 - f32::from(fill.a()) / 255.0)) as u8;
            let picked = Color32::from_rgb(over(fill.r(), pal.panel.r()), over(fill.g(), pal.panel.g()), over(fill.b(), pal.panel.b()));
            let words = visuals.override_text_color.unwrap_or(visuals.selection.stroke.color);
            for (what, a, b) in [
                ("a picked tab", words, picked),
                ("text", pal.text, pal.panel),
                ("weak text", pal.muted, pal.panel),
                ("a warning", pal.warn, pal.panel),
                ("an error", pal.bad, pal.panel),
                ("good news", pal.good, pal.panel),
                ("a main button", Color32::WHITE, pal.go),
            ] {
                assert!(contrast(a, b) >= 4.5, "{theme:?}: {what}: {:.2}", contrast(a, b));
            }
        }
    }

    /// Every symbol the editor shows has a shape in the fonts it carries
    /// (else a player sees an empty box).
    #[test]
    fn the_fonts_have_every_symbol_the_editor_shows() {
        let ctx = egui::Context::default();
        ctx.set_fonts(fonts());
        let _ = ctx.run(egui::RawInput::default(), |_| {});
        let mut missing = std::collections::BTreeSet::new();
        for file in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).unwrap().flatten() {
            let Ok(text) = std::fs::read_to_string(file.path()) else { continue };
            for line in text.lines().filter(|l| !l.trim_start().starts_with("//")) {
                for c in line.chars().filter(|&c| c > '\u{7f}' && c != '\u{fe0f}') {
                    if !ctx.fonts_mut(|f| f.has_glyph(&egui::FontId::proportional(13.0), c)) {
                        missing.insert((c, file.file_name().to_string_lossy().into_owned()));
                    }
                }
            }
        }
        assert!(missing.is_empty(), "{missing:?}");
    }

    #[test]
    fn a_light_desktop_does_not_undo_the_theme() {
        let ctx = egui::Context::default();
        apply_theme(&ctx, AppTheme::EditorialBlack);
        let _ = ctx.run(egui::RawInput { system_theme: Some(egui::Theme::Light), ..Default::default() }, |ctx| {
            assert_eq!(ctx.style().visuals.panel_fill, Color32::BLACK);
        });
    }
}
