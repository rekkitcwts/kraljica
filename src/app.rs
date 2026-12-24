use std::path::Path;
use std::time::Duration;

use eframe::egui;

use crate::chapters::ChapterStore;
use crate::export::{ExportJob, ExportRequest};
use crate::media::load::{load_video, pick_video_file};
use crate::media::playback::{MediaInfo, PlaybackEngine, PlaybackEvent};
use crate::project;
use crate::ui;
use crate::ui::export_wizard::{ExportWizard, WizardOutcome};

pub struct KraljicaApp {
    /// Single in-memory flag controlling empty vs. loaded UI state.
    pub video_loaded: bool,
    loaded_state: ui::loaded::LoadedState,
    playback: PlaybackEngine,
    chapters: ChapterStore,
    export_wizard: ExportWizard,
    export_job: Option<ExportJob>,
    /// Non-blocking status message `(text, is_error)` for load/playback/chapter/export feedback.
    status_message: Option<(String, bool)>,
}

impl KraljicaApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        ui::apply_dark_theme(&cc.egui_ctx);
        Self {
            video_loaded: false,
            loaded_state: ui::loaded::LoadedState::default(),
            playback: PlaybackEngine::new(),
            chapters: ChapterStore::new(),
            export_wizard: ExportWizard::default(),
            export_job: None,
            status_message: None,
        }
    }

    fn set_error(&mut self, msg: String) {
        self.status_message = Some((msg, true));
    }

    fn set_info(&mut self, msg: String) {
        self.status_message = Some((msg, false));
    }

    fn apply_loaded_video(
        &mut self,
        ctx: &egui::Context,
        loaded: crate::media::load::LoadedVideo,
        restored_chapters: Option<Vec<crate::chapters::Chapter>>,
    ) {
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
        // Stops any currently playing video and resets position to frame 0.
        self.playback.set_media(info);
        if let Some(chapters) = restored_chapters {
            self.chapters.replace_all(chapters);
        } else {
            self.chapters.clear();
        }
        self.export_wizard.close();

        let size = [loaded.width as usize, loaded.height as usize];
        let color_image = egui::ColorImage::from_rgba_unmultiplied(size, &loaded.first_frame.rgba);
        let texture = ctx.load_texture("video_frame", color_image, egui::TextureOptions::LINEAR);
        self.loaded_state
            .reset_for_video(texture, loaded.path, loaded.width, loaded.height);
        self.video_loaded = true;
        self.status_message = None;
    }

    fn try_load_path(&mut self, ctx: &egui::Context, path: &Path) {
        match load_video(path) {
            Ok(loaded) => self.apply_loaded_video(ctx, loaded, None),
            Err(err) => self.set_error(err.to_string()),
        }
    }

    fn try_load_project(&mut self, ctx: &egui::Context, path: &Path) {
        let proj = match project::load_project(path) {
            Ok(p) => p,
            Err(err) => {
                self.set_error(err.to_string());
                return;
            }
        };

        // Run the associated video through the exact same validation path.
        match load_video(&proj.video_path) {
            Ok(loaded) => self.apply_loaded_video(ctx, loaded, Some(proj.chapters)),
            Err(err) => self.set_error(format!("Project video invalid: {err}")),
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
                    self.set_error(message);
                }
            }
        }

        if self.playback.is_playing() || self.playback.is_seeking() {
            ctx.request_repaint_after(Duration::from_millis(8));
        }
    }

    fn poll_export(&mut self, ctx: &egui::Context) {
        let result = if let Some(job) = &mut self.export_job {
            job.poll()
        } else {
            return;
        };

        match result {
            Some(Ok(summary)) => {
                self.export_job = None;
                self.set_info(summary);
            }
            Some(Err(message)) => {
                self.export_job = None;
                self.set_error(message);
            }
            None => {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }
    }
}

impl eframe::App for KraljicaApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let keyboard_busy = ui.ctx().egui_wants_keyboard_input();

        // Temporary debug shortcut to flip between empty and loaded states.
        if !keyboard_busy && !self.export_wizard.open && ui.input(|i| i.key_pressed(egui::Key::F2))
        {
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
            if project::is_project_file(first_path) {
                self.try_load_project(ui.ctx(), first_path);
            } else {
                self.try_load_path(ui.ctx(), first_path);
            }
        }

        // Drain off-thread playback / seek frames and export progress without blocking.
        self.poll_playback(ui.ctx());
        self.poll_export(ui.ctx());

        // Playback keyboard shortcuts (ignored while a text field or modal has focus).
        if self.video_loaded && !keyboard_busy && !self.export_wizard.open {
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
                let export_progress = self
                    .export_job
                    .as_ref()
                    .map(|job| (job.fraction, job.label.as_str()));
                let status_ref = self
                    .status_message
                    .as_ref()
                    .map(|(text, is_err)| (text.as_str(), *is_err));

                let events = ui::loaded::show(
                    ui,
                    &mut self.loaded_state,
                    &mut self.chapters,
                    timeline,
                    is_playing,
                    &timecode,
                    export_progress,
                    status_ref,
                );

                if events.open_file {
                    want_open_dialog = true;
                }
                if events.toggle_play_pause {
                    self.playback.toggle_play_pause();
                }
                if events.start_chapter {
                    self.chapters.set_start(self.playback.current_frame());
                    self.status_message = None;
                }
                if events.end_chapter {
                    match self.chapters.commit_end(self.playback.current_frame()) {
                        Ok(_) => self.status_message = None,
                        Err(err) => self.set_error(err.to_string()),
                    }
                }
                if events.export_clicked && self.export_job.is_none() {
                    if self.chapters.chapters.is_empty() {
                        self.set_error("Mark at least one chapter before exporting.".to_string());
                    } else if self.playback.media().is_some() {
                        self.status_message = None;
                        self.export_wizard.open_wizard();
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
            } else {
                let err_only = self
                    .status_message
                    .as_ref()
                    .and_then(|(text, is_err)| is_err.then_some(text.as_str()));
                if ui::empty::show(ui, err_only) {
                    want_open_dialog = true;
                }
            }
        });

        // Two-step export wizard modal.
        if self.export_wizard.open
            && let Some(media) = self.playback.media()
        {
            let source_path = media.path.clone();
            let video_stream_index = media.video_stream_index;
            let fps_num = media.fps_num;
            let fps_den = media.fps_den;

            match self.export_wizard.show(
                ui.ctx(),
                &source_path,
                self.chapters.chapters.len(),
            ) {
                WizardOutcome::Start(mode) => {
                    let req = ExportRequest::from_state(
                        mode,
                        source_path,
                        video_stream_index,
                        fps_num,
                        fps_den,
                        &self.chapters,
                    );
                    self.export_job = Some(ExportJob::start(req));
                    self.status_message = None;
                }
                WizardOutcome::Cancelled | WizardOutcome::StillOpen => {}
            }
        }

        if want_open_dialog {
            self.open_file_dialog(ui.ctx());
        }
    }
}
