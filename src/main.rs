#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod auth;
mod config;
mod logo;
mod minecraft;
mod modrinth;
mod themes;

use app::LauncherApp;
use config::load_config;
use eframe::egui;

fn main() -> eframe::Result<()> {
    let cfg = load_config();
    let icon = logo::window_icon(cfg.active_accent());

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([940.0, 650.0])
            .with_min_inner_size([720.0, 480.0])
            .with_icon(icon)
            .with_app_id("crafty-launcher"),
        ..Default::default()
    };

    eframe::run_native(
        "Crafty Launcher",
        options,
        Box::new(|cc| Ok(Box::new(LauncherApp::new(cc)))),
    )
}
