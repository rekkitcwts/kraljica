mod app;
mod chapters;
mod export;
mod media;
mod project;
mod ui;

use eframe::egui;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Kraljica")
            .with_inner_size([1120.0, 680.0])
            .with_min_inner_size([860.0, 440.0])
            .with_decorations(true),
        ..Default::default()
    };

    eframe::run_native(
        "Kraljica",
        options,
        Box::new(|cc| Ok(Box::new(app::KraljicaApp::new(cc)))),
    )
}
