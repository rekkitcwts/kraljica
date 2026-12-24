use std::path::PathBuf;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Rect, Sense, Stroke, StrokeKind, pos2, vec2,
};

use crate::chapters::{ChapterStore, chapter_rgb};

use super::colors;

const SPLITTER_WIDTH: f32 = 10.0;
const TIMECODE_HEIGHT: f32 = 20.0;
const SCRUB_HEIGHT: f32 = 28.0;
const CONTROLS_HEIGHT: f32 = 34.0;
const ERROR_HEIGHT: f32 = 20.0;
const ROW_GAP: f32 = 10.0;
const MIN_CHAPTERS_RATIO: f32 = 0.20;
const MAX_CHAPTERS_RATIO: f32 = 0.40;
const DEFAULT_CHAPTERS_RATIO: f32 = 0.27;
const PENDING_MARKER_COLOR: Color32 = Color32::from_rgb(245, 200, 66);

#[derive(Default)]
pub struct LoadedEvents {
    pub open_file: bool,
    pub toggle_play_pause: bool,
    pub start_chapter: bool,
    pub end_chapter: bool,
    pub export_clicked: bool,
    pub seek_click: Option<f32>,
    pub scrub_drag: Option<f32>,
    pub scrub_released: Option<f32>,
}

pub struct LoadedState {
    /// Normalized playhead position in `[0.0, 1.0]`.
    pub playhead: f32,
    /// Width fraction reserved for the right-side Chapters column.
    pub chapters_ratio: f32,
    /// Path of the currently loaded video file, if any.
    pub video_path: Option<PathBuf>,
    /// Current displayed video frame uploaded as a texture.
    pub frame_texture: Option<egui::TextureHandle>,
    /// Pixel dimensions of the current displayed frame.
    pub frame_size: Option<[usize; 2]>,
}

impl Default for LoadedState {
    fn default() -> Self {
        Self {
            playhead: 0.0,
            chapters_ratio: DEFAULT_CHAPTERS_RATIO,
            video_path: None,
            frame_texture: None,
            frame_size: None,
        }
    }
}

impl LoadedState {
    /// Replaces the currently loaded video and resets per-file placeholder state.
    pub fn reset_for_video(
        &mut self,
        texture: egui::TextureHandle,
        path: PathBuf,
        width: u32,
        height: u32,
    ) {
        self.playhead = 0.0;
        self.video_path = Some(path);
        self.frame_texture = Some(texture);
        self.frame_size = Some([width as usize, height as usize]);
    }

    /// Updates the displayed frame texture in place when possible to avoid reallocating.
    pub fn update_frame(&mut self, ctx: &egui::Context, width: u32, height: u32, rgba: &[u8]) {
        let size = [width as usize, height as usize];
        let image = egui::ColorImage::from_rgba_unmultiplied(size, rgba);
        if let Some(tex) = &mut self.frame_texture
            && self.frame_size == Some(size)
        {
            tex.set(image, egui::TextureOptions::LINEAR);
        } else {
            let tex = ctx.load_texture("video_frame", image, egui::TextureOptions::LINEAR);
            self.frame_texture = Some(tex);
            self.frame_size = Some(size);
        }
    }
}

pub struct TimelineMeta {
    pub fps_num: u64,
    pub fps_den: u64,
    pub max_frame: u64,
}

