#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod camera;
mod data;
mod drape;
mod gfx;
mod ground;
mod regions;
mod settings;
mod theme;

fn main() -> eframe::Result {
    let viewport = egui::ViewportBuilder::default()
        .with_title("Meteor Spawner")
        .with_inner_size([1500.0, 900.0])
        .with_min_inner_size([1040.0, 600.0])
        .with_fullsize_content_view(true)
        .with_titlebar_shown(false)
        .with_title_shown(false);
    let options = eframe::NativeOptions {
        viewport,
        depth_buffer: 32,
        ..Default::default()
    };
    eframe::run_native(
        "meteor-spawner",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc)?))),
    )
}
