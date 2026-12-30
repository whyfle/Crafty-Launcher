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
            Self::Horizon => &[
                "horizon-launcher",
                "horizon-launcher.exe",
                "horizon-launcher-linux-x86_64.AppImage",
            ],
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
                // Horizon publishes game, nightly and launcher releases in the same
                // repository, so scan recent releases for the newest stable launcher.
                let releases = github_releases_json(
                    client,
                    "https://api.github.com/repos/horizon-rust/horizon/releases?per_page=30",
                    "Horizon",
                )
                .await?;
                let asset = "horizon-launcher-linux-x86_64.AppImage";
                let url = select_horizon_launcher(&releases, asset)?;
                (url, asset.to_string())
            }
            GameEngine::Cinnabar => {
                let release = github_releases_json(
                    client,
                    "https://api.github.com/repos/cinnabar-mc/cinnabar/releases/latest",
                    "Cinnabar",
                )
                .await?;
                let asset = "Cinnabar-x86_64.AppImage";
                let url = github_asset_download_url(&release, asset, "Cinnabar")?;
                (url, asset.to_string())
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
            if engine == GameEngine::Horizon {
                install_horizon_game(&destination, &mut log)?;
                prepare_horizon_game(&destination, &mut log);
            }
            Ok(destination)
        }
    }
}

/// Install the prebuilt Horizon game itself through Horizon's official launcher.
/// The launcher verifies the release signature and unpacks the compiled game, so
/// players do not need to build anything themselves. Minecraft: Java Edition files
/// are still required for the one-time resource preparation.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn install_horizon_game(launcher: &Path, log: &mut impl FnMut(String)) -> Result<()> {
    for tag in ["nightly", "latest"] {
        log(format!("Installing the official Horizon game release ({tag})..."));
        let output = run_horizon_cli(launcher, &["install", tag])?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        if output.status.success() {
            if let Some(line) = stdout.lines().find(|line| line.starts_with("Installed ")) {
                log(line.to_string());
            }
            log("Horizon game installed. Press Play in the Horizon launcher to prepare game resources from your own Minecraft: Java Edition files if needed.".to_string());
            return Ok(());
        }
        let message = format!("{stderr}{stdout}");
        if tag == "nightly" && message.contains("tagged nightly") {
            continue;
        }
        let detail = message
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("the launcher gave no details");
        return Err(anyhow!("Horizon game installation failed: {detail}"));
    }
    Err(anyhow!("No installable Horizon game release was found"))
}

/// Ask the Horizon launcher to prepare game resources automatically after an
/// install. Missing Minecraft: Java Edition files are reported in the log but
/// do not fail the installation itself.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn prepare_horizon_game(launcher: &Path, log: &mut impl FnMut(String)) {
    log("Preparing Horizon game resources...".to_string());
    match run_horizon_cli(launcher, &["prepare"]) {
        Ok(output) if output.status.success() => {
            let stdout = String::from_utf8_lossy(&output.stdout);
            if let Some(line) = stdout.lines().map(str::trim).find(|l| !l.is_empty()) {
                log(line.to_string());
            } else {
                log("Horizon game resources are prepared.".to_string());
            }
        }
        Ok(output) => {
            let detail = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stderr),
                String::from_utf8_lossy(&output.stdout)
            );
            let line = detail
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("the launcher gave no details");
            log(format!(
                "Horizon preparation needs attention: {line}"
            ));
        }
        Err(err) => log(format!("Could not run Horizon prepare: {err:#}")),
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn run_horizon_cli_with_env(
    launcher: &Path,
    args: &[&str],
    envs: &[(&str, &std::ffi::OsStr)],
) -> Result<std::process::Output> {
    let run = |prefix: &[&str]| {
        let mut command = Command::new(launcher);
        for (key, value) in envs {
            command.env(key, value);
        }
        command
            .args(prefix)
            .args(args)
            .output()
            .with_context(|| format!("Could not run {}", launcher.display()))
    };
    let output = run(&[])?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr.contains("FUSE") || stderr.contains("fuse") || stderr.contains("AppImage") {
            return run(&["--appimage-extract-and-run"]);
        }
    }
    Ok(output)
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn run_horizon_cli(launcher: &Path, args: &[&str]) -> Result<std::process::Output> {
    run_horizon_cli_with_env(launcher, args, &[])
}