#[allow(clippy::too_many_arguments)]
pub fn show(
    ui: &mut egui::Ui,
    state: &mut LoadedState,
    chapters: &mut ChapterStore,
    timeline: TimelineMeta,
    is_playing: bool,
    timecode: &str,
    export_progress: Option<(f32, &str)>,
    status_message: Option<(&str, bool)>,
) -> LoadedEvents {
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

    // Left column: Video panel, timecode readout, Scrub bar, Control buttons.
    let show_status_row = export_progress.is_some() || status_message.is_some();
    let extra_error = if show_status_row {
        ERROR_HEIGHT + 4.0
    } else {
        0.0
    };
    let timecode_gap = 6.0;
    let video_height = (left_rect.height()
        - timecode_gap
        - TIMECODE_HEIGHT
        - timecode_gap
        - SCRUB_HEIGHT
        - ROW_GAP
        - CONTROLS_HEIGHT
        - extra_error)
        .max(80.0);

    let video_rect = Rect::from_min_size(left_rect.min, vec2(left_rect.width(), video_height));
    let timecode_rect = Rect::from_min_size(
        pos2(left_rect.min.x, video_rect.max.y + timecode_gap),
        vec2(left_rect.width(), TIMECODE_HEIGHT),
    );
    let scrub_rect = Rect::from_min_size(
        pos2(left_rect.min.x, timecode_rect.max.y + timecode_gap),
        vec2(left_rect.width(), SCRUB_HEIGHT),
    );
    let controls_rect = Rect::from_min_size(
        pos2(left_rect.min.x, scrub_rect.max.y + ROW_GAP),
        vec2(left_rect.width(), CONTROLS_HEIGHT),
    );

    let mut events = LoadedEvents::default();

    show_video_placeholder(ui, video_rect, state);
    show_timecode(ui, timecode_rect, timecode);
    show_scrub_bar(
        ui,
        scrub_rect,
        &mut state.playhead,
        chapters,
        timeline.max_frame,
        &mut events,
    );
    show_controls(ui, controls_rect, is_playing, export_progress.is_some(), &mut events);

    if show_status_row {
        let status_rect = Rect::from_min_size(
            pos2(left_rect.min.x, controls_rect.max.y + 4.0),
            vec2(left_rect.width(), ERROR_HEIGHT),
        );
        if let Some((fraction, label)) = export_progress {
            let mut bar_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(status_rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            bar_ui.add(
                egui::ProgressBar::new(fraction)
                    .desired_width(status_rect.width())
                    .desired_height(ERROR_HEIGHT - 2.0)
                    .text(label),
            );
        } else if let Some((msg, is_error)) = status_message {
            let color = if is_error {
                colors::TEXT_ERROR
            } else {
                colors::TEXT_PRIMARY
            };
            ui.painter().with_clip_rect(status_rect).text(
                pos2(status_rect.min.x, status_rect.center().y),
                Align2::LEFT_CENTER,
                msg,
                FontId::proportional(12.5),
                color,
            );
        }
    }

    show_chapters_panel(ui, chapters_rect, chapters, timeline.fps_num, timeline.fps_den);

    // Advance the parent layout cursor past the manually placed area.
    ui.allocate_rect(total, Sense::hover());

    events
}

fn show_timecode(ui: &mut egui::Ui, rect: Rect, timecode: &str) {
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        timecode,
        FontId::monospace(14.0),
        colors::TEXT_PRIMARY,
    );
}

fn show_video_placeholder(ui: &mut egui::Ui, rect: Rect, state: &LoadedState) {
    let painter = ui.painter();
    let radius = CornerRadius::same(4);
    painter.rect_filled(rect, radius, colors::BG_VIDEO);
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(1.0, colors::BORDER),
        StrokeKind::Inside,
    );

    if let (Some(texture), Some([w, h])) = (&state.frame_texture, state.frame_size)
        && w > 0
        && h > 0
    {
        let inner = rect.shrink(2.0);
        let fit_rect = fit_aspect_rect(inner, w as f32, h as f32);
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        painter.image(texture.id(), fit_rect, uv, Color32::WHITE);
    } else {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "Video",
            FontId::proportional(15.0),
            colors::TEXT_MUTED,
        );
    }
}

