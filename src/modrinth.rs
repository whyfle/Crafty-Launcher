use anyhow::{anyhow, Context, Result};
use futures::stream::{self, StreamExt};
use reqwest::Client;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use crate::config::{instance_dir, unique_instance_id, Instance, ModLoader};

const MODRINTH_API: &str = "https://api.modrinth.com/v2";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectKind {
    Mod,
    Modpack,
}

impl ProjectKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            ProjectKind::Mod => "mod",
            ProjectKind::Modpack => "modpack",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedSort {
    Popular,
    Updated,
    Newest,
}

impl FeedSort {
    pub fn index_param(&self) -> &'static str {
        match self {
            FeedSort::Popular => "downloads",
            FeedSort::Updated => "updated",
            FeedSort::Newest => "newest",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            FeedSort::Popular => "Popular",
            FeedSort::Updated => "Recently Updated",
            FeedSort::Newest => "Newest",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct SearchResponse {
    pub hits: Vec<SearchHit>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SearchHit {
    pub project_id: String,
    #[serde(default)]
    pub slug: String,
    pub title: String,
    pub description: String,
    pub author: String,
    pub downloads: u64,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    pub icon_url: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModrinthVersion {
    pub id: String,
    pub project_id: String,
    pub files: Vec<ModrinthFile>,
    pub dependencies: Vec<ModrinthDependency>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModrinthFile {
    pub url: String,
    pub filename: String,
    pub primary: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModrinthDependency {
    pub version_id: Option<String>,
    pub project_id: Option<String>,
    pub dependency_type: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MrpackIndex {
    pub name: String,
    pub dependencies: HashMap<String, String>,
    pub files: Vec<MrpackFile>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MrpackFile {
    pub path: String,
    pub downloads: Vec<String>,
    pub env: Option<MrpackEnv>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MrpackEnv {
    pub client: Option<String>,
}

pub fn build_client() -> Result<Client> {
    Client::builder()
        .user_agent("Crafty/0.2.0 (https://github.com/whyfle/crafty)")
        .build()
        .context("Failed to build HTTP client")
}

pub async fn search_projects(
    client: &Client,
    query: &str,
    kind: ProjectKind,
    sort: FeedSort,
    mc_version: Option<&str>,
    loader: Option<ModLoader>,
) -> Result<Vec<SearchHit>> {
    let mut facets: Vec<Vec<String>> = vec![vec![format!("project_type:{}", kind.as_str())]];
    if let Some(ver) = mc_version {
        if !ver.is_empty() {
            facets.push(vec![format!("versions:{ver}")]);
        }
    }
    if kind == ProjectKind::Mod {
        if let Some(l) = loader {
            if let Some(slug) = l.modrinth_slug() {
                facets.push(vec![format!("categories:{slug}")]);
            }
        }
    }

    let facets_json = serde_json::to_string(&facets)?;
    let resp = client
        .get(format!("{MODRINTH_API}/search"))
        .query(&[
            ("query", query),
            ("facets", &facets_json),
            ("index", sort.index_param()),
            ("limit", "25"),
        ])
        .send()
        .await
        .context("Failed to query Modrinth search")?
        .error_for_status()?
        .json::<SearchResponse>()
        .await?;

    Ok(resp.hits)
}


/// Fetch the Minecraft versions supported by the official OneClient Modrinth
/// modpack. OneClient 1.8.9 is distributed separately as the static Polyfrost
/// MultiMC/Prism bundle, so it is always included.
pub async fn fetch_oneclient_versions(client: &Client) -> Result<Vec<String>> {
    let project: serde_json::Value = client
        .get(format!("{MODRINTH_API}/project/oneclient-modpack"))
        .header("User-Agent", "Crafty-Launcher")
        .send()
        .await
        .context("Failed to query OneClient on Modrinth")?
        .error_for_status()
        .context("OneClient Modrinth project request failed")?
        .json()
        .await
        .context("Could not parse OneClient Modrinth project")?;

    let mut versions = vec!["1.8.9".to_string()];
    if let Some(game_versions) = project.get("game_versions").and_then(|v| v.as_array()) {
        for version in game_versions {
            if let Some(version) = version.as_str() {
                let version = version.trim();
                if !version.is_empty() && !versions.iter().any(|v| v == version) {
                    versions.push(version.to_string());
                }
            }
        }
    }
    Ok(versions)
}

pub async fn get_compatible_version(
    client: &Client,
    project_id: &str,
    mc_version: Option<&str>,
    loader: Option<&str>,
) -> Result<ModrinthVersion> {
    let mut req = client.get(format!("{MODRINTH_API}/project/{project_id}/version"));
    let mut params: Vec<(&str, String)> = Vec::new();

    if let Some(l) = loader {
        params.push(("loaders", serde_json::to_string(&vec![l])?));
    }
    if let Some(v) = mc_version {
        params.push(("game_versions", serde_json::to_string(&vec![v])?));
    }
    if !params.is_empty() {
        req = req.query(&params);
    }

    let versions: Vec<ModrinthVersion> = req
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    versions
        .into_iter()
        .next()
        .ok_or_else(|| anyhow!("No compatible version found on Modrinth for {project_id}"))
}

async fn get_version_by_id(client: &Client, version_id: &str) -> Result<ModrinthVersion> {
    client
        .get(format!("{MODRINTH_API}/version/{version_id}"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await
        .map_err(Into::into)
}

pub async fn install_mod<FLog>(
    client: &Client,
    project_id: &str,
    instance: &Instance,
    mut on_log: FLog,
) -> Result<Vec<String>>
where
    FLog: FnMut(String),
{
    let loader_filter = instance.loader.modrinth_slug().ok_or_else(|| {
        anyhow!(
            "Selected instance '{}' uses Vanilla. Switch to a modded instance (Fabric/Quilt/Forge/NeoForge) to install mods.",
            instance.name
        )
    })?;

    let mods_dir = instance_dir(&instance.id).join("mods");
    fs::create_dir_all(&mods_dir)?;

    let mut installed = Vec::new();
    let mut visited_projects: HashSet<String> = HashSet::new();
    let mut queue: Vec<(Option<String>, Option<String>)> =
        vec![(Some(project_id.to_string()), None)];

    while let Some((proj_opt, ver_opt)) = queue.pop() {
        if let Some(ref pid) = proj_opt {
            if !visited_projects.insert(pid.clone()) {
                continue;
            }
        }

        let version = if let Some(vid) = ver_opt {
            let v = get_version_by_id(client, &vid).await?;
            if !visited_projects.insert(v.project_id.clone()) && proj_opt.is_none() {
                continue;
            }
            v
        } else if let Some(pid) = proj_opt {
            get_compatible_version(client, &pid, Some(&instance.mc_version), Some(loader_filter))
                .await?
        } else {
            continue;
        };

        let file = version
            .files
            .iter()
            .find(|f| f.primary)
            .or_else(|| version.files.first())
            .ok_or_else(|| anyhow!("No downloadable file in version {}", version.id))?;

        let dest = mods_dir.join(&file.filename);
        if !dest.is_file() {
            on_log(format!("Downloading {}...", file.filename));
            let bytes = client
                .get(&file.url)
                .send()
                .await?
                .error_for_status()?
                .bytes()
                .await?;
            fs::write(&dest, &bytes)?;
        } else {
            on_log(format!("Already installed: {}", file.filename));
        }
        installed.push(file.filename.clone());

        for dep in &version.dependencies {
            if dep.dependency_type == "required" {
                if let Some(vid) = &dep.version_id {
                    queue.push((dep.project_id.clone(), Some(vid.clone())));
                } else if let Some(pid) = &dep.project_id {
                    if !visited_projects.contains(pid) {
                        queue.push((Some(pid.clone()), None));
                    }
                }
            }
        }
    }

    Ok(installed)
}

fn safe_join(base: &Path, rel: &str) -> Result<PathBuf> {
    let mut out = base.to_path_buf();
    for comp in Path::new(rel).components() {
        match comp {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            _ => return Err(anyhow!("Unsafe path in modpack: {rel}")),
        }
    }
    Ok(out)
}

pub async fn install_modpack<FLog, FProg>(
    client: &Client,
    project_id: &str,
    custom_name: Option<&str>,
    existing_instances: &[Instance],
    desired_mc_version: Option<&str>,
    mut on_log: FLog,
    mut on_progress: FProg,
) -> Result<Instance>
where
    FLog: FnMut(String),
    FProg: FnMut(f32, String),
{
    on_progress(0.05, "Fetching modpack version...".to_string());
    let version =
        get_compatible_version(client, project_id, desired_mc_version, None).await?;
    let mrpack_file = version
        .files
        .iter()
        .find(|f| f.filename.ends_with(".mrpack"))
        .or_else(|| version.files.iter().find(|f| f.primary))
        .or_else(|| version.files.first())
        .ok_or_else(|| anyhow!("No .mrpack file found for modpack"))?;

    on_log(format!("Downloading modpack {}...", mrpack_file.filename));
    on_progress(0.10, format!("Downloading {}...", mrpack_file.filename));

    let mrpack_bytes = client
        .get(&mrpack_file.url)
        .send()
        .await?
        .error_for_status()?
        .bytes()
        .await?;

    let cursor = std::io::Cursor::new(mrpack_bytes);
    let mut archive = zip::ZipArchive::new(cursor).context("Failed to open .mrpack archive")?;

    let index: MrpackIndex = {
        let mut idx_entry = archive
            .by_name("modrinth.index.json")
            .context("Missing modrinth.index.json in .mrpack")?;
        let mut raw = String::new();
        idx_entry.read_to_string(&mut raw)?;
        serde_json::from_str(&raw)?
    };

    let mc_version = index
        .dependencies
        .get("minecraft")
        .cloned()
        .ok_or_else(|| anyhow!("Modpack missing minecraft dependency"))?;

    let (loader, loader_version) = if let Some(v) = index.dependencies.get("fabric-loader") {
        (ModLoader::Fabric, Some(v.clone()))
    } else if let Some(v) = index.dependencies.get("quilt-loader") {
        (ModLoader::Quilt, Some(v.clone()))
    } else if let Some(v) = index.dependencies.get("neoforge") {
        (ModLoader::NeoForge, Some(v.clone()))
    } else if let Some(v) = index.dependencies.get("forge") {
        (ModLoader::Forge, Some(v.clone()))
    } else {
        (ModLoader::Vanilla, None)
    };

    let final_name = custom_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&index.name)
        .to_string();

    let inst_id = unique_instance_id(&final_name, existing_instances);
    let inst_path = instance_dir(&inst_id);
    fs::create_dir_all(&inst_path)?;

    let instance = Instance::new(
        inst_id,
        final_name,
        mc_version,
        loader,
        loader_version,
    );

    on_progress(0.20, "Extracting modpack overrides...".to_string());
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry.name().to_string();
        if entry.is_dir() {
            continue;
        }
        let rel = if let Some(r) = name.strip_prefix("overrides/") {
            Some(r)
        } else if let Some(r) = name.strip_prefix("client-overrides/") {
            Some(r)
        } else {
            None
        };
        if let Some(rel_path) = rel {
            if rel_path.is_empty() {
                continue;
            }
            let dest = safe_join(&inst_path, rel_path)?;
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = fs::File::create(&dest)?;
            std::io::copy(&mut entry, &mut out)?;
        }
    }

    let client_files: Vec<MrpackFile> = index
        .files
        .into_iter()
        .filter(|f| {
            f.env
                .as_ref()
                .and_then(|e| e.client.as_deref())
                != Some("unsupported")
        })
        .collect();

    let total = client_files.len().max(1);
    let done = Arc::new(AtomicUsize::new(0));
    on_log(format!("Downloading {total} modpack files..."));

    let mut dl_stream = stream::iter(client_files.into_iter().map(|f| {
        let client = client.clone();
        let inst_path = inst_path.clone();
        async move {
            let dest = safe_join(&inst_path, &f.path)?;
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)?;
            }
            let url = f
                .downloads
                .first()
                .ok_or_else(|| anyhow!("No download URL for {}", f.path))?;
            let bytes = client
                .get(url)
                .send()
                .await?
                .error_for_status()?
                .bytes()
                .await?;
            fs::write(&dest, &bytes)?;
            Ok::<(), anyhow::Error>(())
        }
    }))
    .buffer_unordered(8);

    while let Some(res) = dl_stream.next().await {
        res?;
        let d = done.fetch_add(1, Ordering::Relaxed) + 1;
        let frac = 0.25 + 0.75 * (d as f32 / total as f32);
        on_progress(frac, format!("Downloading modpack files ({d}/{total})..."));
    }

    on_log(format!("Installed modpack '{}'!", instance.name));
    on_progress(1.0, "Modpack installed!".to_string());

    Ok(instance)
}
