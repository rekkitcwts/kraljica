use eframe::egui::{self, Align2, CornerRadius, FontId, Rect, Sense, Stroke, StrokeKind, pos2, vec2};

use super::colors;

const SPLITTER_WIDTH: f32 = 10.0;
const SCRUB_HEIGHT: f32 = 28.0;
const CONTROLS_HEIGHT: f32 = 34.0;
const ROW_GAP: f32 = 10.0;
const MIN_CHAPTERS_RATIO: f32 = 0.20;
const MAX_CHAPTERS_RATIO: f32 = 0.40;
const DEFAULT_CHAPTERS_RATIO: f32 = 0.27;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaybackState {
    Stopped,
    Playing,
    Paused,
}

pub struct LoadedState {
    /// Normalized playhead position in `[0.0, 1.0]`.
    pub playhead: f32,
    /// Visual-only playback control state.
    pub playback: PlaybackState,
    /// Width fraction reserved for the right-side Chapters column.
    pub chapters_ratio: f32,
}

impl Default for LoadedState {
    fn default() -> Self {
        Self {
            playhead: 0.0,
            playback: PlaybackState::Stopped,
            chapters_ratio: DEFAULT_CHAPTERS_RATIO,
        }
    }
}

pub fn show(ui: &mut egui::Ui, state: &mut LoadedState) {
    let total = ui.available_rect_before_wrap();
    let total_width = total.width();

    // Reserve a splitter gap between the left (video/scrub/controls) column and Chapters.
    let content_width = (total_width - SPLITTER_WIDTH).max(1.0);
    let chapters_width = (content_width * state.chapters_ratio)
        .clamp(160.0_f32.min(content_width * 0.45), content_width * 0.45);
    let left_width = (content_width - chapters_width).max(1.0);

    let left_rect = Rect::from_min_size(total.min, vec2(left_width, total.height()));
    let splitter_rect = Rect::from_min_size(
        pos2(left_rect.max.x, total.min.y),
        vec2(SPLITTER_WIDTH, total.height()),
    );
    let chapters_rect = Rect::from_min_size(
        pos2(splitter_rect.max.x, total.min.y),
        vec2(chapters_width, total.height()),
    );

    // Draggable vertical splitter adjusting the Chapters ratio.
    let splitter_resp = ui.interact(
        splitter_rect,
        ui.scope_id().with("chapters_splitter"),
        Sense::drag(),
    );
    if splitter_resp.hovered() || splitter_resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    if splitter_resp.dragged() {
        let delta = splitter_resp.drag_delta().x;
        let new_chapters_width = chapters_width - delta;
        state.chapters_ratio =
            (new_chapters_width / content_width).clamp(MIN_CHAPTERS_RATIO, MAX_CHAPTERS_RATIO);
    }

    // Subtle divider line in the splitter gap.
    let divider_color = if splitter_resp.hovered() || splitter_resp.dragged() {
        colors::BORDER_ACCENT
    } else {
        colors::BORDER
    };
    let divider_x = splitter_rect.center().x;
    ui.painter().line_segment(
        [
            pos2(divider_x, splitter_rect.min.y + 4.0),
            pos2(divider_x, splitter_rect.max.y - 4.0),
        ],
        Stroke::new(1.0, divider_color),
    );

    // Left column: Video panel, Scrub bar, Control buttons (all aligned to left_rect width).
    let video_height = (left_rect.height() - SCRUB_HEIGHT - CONTROLS_HEIGHT - ROW_GAP * 2.0).max(80.0);
    let video_rect = Rect::from_min_size(left_rect.min, vec2(left_rect.width(), video_height));
    let scrub_rect = Rect::from_min_size(
        pos2(left_rect.min.x, video_rect.max.y + ROW_GAP),
        vec2(left_rect.width(), SCRUB_HEIGHT),
    );
    let controls_rect = Rect::from_min_size(
        pos2(left_rect.min.x, scrub_rect.max.y + ROW_GAP),
        vec2(left_rect.width(), CONTROLS_HEIGHT),
    );

    show_video_placeholder(ui, video_rect);
    show_scrub_bar(ui, scrub_rect, &mut state.playhead);
    show_controls(ui, controls_rect, &mut state.playback);
    show_chapters_panel(ui, chapters_rect);

    // Advance the parent layout cursor past the manually placed area.
    ui.allocate_rect(total, Sense::hover());
}

fn show_video_placeholder(ui: &mut egui::Ui, rect: Rect) {
    let painter = ui.painter();
    let radius = CornerRadius::same(4);
    painter.rect_filled(rect, radius, colors::BG_VIDEO);
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(1.0, colors::BORDER),
        StrokeKind::Inside,
    );
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        "Video",
        FontId::proportional(15.0),
        colors::TEXT_MUTED,
    );
}

