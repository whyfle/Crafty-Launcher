//! Horizon's public mod registry and installed-mod metadata.
//!
//! The registry is published by the Horizon project as a static JSON index on
//! GitHub Pages. Installs themselves are performed by `horizon-launcher mods`,
//! which verifies checksums, prepares dependencies, ports compatible Java mods
//! and reports a compatibility verdict.

use anyhow::{Context, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::path::Path;

use crate::config::instance_dir;

pub const HORIZON_REGISTRY_URL: &str = "https://horizon-rust.github.io/horizon-mods/index.json";
pub const HORIZON_REGISTRY_PAGE: &str = "https://playhorizon.dev/mods";

#[derive(Debug, Clone, Deserialize)]
pub struct HorizonRegistry {
    #[serde(default)]
    pub projects: Vec<HorizonProject>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct HorizonProject {
    pub id: String,
    #[serde(default)]
    pub kind: String,
    pub name: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default)]
    pub owners: Vec<String>,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub downloads: u64,
    #[serde(default)]
    pub versions: Vec<HorizonProjectVersion>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct HorizonProjectVersion {
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub published: String,
    #[serde(default)]
    pub game: String,
    #[serde(default)]
    pub side: Option<String>,
}

impl HorizonProject {
    pub fn latest_version(&self) -> Option<&HorizonProjectVersion> {
        self.versions.first()
    }

    pub fn kind_label(&self) -> String {
        kind_label(&self.kind)
    }

    pub fn author_label(&self) -> String {
        if !self.authors.is_empty() {
            self.authors.join(", ")
        } else if !self.owners.is_empty() {
            self.owners.join(", ")
        } else {
            "Unknown author".to_string()
        }
    }
}

pub fn kind_label(kind: &str) -> String {
    match kind {
        "mod" => "Horizon mod",
        "native-mod" => "Native mod",
        "shader" => "Shader",
        "shaderpack" => "Shader pack",
        "resourcepack" | "resource-pack" => "Resource pack",
        "datapack" => "Data pack",
        "modpack" => "Modpack",
        other if !other.is_empty() => other,
        _ => "Content",
    }
    .to_string()
}

pub async fn fetch_registry(client: &Client) -> Result<HorizonRegistry> {
    let registry = client
        .get(HORIZON_REGISTRY_URL)
        .header("User-Agent", "Crafty-Launcher")
        .send()
        .await
        .context("Could not fetch the Horizon mod registry")?
        .error_for_status()
        .context("Horizon mod registry returned an error")?
        .json::<HorizonRegistry>()
        .await
        .context("Could not parse the Horizon mod registry index")?;
    Ok(registry)
}

/// Entry written by `horizon-launcher mods install/list` into `mod-browser.json`.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct HorizonModEntry {
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub project: String,
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub number: String,
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub page: String,
    #[serde(default)]
    pub verdict: String,
    #[serde(default)]
    pub skipped: Vec<String>,
    #[serde(default)]
    pub dependency: bool,
}

impl HorizonModEntry {
    pub fn display_title(&self) -> &str {
        if self.title.trim().is_empty() {
            if !self.slug.trim().is_empty() {
                &self.slug
            } else {
                &self.project
            }
        } else {
            &self.title
        }
    }

    pub fn cli_id(&self) -> &str {
        if !self.slug.trim().is_empty() {
            &self.slug
        } else {
            &self.project
        }
    }

    pub fn kind_label(&self) -> String {
        kind_label(&self.kind)
    }

    /// Horizon only allows mods (not shaders/packs) to be toggled on and off.
    pub fn can_toggle(&self) -> bool {
        self.kind == "mod"
    }
}

#[derive(Debug, Deserialize)]
struct ModBrowserManifest {
    #[serde(default)]
    entries: Vec<HorizonModEntry>,
}

pub fn manifest_path(instance_id: &str) -> std::path::PathBuf {
    instance_dir(instance_id).join("mod-browser.json")
}

pub fn read_manifest(instance_id: &str) -> Vec<HorizonModEntry> {
    let Ok(bytes) = std::fs::read(manifest_path(instance_id)) else {
        return Vec::new();
    };
    serde_json::from_slice::<ModBrowserManifest>(&bytes)
        .map(|m| m.entries)
        .unwrap_or_default()
}

/// Parse `horizon-mods.txt` to see whether a mod manifest entry is enabled.
/// Mod entries are present in the manifest even while disabled, and disabled
/// mods are removed from this file.
pub fn enabled_mod_ids(instance_dir: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(instance_dir.join("horizon-mods.txt")) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            let (key, value) = trimmed.split_once(':')?;
            if value.trim().eq_ignore_ascii_case("true") {
                key.trim()
                    .strip_prefix("mod.")
                    .map(|id| id.to_string())
            } else {
                None
            }
        })
        .collect()
}

