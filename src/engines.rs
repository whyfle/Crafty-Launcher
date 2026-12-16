//! Launch adapters for non-Java Minecraft-compatible clients.
//!
//! Each client keeps its own data and authentication. Crafty only discovers and
//! starts the upstream application; it never copies proprietary game assets.

use anyhow::{anyhow, Context, Result};
use reqwest::Client;
use serde::Deserialize;
use tokio::fs as async_fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use crate::config::data_dir;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameEngine {
    ClassiCube,
    Horizon,
    Cinnabar,
    OneClient,
}

impl GameEngine {
    pub fn label(self) -> &'static str {
        match self {
            Self::ClassiCube => "ClassiCube",
            Self::Horizon => "Horizon",
            Self::Cinnabar => "Cinnabar",
            Self::OneClient => "OneClient",
        }
    }

    fn executable_names(self) -> &'static [&'static str] {
        match self {
            Self::ClassiCube => &["ClassiCube", "ClassiCube.exe", "classicube"],
            Self::Horizon => &["horizon-launcher", "horizon-launcher.exe"],
            Self::Cinnabar => &["Cinnabar", "Cinnabar.exe", "cinnabar"],
            Self::OneClient => &["OneClient.AppImage", "oneclient", "OneClient.exe", "OneClient"],
        }
    }
}

/// Find an upstream client in PATH and common per-user installation folders.
pub fn detect(engine: GameEngine) -> Option<PathBuf> {
    let names = engine.executable_names();

    for dir in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut roots = Vec::new();
    if let Some(home) = home {
        roots.push(home.join(".local/bin"));
        roots.push(home.join(".local/share"));
        roots.push(home.join("Applications"));
        roots.push(home.join("Games"));
    }
    roots.push(data_dir().join("clients/oneclient"));

    #[cfg(windows)]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            roots.push(local.join("Programs/OneClient"));
            roots.push(local.join("OneClient"));
        }
        if let Some(program_files) = std::env::var_os("PROGRAMFILES").map(PathBuf::from) {
            roots.push(program_files.join("OneClient"));
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            roots.push(parent.join("engines"));
            roots.push(parent.join("crafty_data/engines"));
        }
    }

    for root in roots {
        for name in names {
            let candidate = root.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
            let nested = root.join(engine.label()).join(name);
            if nested.is_file() {
                return Some(nested);
            }
        }
    }
    None
}

/// Start the selected upstream client without taking over its account/session flow.
pub fn launch(engine: GameEngine, executable: &str) -> Result<Child> {
    let path = Path::new(executable.trim());
    if executable.trim().is_empty() {
        return Err(anyhow!("Set the {} executable path first.", engine.label()));
    }
    if !path.is_file() {
        return Err(anyhow!("{} executable does not exist: {}", engine.label(), path.display()));
    }

    let mut command = Command::new(path);
    if let Some(parent) = path.parent() {
        command.current_dir(parent);
    }
    command.spawn().with_context(|| format!("Failed to start {}", engine.label()))
}


#[derive(Debug, Deserialize)]
struct GithubRelease {
    assets: Vec<GithubReleaseAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubReleaseAsset {
    name: String,
    browser_download_url: String,
}

/// Download the official OneClient desktop installer from the latest Polyfrost release.
/// On Linux this installs a self-contained AppImage into Crafty's data directory.
/// On Windows it downloads the official setup executable; the caller opens it for the
/// normal user-confirmed installation flow.
pub async fn install_oneclient(client: &Client) -> Result<PathBuf> {
    let releases: Vec<GithubRelease> = client
        .get("https://api.github.com/repos/Polyfrost/OneLauncher/releases")
        .header("User-Agent", "Crafty-Launcher")
        .send()
        .await
        .context("Failed to query OneClient releases")?
        .error_for_status()
        .context("OneClient release lookup failed")?
        .json()
        .await
        .context("Could not read OneClient release metadata")?;

    #[cfg(target_os = "linux")]
    let asset_suffix = ".AppImage";
    #[cfg(target_os = "windows")]
    let asset_suffix = "x64-setup.exe";
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    return Err(anyhow!("Automatic OneClient installation is currently supported on Linux x86_64 and Windows x64."));

    #[cfg(target_arch = "x86_64")]
    let asset = releases
        .iter()
        .flat_map(|release| release.assets.iter())
        .find(|asset| {
            let name = asset.name.to_ascii_lowercase();
            #[cfg(target_os = "linux")]
            { name.starts_with("oneclient_app_") && name.ends_with(&asset_suffix.to_ascii_lowercase()) && name.contains("x86_64") }
            #[cfg(target_os = "windows")]
            { name.starts_with("oneclient_app_") && name.ends_with(&asset_suffix.to_ascii_lowercase()) }
        })
        .ok_or_else(|| anyhow!("No compatible OneClient x86_64 installer was found in the latest release."))?;

    #[cfg(not(target_arch = "x86_64"))]
    return Err(anyhow!("Automatic OneClient installation currently requires an x86_64 build of Crafty."));

    let bytes = client
        .get(&asset.browser_download_url)
        .send()
        .await
        .context("Failed to download OneClient")?
        .error_for_status()
        .context("OneClient download failed")?
        .bytes()
        .await
        .context("Could not read the OneClient download")?;

    let install_dir = data_dir().join("clients/oneclient");
    async_fs::create_dir_all(&install_dir).await?;
    #[cfg(target_os = "linux")]
    let destination = install_dir.join("OneClient.AppImage");
    #[cfg(target_os = "windows")]
    let destination = install_dir.join("OneClient-Setup.exe");
    async_fs::write(&destination, &bytes).await?;

    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;
        let permissions = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(&destination, permissions)
            .context("Could not mark the OneClient AppImage as executable")?;
    }

    Ok(destination)
}
