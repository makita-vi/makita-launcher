//! The launcher's palette, wordmark and Play button.

use eframe::egui::{self, Color32, CornerRadius, FontId, Sense, Stroke, Vec2, vec2};

// Near-black neutrals, one pink accent used sparingly.
pub const DEEP: Color32 = Color32::from_rgb(10, 10, 12);
pub const BG: Color32 = Color32::from_rgb(14, 14, 17);
pub const PANEL: Color32 = Color32::from_rgb(11, 11, 14);
pub const CARD: Color32 = Color32::from_rgb(21, 21, 25);
pub const RAISED: Color32 = Color32::from_rgb(30, 30, 35);
pub const HOVER: Color32 = Color32::from_rgb(38, 38, 44);
pub const PRESS: Color32 = Color32::from_rgb(46, 46, 53);
pub const BORDER: Color32 = Color32::from_rgb(36, 36, 42);
pub const TEXT: Color32 = Color32::from_rgb(236, 236, 240);
pub const MUTED: Color32 = Color32::from_rgb(142, 142, 152);
pub const FAINT: Color32 = Color32::from_rgb(92, 92, 102);
pub const ACCENT: Color32 = Color32::from_rgb(255, 79, 139);

/// The sidebar wordmark: "makita" with an accent dot.
pub fn wordmark(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    let p = ui.painter();
    let text = p.text(rect.left_center() + vec2(6.0, 0.0), egui::Align2::LEFT_CENTER, "makita", FontId::proportional(20.0), TEXT);
    p.circle_filled(egui::pos2(text.right() + 4.5, text.bottom() - 5.5), 2.6, ACCENT);
}

/// The call to action: a flat accent button.
pub fn play_button(ui: &mut egui::Ui, text: &str, size: Vec2, enabled: bool) -> egui::Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, text));
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let radius = CornerRadius::same(10);
        let font = FontId::proportional((size.y * 0.32).clamp(13.0, 16.0));
        if enabled {
            let fill = if response.is_pointer_button_down_on() {
                ACCENT.linear_multiply(0.85)
            } else if response.hovered() {
                Color32::from_rgb(255, 104, 157)
            } else {
                ACCENT
            };
            p.rect_filled(rect, radius, fill);
            p.text(rect.center(), egui::Align2::CENTER_CENTER, text, font, Color32::WHITE);
        } else {
            p.rect(rect, radius, RAISED, Stroke::NONE, egui::StrokeKind::Inside);
            p.text(rect.center(), egui::Align2::CENTER_CENTER, text, font, FAINT);
        }
        if response.has_focus() {
            p.rect_stroke(rect.expand(2.0), CornerRadius::same(12), Stroke::new(1.0_f32, TEXT), egui::StrokeKind::Outside);
        }
    }
    if enabled { response.on_hover_cursor(egui::CursorIcon::PointingHand) } else { response }
}
