use eframe::egui::{self, Align2, CornerRadius, FontId, Sense, Stroke, StrokeKind};

use super::colors;

/// Renders the empty-state drop zone.
/// Returns `true` when the user clicks the zone or drops a file onto it (stub trigger).
pub fn show(ui: &mut egui::Ui) -> bool {
    let (file_hovered, file_dropped) = ui.input(|i| {
        (
            !i.raw.hovered_files.is_empty(),
            !i.raw.dropped_files.is_empty(),
        )
    });

    let available = ui.available_size();
    let (rect, response) = ui.allocate_exact_size(available, Sense::click());

    let pointer_hovered = response.hovered();
    let highlighted = pointer_hovered || file_hovered;

    if pointer_hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    let fill = if file_hovered {
        colors::BG_DROP_DRAG
    } else if pointer_hovered {
        colors::BG_DROP_HOVER
    } else {
        colors::BG_PANEL
    };

    let stroke = if highlighted {
        Stroke::new(2.0, colors::BORDER_ACCENT)
    } else {
        Stroke::new(1.5, colors::BORDER)
    };

    let painter = ui.painter();
    let radius = CornerRadius::same(8);
    painter.rect_filled(rect, radius, fill);
    painter.rect_stroke(rect, radius, stroke, StrokeKind::Inside);

    let text_color = if highlighted {
        colors::TEXT_PRIMARY
    } else {
        colors::TEXT_MUTED
    };

    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        "Click here to load a video file, or drag one here",
        FontId::proportional(16.0),
        text_color,
    );

    response.clicked() || file_dropped
}