fn fit_aspect_rect(bounds: Rect, src_w: f32, src_h: f32) -> Rect {
    let bounds_w = bounds.width().max(1.0);
    let bounds_h = bounds.height().max(1.0);
    let src_aspect = src_w / src_h;
    let bounds_aspect = bounds_w / bounds_h;

    let size = if src_aspect > bounds_aspect {
        vec2(bounds_w, bounds_w / src_aspect)
    } else {
        vec2(bounds_h * src_aspect, bounds_h)
    };

    Rect::from_center_size(bounds.center(), size)
}

fn show_scrub_bar(
    ui: &mut egui::Ui,
    rect: Rect,
    playhead: &mut f32,
    chapters: &ChapterStore,
    max_frame: u64,
    events: &mut LoadedEvents,
) {
    let response = ui.interact(
        rect,
        ui.scope_id().with("scrub_bar"),
        Sense::click_and_drag(),
    );

    let radius = CornerRadius::same(4);
    let track_h = 6.0;
    let region_h = 16.0;
    let handle_radius = 7.0;
    let track_left = rect.min.x + handle_radius;
    let track_right = (rect.max.x - handle_radius).max(track_left + 1.0);
    let track_width = track_right - track_left;

    if (response.clicked() || response.dragged() || response.drag_stopped())
        && let Some(pointer_pos) = response.interact_pointer_pos()
    {
        let normalized = ((pointer_pos.x - track_left) / track_width).clamp(0.0, 1.0);
        *playhead = normalized;

        if response.drag_stopped() {
            events.scrub_released = Some(normalized);
        } else if response.dragged() {
            events.scrub_drag = Some(normalized);
        } else if response.clicked() {
            events.seek_click = Some(normalized);
        }
    } else if response.drag_stopped() {
        events.scrub_released = Some((*playhead).clamp(0.0, 1.0));
    }

    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    let handle_x = track_left + (*playhead).clamp(0.0, 1.0) * track_width;
    let center_y = rect.center().y;

    let painter = ui.painter();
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

    // Progress fill up to playhead (kept subtle beneath chapter regions).
    let progress_rect = Rect::from_min_max(
        pos2(track_left, center_y - track_h * 0.5),
        pos2(handle_x, center_y + track_h * 0.5),
    );
    painter.rect_filled(
        progress_rect,
        CornerRadius::same(3),
        Color32::from_rgba_unmultiplied(96, 148, 224, 150),
    );

    // Committed chapter regions (non-interactive; distinct colour per chapter).
    let denom = max_frame.max(1) as f64;
    for (idx, chapter) in chapters.chapters.iter().enumerate() {
        let start_norm = (chapter.start_frame as f64 / denom).clamp(0.0, 1.0) as f32;
        let end_norm = (chapter.end_frame as f64 / denom).clamp(0.0, 1.0) as f32;
        let x0 = track_left + start_norm * track_width;
        let x1 = (track_left + end_norm * track_width).max(x0 + 3.0).min(track_right);

        let [r, g, b] = chapter_rgb(idx);
        let fill = Color32::from_rgba_unmultiplied(r, g, b, 115);
        let border = Color32::from_rgb(r, g, b);
        let region_rect = Rect::from_min_max(
            pos2(x0, center_y - region_h * 0.5),
            pos2(x1, center_y + region_h * 0.5),
        );
        painter.rect_filled(region_rect, CornerRadius::same(2), fill);
        painter.rect_stroke(
            region_rect,
            CornerRadius::same(2),
            Stroke::new(1.0, border),
            StrokeKind::Inside,
        );
    }

    // Pending (uncommitted) chapter start marker.
    if let Some(pending_frame) = chapters.pending_start {
        let norm = (pending_frame as f64 / denom).clamp(0.0, 1.0) as f32;
        let px = track_left + norm * track_width;
        painter.line_segment(
            [pos2(px, rect.min.y + 3.0), pos2(px, rect.max.y - 3.0)],
            Stroke::new(2.0, PENDING_MARKER_COLOR),
        );
        let flag = vec![
            pos2(px - 4.0, rect.min.y + 2.0),
            pos2(px + 4.0, rect.min.y + 2.0),
            pos2(px, rect.min.y + 8.0),
        ];
        painter.add(egui::Shape::convex_polygon(
            flag,
            PENDING_MARKER_COLOR,
            Stroke::NONE,
        ));
    }

    // Playhead rendered on top of all regions and markers so it stays visible.
    painter.line_segment(
        [
            pos2(handle_x, rect.min.y + 2.0),
            pos2(handle_x, rect.max.y - 2.0),
        ],
        Stroke::new(1.5, colors::PLAYHEAD),
    );
    let handle_stroke = if response.hovered() || response.dragged() {
        Stroke::new(2.0, colors::ACCENT)
    } else {
        Stroke::new(1.5, colors::BG_APP)
    };
    painter.circle_filled(pos2(handle_x, center_y), handle_radius, colors::PLAYHEAD);
    painter.circle_stroke(pos2(handle_x, center_y), handle_radius, handle_stroke);
}

