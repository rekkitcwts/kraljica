mod app;
mod chapters;
mod export;
mod media;
mod project;
mod ui;

use eframe::egui;

const APP_ICON_PNG: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/app_icon.png"));

fn load_window_icon() -> Option<egui::IconData> {
    let decoded = image::load_from_memory_with_format(APP_ICON_PNG, image::ImageFormat::Png).ok()?;
    let rgba = decoded.to_rgba8();
    let (width, height) = rgba.dimensions();
    Some(egui::IconData {
        rgba: rgba.into_raw(),
        width,
        height,
    })
}

fn main() -> eframe::Result {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Kraljica")
        .with_inner_size([1120.0, 680.0])
        .with_min_inner_size([860.0, 440.0])
        .with_decorations(true);

    if let Some(icon) = load_window_icon() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "Kraljica",
        options,
        Box::new(|cc| Ok(Box::new(app::KraljicaApp::new(cc)))),
    )
}
