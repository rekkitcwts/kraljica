use eframe::egui;

use crate::ui;

pub struct KraljicaApp {
    /// Single in-memory flag controlling empty vs. loaded UI state.
    pub video_loaded: bool,
    loaded_state: ui::loaded::LoadedState,
}

impl KraljicaApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        ui::apply_dark_theme(&cc.egui_ctx);
        Self {
            video_loaded: false,
            loaded_state: ui::loaded::LoadedState::default(),
        }
    }
}

impl eframe::App for KraljicaApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // Temporary debug shortcut to flip between empty and loaded states.
        if ui.input(|i| i.key_pressed(egui::Key::F2)) {
            self.video_loaded = !self.video_loaded;
        }

        let frame = egui::Frame::new()
            .fill(ui::colors::BG_APP)
            .inner_margin(egui::Margin::same(12));

        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            if self.video_loaded {
                ui::loaded::show(ui, &mut self.loaded_state);
            } else if ui::empty::show(ui) {
                // Stub: clicking or dropping a file only flips the flag.
                self.video_loaded = true;
            }
        });
    }
}
