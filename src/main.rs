#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod auth;
mod config;
mod engines;
mod horizon_mods;
mod logo;
mod minecraft;
mod modrinth;
mod themes;

use app::LauncherApp;
use config::load_config;
use eframe::egui;

#[cfg(target_os = "linux")]
pub(crate) fn install_linux_desktop_integration(accent: egui::Color32) {
    use std::path::PathBuf;

    if std::env::var_os("FLATPAK_ID")
        .map(|v| !v.is_empty())
        .unwrap_or(false)
    {
        return;
    }

    let Some(data_home) = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .map(|home| PathBuf::from(home).join(".local").join("share"))
        })
    else {
        return;
    };

    const SIZES: &[u32] = &[16, 24, 32, 48, 64, 128, 256, 512];

    let mut changed = false;

    // Wayland (KDE Plasma, GNOME, etc.) resolves a window's taskbar icon through
    // the desktop file and the active icon theme rather than the _NET_WM_ICON
    // property. Generate every icon size from the same procedural Crafty logo
    // and accent as the in-app logo/window icon, then install them into the
    // user's hicolor theme so the taskbar icon stays coherent with the theme.
    let hicolor = data_home.join("icons").join("hicolor");
    for &size in SIZES {
        let bytes = logo::png_bytes(size as usize, accent);
        let dir = hicolor.join(format!("{size}x{size}")).join("apps");
        let path = dir.join("crafty-launcher.png");
        if std::fs::read(&path).map(|existing| existing == bytes).unwrap_or(false) {
            continue;
        }
        if std::fs::create_dir_all(&dir).is_ok() && std::fs::write(&path, &bytes).is_ok() {
            changed = true;
        }
    }
    let pixmaps = data_home.join("pixmaps");
    let pixmap_path = pixmaps.join("crafty-launcher.png");
    let pixmap_bytes = logo::png_bytes(256, accent);
    if !std::fs::read(&pixmap_path)
        .map(|existing| existing == pixmap_bytes)
        .unwrap_or(false)
        && std::fs::create_dir_all(&pixmaps).is_ok()
        && std::fs::write(&pixmap_path, &pixmap_bytes).is_ok()
    {
        changed = true;
    }

    let exe = std::env::var_os("APPIMAGE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok())
        .unwrap_or_else(|| PathBuf::from("crafty-launcher"));
    let mut exec = exe.display().to_string();
    if exec.contains(' ') || exec.contains('\t') {
        exec = format!(
            "\"{}\"",
            exec.replace('\\', "\\\\").replace('"', "\\\"")
        );
    }
    let desktop_entry = format!(
        "[Desktop Entry]\nType=Application\nName=Crafty Launcher\nGenericName=Minecraft Launcher\nComment=A fast, self-contained Minecraft launcher written in Rust\nExec={exec}\nIcon=crafty-launcher\nTerminal=false\nCategories=Game;\nKeywords=minecraft;launcher;mods;modrinth;\nStartupWMClass=crafty-launcher\n"
    );
    let applications = data_home.join("applications");
    let desktop_path = applications.join("crafty-launcher.desktop");
    if !std::fs::read_to_string(&desktop_path)
        .map(|existing| existing == desktop_entry)
        .unwrap_or(false)
        && std::fs::create_dir_all(&applications).is_ok()
        && std::fs::write(&desktop_path, desktop_entry).is_ok()
    {
        changed = true;
    }

    if changed {
        let refresh = |program: &str, args: &[&std::ffi::OsStr]| {
            let _ = std::process::Command::new(program)
                .args(args)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        };
        refresh(
            "gtk-update-icon-cache",
            &[
                std::ffi::OsStr::new("-f"),
                std::ffi::OsStr::new("-t"),
                std::ffi::OsStr::new("-q"),
                hicolor.as_os_str(),
            ],
        );
        refresh(
            "update-desktop-database",
            &[std::ffi::OsStr::new("-q"), applications.as_os_str()],
        );
        if std::process::Command::new("kbuildsycoca6")
            .arg("--noincremental")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_err()
        {
            refresh("kbuildsycoca5", &[]);
        }
    }
}

fn main() -> eframe::Result<()> {
    let cfg = load_config();
    let accent = cfg.active_accent();

    #[cfg(target_os = "linux")]
    install_linux_desktop_integration(accent);

    let icon = logo::window_icon(accent);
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
        concat!("Crafty Launcher v", env!("CARGO_PKG_VERSION")),
        options,
        Box::new(|cc| Ok(Box::new(LauncherApp::new(cc)))),
    )
}
