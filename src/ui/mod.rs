pub mod empty;
pub mod export_wizard;
pub mod loaded;

use eframe::egui::{self, Color32, CornerRadius, Stroke};

pub mod colors {
    use eframe::egui::Color32;

    pub const BG_APP: Color32 = Color32::from_rgb(16, 17, 20);
    pub const BG_PANEL: Color32 = Color32::from_rgb(24, 26, 30);
    pub const BG_VIDEO: Color32 = Color32::from_rgb(10, 11, 13);
    pub const BG_DROP_HOVER: Color32 = Color32::from_rgb(30, 36, 46);
    pub const BG_DROP_DRAG: Color32 = Color32::from_rgb(32, 44, 62);
    pub const BG_TRACK: Color32 = Color32::from_rgb(38, 41, 48);
    pub const BG_BUTTON: Color32 = Color32::from_rgb(36, 39, 46);
    pub const BG_BUTTON_HOVER: Color32 = Color32::from_rgb(48, 52, 62);
    pub const BG_BUTTON_ACTIVE: Color32 = Color32::from_rgb(58, 66, 82);

    pub const BORDER: Color32 = Color32::from_rgb(46, 50, 58);
    pub const BORDER_ACCENT: Color32 = Color32::from_rgb(96, 148, 224);

    pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(220, 224, 232);
    pub const TEXT_MUTED: Color32 = Color32::from_rgb(128, 134, 148);
    pub const TEXT_ERROR: Color32 = Color32::from_rgb(232, 118, 118);
    pub const ACCENT: Color32 = Color32::from_rgb(96, 148, 224);
    pub const PLAYHEAD: Color32 = Color32::from_rgb(232, 236, 244);
}

pub fn apply_dark_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = colors::BG_APP;
    visuals.panel_fill = colors::BG_APP;
    visuals.extreme_bg_color = colors::BG_VIDEO;
    visuals.override_text_color = Some(colors::TEXT_PRIMARY);
    visuals.selection.bg_fill = Color32::from_rgb(48, 78, 122);
    visuals.selection.stroke = Stroke::new(1.0, colors::ACCENT);

    let radius = CornerRadius::same(4);
    visuals.widgets.noninteractive.bg_fill = colors::BG_PANEL;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, colors::BORDER);
    visuals.widgets.noninteractive.corner_radius = radius;

    visuals.widgets.inactive.bg_fill = colors::BG_BUTTON;
    visuals.widgets.inactive.weak_bg_fill = colors::BG_BUTTON;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, colors::BORDER);
    visuals.widgets.inactive.corner_radius = radius;

    visuals.widgets.hovered.bg_fill = colors::BG_BUTTON_HOVER;
    visuals.widgets.hovered.weak_bg_fill = colors::BG_BUTTON_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, colors::BORDER_ACCENT);
    visuals.widgets.hovered.corner_radius = radius;

    visuals.widgets.active.bg_fill = colors::BG_BUTTON_ACTIVE;
    visuals.widgets.active.weak_bg_fill = colors::BG_BUTTON_ACTIVE;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, colors::ACCENT);
    visuals.widgets.active.corner_radius = radius;

    ctx.set_theme(egui::Theme::Dark);
    ctx.set_visuals(visuals);
}
