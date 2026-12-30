use anyhow::{Context, Result};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

use crate::auth::MicrosoftAccount;
use crate::themes::{load_css_file, parse_css_theme, ThemeKind};
use eframe::egui::Color32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModLoader {
    Vanilla,
    Fabric,
    Quilt,
    Forge,
    NeoForge,
    EvilForge,
    OneClient,
    Horizon,
}

impl ModLoader {
    pub fn all() -> &'static [ModLoader] {
        &[
            ModLoader::Fabric,
            ModLoader::Vanilla,
            ModLoader::Quilt,
            ModLoader::Forge,
            ModLoader::NeoForge,
            ModLoader::OneClient,
            ModLoader::Horizon,
        ]
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            ModLoader::Vanilla => "Vanilla",
            ModLoader::Fabric => "Fabric",
            ModLoader::Quilt => "Quilt",
            ModLoader::Forge => "Forge",
            ModLoader::NeoForge => "NeoForge",
            ModLoader::EvilForge => "Evil Forge",
            ModLoader::OneClient => "OneClient",
            ModLoader::Horizon => "Horizon",
        }
    }

    pub fn modrinth_slug(&self) -> Option<&'static str> {
        match self {
            ModLoader::Vanilla => None,
            ModLoader::Fabric => Some("fabric"),
            ModLoader::Quilt => Some("quilt"),
            ModLoader::Forge | ModLoader::EvilForge => Some("forge"),
            ModLoader::NeoForge => Some("neoforge"),
            ModLoader::OneClient => Some("fabric"),
            ModLoader::Horizon => None,
        }
    }

    pub fn supports_mods(&self) -> bool {
        !matches!(self, ModLoader::Vanilla | ModLoader::Horizon)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Instance {
    pub id: String,
    pub name: String,
    pub mc_version: String,
    pub loader: ModLoader,
    pub loader_version: Option<String>,
    /// Custom instance icon stored inside the instance folder (file name only).
    #[serde(default)]
    pub icon: Option<String>,
    /// Optional per-instance memory override in MB.
    #[serde(default)]
    pub ram_mb: Option<u32>,
    /// Optional per-instance JVM arguments override.
    #[serde(default)]
    pub jvm_args: Option<String>,
}

impl Instance {
    pub fn new(
        id: String,
        name: String,
        mc_version: String,
        loader: ModLoader,
        loader_version: Option<String>,
    ) -> Self {
        Self {
            id,
            name,
            mc_version,
            loader,
            loader_version,
            icon: None,
            ram_mb: None,
            jvm_args: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct EngineConfig {
    pub classicube_path: String,
    pub horizon_path: String,
    pub cinnabar_path: String,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            classicube_path: String::new(),
            horizon_path: String::new(),
            cinnabar_path: String::new(),
        }
    }
}

impl EngineConfig {
    pub fn path(&self, engine: crate::engines::GameEngine) -> &str {
        match engine {
            crate::engines::GameEngine::ClassiCube => &self.classicube_path,
            crate::engines::GameEngine::Horizon => &self.horizon_path,
            crate::engines::GameEngine::Cinnabar => &self.cinnabar_path,
        }
    }

    pub fn set_path(&mut self, engine: crate::engines::GameEngine, path: String) {
        match engine {
            crate::engines::GameEngine::ClassiCube => self.classicube_path = path,
            crate::engines::GameEngine::Horizon => self.horizon_path = path,
            crate::engines::GameEngine::Cinnabar => self.cinnabar_path = path,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LauncherConfig {
    pub username: String,
    pub ram_mb: u32,
    pub jvm_args: String,
    pub selected_instance_id: Option<String>,
    pub java_path: String,
    pub theme: ThemeKind,
    pub use_microsoft: bool,
    pub ms_client_id: String,
    pub ms_account: Option<MicrosoftAccount>,
    pub instances: Vec<Instance>,
    pub engines: EngineConfig,
    /// Keep the detached logs window permanently open.
    #[serde(default)]
    pub keep_logs_open: bool,
}

impl Default for LauncherConfig {
    fn default() -> Self {
        Self {
            username: "Player".to_string(),
            ram_mb: 2048,
            jvm_args: String::new(),
            selected_instance_id: None,
            java_path: String::new(),
            theme: ThemeKind::CraftyDark,
            use_microsoft: false,
            ms_client_id: String::new(),
            ms_account: None,
            instances: Vec::new(),
            engines: EngineConfig::default(),
            keep_logs_open: false,
        }
    }
}

impl LauncherConfig {
    pub fn active_accent(&self) -> Color32 {
        if self.theme == ThemeKind::CustomCss {
            if let Some(css) = load_css_file(&theme_css_path()) {
                if let Some(acc) = parse_css_theme(&css).accent {
                    return acc;
                }
            }
        }
        self.theme.accent()
    }
}

fn portable_data_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;

    #[cfg(target_os = "linux")]
    {
        // deb/rpm installs live in system directories and must not write there.
        const SYSTEM_DIRS: &[&str] = &[
            "/usr/bin",
            "/usr/local/bin",
            "/usr/games",
            "/usr/lib",
            "/usr/lib64",
            "/usr/libexec",
            "/opt",
            "/app",
            "/nix/store",
        ];
        if SYSTEM_DIRS.iter().any(|p| {
            let p = Path::new(p);
            dir == p || dir.starts_with(p)
        }) {
            return None;
        }
    }

    Some(dir.join("crafty_data"))
}

pub fn data_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("CRAFTY_DATA_DIR") {
        let dir = dir.trim();
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }

    #[cfg(target_os = "linux")]
    {
        // An AppImage runs from a read-only mount; keep data next to the .AppImage.
        if let Ok(appimage) = std::env::var("APPIMAGE") {
            if let Some(parent) = Path::new(&appimage).parent() {
                return parent.join("crafty_data");
            }
        }
    }

    if let Some(dir) = portable_data_dir() {
        return dir;
    }

    if let Some(proj) = ProjectDirs::from("dev", "whyfle", "crafty") {
        proj.data_dir().to_path_buf()
    } else {
        PathBuf::from("crafty_data")
    }
}

pub fn java_dir() -> PathBuf {
    data_dir().join("java")
}

pub fn theme_css_path() -> PathBuf {
    data_dir().join("theme.css")
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.json")
}

pub fn instances_dir() -> PathBuf {
    data_dir().join("instances")
}

pub fn instance_dir(instance_id: &str) -> PathBuf {
    instances_dir().join(instance_id)
}

pub fn versions_dir() -> PathBuf {
    data_dir().join("versions")
}

pub fn libraries_dir() -> PathBuf {
    data_dir().join("libraries")
}

pub fn assets_dir() -> PathBuf {
    data_dir().join("assets")
}

pub fn sanitize_id(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = s.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "instance".to_string()
    } else {
        trimmed
    }
}

pub fn unique_instance_id(base: &str, existing: &[Instance]) -> String {
    let base_id = sanitize_id(base);
    if !existing.iter().any(|i| i.id == base_id) {
        return base_id;
    }
    let mut n = 2;
    loop {
        let candidate = format!("{base_id}-{n}");
        if !existing.iter().any(|i| i.id == candidate) {
            return candidate;
        }
        n += 1;
    }
}

pub fn load_config() -> LauncherConfig {
    let path = config_path();
    if let Ok(bytes) = fs::read(&path) {
        if let Ok(cfg) = serde_json::from_slice::<LauncherConfig>(&bytes) {
            return cfg;
        }
    }
    LauncherConfig::default()
}

pub fn save_config(cfg: &LauncherConfig) -> Result<()> {
    let path = config_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).context("Failed to create config directory")?;
    }
    let json = serde_json::to_string_pretty(cfg)?;
    fs::write(&path, json).context("Failed to write config.json")?;
    Ok(())
}

pub fn list_installed_mods(instance_id: &str) -> Vec<String> {
    let mods_path = instance_dir(instance_id).join("mods");
    let Ok(entries) = fs::read_dir(&mods_path) else {
        return Vec::new();
    };
    let mut mods: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.is_file() {
                p.file_name().and_then(|n| n.to_str()).map(|s| s.to_string())
            } else {
                None
            }
        })
        .collect();
    mods.sort();
    mods
}

pub fn remove_mod(instance_id: &str, filename: &str) -> Result<()> {
    let p = instance_dir(instance_id).join("mods").join(filename);
    if Path::new(&p).exists() {
        fs::remove_file(&p).with_context(|| format!("Failed to remove {}", p.display()))?;
    }
    Ok(())
}

pub fn toggle_mod(instance_id: &str, filename: &str) -> Result<()> {
    let mods_dir = instance_dir(instance_id).join("mods");
    let src = mods_dir.join(filename);
    let dst_name = if let Some(stripped) = filename.strip_suffix(".disabled") {
        stripped.to_string()
    } else {
        format!("{filename}.disabled")
    };
    let dst = mods_dir.join(dst_name);
    if src.exists() {
        fs::rename(&src, &dst)?;
    }
    Ok(())
}
