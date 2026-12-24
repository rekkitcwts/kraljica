use std::path::Path;
use std::time::Duration;

use eframe::egui;

use crate::chapters::ChapterStore;
use crate::media::load::{load_video, pick_video_file};
use crate::media::playback::{MediaInfo, PlaybackEngine, PlaybackEvent};
use crate::ui;

pub struct KraljicaApp {
    /// Single in-memory flag controlling empty vs. loaded UI state.
    pub video_loaded: bool,
    loaded_state: ui::loaded::LoadedState,
    playback: PlaybackEngine,
    chapters: ChapterStore,
    /// Non-blocking message describing the most recent load/playback/chapter error, if any.
    load_error: Option<String>,
}

impl KraljicaApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        ui::apply_dark_theme(&cc.egui_ctx);
        Self {
            video_loaded: false,
            loaded_state: ui::loaded::LoadedState::default(),
            playback: PlaybackEngine::new(),
            chapters: ChapterStore::new(),
            load_error: None,
        }
    }

    fn try_load_path(&mut self, ctx: &egui::Context, path: &Path) {
        match load_video(path) {
            Ok(loaded) => {
                let info = MediaInfo::new(
                    loaded.path.clone(),
                    loaded.width,
                    loaded.height,
                    loaded.fps_num,
                    loaded.fps_den,
                    loaded.duration_secs,
                    loaded.has_audio,
                    loaded.video_stream_index,
                );
                // Stops any currently playing video, resets position to frame 0,
                // and clears all chapters/pending start from the previous file.
                self.playback.set_media(info);
                self.chapters.clear();

                let size = [loaded.width as usize, loaded.height as usize];
                let color_image =
                    egui::ColorImage::from_rgba_unmultiplied(size, &loaded.first_frame.rgba);
                let texture =
                    ctx.load_texture("video_frame", color_image, egui::TextureOptions::LINEAR);
                self.loaded_state
                    .reset_for_video(texture, loaded.path, loaded.width, loaded.height);
                self.video_loaded = true;
                self.load_error = None;
            }
            Err(err) => {
                self.load_error = Some(err.to_string());
            }
        }
    }

    fn open_file_dialog(&mut self, ctx: &egui::Context) {
        if let Some(path) = pick_video_file() {
            self.try_load_path(ctx, &path);
        }
    }

    fn poll_playback(&mut self, ctx: &egui::Context) {
        for event in self.playback.poll_events() {
            match event {
                PlaybackEvent::Frame { frame_index, frame } => {
                    self.loaded_state
                        .update_frame(ctx, frame.width, frame.height, &frame.rgba);
                    if let Some(media) = self.playback.media() {
                        self.loaded_state.playhead = media.frame_to_normalized(frame_index);
                    }
                }
                PlaybackEvent::Ended { last_frame_index } => {
                    if let Some(media) = self.playback.media() {
                        self.loaded_state.playhead = media.frame_to_normalized(last_frame_index);
                    }
                }
                PlaybackEvent::Error { message } => {
                    self.load_error = Some(message);
                }
            }
        }

        if self.playback.is_playing() || self.playback.is_seeking() {
            ctx.request_repaint_after(Duration::from_millis(8));
        }
    }
}

impl eframe::App for KraljicaApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let keyboard_busy = ui.ctx().egui_wants_keyboard_input();

        // Temporary debug shortcut to flip between empty and loaded states.
        if !keyboard_busy && ui.input(|i| i.key_pressed(egui::Key::F2)) {
            self.video_loaded = !self.video_loaded;
            if !self.video_loaded {
                self.playback.pause();
            }
        }

        // Accept dropped files in either state; ignore non-file drops.
        let dropped_paths: Vec<_> = ui.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .collect()
        });
        if let Some(first_path) = dropped_paths.first() {
            self.try_load_path(ui.ctx(), first_path);
        }

        // Drain off-thread playback / seek frames without blocking the UI.
        self.poll_playback(ui.ctx());

        // Playback keyboard shortcuts (ignored while a text field has focus).
        if self.video_loaded && !keyboard_busy {
            let (toggle_space, step_left, step_right) = ui.input_mut(|i| {
                let space = i.consume_key(egui::Modifiers::NONE, egui::Key::Space);
                let left = i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft);
                let right = i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight);
                (space, left, right)
            });

            if toggle_space {
                self.playback.toggle_play_pause();
            }
            if step_left {
                self.playback.step_frame(-1);
                if let Some(media) = self.playback.media() {
                    self.loaded_state.playhead =
                        media.frame_to_normalized(self.playback.current_frame());
                }
            }
            if step_right {
                self.playback.step_frame(1);
                if let Some(media) = self.playback.media() {
                    self.loaded_state.playhead =
                        media.frame_to_normalized(self.playback.current_frame());
                }
            }
        }

        let frame = egui::Frame::new()
            .fill(ui::colors::BG_APP)
            .inner_margin(egui::Margin::same(12));

        let mut want_open_dialog = false;

        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            if self.video_loaded {
                let timecode = self.playback.timecode();
                let is_playing = self.playback.is_playing();
                let timeline = match self.playback.media() {
                    Some(media) => ui::loaded::TimelineMeta {
                        fps_num: media.fps_num,
                        fps_den: media.fps_den,
                        max_frame: media.max_frame_index(),
                    },
                    None => ui::loaded::TimelineMeta {
                        fps_num: 30,
                        fps_den: 1,
                        max_frame: 0,
                    },
                };

                let events = ui::loaded::show(
                    ui,
                    &mut self.loaded_state,
                    &mut self.chapters,
                    timeline,
                    is_playing,
                    &timecode,
                    self.load_error.as_deref(),
                );

                if events.open_file {
                    want_open_dialog = true;
                }
                if events.toggle_play_pause {
                    self.playback.toggle_play_pause();
                }
                if events.start_chapter {
                    self.chapters.set_start(self.playback.current_frame());
                    self.load_error = None;
                }
                if events.end_chapter {
                    match self.chapters.commit_end(self.playback.current_frame()) {
                        Ok(_) => self.load_error = None,
                        Err(err) => self.load_error = Some(err.to_string()),
                    }
                }
                if let Some(norm) = events.scrub_drag
                    && let Some(media) = self.playback.media()
                {
                    let target = media.normalized_to_frame(norm);
                    self.playback.scrub_preview(target);
                }
                if let Some(norm) = events.scrub_released
                    && let Some(media) = self.playback.media()
                {
                    let target = media.normalized_to_frame(norm);
                    self.playback.seek_to_frame(target);
                } else if let Some(norm) = events.seek_click
                    && let Some(media) = self.playback.media()
                {
                    let target = media.normalized_to_frame(norm);
                    self.playback.seek_to_frame(target);
                }
            } else if ui::empty::show(ui, self.load_error.as_deref()) {
                want_open_dialog = true;
            }
        });

        if want_open_dialog {
            self.open_file_dialog(ui.ctx());
        }
    }
}