/// Run Horizon's mod browser CLI with the given Crafty instance folder as
/// Horizon's home and instance root, matching the game directory used by
/// `horizon-client --game-dir`.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn horizon_mods_cli(
    executable: &str,
    instance_dir: &Path,
    args: &[&str],
) -> Result<std::process::Output> {
    let path = Path::new(executable.trim());
    if executable.trim().is_empty() || !path.is_file() {
        return Err(anyhow!(
            "Horizon launcher is not installed. Install Horizon or set its path in Settings → Horizon first."
        ));
    }
    if !instance_dir.is_dir() {
        std::fs::create_dir_all(instance_dir)
            .with_context(|| format!("Could not create instance folder {}", instance_dir.display()))?;
    }
    run_horizon_cli_with_env(
        path,
        args,
        &[("HORIZON_HOME", instance_dir.as_os_str())],
    )
}

fn horizon_cli_error_detail(output: &std::process::Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let combined = format!("{stderr}{stdout}");
    let mut lines = combined.lines().map(str::trim).filter(|line| !line.is_empty());
    let error = lines
        .clone()
        .find(|line| line.starts_with("error:"))
        .or_else(|| lines.next())
        .unwrap_or("the Horizon launcher gave no details");
    let install = lines.find(|line| line.starts_with("Install runs:"));
    match install {
        Some(install) if !error.contains(install) => format!("{error} ({install})"),
        _ => error.to_string(),
    }
}

const HORIZON_NATIVE_VERSION_MARKER: &str = "horizon-native-version.txt";