pub fn is_entry_enabled(entry: &HorizonModEntry, enabled_ids: &[String]) -> bool {
    if !entry.can_toggle() {
        return true;
    }
    enabled_ids.iter().any(|id| {
        id.eq_ignore_ascii_case(entry.cli_id())
            || id.eq_ignore_ascii_case(&entry.project)
            || (!entry.slug.is_empty() && id.eq_ignore_ascii_case(&entry.slug))
    })
}

fn entry_is_native(entry: &HorizonModEntry) -> bool {
    entry.kind.eq_ignore_ascii_case("native-mod")
        || entry
            .file
            .replace('\\', "/")
            .trim_start_matches("./")
            .starts_with("horizon-native-mods/")
}

/// Whether the instance has at least one enabled native (`.hmod` source) mod.
/// Horizon's `native-build` fails when nothing native is turned on, so Crafty
/// clears its built-version marker instead of invoking the CLI in that case.
pub fn has_enabled_native_mods(instance_dir: &Path) -> bool {
    let enabled = enabled_mod_ids(instance_dir);
    let entries = std::fs::read(instance_dir.join("mod-browser.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<ModBrowserManifest>(&bytes).ok())
        .map(|m| m.entries)
        .unwrap_or_default();
    let manifest_has_native = entries.iter().any(entry_is_native);
    for entry in &entries {
        if !entry_is_native(entry) {
            continue;
        }
        if !entry.can_toggle() || is_entry_enabled(entry, &enabled) {
            return true;
        }
    }
    if manifest_has_native {
        return false;
    }
    // Fallback when the mod browser manifest is unavailable: match `.hmod`
    // file stems against enabled `mod.<id>:true` entries.
    let native_dir = instance_dir.join("horizon-native-mods");
    let Ok(read_dir) = std::fs::read_dir(&native_dir) else {
        return false;
    };
    read_dir.flatten().any(|item| {
        let name = item.file_name().to_string_lossy().to_string();
        name.strip_suffix(".hmod").is_some_and(|id| {
            enabled.iter().any(|enabled_id| enabled_id.eq_ignore_ascii_case(id))
        })
    })
}

/// List installed Horizon content for an instance. Prefer Horizon's own
/// manifest, falling back to scanning its mod directories when the manifest is
/// not available yet.
pub fn read_installed_entries(instance_id: &str) -> Vec<HorizonModEntry> {
    let mut entries = read_manifest(instance_id);
    if !entries.is_empty() {
        return entries;
    }

    let root = instance_dir(instance_id);
    for (dir_name, kind) in [("horizon-mods", "mod"), ("horizon-native-mods", "native-mod")] {
        let dir = root.join(dir_name);
        let Ok(read_dir) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut found: Vec<HorizonModEntry> = read_dir
            .flatten()
            .filter_map(|item| {
                let _path = item.path();
                let name = item.file_name().to_string_lossy().to_string();
                let id = name
                    .strip_suffix(".hmod")
                    .unwrap_or(&name)
                    .to_string();
                if id.is_empty() {
                    return None;
                }
                Some(HorizonModEntry {
                    source: "horizon".to_string(),
                    project: id.clone(),
                    slug: id.clone(),
                    title: id,
                    kind: kind.to_string(),
                    ..Default::default()
                })
            })
            .collect();
        found.sort_by(|a, b| a.title.to_ascii_lowercase().cmp(&b.title.to_ascii_lowercase()));
        entries.extend(found);
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enabled_ids_parse_manifest_entries() {
        let text = "mod.day_counter:true\nmod.waystones:false\nother:value\n";
        let ids: Vec<String> = text
            .lines()
            .filter_map(|line| {
                let (k, v) = line.split_once(':')?;
                if v.trim().eq_ignore_ascii_case("true") {
                    k.strip_prefix("mod.").map(str::to_string)
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(ids, vec!["day_counter"]);
    }

    #[test]
    fn parses_registry_project() {
        let raw = r#"{
            "schema": 1,
            "projects": [{
                "id": "day_counter",
                "kind": "mod",
                "name": "Day Counter",
                "summary": "Count days",
                "icon": "https://example.invalid/icon.png",
                "downloads": 42,
                "versions": [{"version": "1.0.0", "game": "26.3"}]
            }]
        }"#;
        let parsed: HorizonRegistry = serde_json::from_str(raw).unwrap();
        assert_eq!(parsed.projects.len(), 1);
        assert_eq!(parsed.projects[0].id, "day_counter");
        assert_eq!(parsed.projects[0].latest_version().unwrap().version, "1.0.0");
    }
}
