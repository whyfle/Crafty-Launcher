//! Launch and install adapters for non-Java Minecraft-compatible clients.
//!
//! Each client keeps its own data and authentication. Crafty only downloads the
//! upstream client binaries; it never bundles proprietary Minecraft assets.

use anyhow::{anyhow, Context, Result};
use reqwest::Client;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameEngine {
    ClassiCube,
    Horizon,
    Cinnabar,
}

impl GameEngine {
    pub fn label(self) -> &'static str {
        match self {
            Self::ClassiCube => "ClassiCube",
            Self::Horizon => "Horizon",
            Self::Cinnabar => "Cinnabar",
        }
    }

    fn executable_names(self) -> &'static [&'static str] {
        match self {
            Self::ClassiCube => &["ClassiCube", "ClassiCube.exe", "classicube"],
            Self::Horizon => &["horizon-launcher", "horizon-launcher.exe"],
            Self::Cinnabar => &["Cinnabar", "Cinnabar.exe", "cinnabar"],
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

/// Download and install an upstream client into Crafty's managed engines folder.
/// The first implementation supports Linux x86_64, matching the official assets.
pub async fn install(
    client: &Client,
    engine: GameEngine,
    install_root: &Path,
    mut log: impl FnMut(String),
) -> Result<PathBuf> {
    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    {
        let _ = (client, engine, install_root, &mut log);
        return Err(anyhow!(
            "Automatic installation currently supports Linux x86_64 only. Use the official download page for this platform."
        ));
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        use std::fs;
        use std::io::Cursor;
        use std::os::unix::fs::PermissionsExt;

        fs::create_dir_all(install_root)
            .with_context(|| format!("Could not create {}", install_root.display()))?;
        log(format!("Fetching the latest {} release information...", engine.label()));

        let (url, filename) = match engine {
            GameEngine::ClassiCube => (
                "https://cdn.classicube.net/client/release/nix64/ClassiCube.tar.gz".to_string(),
                "ClassiCube.tar.gz".to_string(),
            ),
            GameEngine::Horizon => {
                let page = client
                    .get("https://playhorizon.dev/releases")
                    .send()
                    .await
                    .context("Could not reach Horizon's official releases page")?
                    .error_for_status()
                    .context("Horizon releases page returned an error")?
                    .text()
                    .await
                    .context("Could not read Horizon's releases page")?;
                let asset = "horizon-launcher-linux-x86_64.AppImage";
                let index = page.find(asset).ok_or_else(|| {
                    anyhow!("Could not find the Linux x86_64 AppImage on Horizon's official releases page")
                })?;
                let prefix = &page[..index];
                let href_start = prefix.rfind("href=").ok_or_else(|| {
                    anyhow!("Could not locate Horizon's official download link")
                })? + 5;
                let href_part = prefix[href_start..].trim_start_matches(['"', '\'']);
                let href = href_part.split(['"', '\'']).next().unwrap_or_default();
                if href.is_empty() {
                    return Err(anyhow!("Horizon download link was empty"));
                }
                let base = reqwest::Url::parse("https://playhorizon.dev/releases")?;
                let resolved = base.join(href)?;
                (resolved.to_string(), asset.to_string())
            }
            GameEngine::Cinnabar => {
                let release: serde_json::Value = client
                    .get("https://api.github.com/repos/cinnabar-mc/cinnabar/releases/latest")
                    .header("User-Agent", "Crafty-Launcher")
                    .send()
                    .await
                    .context("Could not query Cinnabar's official GitHub releases")?
                    .error_for_status()
                    .context("Cinnabar releases API returned an error")?
                    .json()
                    .await
                    .context("Could not parse Cinnabar release metadata")?;
                let assets = release["assets"]
                    .as_array()
                    .ok_or_else(|| anyhow!("Cinnabar release did not contain an asset list"))?;
                let asset = assets.iter().find(|asset| {
                    asset["name"].as_str() == Some("Cinnabar-x86_64.AppImage")
                }).ok_or_else(|| anyhow!("No x86_64 Linux AppImage was found in the latest Cinnabar release"))?;
                let url = asset["browser_download_url"]
                    .as_str()
                    .ok_or_else(|| anyhow!("Cinnabar release asset had no download URL"))?;
                (url.to_string(), "Cinnabar-x86_64.AppImage".to_string())
            }
        };

        log(format!("Downloading {}...", engine.label()));
        let bytes = client
            .get(&url)
            .header("User-Agent", "Crafty-Launcher")
            .send()
            .await
            .with_context(|| format!("Could not download {}", engine.label()))?
            .error_for_status()
            .with_context(|| format!("{} download returned an error", engine.label()))?
            .bytes()
            .await
            .with_context(|| format!("Could not read {} download", engine.label()))?;

        let client_dir = install_root.join(match engine {
            GameEngine::ClassiCube => "ClassiCube",
            GameEngine::Horizon => "Horizon",
            GameEngine::Cinnabar => "Cinnabar",
        });
        fs::create_dir_all(&client_dir)?;
        let destination = client_dir.join(&filename);
        let temporary = client_dir.join(format!("{filename}.download"));
        fs::write(&temporary, &bytes)
            .with_context(|| format!("Could not save {}", temporary.display()))?;

        if engine == GameEngine::ClassiCube {
            let decoder = flate2::read::GzDecoder::new(Cursor::new(bytes));
            let mut archive = tar::Archive::new(decoder);
            archive.unpack(&client_dir)
                .context("Could not safely extract the official ClassiCube archive")?;
            let _ = fs::remove_file(&temporary);
            let executable = find_executable(&client_dir, engine.executable_names())
                .ok_or_else(|| anyhow!("ClassiCube archive did not contain its executable"))?;
            fs::set_permissions(&executable, fs::Permissions::from_mode(0o755))
                .context("Could not mark ClassiCube executable")?;
            Ok(executable)
        } else {
            fs::rename(&temporary, &destination)
                .with_context(|| format!("Could not install {}", engine.label()))?;
            fs::set_permissions(&destination, fs::Permissions::from_mode(0o755))
                .with_context(|| format!("Could not mark {} executable", engine.label()))?;
            Ok(destination)
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn find_executable(root: &Path, names: &[&str]) -> Option<PathBuf> {
    let entries = std::fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_executable(&path, names) {
                return Some(found);
            }
        } else if path.is_file()
            && path.file_name().and_then(|n| n.to_str())
                .is_some_and(|name| names.iter().any(|candidate| name.eq_ignore_ascii_case(candidate)))
        {
            return Some(path);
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