/// Read the native-build version selected for this Crafty instance, if any.
pub fn horizon_native_version(instance_dir: &Path) -> Option<String> {
    std::fs::read_to_string(instance_dir.join(HORIZON_NATIVE_VERSION_MARKER))
        .ok()
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

fn clear_horizon_native_version(instance_dir: &Path) {
    let _ = std::fs::remove_file(instance_dir.join(HORIZON_NATIVE_VERSION_MARKER));
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn horizon_global_instance_version() -> Option<String> {
    for data in horizon_data_dirs() {
        let Ok(text) = std::fs::read_to_string(data.join("instances.json")) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        if let Some(version) = value
            .get("instances")
            .and_then(|instances| instances.get("horizon"))
            .and_then(|instance| instance.get("version"))
            .and_then(|version| version.as_str())
            .filter(|version| version.starts_with("native-"))
        {
            return Some(version.to_string());
        }
    }
    None
}

/// Rebuild the instance's native Horizon version after its native mods change.
/// Returns `Ok(None)` when no native mod is enabled (the marker is cleared and
/// the game plays the unmodified base version). Returns the built version ID
/// on success and records it in the instance folder for `launch_horizon`.
pub fn horizon_mods_rebuild(
    executable: &str,
    instance_dir: &Path,
    version: &str,
) -> Result<Option<String>> {
    if !crate::horizon_mods::has_enabled_native_mods(instance_dir) {
        clear_horizon_native_version(instance_dir);
        return Ok(None);
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        let mut args = vec![
            "native-build",
            "--instance",
            "horizon",
            "--trust-native-code",
            "--json",
        ];
        let version = version.trim();
        if !version.is_empty() {
            args.push("--version");
            args.push(version);
        }
        let output = horizon_mods_cli(executable, instance_dir, &args)?;
        if !output.status.success() {
            clear_horizon_native_version(instance_dir);
            return Err(anyhow!(
                "Horizon native rebuild failed: {}",
                horizon_cli_error_detail(&output)
            ));
        }
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let mut built = stdout
            .split_whitespace()
            .map(|token| token.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_'))
            .find(|token| {
                token.starts_with("native-")
                    && horizon_data_dirs()
                        .iter()
                        .any(|data| horizon_client_in(&data.join("versions").join(token)).is_some())
            })
            .map(str::to_string);
        if built.is_none() {
            built = horizon_global_instance_version().filter(|candidate| {
                horizon_data_dirs()
                    .iter()
                    .any(|data| horizon_client_in(&data.join("versions").join(candidate)).is_some())
            });
        }
        let Some(built) = built else {
            clear_horizon_native_version(instance_dir);
            return Err(anyhow!(
                "Horizon native rebuild finished but no built version was reported."
            ));
        };
        std::fs::write(instance_dir.join(HORIZON_NATIVE_VERSION_MARKER), format!("{built}\n"))
            .with_context(|| {
                format!(
                    "Could not record the Horizon native version in {}",
                    instance_dir.display()
                )
            })?;
        Ok(Some(built))
    }
    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    {
        let _ = (executable, version);
        Err(anyhow!(
            "Horizon native mod builds currently support Linux x86_64 only."
        ))
    }
}

/// Install a Horizon registry project or a Modrinth mod into a Crafty Horizon
/// instance using Horizon's own verified installer. Returns a human-readable
/// report including compatibility verdicts and skipped features.
pub fn horizon_mods_install(
    executable: &str,
    instance_dir: &Path,
    source: &str,
    project: &str,
) -> Result<String> {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        let source = source.trim();
        if source != "horizon" && source != "modrinth" {
            return Err(anyhow!("Unsupported Horizon mod source: {source}"));
        }
        let project = project.trim();
        if project.is_empty() {
            return Err(anyhow!("No mod project was selected."));
        }
        let output = horizon_mods_cli(
            executable,
            instance_dir,
            &[
                "mods",
                "install",
                "--source",
                source,
                "--instance",
                "horizon",
                "--json",
                project,
            ],
        )?;
        if !output.status.success() {
            return Err(anyhow!(
                "Horizon mod install failed: {}",
                horizon_cli_error_detail(&output)
            ));
        }
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if let Ok(entries) = serde_json::from_str::<Vec<crate::horizon_mods::HorizonModEntry>>(&stdout) {
            let mut lines = Vec::new();
            for entry in entries {
                let verdict = if entry.verdict.trim().is_empty() {
                    String::new()
                } else {
                    format!(" — verdict: {}", entry.verdict)
                };
                lines.push(format!(
                    "Installed {} ({}) {}{}",
                    entry.display_title(),
                    entry.kind_label(),
                    entry.version,
                    verdict
                ));
                if !entry.file.trim().is_empty() {
                    lines.push(format!("  file: {}", entry.file));
                }
                for skipped in &entry.skipped {
                    lines.push(format!("  skipped: {skipped}"));
                }
            }
            if !lines.is_empty() {
                return Ok(lines.join("\n"));
            }
        }
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&stdout) {
            if let Some(obj) = value.as_object() {
                if let Some(pack) = obj.get("pack").and_then(|v| v.as_str()) {
                    let version = obj.get("version").and_then(|v| v.as_str()).unwrap_or("");
                    let mods = obj
                        .get("mods")
                        .and_then(|v| v.as_array())
                        .map(|arr| arr.len())
                        .unwrap_or(0);
                    return Ok(format!(
                        "Installed Horizon modpack '{pack}' {version} ({mods} bundled mods)."
                    ));
                }
            }
        }
        if stdout.is_empty() {
            Ok(format!("Installed {project} into the Horizon instance."))
        } else {
            Ok(stdout)
        }
    }
    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    {
        Err(anyhow!(
            "Horizon mod installation currently supports Linux x86_64 only."
        ))
    }
}

/// Enable, disable or remove an installed Horizon mod via Horizon's CLI.
pub fn horizon_mods_action(
    executable: &str,
    instance_dir: &Path,
    action: &str,
    id: &str,
) -> Result<String> {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        let action = match action {
            "enable" | "disable" | "remove" => action,
            other => return Err(anyhow!("Unknown Horizon mod action: {other}")),
        };
        let id = id.trim();
        if id.is_empty() {
            return Err(anyhow!("No installed mod was specified."));
        }
        let output = horizon_mods_cli(
            executable,
            instance_dir,
            &["mods", action, "--instance", "horizon", "--json", id],
        )?;
        if !output.status.success() {
            return Err(anyhow!(
                "Horizon mod {action} failed: {}",
                horizon_cli_error_detail(&output)
            ));
        }
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if !stdout.is_empty() {
            Ok(stdout)
        } else if !stderr.is_empty() {
            Ok(stderr)
        } else {
            Ok(format!("Horizon mod {action} completed for {id}."))
        }
    }
    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    {
        Err(anyhow!(
            "Horizon mod management currently supports Linux x86_64 only."
        ))
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
async fn github_releases_json(
    client: &Client,
    url: &str,
    label: &str,
) -> Result<serde_json::Value> {
    client
        .get(url)
        .header("User-Agent", "Crafty-Launcher")
        .send()
        .await
        .with_context(|| format!("Could not query {}'s official GitHub releases", label))?
        .error_for_status()
        .with_context(|| format!("{} releases API returned an error", label))?
        .json()
        .await
        .with_context(|| format!("Could not parse {} release metadata", label))
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn github_asset_download_url(
    release: &serde_json::Value,
    asset_name: &str,
    label: &str,
) -> Result<String> {
    let asset = release["assets"]
        .as_array()
        .and_then(|assets| {
            assets
                .iter()
                .find(|asset| asset["name"].as_str() == Some(asset_name))
        })
        .ok_or_else(|| {
            anyhow!(
                "No {} was found in the latest {} release",
                asset_name,
                label
            )
        })?;
    asset["browser_download_url"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| anyhow!("{} release asset had no download URL", label))
}

/// Pick the newest stable Horizon launcher release that ships the Linux x86_64 AppImage.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn select_horizon_launcher(releases: &serde_json::Value, asset_name: &str) -> Result<String> {
    let releases = releases
        .as_array()
        .ok_or_else(|| anyhow!("Horizon releases API did not contain a release list"))?;
    let release = releases
        .iter()
        .find(|release| {
            !release["draft"].as_bool().unwrap_or(false)
                && !release["prerelease"].as_bool().unwrap_or(false)
                && release["assets"].as_array().is_some_and(|assets| {
                    assets
                        .iter()
                        .any(|asset| asset["name"].as_str() == Some(asset_name))
                })
        })
        .ok_or_else(|| {
            anyhow!(
                "No stable Horizon launcher release with {} was found",
                asset_name
            )
        })?;
    github_asset_download_url(release, asset_name, "Horizon")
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

fn horizon_dir_is_native_build(dir: &Path) -> bool {
    dir.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with("native-"))
        || dir.join("native-mods.json").is_file()
}

fn scan_horizon_versions_on_disk() -> Vec<String> {
    let mut found: Vec<(std::time::SystemTime, String)> = Vec::new();
    for data in horizon_data_dirs() {
        let Ok(entries) = std::fs::read_dir(data.join("versions")) else {
            continue;
        };
        for entry in entries.flatten() {
            let dir = entry.path();
            if !dir.is_dir() || horizon_client_in(&dir).is_none() || horizon_dir_is_native_build(&dir) {
                continue;
            }
            let modified = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            found.push((modified, entry.file_name().to_string_lossy().into_owned()));
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    found.into_iter().map(|(_, tag)| tag).collect()
}

/// List Horizon versions installed by the official launcher (works offline).
pub fn horizon_installed_versions(executable: &str) -> Vec<String> {
    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    {
        let _ = executable;
        scan_horizon_versions_on_disk()
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        let path = Path::new(executable.trim());
        if !executable.trim().is_empty() && path.is_file() {
            if let Ok(output) = run_horizon_cli(path, &["versions", "--installed"]) {
                if output.status.success() {
                    let versions = parse_installed_versions(&String::from_utf8_lossy(&output.stdout));
                    if !versions.is_empty() {
                        return versions;
                    }
                }
            }
        }
        scan_horizon_versions_on_disk()
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn parse_installed_versions(output: &str) -> Vec<String> {
    output
        .lines()
        .filter_map(|line| {
            let tag = line
                .trim()
                .trim_start_matches('*')
                .trim()
                .split_whitespace()
                .next()?;
            (!tag.is_empty() && !tag.starts_with("native-")).then(|| tag.to_string())
        })
        .collect()
}

/// Install or select a specific Horizon release through the official launcher.
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
pub fn install_horizon_version(_executable: &str, _tag: &str) -> Result<String> {
    Err(anyhow!(
        "Horizon version installation currently supports Linux x86_64 only."
    ))
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub fn install_horizon_version(executable: &str, tag: &str) -> Result<String> {
    let path = Path::new(executable.trim());
    if executable.trim().is_empty() {
        return Err(anyhow!("Set the Horizon executable path first."));
    }
    if !path.is_file() {
        return Err(anyhow!("Horizon executable does not exist: {}", path.display()));
    }
    let output = run_horizon_cli(path, &["install", tag])?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if output.status.success() {
        let mut prepared = Vec::new();
        prepare_horizon_game(path, &mut |msg| prepared.push(msg));
        let mut message = stdout
            .lines()
            .find(|line| line.starts_with("Installed "))
            .map(str::to_string)
            .unwrap_or_else(|| format!("Installed Horizon {tag}."));
        if !prepared.is_empty() {
            message.push('\n');
            message.push_str(&prepared.join("\n"));
        }
        return Ok(message);
    }
    let message = format!("{stderr}{stdout}");
    let detail = message
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("the launcher gave no details");
    Err(anyhow!("Horizon {tag} install failed: {detail}"))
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

fn horizon_data_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut push = |path: PathBuf| {
        if !path.as_os_str().is_empty() && !dirs.contains(&path) {
            dirs.push(path);
        }
    };

    if let Some(home) = std::env::var_os("HORIZON_LAUNCHER_HOME") {
        if !home.is_empty() {
            push(PathBuf::from(&home));
            push(PathBuf::from(home).join("horizon-launcher"));
        }
    }
    if let Some(base) = directories::BaseDirs::new() {
        push(base.data_dir().join("horizon-launcher"));
    }
    #[cfg(target_os = "linux")]
    if let Some(home) = std::env::var_os("HOME") {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
            if !xdg.is_empty() {
                push(PathBuf::from(xdg).join("horizon-launcher"));
            }
        }
        push(PathBuf::from(home).join(".local/share/horizon-launcher"));
    }
    #[cfg(windows)]
    for key in ["APPDATA", "LOCALAPPDATA"] {
        if let Some(value) = std::env::var_os(key) {
            push(PathBuf::from(value).join("horizon-launcher"));
        }
    }
    #[cfg(target_os = "macos")]
    if let Some(home) = std::env::var_os("HOME") {
        push(PathBuf::from(home).join("Library/Application Support/horizon-launcher"));
    }
    dirs
}

fn horizon_client_in(version_dir: &Path) -> Option<PathBuf> {
    for name in ["horizon-client", "horizon-client.exe"] {
        let candidate = version_dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Find the newest installed Horizon version folder, preferring `requested` when set.
fn resolve_horizon_version_dir(requested: &str) -> Result<PathBuf> {
    let requested = requested.trim();
    let mut newest: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();

    for data in horizon_data_dirs() {
        let versions_dir = data.join("versions");
        let Ok(entries) = std::fs::read_dir(&versions_dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let dir = entry.path();
            if !dir.is_dir()
                || horizon_client_in(&dir).is_none()
                || horizon_dir_is_native_build(&dir)
            {
                continue;
            }
            if !requested.is_empty()
                && entry.file_name().to_string_lossy().eq_ignore_ascii_case(requested)
            {
                return Ok(dir);
            }
            let modified = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            newest.push((modified, dir));
        }
    }

    newest.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    newest
        .into_iter()
        .next()
        .map(|(_, dir)| dir)
        .ok_or_else(|| {
            if requested.is_empty() {
                anyhow!(
                    "No Horizon game installation was found. Install Horizon in Settings → Horizon first."
                )
            } else {
                anyhow!(
                    "Horizon version '{requested}' is not installed and no other Horizon game installation was found. Install it in Settings → Horizon first."
                )
            }
        })
}

fn horizon_resources_version(version_dir: &Path) -> Option<String> {
    let lock_path = version_dir.join("research-lock.json");
    if let Ok(text) = std::fs::read_to_string(lock_path) {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
            if let Some(version) = value
                .get("minecraft")
                .and_then(|m| m.get("version"))
                .and_then(|v| v.as_str())
            {
                if !version.trim().is_empty() {
                    return Some(version.to_string());
                }
            }
        }
    }
    let root = version_dir.join(".local/horizon-client");
    let entries = std::fs::read_dir(root).ok()?;
    let mut candidates: Vec<String> = entries
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    candidates.sort();
    candidates.pop()
}

fn horizon_prepared_in(version_dir: &Path, mc_version: &str) -> Option<PathBuf> {
    let resources = version_dir.join(".local/horizon-client").join(mc_version);
    if resources.join("horizon-resources.json").is_file() || resources.join("assets").is_dir() {
        Some(resources)
    } else {
        None
    }
}

/// Resolve the installed game folder whose working directory holds prepared
/// resources for `mc_version`. The launcher's default resources path is relative
/// to the current directory, so running from this folder lets `horizon-client`
/// find prepared files without registering an extra runtime lease.
fn resolve_horizon_resources_root(version_dir: &Path, mc_version: &str) -> Result<PathBuf> {
    if horizon_prepared_in(version_dir, mc_version).is_some() {
        return Ok(version_dir.to_path_buf());
    }

    for data in horizon_data_dirs() {
        let versions_dir = data.join("versions");
        let Ok(entries) = std::fs::read_dir(&versions_dir) else {
            continue;
        };
        let mut candidates: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|dir| dir.is_dir() && horizon_client_in(dir).is_some())
            .collect();
        candidates.sort();
        for dir in candidates {
            if horizon_prepared_in(&dir, mc_version).is_some() {
                return Ok(dir);
            }
        }
    }

    Err(anyhow!(
        "Horizon game resources for Minecraft {mc_version} are not prepared. Open Settings → Horizon and click Install / Update (or prepare the version with the Horizon launcher) first."
    ))
}

/// Normalize Crafty's offline username into the printable 1–16 character name
/// accepted by `horizon-client --name`.
pub fn horizon_offline_name(raw: &str) -> String {
    let mut name: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_graphic())
        .take(16)
        .collect();
    if name.is_empty() {
        name = "Player".to_string();
    }
    name
}

fn find_horizon_built_version_dir(built: &str, base_name: &str) -> Option<PathBuf> {
    let built = built.trim();
    if built.is_empty() {
        return None;
    }
    for data in horizon_data_dirs() {
        let dir = data.join("versions").join(built);
        if horizon_client_in(&dir).is_none() {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(dir.join("native-mods.json")) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        let matches_base = value
            .get("base")
            .and_then(|base| base.as_str())
            .is_some_and(|base| base.eq_ignore_ascii_case(base_name));
        if matches_base {
            return Some(dir);
        }
    }
    None
}

/// Launch the installed Rust Horizon game directly, skipping the Horizon
/// launcher UI and Microsoft sign-in. `--developer-single-player` runs the game
/// in account-free single-player mode with the supplied offline username.
/// When the instance has a rebuilt native-mod version, its client is launched
/// while keeping the base version's prepared resources as the working folder.
pub fn launch_horizon(version: &str, game_dir: &Path, player_name: &str) -> Result<Child> {
    let base_dir = resolve_horizon_version_dir(version)?;
    let built_dir = horizon_native_version(game_dir).and_then(|built| {
        let base_name = base_dir.file_name()?.to_string_lossy().into_owned();
        find_horizon_built_version_dir(&built, &base_name)
    });
    let launch_dir = built_dir.as_deref().unwrap_or(&base_dir);
    let client = horizon_client_in(launch_dir)
        .ok_or_else(|| anyhow!("Horizon version folder has no horizon-client executable"))?;
    let mc_version = horizon_resources_version(&base_dir).ok_or_else(|| {
        anyhow!(
            "Could not determine the Minecraft version for Horizon at {}",
            base_dir.display()
        )
    })?;
    let resources_root = resolve_horizon_resources_root(&base_dir, &mc_version)?;
    let offline_name = horizon_offline_name(player_name);

    std::fs::create_dir_all(game_dir)
        .with_context(|| format!("Could not create Horizon game folder {}", game_dir.display()))?;
    let home_dir = game_dir.join("horizon-home");
    std::fs::create_dir_all(&home_dir)
        .with_context(|| format!("Could not create Horizon home folder {}", home_dir.display()))?;

    let mut command = Command::new(&client);
    command
        .current_dir(&resources_root)
        .arg("--game-dir")
        .arg(game_dir)
        .arg("--home")
        .arg(&home_dir)
        .arg("--developer-single-player")
        .arg("--name")
        .arg(&offline_name);
    command.spawn().with_context(|| {
        format!(
            "Failed to start Horizon client {} (version folder {})",
            client.display(),
            launch_dir.display()
        )
    })
}

#[cfg(all(test, target_os = "linux", target_arch = "x86_64"))]
mod tests {
    use super::*;

    #[test]
    fn selects_latest_stable_horizon_launcher_asset() {
        let releases = serde_json::json!([
            {
                "tag_name": "nightly-2026-12-26",
                "prerelease": true,
                "draft": false,
                "assets": [{ "name": "horizon-linux-x86_64.tar.gz", "browser_download_url": "https://example.invalid/nightly.tar.gz" }]
            },
            {
                "tag_name": "launcher@0.2.137",
                "prerelease": false,
                "draft": false,
                "assets": [
                    { "name": "SHA256SUMS", "browser_download_url": "https://example.invalid/SHA256SUMS" },
                    { "name": "horizon-launcher-linux-x86_64.AppImage", "browser_download_url": "https://github.com/horizon-rust/horizon/releases/download/launcher%400.2.137/horizon-launcher-linux-x86_64.AppImage" }
                ]
            },
            {
                "tag_name": "launcher@0.2.136",
                "prerelease": false,
                "draft": false,
                "assets": [
                    { "name": "horizon-launcher-linux-x86_64.AppImage", "browser_download_url": "https://github.com/horizon-rust/horizon/releases/download/launcher%400.2.136/horizon-launcher-linux-x86_64.AppImage" }
                ]
            }
        ]);

        let url = select_horizon_launcher(&releases, "horizon-launcher-linux-x86_64.AppImage")
            .expect("should find the latest stable launcher");
        assert!(url.ends_with("/launcher%400.2.137/horizon-launcher-linux-x86_64.AppImage"));
    }

    #[test]
    fn parses_installed_horizon_versions() {
        let output = "  nightly-2026-12-25-0342a42  not prepared\n* v0.2.97  prepared\n";
        assert_eq!(
            parse_installed_versions(output),
            vec!["nightly-2026-12-25-0342a42", "v0.2.97"]
        );
    }

    #[test]
    fn sanitizes_horizon_offline_names() {
        assert_eq!(horizon_offline_name("  Tester  "), "Tester");
        assert_eq!(horizon_offline_name("has space"), "hasspace");
        assert_eq!(horizon_offline_name(""), "Player");
        assert_eq!(horizon_offline_name("ThisNameIsWayTooLong"), "ThisNameIsWayToo");
    }
}
