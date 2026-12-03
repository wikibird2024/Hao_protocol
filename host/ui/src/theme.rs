//! Every color and size of the UI in one place, for the dark and the light theme.

use eframe::egui::{self, Color32, CornerRadius, Theme};

/// Status lights, the same meaning everywhere (🟢 fine, 🟡 needs a look, 🔴 stop or broken).
pub const GOOD: Color32 = Color32::from_rgb(22, 163, 74);
pub const WARN: Color32 = Color32::from_rgb(217, 119, 6);
pub const BAD: Color32 = Color32::from_rgb(220, 38, 38);
pub const IDLE: Color32 = Color32::from_rgb(120, 130, 145);
pub const ACCENT: Color32 = Color32::from_rgb(37, 99, 235);

/// The STOP button: always this red, always the same place.
pub const STOP_FILL: Color32 = Color32::from_rgb(200, 30, 30);
pub const STOP_TEXT: Color32 = Color32::WHITE;

pub const NAV_WIDTH: f32 = 168.0;
pub const RADIUS: u8 = 6;
pub const CARD_RADIUS: u8 = 10;

pub fn apply(ctx: &egui::Context) {
    for theme in [Theme::Dark, Theme::Light] {
        ctx.style_mut_of(theme, |style| {
            style.spacing.item_spacing = egui::vec2(8.0, 8.0);
            style.spacing.button_padding = egui::vec2(12.0, 6.0);
            style.spacing.interact_size.y = 26.0;
            let visuals = &mut style.visuals;
            visuals.window_corner_radius = CornerRadius::same(CARD_RADIUS);
            for widget in [
                &mut visuals.widgets.noninteractive,
                &mut visuals.widgets.inactive,
                &mut visuals.widgets.hovered,
                &mut visuals.widgets.active,
                &mut visuals.widgets.open,
            ] {
                widget.corner_radius = CornerRadius::same(RADIUS);
            }
            visuals.selection.bg_fill = ACCENT.gamma_multiply(if theme == Theme::Dark { 0.6 } else { 0.25 });
            visuals.hyperlink_color = ACCENT;
        });
    }
}

/// The background of a card (a group of related fields).
pub fn card(ui: &egui::Ui) -> egui::Frame {
    let visuals = ui.visuals();
    egui::Frame::new()
        .fill(visuals.faint_bg_color)
        .stroke(visuals.widgets.noninteractive.bg_stroke)
        .corner_radius(CornerRadius::same(CARD_RADIUS))
        .inner_margin(egui::Margin::same(14))
}
