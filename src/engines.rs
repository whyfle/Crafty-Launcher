//! Launch adapters for non-Java Minecraft-compatible clients.
//!
//! Each client keeps its own data and authentication. Crafty only discovers and
//! starts the upstream application; it never copies proprietary game assets.

use anyhow::{anyhow, Context, Result};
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

