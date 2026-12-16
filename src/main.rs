#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod auth;
mod config;
mod engines;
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
    // Wayland/X11 match the window to its .desktop file by app id. Flatpak
    // names that file after the Flatpak id, so use it when we are sandboxed.
    let app_id = std::env::var("FLATPAK_ID")
        .ok()
        .filter(|id| !id.is_empty())
        .unwrap_or_else(|| "crafty-launcher".to_string());

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([940.0, 650.0])
            .with_min_inner_size([720.0, 480.0])
            .with_icon(icon)
            .with_app_id(app_id),
        ..Default::default()
    };

    eframe::run_native(
        format!("Crafty Launcher v{}", env!("CARGO_PKG_VERSION")),
        options,
        Box::new(|cc| Ok(Box::new(LauncherApp::new(cc)))),
    )
}
