use anyhow::{anyhow, Context, Result};
use futures::stream::{self, StreamExt};
use md5::{Digest, Md5};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn apply_no_window(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use crate::config::{
    assets_dir, data_dir, instance_dir, java_dir, libraries_dir, unique_instance_id, versions_dir,
    Instance, ModLoader,
};

const MANIFEST_URL: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";

#[derive(Debug, Clone)]
pub struct LaunchAuth {
    pub username: String,
    pub uuid: String,
    pub access_token: String,
    pub user_type: String,
}

impl LaunchAuth {
    pub fn offline(username: &str) -> Self {
        Self {
            username: username.to_string(),
            uuid: offline_uuid(username),
            access_token: "0".to_string(),
            user_type: "legacy".to_string(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct VersionManifest {
    pub versions: Vec<ManifestVersion>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ManifestVersion {
    pub id: String,
    #[serde(rename = "type")]
    pub version_type: String,
    pub url: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct VersionJson {
    #[serde(rename = "mainClass")]
    pub main_class: String,
    #[serde(rename = "javaVersion")]
    pub java_version: Option<JavaVersionRef>,
    pub downloads: Option<VersionDownloads>,
    #[serde(rename = "assetIndex")]
    pub asset_index: Option<AssetIndexRef>,
    pub libraries: Vec<Library>,
    pub arguments: Option<Arguments>,
    #[serde(rename = "minecraftArguments")]
    pub minecraft_arguments: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JavaVersionRef {
    #[serde(rename = "majorVersion")]
    pub major_version: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VersionDownloads {
    pub client: DownloadArtifact,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadArtifact {
    pub url: String,
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetIndexRef {
    pub id: String,
    pub url: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AssetIndexFile {
    pub objects: HashMap<String, AssetObject>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AssetObject {
    pub hash: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Library {
    pub name: String,
    pub downloads: Option<LibraryDownloads>,
    pub url: Option<String>,
    pub rules: Option<Vec<Rule>>,
    pub natives: Option<HashMap<String, String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LibraryDownloads {
    pub artifact: Option<LibraryArtifact>,
    pub classifiers: Option<HashMap<String, LibraryArtifact>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LibraryArtifact {
    pub path: Option<String>,
    pub url: String,
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Rule {
    pub action: String,
    pub os: Option<OsRule>,
    pub features: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OsRule {
    pub name: Option<String>,
    pub arch: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Arguments {
    pub game: Option<Vec<serde_json::Value>>,
    pub jvm: Option<Vec<serde_json::Value>>,
}

/// Launch metadata for the official OneClient 1.8.9 MultiMC/Prism bundle.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OneClientProfile {
    #[serde(rename = "mainClass")]
    pub main_class: String,
    #[serde(rename = "javaMajor")]
    pub java_major: u32,
    #[serde(rename = "clientJar")]
    pub client_jar: DownloadArtifact,
    #[serde(rename = "assetIndex")]
    pub asset_index: AssetIndexRef,
    pub libraries: Vec<Library>,
    #[serde(rename = "minecraftArguments")]
    pub minecraft_arguments: String,
    #[serde(rename = "jvmArgs", default)]
    pub jvm_args: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FabricLoaderEntry {
    pub loader: FabricLoaderInfo,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FabricLoaderInfo {
    pub version: String,
    pub stable: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LoaderProfileJson {
    #[serde(rename = "mainClass")]
    pub main_class: String,
    pub libraries: Vec<Library>,
    pub arguments: Option<Arguments>,
}

#[derive(Debug, Deserialize)]
struct ForgePromotions {
    promos: HashMap<String, String>,
}

#[derive(Debug, Deserialize)]
struct NeoForgeVersions {
    versions: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct InstallProfile {
    libraries: Option<Vec<Library>>,
    processors: Option<Vec<ForgeProcessor>>,
    data: Option<HashMap<String, InstallDataEntry>>,
}

#[derive(Debug, Deserialize)]
struct InstallDataEntry {
    client: String,
}

#[derive(Debug, Deserialize)]
struct ForgeProcessor {
    jar: String,
    classpath: Vec<String>,
    args: Vec<String>,
    sides: Option<Vec<String>>,
}

pub fn current_os_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "osx"
    } else {
        "linux"
    }
}

pub fn current_arch_name() -> &'static str {
    if cfg!(target_arch = "x86_64") {
        "x86_64"
    } else if cfg!(target_arch = "x86") {
        "x86"
    } else if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "unknown"
    }
}

pub fn rules_allow(rules: &Option<Vec<Rule>>) -> bool {
    let Some(rules) = rules else {
        return true;
    };
    if rules.is_empty() {
        return true;
    }

    let os = current_os_name();
    let arch = current_arch_name();
    let mut allowed = false;

    for rule in rules {
        if rule.features.is_some() {
            continue;
        }
        let os_matches = match &rule.os {
            None => true,
            Some(os_rule) => {
                let name_ok = os_rule
                    .name
                    .as_deref()
                    .map(|n| n == os)
                    .unwrap_or(true);
                let arch_ok = os_rule
                    .arch
                    .as_deref()
                    .map(|a| a == arch || (a == "x86" && arch == "x86_64"))
                    .unwrap_or(true);
                name_ok && arch_ok
            }
        };

        if os_matches {
            allowed = rule.action == "allow";
        }
    }

    allowed
}

pub fn maven_to_path(coords: &str) -> Option<String> {
    let (main_part, ext) = match coords.split_once('@') {
        Some((m, e)) => (m, e),
        None => (coords, "jar"),
    };
    let parts: Vec<&str> = main_part.split(':').collect();
    if parts.len() < 3 {
        return None;
    }
    let group = parts[0].replace('.', "/");
    let artifact = parts[1];
    let version = parts[2];
    if parts.len() >= 4 {
        let classifier = parts[3];
        Some(format!(
            "{group}/{artifact}/{version}/{artifact}-{version}-{classifier}.{ext}"
        ))
    } else {
        Some(format!(
            "{group}/{artifact}/{version}/{artifact}-{version}.{ext}"
        ))
    }
}

pub fn maven_dedup_key(coords: &str) -> String {
    let main_part = coords.split('@').next().unwrap_or(coords);
    let parts: Vec<&str> = main_part.split(':').collect();
    if parts.len() >= 4 {
        format!("{}:{}:{}", parts[0], parts[1], parts[3])
    } else if parts.len() >= 2 {
        format!("{}:{}", parts[0], parts[1])
    } else {
        coords.to_string()
    }
}

pub fn offline_uuid(username: &str) -> String {
    let mut hasher = Md5::new();
    hasher.update(format!("OfflinePlayer:{username}").as_bytes());
    let mut bytes: [u8; 16] = hasher.finalize().into();
    bytes[6] = (bytes[6] & 0x0f) | 0x30;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    format!(
        "{}-{}-{}-{}-{}",
        hex::encode(&bytes[0..4]),
        hex::encode(&bytes[4..6]),
        hex::encode(&bytes[6..8]),
        hex::encode(&bytes[8..10]),
        hex::encode(&bytes[10..16])
    )
}

#[derive(Debug, Deserialize)]
struct AdoptiumAsset {
    binary: AdoptiumBinary,
}

#[derive(Debug, Deserialize)]
struct AdoptiumBinary {
    package: AdoptiumPackage,
}

#[derive(Debug, Deserialize)]
struct AdoptiumPackage {
    link: String,
    name: String,
}

pub fn portable_java_exe(major: u32) -> PathBuf {
    let exe_name = if cfg!(windows) { "java.exe" } else { "java" };
    java_dir().join(format!("jre-{major}")).join("bin").join(exe_name)
}

pub fn find_java(configured_path: &str) -> Option<PathBuf> {
    let trimmed = configured_path.trim();
    if !trimmed.is_empty() {
        let p = PathBuf::from(trimmed);
        if p.is_file() {
            return Some(p);
        }
    }

    for major in [25, 21, 17, 16, 8] {
        let p = portable_java_exe(major);
        if p.is_file() {
            return Some(p);
        }
    }

    let exe_name = if cfg!(windows) { "java.exe" } else { "java" };

    if let Ok(java_home) = std::env::var("JAVA_HOME") {
        let candidate = PathBuf::from(java_home).join("bin").join(exe_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    let mut cmd = Command::new(exe_name);
    apply_no_window(&mut cmd);
    if cmd
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok()
    {
        return Some(PathBuf::from(exe_name));
    }

    if cfg!(windows) {
        let roots = [
            r"C:\Program Files\Eclipse Adoptium",
            r"C:\Program Files\Java",
            r"C:\Program Files\Microsoft",
            r"C:\Program Files\Zulu",
            r"C:\Program Files\BellSoft",
        ];
        for root in roots {
            if let Ok(entries) = fs::read_dir(root) {
                for entry in entries.flatten() {
                    let candidate = entry.path().join("bin").join("java.exe");
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                }
            }
        }
    }

    None
}

fn extract_zip_jre<B: AsRef<[u8]>>(bytes: B, target_dir: &Path) -> Result<()> {
    let cursor = std::io::Cursor::new(bytes.as_ref());
    let mut archive = zip::ZipArchive::new(cursor)?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().to_string();
        // Strip top-level folder inside the Adoptium zip (e.g. "jdk-21.0.5+11-jre/")
        let rel = match name.split_once('/') {
            Some((_, rest)) if !rest.is_empty() => rest,
            _ => continue,
        };
        if Path::new(rel).components().any(|c| {
            matches!(
                c,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        }) {
            continue;
        }
        let out_path = target_dir.join(rel);
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out_file = fs::File::create(&out_path)?;
        std::io::copy(&mut entry, &mut out_file)?;
    }
    Ok(())
}

fn extract_tar_gz_jre<B: AsRef<[u8]>>(bytes: B, target_dir: &Path) -> Result<()> {
    let staging = target_dir.with_file_name(format!(
        "{}-extracting-{}",
        target_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("jre"),
        std::process::id()
    ));
    if staging.exists() {
        fs::remove_dir_all(&staging)?;
    }
    fs::create_dir_all(&staging)?;

    let decoder = flate2::read::GzDecoder::new(std::io::Cursor::new(bytes.as_ref()));
    let mut archive = tar::Archive::new(decoder);
    archive
        .unpack(&staging)
        .context("Failed to extract JRE archive")?;

    if target_dir.exists() {
        fs::remove_dir_all(target_dir)?;
    }

    let mut entries: Vec<PathBuf> = fs::read_dir(&staging)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    // Adoptium tarballs contain a single top-level directory; flatten it.
    if entries.len() == 1 && entries[0].is_dir() {
        fs::rename(&entries[0], target_dir)?;
    } else {
        fs::create_dir_all(target_dir)?;
        for entry in entries.drain(..) {
            if let Some(name) = entry.file_name() {
                fs::rename(&entry, target_dir.join(name))?;
            }
        }
    }
    let _ = fs::remove_dir_all(&staging);
    Ok(())
}

#[cfg(unix)]
fn make_java_executable(target_dir: &Path) {
    use std::os::unix::fs::PermissionsExt;

    let bin_dir = target_dir.join("bin");
    if let Ok(entries) = fs::read_dir(bin_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            if let Ok(meta) = entry.metadata() {
                let mut perms = meta.permissions();
                perms.set_mode(perms.mode() | 0o755);
                let _ = fs::set_permissions(&path, perms);
            }
        }
    }
}

#[cfg(not(unix))]
fn make_java_executable(_target_dir: &Path) {}

pub async fn ensure_java(
    client: &Client,
    major: u32,
    configured_path: &str,
    on_log: &mut (dyn FnMut(String) + Send),
    on_progress: &mut (dyn FnMut(f32, String) + Send),
) -> Result<PathBuf> {
    let trimmed = configured_path.trim();
    if !trimmed.is_empty() {
        let p = PathBuf::from(trimmed);
        if p.is_file() {
            return Ok(p);
        }
    }

    let portable = portable_java_exe(major);
    if portable.is_file() {
        return Ok(portable);
    }

    let os = if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "mac"
    } else {
        "linux"
    };
    let arch = if cfg!(target_arch = "x86_64") {
        "x64"
    } else if cfg!(target_arch = "aarch64") {
        "aarch64"
    } else {
        "x32"
    };

    on_progress(0.03, format!("Auto-installing portable Java {major}..."));
    on_log(format!(
        "Portable Java {major} not found — downloading Eclipse Temurin JRE {major}..."
    ));

    let api_url = format!(
        "https://api.adoptium.net/v3/assets/latest/{major}/hotspot?architecture={arch}&image_type=jre&os={os}&vendor=eclipse"
    );
    let assets: Vec<AdoptiumAsset> = client
        .get(&api_url)
        .send()
        .await
        .context("Failed to query Adoptium Java API")?
        .error_for_status()?
        .json()
        .await?;

    let pkg = assets
        .into_iter()
        .next()
        .map(|a| a.binary.package)
        .ok_or_else(|| anyhow!("No Adoptium JRE {major} package found for {os}/{arch}"))?;

    let lower_name = pkg.name.to_ascii_lowercase();
    let is_zip = lower_name.ends_with(".zip");
    let is_tar_gz = lower_name.ends_with(".tar.gz") || lower_name.ends_with(".tgz");
    if !is_zip && !is_tar_gz {
        return Err(anyhow!(
            "Unsupported JRE package format ({}). Please set Java path in Settings.",
            pkg.name
        ));
    }

    on_log(format!("Downloading {}...", pkg.name));
    let bytes = client
        .get(&pkg.link)
        .send()
        .await
        .context("Failed to download Adoptium JRE")?
        .error_for_status()?
        .bytes()
        .await?;

    on_progress(0.06, format!("Extracting portable Java {major}..."));
    let target_dir = java_dir().join(format!("jre-{major}"));
    fs::create_dir_all(java_dir())?;
    if target_dir.exists() {
        fs::remove_dir_all(&target_dir)?;
    }

    if is_zip {
        fs::create_dir_all(&target_dir)?;
        extract_zip_jre(bytes, &target_dir)?;
    } else {
        extract_tar_gz_jre(bytes, &target_dir)?;
    }
    make_java_executable(&target_dir);

    if !portable.is_file() {
        return Err(anyhow!(
            "Extracted Java {major} but {} was not found",
            portable.display()
        ));
    }

    on_log(format!("Installed portable Java {major} at {}", portable.display()));
    Ok(portable)
}

pub async fn fetch_version_manifest(client: &Client) -> Result<VersionManifest> {
    let resp = client
        .get(MANIFEST_URL)
        .send()
        .await
        .context("Failed to fetch Mojang version manifest")?
        .error_for_status()?;
    resp.json::<VersionManifest>()
        .await
        .context("Failed to parse Mojang version manifest")
}

async fn fetch_latest_fabric_loader(client: &Client, mc_version: &str) -> Result<String> {
    let url = format!("https://meta.fabricmc.net/v2/versions/loader/{mc_version}");
    let resp = client
        .get(&url)
        .send()
        .await
        .context("Failed to query Fabric Meta API")?
        .error_for_status()
        .with_context(|| format!("Minecraft {mc_version} may not be supported by Fabric"))?;
    let entries: Vec<FabricLoaderEntry> = resp.json().await?;
    entries
        .iter()
        .find(|e| e.loader.stable)
        .or_else(|| entries.first())
        .map(|e| e.loader.version.clone())
        .ok_or_else(|| anyhow!("No Fabric loader versions found for {mc_version}"))
}

async fn fetch_latest_quilt_loader(client: &Client, mc_version: &str) -> Result<String> {
    let url = format!("https://meta.quiltmc.org/v3/versions/loader/{mc_version}");
    let resp = client
        .get(&url)
        .send()
        .await
        .context("Failed to query Quilt Meta API")?
        .error_for_status()
        .with_context(|| format!("Minecraft {mc_version} may not be supported by Quilt"))?;
    let entries: Vec<FabricLoaderEntry> = resp.json().await?;
    entries
        .first()
        .map(|e| e.loader.version.clone())
        .ok_or_else(|| anyhow!("No Quilt loader versions found for {mc_version}"))
}

async fn fetch_latest_forge_version(client: &Client, mc_version: &str) -> Result<String> {
    let promos: ForgePromotions = client
        .get("https://files.minecraftforge.net/net/minecraftforge/forge/promotions_slim.json")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    let rec_key = format!("{mc_version}-recommended");
    let lat_key = format!("{mc_version}-latest");
    let forge_ver = promos
        .promos
        .get(&rec_key)
        .or_else(|| promos.promos.get(&lat_key))
        .ok_or_else(|| anyhow!("No Forge version found for Minecraft {mc_version}"))?;

    Ok(format!("{mc_version}-{forge_ver}"))
}

async fn fetch_latest_neoforge_version(client: &Client, mc_version: &str) -> Result<String> {
    let prefix = mc_version
        .strip_prefix("1.")
        .ok_or_else(|| anyhow!("Unsupported MC version format for NeoForge: {mc_version}"))?;
    let prefix_dot = format!("{prefix}.");

    let list: NeoForgeVersions = client
        .get("https://maven.neoforged.net/api/maven/versions/releases/net/neoforged/neoforge")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    list.versions
        .into_iter()
        .rev()
        .find(|v| v.starts_with(&prefix_dot))
        .ok_or_else(|| anyhow!("No NeoForge version found for Minecraft {mc_version}"))
}

/// How many compatible loader releases the New Instance dropdown offers.
const MAX_LOADER_VERSION_CHOICES: usize = 10;

/// Fetch the selectable loader versions for a Minecraft version.
/// Returned newest-first, capped to the newest [`MAX_LOADER_VERSION_CHOICES`]
/// compatible releases; an empty list means the loader has no specific
/// version choice (Vanilla) or the version is not supported.
pub async fn fetch_loader_versions(
    client: &Client,
    loader: ModLoader,
    mc_version: &str,
) -> Result<Vec<String>> {
    if mc_version.trim().is_empty() {
        return Ok(Vec::new());
    }
    match loader {
        ModLoader::Vanilla
        | ModLoader::EvilForge
        | ModLoader::OneClient
        | ModLoader::Horizon => Ok(Vec::new()),
        ModLoader::Fabric => {
            let url = format!("https://meta.fabricmc.net/v2/versions/loader/{mc_version}");
            let resp = client
                .get(&url)
                .send()
                .await
                .context("Failed to query Fabric Meta API")?
                .error_for_status()
                .with_context(|| format!("Minecraft {mc_version} may not be supported by Fabric"))?;
            let entries: Vec<FabricLoaderEntry> = resp.json().await?;
            Ok(unique_in_order(entries.into_iter().map(|e| e.loader.version))
                .into_iter()
                .take(MAX_LOADER_VERSION_CHOICES)
                .collect())
        }
        ModLoader::Quilt => {
            let url = format!("https://meta.quiltmc.org/v3/versions/loader/{mc_version}");
            let resp = client
                .get(&url)
                .send()
                .await
                .context("Failed to query Quilt Meta API")?
                .error_for_status()
                .with_context(|| format!("Minecraft {mc_version} may not be supported by Quilt"))?;
            let entries: Vec<FabricLoaderEntry> = resp.json().await?;
            Ok(unique_in_order(entries.into_iter().map(|e| e.loader.version))
                .into_iter()
                .take(MAX_LOADER_VERSION_CHOICES)
                .collect())
        }
        ModLoader::Forge => {
            let xml = client
                .get("https://maven.minecraftforge.net/net/minecraftforge/forge/maven-metadata.xml")
                .send()
                .await
                .context("Failed to query Forge version metadata")?
                .error_for_status()?
                .text()
                .await?;
            let prefix = format!("{mc_version}-");
            let versions: Vec<String> = parse_maven_versions(&xml)
                .into_iter()
                .filter_map(|v| v.strip_prefix(&prefix).map(str::to_string))
                .collect();
            Ok(unique_in_order(versions.into_iter())
                .into_iter()
                .take(MAX_LOADER_VERSION_CHOICES)
                .collect())
        }
        ModLoader::NeoForge => {
            let prefix = mc_version
                .strip_prefix("1.")
                .ok_or_else(|| anyhow!("Unsupported MC version format for NeoForge: {mc_version}"))?;
            let prefix_dot = format!("{prefix}.");
            let list: NeoForgeVersions = client
                .get("https://maven.neoforged.net/api/maven/versions/releases/net/neoforged/neoforge")
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            let versions: Vec<String> = list
                .versions
                .into_iter()
                .filter(|v| v.starts_with(&prefix_dot))
                .collect();
            Ok(unique_in_order(versions.into_iter())
                .into_iter()
                .take(MAX_LOADER_VERSION_CHOICES)
                .collect())
        }
    }
}

fn unique_in_order(iter: impl Iterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in iter {
        if !item.trim().is_empty() && seen.insert(item.clone()) {
            out.push(item);
        }
    }
    out
}

fn parse_maven_versions(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<version>") {
        rest = &rest[start + "<version>".len()..];
        if let Some(end) = rest.find("</version>") {
            out.push(rest[..end].trim().to_string());
            rest = &rest[end + "</version>".len()..];
        } else {
            break;
        }
    }
    out
}

async fn download_file_if_needed(
    client: &Client,
    url: &str,
    dest: &Path,
    expected_size: Option<u64>,
) -> Result<()> {
    if dest.is_file() {
        if let Some(size) = expected_size {
            if let Ok(meta) = fs::metadata(dest) {
                if meta.len() == size {
                    return Ok(());
                }
            }
        } else if fs::metadata(dest).map(|m| m.len() > 0).unwrap_or(false) {
            return Ok(());
        }
    }

    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }

    let bytes = client
        .get(url)
        .send()
        .await
        .with_context(|| format!("Request failed for {url}"))?
        .error_for_status()
        .with_context(|| format!("HTTP error for {url}"))?
        .bytes()
        .await?;

    fs::write(dest, &bytes).with_context(|| format!("Failed to write {}", dest.display()))?;
    Ok(())
}

async fn download_library_list(client: &Client, libs: &[Library], default_repo: &str) -> Result<()> {
    let lib_root = libraries_dir();
    let mut tasks = Vec::new();
    for lib in libs {
        if !rules_allow(&lib.rules) {
            continue;
        }
        if let Some(dl) = &lib.downloads {
            if let Some(art) = &dl.artifact {
                let rel = art
                    .path
                    .clone()
                    .or_else(|| maven_to_path(&lib.name))
                    .ok_or_else(|| anyhow!("Cannot resolve path for {}", lib.name))?;
                if !art.url.is_empty() {
                    tasks.push((art.url.clone(), lib_root.join(rel), art.size));
                }
            }
        } else if let Some(rel) = maven_to_path(&lib.name) {
            let base = lib.url.as_deref().unwrap_or(default_repo).trim_end_matches('/');
            tasks.push((format!("{base}/{rel}"), lib_root.join(rel), None));
        }
    }

    let mut s = stream::iter(tasks.into_iter().map(|(url, dest, sz)| {
        let client = client.clone();
        async move { download_file_if_needed(&client, &url, &dest, sz).await }
    }))
    .buffer_unordered(8);

    while let Some(res) = s.next().await {
        res?;
    }
    Ok(())
}

fn read_jar_main_class(jar_path: &Path) -> Result<String> {
    let file = fs::File::open(jar_path)?;
    let mut archive = zip::ZipArchive::new(file)?;
    let mut mf = archive.by_name("META-INF/MANIFEST.MF")?;
    let mut text = String::new();
    mf.read_to_string(&mut text)?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("Main-Class:") {
            return Ok(rest.trim().to_string());
        }
    }
    Err(anyhow!("Main-Class not found in {}", jar_path.display()))
}

async fn install_forge_like_installer(
    client: &Client,
    installer_url: &str,
    ver_dir: &Path,
    profile_cache_path: &Path,
    marker_path: &Path,
    client_jar: &Path,
    java_bin: &Path,
    default_repo: &str,
    on_log: &mut (dyn FnMut(String) + Send),
) -> Result<LoaderProfileJson> {
    let installer_path = ver_dir.join("forge-installer.jar");
    on_log(format!("Downloading installer from {installer_url}..."));
    download_file_if_needed(client, installer_url, &installer_path, None).await?;

    let (version_json_str, install_profile_str) = {
        let f = fs::File::open(&installer_path)?;
        let mut archive = zip::ZipArchive::new(f)?;

        // Extract bundled maven/ directory if present
        let lib_root = libraries_dir();
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i)?;
            let name = entry.name().to_string();
            if entry.is_dir() {
                continue;
            }
            if let Some(rel) = name.strip_prefix("maven/") {
                if !rel.is_empty() {
                    let dest = lib_root.join(rel);
                    if !dest.is_file() {
                        if let Some(p) = dest.parent() {
                            fs::create_dir_all(p)?;
                        }
                        let mut out = fs::File::create(&dest)?;
                        std::io::copy(&mut entry, &mut out)?;
                    }
                }
            }
        }

        let mut vj = String::new();
        archive.by_name("version.json")?.read_to_string(&mut vj)?;

        let mut ip = String::new();
        archive.by_name("install_profile.json")?.read_to_string(&mut ip)?;
        (vj, ip)
    };

    fs::write(profile_cache_path, &version_json_str)?;
    let profile: LoaderProfileJson = serde_json::from_str(&version_json_str)?;

    if !marker_path.is_file() {
        let install_profile: InstallProfile = serde_json::from_str(&install_profile_str)?;
        if let Some(libs) = &install_profile.libraries {
            on_log("Downloading installer processor libraries...".to_string());
            download_library_list(client, libs, default_repo).await?;
        }

        // Resolve data variables
        let temp_data_dir = ver_dir.join("installer_data");
        fs::create_dir_all(&temp_data_dir)?;
        let mut data_vars: HashMap<String, String> = HashMap::new();
        data_vars.insert("SIDE".to_string(), "client".to_string());
        data_vars.insert(
            "MINECRAFT_JAR".to_string(),
            client_jar.to_string_lossy().to_string(),
        );
        data_vars.insert("ROOT".to_string(), data_dir().to_string_lossy().to_string());
        data_vars.insert(
            "INSTALLER".to_string(),
            installer_path.to_string_lossy().to_string(),
        );
        data_vars.insert(
            "LIBRARY_DIR".to_string(),
            libraries_dir().to_string_lossy().to_string(),
        );

        if let Some(data_map) = &install_profile.data {
            let f = fs::File::open(&installer_path)?;
            let mut archive = zip::ZipArchive::new(f)?;
            for (k, v) in data_map {
                let val = &v.client;
                if let Some(stripped) = val.strip_prefix('/') {
                    let out_path = temp_data_dir.join(
                        Path::new(stripped)
                            .file_name()
                            .unwrap_or_else(|| std::ffi::OsStr::new("data.bin")),
                    );
                    if let Ok(mut entry) = archive.by_name(stripped) {
                        let mut out = fs::File::create(&out_path)?;
                        std::io::copy(&mut entry, &mut out)?;
                        data_vars.insert(k.clone(), out_path.to_string_lossy().to_string());
                    }
                } else if val.starts_with('[') && val.ends_with(']') {
                    let coords = &val[1..val.len() - 1];
                    if let Some(rel) = maven_to_path(coords) {
                        data_vars.insert(
                            k.clone(),
                            libraries_dir().join(rel).to_string_lossy().to_string(),
                        );
                    }
                } else {
                    data_vars.insert(k.clone(), val.clone());
                }
            }
        }

        if let Some(processors) = &install_profile.processors {
            let sep = if cfg!(windows) { ";" } else { ":" };
            for (idx, proc_item) in processors.iter().enumerate() {
                if let Some(sides) = &proc_item.sides {
                    if !sides.is_empty() && !sides.iter().any(|s| s == "client") {
                        continue;
                    }
                }
                let jar_rel = maven_to_path(&proc_item.jar)
                    .ok_or_else(|| anyhow!("Invalid processor jar {}", proc_item.jar))?;
                let jar_path = libraries_dir().join(jar_rel);
                let main_cls = read_jar_main_class(&jar_path)?;

                let mut cp_parts = vec![jar_path.to_string_lossy().to_string()];
                for c in &proc_item.classpath {
                    if let Some(rel) = maven_to_path(c) {
                        cp_parts.push(libraries_dir().join(rel).to_string_lossy().to_string());
                    }
                }
                let cp = cp_parts.join(sep);

                let resolved_args: Vec<String> = proc_item
                    .args
                    .iter()
                    .map(|a| {
                        if a.starts_with('[') && a.ends_with(']') {
                            let coords = &a[1..a.len() - 1];
                            if let Some(rel) = maven_to_path(coords) {
                                return libraries_dir().join(rel).to_string_lossy().to_string();
                            }
                        }
                        let mut s = a.clone();
                        for (k, v) in &data_vars {
                            s = s.replace(&format!("{{{k}}}"), v);
                        }
                        s
                    })
                    .collect();

                on_log(format!(
                    "Running installer processor {}/{}: {}",
                    idx + 1,
                    processors.len(),
                    proc_item.jar
                ));

                let mut proc_cmd = Command::new(java_bin);
                apply_no_window(&mut proc_cmd);
                let output = proc_cmd
                    .arg("-cp")
                    .arg(&cp)
                    .arg(&main_cls)
                    .args(&resolved_args)
                    .output()
                    .context("Failed to execute Forge/NeoForge processor")?;

                if !output.status.success() {
                    let err_txt = String::from_utf8_lossy(&output.stderr);
                    return Err(anyhow!(
                        "Processor {} failed: {}",
                        proc_item.jar,
                        err_txt.trim()
                    ));
                }
            }
        }

        fs::write(marker_path, b"ok")?;
    }

    Ok(profile)
}

fn extract_natives(jar_path: &Path, natives_dir: &Path) -> Result<()> {
    let file = fs::File::open(jar_path)?;
    let mut archive = zip::ZipArchive::new(file)?;
    fs::create_dir_all(natives_dir)?;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry.name().to_string();
        if entry.is_dir() || name.starts_with("META-INF/") {
            continue;
        }
        if name.ends_with(".dll") || name.ends_with(".so") || name.ends_with(".dylib") {
            let file_name = Path::new(&name)
                .file_name()
                .ok_or_else(|| anyhow!("Invalid native entry {name}"))?;
            let out_path = natives_dir.join(file_name);
            let mut out_file = fs::File::create(out_path)?;
            std::io::copy(&mut entry, &mut out_file)?;
        }
    }
    Ok(())
}

const ONECLIENT_BUNDLE_URL: &str =
    "https://data-v2.polyfrost.org/oneclient/bundles/generated/oneclient-1.8.9-ornithe-multimc.zip";

fn safe_relative_join(base: &Path, rel: &str) -> Result<PathBuf> {
    let mut out = base.to_path_buf();
    for comp in Path::new(rel).components() {
        match comp {
            std::path::Component::Normal(part) => out.push(part),
            std::path::Component::CurDir => {}
            _ => return Err(anyhow!("Unsafe path in OneClient bundle: {rel}")),
        }
    }
    Ok(out)
}

fn json_string_list(value: Option<&serde_json::Value>) -> Vec<String> {
    let Some(items) = value.and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
        match item {
            serde_json::Value::String(s) => out.push(s.clone()),
            serde_json::Value::Object(obj) => {
                let rules: Option<Vec<Rule>> = obj
                    .get("rules")
                    .and_then(|r| serde_json::from_value(r.clone()).ok());
                if !rules_allow(&rules) {
                    continue;
                }
                if let Some(v) = obj.get("value") {
                    if let Some(s) = v.as_str() {
                        out.push(s.to_string());
                    } else if let Some(arr) = v.as_array() {
                        for x in arr {
                            if let Some(s) = x.as_str() {
                                out.push(s.to_string());
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// Download the official OneClient 1.8.9 MultiMC/Prism `.zip` bundle directly
/// from Polyfrost and install it as a normal Crafty instance.
pub async fn install_oneclient<FLog, FProg>(
    client: &Client,
    custom_name: Option<&str>,
    existing_instances: &[Instance],
    desired_mc_version: &str,
    mut on_log: FLog,
    mut on_progress: FProg,
) -> Result<Instance>
where
    FLog: FnMut(String),
    FProg: FnMut(f32, String),
{
    let desired_mc_version = desired_mc_version.trim();
    if !desired_mc_version.is_empty() && desired_mc_version != "1.8.9" {
        on_progress(0.03, format!("Fetching OneClient {desired_mc_version} modpack..."));
        on_log(format!(
            "Installing OneClient for Minecraft {desired_mc_version} from Polyfrost's official Modrinth modpack..."
        ));
        let default_name = format!("OneClient {desired_mc_version}");
        let name = custom_name
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(default_name.as_str());
        let mut instance = crate::modrinth::install_modpack(
            client,
            "oneclient-modpack",
            Some(name),
            existing_instances,
            Some(desired_mc_version),
            &mut on_log,
            &mut on_progress,
        )
        .await
        .with_context(|| {
            format!(
                "Could not install the official OneClient modpack for Minecraft {desired_mc_version}"
            )
        })?;
        // Keep OneClient as the user-visible loader. Without a static
        // oneclient-profile.json, the launcher uses the Fabric profile that the
        // Modrinth modpack pins for this version.
        instance.loader = ModLoader::OneClient;
        on_log(format!(
            "Installed OneClient '{}' (Minecraft {}, Fabric loader {}).",
            instance.name,
            instance.mc_version,
            instance.loader_version.as_deref().unwrap_or("latest")
        ));
        on_progress(1.0, "OneClient installed!".to_string());
        return Ok(instance);
    }

    on_progress(0.02, "Downloading OneClient 1.8.9 bundle...".to_string());
    on_log(format!(
        "Downloading the official OneClient 1.8.9 MultiMC/Prism bundle from Polyfrost..."
    ));

    let tmp_path = data_dir().join("oneclient-bundle.zip");
    if let Some(parent) = tmp_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let resp = client
        .get(ONECLIENT_BUNDLE_URL)
        .send()
        .await
        .context("Failed to download OneClient bundle")?
        .error_for_status()
        .context("OneClient bundle download returned an error")?;
    let total = resp.content_length().unwrap_or(0);
    let mut file = fs::File::create(&tmp_path)?;
    let mut downloaded: u64 = 0;
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.context("Failed while reading OneClient bundle")?;
        file.write_all(&chunk)?;
        downloaded += chunk.len() as u64;
        if total > 0 {
            let frac = 0.02 + 0.33 * (downloaded as f32 / total as f32);
            on_progress(
                frac,
                format!(
                    "Downloading OneClient 1.8.9 ({:.1}/{:.1} MB)...",
                    downloaded as f64 / 1_048_576.0,
                    total as f64 / 1_048_576.0
                ),
            );
        }
    }
    file.flush()?;
    drop(file);
    on_log(format!(
        "Downloaded OneClient bundle ({:.1} MB).",
        downloaded as f64 / 1_048_576.0
    ));

    // First pass: read the MultiMC metadata files (small, stored uncompressed).
    let mut archive =
        zip::ZipArchive::new(fs::File::open(&tmp_path)?).context("Invalid OneClient bundle")?;
    let mut cfg_name: Option<String> = None;
    let mut mmc_pack: Option<serde_json::Value> = None;
    let mut patches: Vec<(String, serde_json::Value)> = Vec::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry.name().to_string();
        if name == "instance.cfg" {
            let mut raw = String::new();
            entry.read_to_string(&mut raw)?;
            for line in raw.lines() {
                if let Some(v) = line.trim().strip_prefix("name=") {
                    if !v.trim().is_empty() {
                        cfg_name = Some(v.trim().to_string());
                    }
                }
            }
        } else if name == "mmc-pack.json" {
            let mut raw = String::new();
            entry.read_to_string(&mut raw)?;
            mmc_pack = Some(serde_json::from_str(&raw).context("Invalid mmc-pack.json")?);
        } else if name.starts_with("patches/") && name.ends_with(".json") {
            let mut raw = String::new();
            entry.read_to_string(&mut raw)?;
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) {
                patches.push((name, value));
            }
        }
    }

    let final_name = custom_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or(cfg_name)
        .unwrap_or_else(|| "OneClient 1.8.9".to_string());
    let inst_id = unique_instance_id(&final_name, existing_instances);
    let inst_path = instance_dir(&inst_id);
    if inst_path.exists() {
        let _ = fs::remove_dir_all(&inst_path);
    }
    fs::create_dir_all(&inst_path)?;

    // Second pass: extract `.minecraft/*` into the Crafty instance folder.
    let archive_len = archive.len().max(1);
    let mut extracted = 0usize;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().to_string();
        let Some(rel) = name.strip_prefix(".minecraft/") else {
            continue;
        };
        if rel.is_empty() {
            continue;
        }
        let dest = safe_relative_join(&inst_path, rel)?;
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out = fs::File::create(&dest)?;
        std::io::copy(&mut entry, &mut out)?;
        extracted += 1;
        if extracted % 10 == 0 {
            on_progress(
                0.35 + 0.30 * (i as f32 / archive_len as f32),
                format!("Extracting OneClient files... ({extracted})"),
            );
        }
    }
    drop(archive);
    on_log(format!(
        "Extracted {extracted} OneClient game/mod files into the instance."
    ));

    on_progress(0.68, "Building OneClient launch profile...".to_string());
    let base_patch = patches
        .iter()
        .find(|(name, _)| name.ends_with("net.minecraft.json"))
        .map(|(_, value)| value.clone())
        .ok_or_else(|| anyhow!("OneClient bundle is missing patches/net.minecraft.json"))?;

    let mc_version = base_patch
        .get("version")
        .and_then(|v| v.as_str())
        .unwrap_or("1.8.9")
        .to_string();
    let java_major = base_patch
        .get("compatibleJavaMajors")
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.first())
        .and_then(|v| v.as_u64())
        .unwrap_or(25) as u32;
    let client_jar: DownloadArtifact = serde_json::from_value(
        base_patch
            .pointer("/mainJar/downloads/artifact")
            .cloned()
            .ok_or_else(|| anyhow!("OneClient base patch missing mainJar download"))?,
    )?;
    let asset_index: AssetIndexRef = serde_json::from_value(
        base_patch
            .get("assetIndex")
            .cloned()
            .ok_or_else(|| anyhow!("OneClient base patch missing assetIndex"))?,
    )?;
    let base_libraries: Vec<Library> = base_patch
        .get("libraries")
        .cloned()
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or_default();
    let minecraft_arguments = base_patch
        .get("minecraftArguments")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let mut extra_libraries: Vec<Library> = Vec::new();
    for (name, patch) in &patches {
        if name.ends_with("net.minecraft.json") {
            continue;
        }
        if let Some(libs) = patch.get("libraries").and_then(|v| v.as_array()) {
            for lib in libs {
                if let Ok(parsed) = serde_json::from_value::<Library>(lib.clone()) {
                    extra_libraries.push(parsed);
                }
            }
        }
    }

    let loader_version = mmc_pack
        .as_ref()
        .and_then(|pack| pack.get("components"))
        .and_then(|c| c.as_array())
        .and_then(|components| {
            components.iter().find(|c| {
                c.get("uid").and_then(|u| u.as_str()) == Some("net.fabricmc.fabric-loader")
            })
        })
        .and_then(|c| c.get("version"))
        .and_then(|v| v.as_str())
        .unwrap_or("0.20.1")
        .to_string();

    on_log(format!(
        "Resolving Ornithe Fabric Loader {loader_version} profile for Minecraft {mc_version}..."
    ));
    let loader_url = format!(
        "https://meta.ornithemc.net/v3/versions/gen2/fabric-loader/{mc_version}/{loader_version}/profile/json"
    );
    let loader_profile: LoaderProfileJson = client
        .get(&loader_url)
        .send()
        .await
        .context("Failed to fetch Ornithe Fabric Loader profile")?
        .error_for_status()
        .context("Ornithe Fabric Loader profile request failed")?
        .json()
        .await
        .context("Invalid Ornithe Fabric Loader profile")?;

    let mut jvm_args: Vec<String> = json_string_list(base_patch.get("+jvmArgs"));
    if let Some(args) = &loader_profile.arguments {
        if let Some(jvm) = &args.jvm {
            for s in json_string_list(Some(&serde_json::Value::Array(jvm.clone()))) {
                jvm_args.push(s);
            }
        }
    }
    jvm_args.push("-Djava.library.path=${natives_directory}".to_string());
    let mut seen_args = HashSet::new();
    jvm_args.retain(|a| seen_args.insert(a.clone()));

    let mut libraries: Vec<Library> = Vec::new();
    libraries.extend(extra_libraries);
    libraries.extend(loader_profile.libraries);
    libraries.extend(base_libraries);

    let profile = OneClientProfile {
        main_class: loader_profile.main_class,
        java_major,
        client_jar,
        asset_index,
        libraries,
        minecraft_arguments,
        jvm_args,
    };
    fs::write(
        inst_path.join("oneclient-profile.json"),
        serde_json::to_string_pretty(&profile)?,
    )?;
    let _ = fs::remove_file(&tmp_path);

    let instance = Instance::new(
        inst_id,
        final_name,
        mc_version,
        ModLoader::OneClient,
        Some(format!("Ornithe / Fabric Loader {loader_version}")),
    );
    on_log(format!(
        "Installed OneClient '{}' (Minecraft 1.8.9, Java {java_major}).",
        instance.name
    ));
    on_progress(1.0, "OneClient installed!".to_string());
    Ok(instance)
}

pub async fn prepare_and_launch<FLog, FProg>(
    client: &Client,
    instance: &Instance,
    auth: &LaunchAuth,
    ram_mb: u32,
    extra_user_jvm_args: &str,
    configured_java: &str,
    mut on_log: FLog,
    mut on_progress: FProg,
) -> Result<()>
where
    FLog: FnMut(String) + Send + 'static,
    FProg: FnMut(f32, String) + Send,
{
    on_progress(0.02, "Fetching version metadata...".to_string());

    let ver_dir = versions_dir().join(&instance.mc_version);
    let ver_json_path = ver_dir.join(format!("{}.json", instance.mc_version));
    let oneclient_profile: Option<OneClientProfile> = if instance.loader == ModLoader::OneClient {
        let profile_path = instance_dir(&instance.id).join("oneclient-profile.json");
        if profile_path.is_file() {
            Some(
                serde_json::from_str(&fs::read_to_string(&profile_path)?)
                    .context("Invalid OneClient launch profile")?,
            )
        } else {
            None
        }
    } else {
        None
    };
    let version_json: VersionJson = if let Some(profile) = &oneclient_profile {
        VersionJson {
            main_class: profile.main_class.clone(),
            java_version: Some(JavaVersionRef {
                major_version: profile.java_major,
            }),
            downloads: Some(VersionDownloads {
                client: profile.client_jar.clone(),
            }),
            asset_index: Some(profile.asset_index.clone()),
            libraries: Vec::new(),
            arguments: Some(Arguments {
                game: None,
                jvm: Some(
                    profile
                        .jvm_args
                        .iter()
                        .cloned()
                        .map(serde_json::Value::String)
                        .collect(),
                ),
            }),
            minecraft_arguments: Some(profile.minecraft_arguments.clone()),
        }
    } else if ver_json_path.is_file() {
        serde_json::from_str(&fs::read_to_string(&ver_json_path)?)?
    } else {
        let manifest = fetch_version_manifest(client).await?;
        let entry = manifest
            .versions
            .into_iter()
            .find(|v| v.id == instance.mc_version)
            .ok_or_else(|| anyhow!("Minecraft version {} not found", instance.mc_version))?;
        let raw = client.get(&entry.url).send().await?.error_for_status()?.text().await?;
        fs::create_dir_all(&ver_dir)?;
        fs::write(&ver_json_path, &raw)?;
        serde_json::from_str(&raw)?
    };

    let required_java = version_json
        .java_version
        .as_ref()
        .map(|j| j.major_version)
        .unwrap_or(8);
    let java_bin = ensure_java(
        client,
        required_java,
        configured_java,
        &mut on_log,
        &mut on_progress,
    )
    .await?;
    on_log(format!("Using Java {required_java}: {}", java_bin.display()));

    on_progress(0.10, format!("Checking Minecraft {} client...", instance.mc_version));
    let client_jar = ver_dir.join(format!("{}.jar", instance.mc_version));
    if let Some(dl) = &version_json.downloads {
        download_file_if_needed(client, &dl.client.url, &client_jar, dl.client.size).await?;
    } else {
        return Err(anyhow!("Version JSON missing client download"));
    }

    let mut main_class = version_json.main_class.clone();
    let mut all_libraries: Vec<Library> = Vec::new();
    let mut extra_game_args: Vec<serde_json::Value> = Vec::new();
    let mut extra_jvm_args: Vec<serde_json::Value> = Vec::new();

    match instance.loader {
        ModLoader::Horizon => {
            return Err(anyhow!(
                "Horizon instances are launched through the Horizon client, not the Java runtime."
            ));
        }
        ModLoader::Vanilla => {}
        ModLoader::OneClient if oneclient_profile.is_some() => {
            let profile = oneclient_profile.as_ref().unwrap();
            main_class = profile.main_class.clone();
            all_libraries.extend(profile.libraries.clone());
            on_log(format!(
                "Using OneClient 1.8.9 profile ({})",
                instance
                    .loader_version
                    .as_deref()
                    .unwrap_or("Ornithe / Fabric")
            ));
        }
        ModLoader::Fabric | ModLoader::OneClient => {
            let loader_ver = match &instance.loader_version {
                Some(v) if !v.is_empty() => v.clone(),
                _ => fetch_latest_fabric_loader(client, &instance.mc_version).await?,
            };
            on_log(format!("Using Fabric Loader {loader_ver}"));
            on_progress(0.15, format!("Fetching Fabric {loader_ver} profile..."));
            let cache_path = ver_dir.join(format!("fabric-{loader_ver}.json"));
            let profile: LoaderProfileJson = if cache_path.is_file() {
                serde_json::from_str(&fs::read_to_string(&cache_path)?)?
            } else {
                let url = format!(
                    "https://meta.fabricmc.net/v2/versions/loader/{}/{}/profile/json",
                    instance.mc_version, loader_ver
                );
                let raw = client.get(&url).send().await?.error_for_status()?.text().await?;
                fs::write(&cache_path, &raw)?;
                serde_json::from_str(&raw)?
            };
            main_class = profile.main_class;
            all_libraries.extend(profile.libraries);
            if let Some(args) = profile.arguments {
                if let Some(g) = args.game {
                    extra_game_args.extend(g);
                }
                if let Some(j) = args.jvm {
                    extra_jvm_args.extend(j);
                }
            }
        }
        ModLoader::Quilt => {
            let loader_ver = match &instance.loader_version {
                Some(v) if !v.is_empty() => v.clone(),
                _ => fetch_latest_quilt_loader(client, &instance.mc_version).await?,
            };
            on_log(format!("Using Quilt Loader {loader_ver}"));
            on_progress(0.15, format!("Fetching Quilt {loader_ver} profile..."));
            let cache_path = ver_dir.join(format!("quilt-{loader_ver}.json"));
            let profile: LoaderProfileJson = if cache_path.is_file() {
                serde_json::from_str(&fs::read_to_string(&cache_path)?)?
            } else {
                let url = format!(
                    "https://meta.quiltmc.org/v3/versions/loader/{}/{}/profile/json",
                    instance.mc_version, loader_ver
                );
                let raw = client.get(&url).send().await?.error_for_status()?.text().await?;
                fs::write(&cache_path, &raw)?;
                serde_json::from_str(&raw)?
            };
            main_class = profile.main_class;
            all_libraries.extend(profile.libraries);
            if let Some(args) = profile.arguments {
                if let Some(g) = args.game {
                    extra_game_args.extend(g);
                }
                if let Some(j) = args.jvm {
                    extra_jvm_args.extend(j);
                }
            }
        }
        ModLoader::Forge | ModLoader::EvilForge => {
            let full_ver = match &instance.loader_version {
                Some(v) if !v.is_empty() => {
                    if v.contains('-') {
                        v.clone()
                    } else {
                        format!("{}-{v}", instance.mc_version)
                    }
                }
                _ => fetch_latest_forge_version(client, &instance.mc_version).await?,
            };
            let label = instance.loader.display_name();
            on_log(format!("Using {label} {full_ver}"));
            on_progress(0.15, format!("Preparing {label} {full_ver}..."));

            let cache_path = ver_dir.join(format!("forge-{full_ver}.json"));
            let marker_path = ver_dir.join(format!("forge-{full_ver}.installed"));
            let profile = if cache_path.is_file() && marker_path.is_file() {
                serde_json::from_str(&fs::read_to_string(&cache_path)?)?
            } else {
                let url = format!(
                    "https://maven.minecraftforge.net/net/minecraftforge/forge/{full_ver}/forge-{full_ver}-installer.jar"
                );
                install_forge_like_installer(
                    client,
                    &url,
                    &ver_dir,
                    &cache_path,
                    &marker_path,
                    &client_jar,
                    &java_bin,
                    "https://maven.minecraftforge.net/",
                    &mut on_log,
                )
                .await?
            };

            main_class = profile.main_class;
            all_libraries.extend(profile.libraries);
            if let Some(args) = profile.arguments {
                if let Some(g) = args.game {
                    extra_game_args.extend(g);
                }
                if let Some(j) = args.jvm {
                    extra_jvm_args.extend(j);
                }
            }
        }
        ModLoader::NeoForge => {
            let nf_ver = match &instance.loader_version {
                Some(v) if !v.is_empty() => v.clone(),
                _ => fetch_latest_neoforge_version(client, &instance.mc_version).await?,
            };
            on_log(format!("Using NeoForge {nf_ver}"));
            on_progress(0.15, format!("Preparing NeoForge {nf_ver}..."));

            let cache_path = ver_dir.join(format!("neoforge-{nf_ver}.json"));
            let marker_path = ver_dir.join(format!("neoforge-{nf_ver}.installed"));
            let profile = if cache_path.is_file() && marker_path.is_file() {
                serde_json::from_str(&fs::read_to_string(&cache_path)?)?
            } else {
                let url = format!(
                    "https://maven.neoforged.net/releases/net/neoforged/neoforge/{nf_ver}/neoforge-{nf_ver}-installer.jar"
                );
                install_forge_like_installer(
                    client,
                    &url,
                    &ver_dir,
                    &cache_path,
                    &marker_path,
                    &client_jar,
                    &java_bin,
                    "https://maven.neoforged.net/releases/",
                    &mut on_log,
                )
                .await?
            };

            main_class = profile.main_class;
            all_libraries.extend(profile.libraries);
            if let Some(args) = profile.arguments {
                if let Some(g) = args.game {
                    extra_game_args.extend(g);
                }
                if let Some(j) = args.jvm {
                    extra_jvm_args.extend(j);
                }
            }
        }
    }

    let mut seen_libs: HashSet<String> = HashSet::new();
    let mut merged_libraries: Vec<Library> = Vec::new();
    for lib in all_libraries
        .into_iter()
        .chain(version_json.libraries.into_iter())
    {
        if !rules_allow(&lib.rules) {
            continue;
        }
        let key = maven_dedup_key(&lib.name);
        if seen_libs.insert(key) {
            merged_libraries.push(lib);
        }
    }

    on_progress(0.20, "Downloading libraries...".to_string());
    let natives_dir = ver_dir.join("natives");
    let lib_root = libraries_dir();
    let mut classpath_entries: Vec<PathBuf> = Vec::new();
    let mut lib_tasks: Vec<(String, PathBuf, Option<u64>, bool)> = Vec::new();

    for lib in &merged_libraries {
        if let Some(downloads) = &lib.downloads {
            if let Some(artifact) = &downloads.artifact {
                let rel_path = artifact
                    .path
                    .clone()
                    .or_else(|| maven_to_path(&lib.name))
                    .ok_or_else(|| anyhow!("Cannot resolve path for {}", lib.name))?;
                let dest = lib_root.join(&rel_path);
                classpath_entries.push(dest.clone());
                if !artifact.url.is_empty() {
                    lib_tasks.push((artifact.url.clone(), dest, artifact.size, false));
                }
            }
            if let (Some(natives_map), Some(classifiers)) = (&lib.natives, &downloads.classifiers) {
                if let Some(classifier_key) = natives_map.get(current_os_name()) {
                    let resolved_key = classifier_key.replace(
                        "${arch}",
                        if cfg!(target_pointer_width = "64") {
                            "64"
                        } else {
                            "32"
                        },
                    );
                    if let Some(native_art) = classifiers.get(&resolved_key) {
                        let rel_path = native_art
                            .path
                            .clone()
                            .unwrap_or_else(|| format!("natives/{}.jar", resolved_key));
                        let dest = lib_root.join(&rel_path);
                        if !native_art.url.is_empty() {
                            lib_tasks.push((native_art.url.clone(), dest, native_art.size, true));
                        }
                    }
                }
            }
        } else if let Some(rel_path) = maven_to_path(&lib.name) {
            let base_url = lib
                .url
                .as_deref()
                .unwrap_or("https://libraries.minecraft.net/")
                .trim_end_matches('/');
            let url = format!("{base_url}/{rel_path}");
            let dest = lib_root.join(&rel_path);
            classpath_entries.push(dest.clone());
            lib_tasks.push((url, dest, None, false));
        }
    }

    let total_libs = lib_tasks.len().max(1);
    let done_libs = Arc::new(AtomicUsize::new(0));
    let mut native_jars = Vec::new();

    let mut lib_stream = stream::iter(lib_tasks.into_iter().map(|(url, dest, size, is_native)| {
        let client = client.clone();
        async move {
            download_file_if_needed(&client, &url, &dest, size).await?;
            Ok::<(PathBuf, bool), anyhow::Error>((dest, is_native))
        }
    }))
    .buffer_unordered(8);

    while let Some(res) = lib_stream.next().await {
        let (dest, is_native) = res?;
        if is_native {
            native_jars.push(dest);
        }
        let d = done_libs.fetch_add(1, Ordering::Relaxed) + 1;
        let frac = 0.20 + 0.30 * (d as f32 / total_libs as f32);
        on_progress(frac, format!("Downloading libraries ({d}/{total_libs})..."));
    }

    for nj in native_jars {
        extract_natives(&nj, &natives_dir)?;
    }
    if !matches!(
        instance.loader,
        ModLoader::Forge | ModLoader::NeoForge | ModLoader::EvilForge
    ) {
        classpath_entries.push(client_jar);
    }

    let asset_index_id = if let Some(asset_ref) = &version_json.asset_index {
        let index_path = assets_dir()
            .join("indexes")
            .join(format!("{}.json", asset_ref.id));
        download_file_if_needed(client, &asset_ref.url, &index_path, None).await?;
        let index_file: AssetIndexFile = serde_json::from_str(&fs::read_to_string(&index_path)?)?;

        let total_assets = index_file.objects.len().max(1);
        let done_assets = Arc::new(AtomicUsize::new(0));
        on_progress(0.50, format!("Checking {total_assets} game assets..."));

        let objects_dir = assets_dir().join("objects");
        let mut asset_stream = stream::iter(index_file.objects.into_values().map(|obj| {
            let client = client.clone();
            let objects_dir = objects_dir.clone();
            async move {
                let prefix = &obj.hash[0..2];
                let dest = objects_dir.join(prefix).join(&obj.hash);
                let url = format!("https://resources.download.minecraft.net/{prefix}/{}", obj.hash);
                download_file_if_needed(&client, &url, &dest, Some(obj.size)).await
            }
        }))
        .buffer_unordered(16);

        while let Some(res) = asset_stream.next().await {
            res?;
            let d = done_assets.fetch_add(1, Ordering::Relaxed) + 1;
            if d % 50 == 0 || d == total_assets {
                let frac = 0.50 + 0.45 * (d as f32 / total_assets as f32);
                on_progress(frac, format!("Downloading assets ({d}/{total_assets})..."));
            }
        }

        asset_ref.id.clone()
    } else {
        "legacy".to_string()
    };

    on_progress(0.98, "Starting Minecraft...".to_string());
    let game_dir = instance_dir(&instance.id);
    fs::create_dir_all(game_dir.join("mods"))?;

    let sep = if cfg!(windows) { ";" } else { ":" };
    let classpath = classpath_entries
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join(sep);

    let mut vars: HashMap<&str, String> = HashMap::new();
    vars.insert("auth_player_name", auth.username.clone());
    vars.insert("version_name", instance.mc_version.clone());
    vars.insert("game_directory", game_dir.to_string_lossy().to_string());
    vars.insert("assets_root", assets_dir().to_string_lossy().to_string());
    vars.insert("assets_index_name", asset_index_id);
    vars.insert("auth_uuid", auth.uuid.clone());
    vars.insert("auth_access_token", auth.access_token.clone());
    vars.insert("clientid", "0".to_string());
    vars.insert("auth_xuid", "0".to_string());
    vars.insert("user_properties", "{}".to_string());
    vars.insert("user_type", auth.user_type.clone());
    vars.insert("version_type", "release".to_string());
    vars.insert("natives_directory", natives_dir.to_string_lossy().to_string());
    vars.insert("launcher_name", "Crafty".to_string());
    vars.insert("launcher_version", "0.2.0".to_string());
    vars.insert("classpath", classpath.clone());
    vars.insert("classpath_separator", sep.to_string());
    vars.insert("library_directory", lib_root.to_string_lossy().to_string());

    let replace_vars = |s: &str| -> String {
        let mut out = s.to_string();
        for (k, v) in &vars {
            out = out.replace(&format!("${{{k}}}"), v);
        }
        out
    };

    let mut jvm_args = vec![format!("-Xmx{ram_mb}M"), "-Xms512M".to_string()];
    for tok in extra_user_jvm_args.split_whitespace() {
        jvm_args.push(tok.to_string());
    }
    if let Some(args) = &version_json.arguments {
        if let Some(jvm) = &args.jvm {
            collect_args(jvm, &mut jvm_args, &replace_vars);
        }
    } else {
        jvm_args.push(format!("-Djava.library.path={}", natives_dir.display()));
        jvm_args.push("-cp".to_string());
        jvm_args.push(classpath.clone());
    }
    collect_args(&extra_jvm_args, &mut jvm_args, &replace_vars);

    if !jvm_args.iter().any(|a| a == "-cp" || a == "-classpath") {
        jvm_args.push("-cp".to_string());
        jvm_args.push(classpath);
    }

    let mut game_args = Vec::new();
    if let Some(args) = &version_json.arguments {
        if let Some(game) = &args.game {
            collect_args(game, &mut game_args, &replace_vars);
        }
    }
    if game_args.is_empty() {
        if let Some(legacy_args) = &version_json.minecraft_arguments {
            for tok in legacy_args.split_whitespace() {
                game_args.push(replace_vars(tok));
            }
        }
    }
    collect_args(&extra_game_args, &mut game_args, &replace_vars);

    on_log(format!(
        "Launching {} ({} - {}) as {} ({})...",
        instance.name,
        instance.mc_version,
        instance.loader.display_name(),
        auth.username,
        auth.user_type
    ));

    let mut launch_cmd = Command::new(&java_bin);
    apply_no_window(&mut launch_cmd);
    if instance.loader == ModLoader::OneClient {
        launch_cmd.env("__GL_THREADED_OPTIMIZATIONS", "0");
    }
    let mut child = launch_cmd
        .current_dir(&game_dir)
        .args(&jvm_args)
        .arg(&main_class)
        .args(&game_args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Failed to spawn Java process")?;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    on_progress(1.0, "Minecraft is running!".to_string());

    let log_arc = Arc::new(std::sync::Mutex::new(on_log));

    let log_out = Arc::clone(&log_arc);
    let t1 = std::thread::spawn(move || {
        if let Some(out) = stdout {
            let reader = BufReader::new(out);
            for line in reader.lines().map_while(Result::ok) {
                if let Ok(mut cb) = log_out.lock() {
                    cb(format!("[MC] {line}"));
                }
            }
        }
    });

    let log_err = Arc::clone(&log_arc);
    let t2 = std::thread::spawn(move || {
        if let Some(err) = stderr {
            let reader = BufReader::new(err);
            for line in reader.lines().map_while(Result::ok) {
                if let Ok(mut cb) = log_err.lock() {
                    cb(format!("[MC/ERR] {line}"));
                }
            }
        }
    });

    let status = tokio::task::spawn_blocking(move || child.wait())
        .await
        .context("Wait task failed")??;
    let _ = t1.join();
    let _ = t2.join();
    if let Ok(mut cb) = log_arc.lock() {
        cb(format!("Minecraft exited with status: {status}"));
    }

    Ok(())
}

fn collect_args<F>(items: &[serde_json::Value], out: &mut Vec<String>, replace: &F)
where
    F: Fn(&str) -> String,
{
    for item in items {
        match item {
            serde_json::Value::String(s) => out.push(replace(s)),
            serde_json::Value::Object(obj) => {
                let rules: Option<Vec<Rule>> = obj
                    .get("rules")
                    .and_then(|r| serde_json::from_value(r.clone()).ok());
                if !rules_allow(&rules) {
                    continue;
                }
                if let Some(val) = obj.get("value") {
                    match val {
                        serde_json::Value::String(s) => out.push(replace(s)),
                        serde_json::Value::Array(arr) => {
                            for v in arr {
                                if let Some(s) = v.as_str() {
                                    out.push(replace(s));
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_offline_uuid_notch() {
        assert_eq!(offline_uuid("Notch"), "b50ad385-829d-3141-a216-7e7d7539ba7f");
    }

    #[test]
    fn test_parse_maven_versions() {
        let xml = "<metadata><versioning><versions><version>1.20.1-47.3.0</version><version>1.21.1-52.0.1</version></versions></versioning></metadata>";
        assert_eq!(
            parse_maven_versions(xml),
            vec!["1.20.1-47.3.0", "1.21.1-52.0.1"]
        );
    }

    #[test]
    fn test_maven_to_path() {
        assert_eq!(
            maven_to_path("net.fabricmc:fabric-loader:0.16.5").as_deref(),
            Some("net/fabricmc/fabric-loader/0.16.5/fabric-loader-0.16.5.jar")
        );
        assert_eq!(
            maven_to_path("org.lwjgl:lwjgl:3.3.3:natives-windows").as_deref(),
            Some("org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3-natives-windows.jar")
        );
        assert_eq!(
            maven_to_path("net.minecraftforge:forge:1.20.1-47.3.0:universal@jar").as_deref(),
            Some("net/minecraftforge/forge/1.20.1-47.3.0/forge-1.20.1-47.3.0-universal.jar")
        );
    }
}
