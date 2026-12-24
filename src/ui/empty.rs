use eframe::egui::{self, Align2, CornerRadius, FontId, Sense, Stroke, StrokeKind, pos2};

use super::colors;

/// Renders the empty-state drop zone.
/// Returns `true` when the user clicks the zone to open a file picker.
pub fn show(ui: &mut egui::Ui, error_message: Option<&str>) -> bool {
    let file_hovered = ui.input(|i| !i.raw.hovered_files.is_empty());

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

    if let Some(error) = error_message {
        let wrap_width = (rect.width() - 48.0).max(120.0);
        let galley = painter.layout(
            error.to_string(),
            FontId::proportional(13.0),
            colors::TEXT_ERROR,
            wrap_width,
        );
        let text_pos = pos2(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y + 22.0,
        );
        painter.galley(text_pos, galley, colors::TEXT_ERROR);
    }

    response.clicked()
}