fn show_controls(
    ui: &mut egui::Ui,
    rect: Rect,
    is_playing: bool,
    exporting: bool,
    events: &mut LoadedEvents,
) {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );

    child.spacing_mut().item_spacing.x = 6.0;

    let btn_height = rect.height();

    if child
        .add_sized([76.0, btn_height], egui::Button::new("Open File"))
        .clicked()
    {
        events.open_file = true;
    }

    if child
        .add_sized([96.0, btn_height], egui::Button::new("Start Chapter"))
        .clicked()
    {
        events.start_chapter = true;
    }
    if child
        .add_sized([92.0, btn_height], egui::Button::new("End Chapter"))
        .clicked()
    {
        events.end_chapter = true;
    }

    let toggle_label = if is_playing { "Pause" } else { "Play" };
    if child
        .add_sized(
            [68.0, btn_height],
            egui::Button::new(toggle_label).selected(is_playing),
        )
        .clicked()
    {
        events.toggle_play_pause = true;
    }

    if child
        .add_enabled(
            !exporting,
            egui::Button::new("Export").min_size(vec2(62.0, btn_height)),
        )
        .clicked()
    {
        events.export_clicked = true;
    }
}

enum CardAction {
    BeginRename(usize),
    CommitRename,
    CancelRename,
    Delete(usize),
}

