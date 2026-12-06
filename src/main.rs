#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod cache;
mod camera;
mod data;
mod drape;
mod gfx;
mod ground;
mod inspect;
mod job;
mod list;
mod navmesh;
mod pick;
mod regions;
mod settings;
mod sql;
mod theme;
mod under;
mod xiv;
mod zone;
mod zonegfx;

use eframe::egui_wgpu::{wgpu, WgpuSetup};

fn main() -> eframe::Result {
    let viewport = egui::ViewportBuilder::default()
        .with_title("Meteor Spawner")
        .with_inner_size([1500.0, 900.0])
        .with_min_inner_size([860.0, 520.0])
        .with_resizable(true)
        .with_fullsize_content_view(true)
        .with_titlebar_shown(false)
        .with_title_shown(false);
    let mut options = eframe::NativeOptions {
        viewport,
        depth_buffer: 32,
        ..Default::default()
    };
    // The game's textures are DXT blocks. Ask for a GPU that reads them as they are, where there
    // is one; where there isn't, the app unpacks them itself.
    if let WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup {
        let usual = setup.device_descriptor.clone();
        setup.device_descriptor = std::sync::Arc::new(move |adapter| {
            let mut descriptor = usual(adapter);
            descriptor.required_features |=
                adapter.features() & wgpu::Features::TEXTURE_COMPRESSION_BC;
            descriptor
        });
    }
    eframe::run_native(
        "meteor-spawner",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc)?))),
    )
}