fn show_scrub_bar(ui: &mut egui::Ui, rect: Rect, playhead: &mut f32) {
    let response = ui.interact(
        rect,
        ui.scope_id().with("scrub_bar"),
        Sense::click_and_drag(),
    );

    let radius = CornerRadius::same(4);
    let track_h = 6.0;
    let handle_radius = 7.0;
    let track_left = rect.min.x + handle_radius;
    let track_right = (rect.max.x - handle_radius).max(track_left + 1.0);
    let track_width = track_right - track_left;

    if (response.clicked() || response.dragged())
        && let Some(pointer_pos) = response.interact_pointer_pos()
    {
        *playhead = ((pointer_pos.x - track_left) / track_width).clamp(0.0, 1.0);
    }

    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    let handle_x = track_left + (*playhead).clamp(0.0, 1.0) * track_width;
    let center_y = rect.center().y;

    let painter = ui.painter();
    // Subtle container backdrop so the scrub bar spans the full video width clearly.
    painter.rect_filled(rect, radius, colors::BG_PANEL);
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(1.0, colors::BORDER),
        StrokeKind::Inside,
    );

    // Base track.
    let track_rect = Rect::from_min_max(
        pos2(track_left, center_y - track_h * 0.5),
        pos2(track_right, center_y + track_h * 0.5),
    );
    painter.rect_filled(track_rect, CornerRadius::same(3), colors::BG_TRACK);

    // Filled progress segment up to playhead.
    let progress_rect = Rect::from_min_max(
        pos2(track_left, center_y - track_h * 0.5),
        pos2(handle_x, center_y + track_h * 0.5),
    );
    painter.rect_filled(progress_rect, CornerRadius::same(3), colors::ACCENT);

    // Draggable playhead handle.
    let handle_stroke = if response.hovered() || response.dragged() {
        Stroke::new(2.0, colors::ACCENT)
    } else {
        Stroke::new(1.0, colors::BORDER)
    };
    painter.circle_filled(pos2(handle_x, center_y), handle_radius, colors::PLAYHEAD);
    painter.circle_stroke(pos2(handle_x, center_y), handle_radius, handle_stroke);
}

fn show_controls(ui: &mut egui::Ui, rect: Rect, playback: &mut PlaybackState) {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );

    child.spacing_mut().item_spacing.x = 8.0;

    let btn_height = rect.height();
    let _start_clicked = child
        .add_sized([116.0, btn_height], egui::Button::new("Start Chapter"))
        .clicked();
    let _end_clicked = child
        .add_sized([116.0, btn_height], egui::Button::new("End Chapter"))
        .clicked();

    // Third control: Play / Pause / Stop buttons grouped tightly.
    child.add_space(4.0);
    child.spacing_mut().item_spacing.x = 4.0;

    let play_active = *playback == PlaybackState::Playing;
    if child
        .add_sized(
            [56.0, btn_height],
            egui::Button::new("Play").selected(play_active),
        )
        .clicked()
    {
        *playback = PlaybackState::Playing;
    }

    let pause_active = *playback == PlaybackState::Paused;
    if child
        .add_sized(
            [62.0, btn_height],
            egui::Button::new("Pause").selected(pause_active),
        )
        .clicked()
    {
        *playback = PlaybackState::Paused;
    }

    let stop_active = *playback == PlaybackState::Stopped;
    if child
        .add_sized(
            [56.0, btn_height],
            egui::Button::new("Stop").selected(stop_active),
        )
        .clicked()
    {
        *playback = PlaybackState::Stopped;
    }
}

fn show_chapters_panel(ui: &mut egui::Ui, rect: Rect) {
    let radius = CornerRadius::same(4);
    let painter = ui.painter();
    painter.rect_filled(rect, radius, colors::BG_PANEL);
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(1.0, colors::BORDER),
        StrokeKind::Inside,
    );

    let header_rect = Rect::from_min_max(rect.min, pos2(rect.max.x, rect.min.y + 34.0));
    painter.text(
        pos2(header_rect.min.x + 12.0, header_rect.center().y),
        Align2::LEFT_CENTER,
        "Chapters",
        FontId::proportional(14.0),
        colors::TEXT_PRIMARY,
    );
    painter.line_segment(
        [
            pos2(rect.min.x, header_rect.max.y),
            pos2(rect.max.x, header_rect.max.y),
        ],
        Stroke::new(1.0, colors::BORDER),
    );

    let body_rect = Rect::from_min_max(pos2(rect.min.x, header_rect.max.y), rect.max);
    painter.text(
        body_rect.center(),
        Align2::CENTER_CENTER,
        "No chapters yet",
        FontId::proportional(13.0),
        colors::TEXT_MUTED,
    );
}