fn show_chapters_panel(
    ui: &mut egui::Ui,
    rect: Rect,
    chapters: &mut ChapterStore,
    fps_num: u64,
    fps_den: u64,
) {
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

    let body_rect = Rect::from_min_max(pos2(rect.min.x, header_rect.max.y + 1.0), rect.max);

    if chapters.chapters.is_empty() {
        painter.text(
            body_rect.center(),
            Align2::CENTER_CENTER,
            "No chapters yet",
            FontId::proportional(13.0),
            colors::TEXT_MUTED,
        );
        return;
    }

    let content_rect = body_rect.shrink2(vec2(8.0, 8.0));
    let mut body_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(content_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    body_ui.set_clip_rect(content_rect);

    let mut deferred_action: Option<CardAction> = None;

    egui::ScrollArea::vertical()
        .id_salt("chapters_scroll")
        .auto_shrink([false, false])
        .show(&mut body_ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;

            for (idx, chapter) in chapters.chapters.iter().enumerate() {
                let [r, g, b] = chapter_rgb(idx);
                let accent = Color32::from_rgb(r, g, b);
                let badge_fill = Color32::from_rgba_unmultiplied(r, g, b, 45);
                let is_editing = chapters.editing_index == Some(idx);

                let card_frame = egui::Frame::new()
                    .fill(colors::BG_APP)
                    .stroke(Stroke::new(1.0, colors::BORDER))
                    .corner_radius(CornerRadius::same(4))
                    .inner_margin(egui::Margin {
                        left: 10,
                        right: 8,
                        top: 8,
                        bottom: 8,
                    });

                let card_resp = card_frame.show(ui, |ui| {
                    ui.set_width(ui.available_width());

                    // Top row: boxed index badge + chapter name (or inline rename input).
                    ui.horizontal(|ui| {
                        let badge_frame = egui::Frame::new()
                            .fill(badge_fill)
                            .stroke(Stroke::new(1.0, accent))
                            .corner_radius(CornerRadius::same(3))
                            .inner_margin(egui::Margin::symmetric(6, 2));
                        badge_frame.show(ui, |ui| {
                            ui.label(
                                egui::RichText::new(format!("{}", idx + 1))
                                    .size(12.0)
                                    .strong()
                                    .color(colors::TEXT_PRIMARY),
                            );
                        });

                        if is_editing {
                            let edit_resp = ui.add(
                                egui::TextEdit::singleline(&mut chapters.editing_buffer)
                                    .desired_width(ui.available_width())
                                    .font(FontId::proportional(13.0)),
                            );
                            if chapters.rename_needs_focus {
                                edit_resp.request_focus();
                                chapters.rename_needs_focus = false;
                            }
                            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                deferred_action = Some(CardAction::CancelRename);
                            } else if edit_resp.lost_focus() {
                                deferred_action = Some(CardAction::CommitRename);
                            }
                        } else {
                            let name = chapter.display_name(idx + 1);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(name)
                                        .size(13.5)
                                        .strong()
                                        .color(colors::TEXT_PRIMARY),
                                )
                                .truncate(),
                            );
                        }
                    });

                    ui.add_space(4.0);

                    // Start — End timecodes.
                    let start_tc = chapter.start_timecode(fps_num, fps_den);
                    let end_tc = chapter.end_timecode(fps_num, fps_den);
                    ui.label(
                        egui::RichText::new(format!("{start_tc} — {end_tc}"))
                            .font(FontId::monospace(12.0))
                            .color(colors::TEXT_PRIMARY),
                    );

                    // Duration timecode.
                    let dur_tc = chapter.duration_timecode(fps_num, fps_den);
                    ui.label(
                        egui::RichText::new(format!("Duration: {dur_tc}"))
                            .size(12.0)
                            .color(colors::TEXT_MUTED),
                    );

                    // Bottom row: "..." button anchored on lower right, ms + frames truncated on left.
                    let dur_ms = chapter.duration_ms(fps_num, fps_den);
                    let dur_frames = chapter.duration_frames();
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let menu_btn = ui.add_sized(
                                [28.0, 20.0],
                                egui::Button::new(egui::RichText::new("...").size(12.0)),
                            );
                            egui::Popup::menu(&menu_btn).show(|ui| {
                                ui.set_min_width(96.0);
                                if ui.button("Rename").clicked() {
                                    deferred_action = Some(CardAction::BeginRename(idx));
                                }
                                if ui.button("Delete").clicked() {
                                    deferred_action = Some(CardAction::Delete(idx));
                                }
                            });

                            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(format!(
                                            "{dur_ms} ms, {dur_frames} frames"
                                        ))
                                        .size(11.5)
                                        .color(colors::TEXT_MUTED),
                                    )
                                    .truncate(),
                                );
                            });
                        });
                    });
                });

                // Left accent stripe linking card to its scrub bar region colour.
                let card_rect = card_resp.response.rect;
                let stripe_rect = Rect::from_min_max(
                    card_rect.min,
                    pos2(card_rect.min.x + 3.0, card_rect.max.y),
                );
                ui.painter()
                    .rect_filled(stripe_rect, CornerRadius::same(2), accent);
            }
        });

    if let Some(action) = deferred_action {
        match action {
            CardAction::BeginRename(idx) => chapters.begin_rename(idx),
            CardAction::CommitRename => chapters.commit_rename(),
            CardAction::CancelRename => chapters.cancel_rename(),
            CardAction::Delete(idx) => chapters.delete(idx),
        }
    }
}
