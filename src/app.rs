use eframe::egui::{self, Color32, RichText, TextureHandle};
use futures::stream::{self, StreamExt};
use reqwest::Client;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};

use crate::auth::{
    poll_device_code_and_login, refresh_microsoft_account, start_device_code, DeviceCodeResponse,
    MicrosoftAccount,
};
use crate::engines::{
    detect as detect_engine, horizon_installed_versions, horizon_offline_name,
    install as install_engine, install_horizon_version, launch as launch_engine,
    launch_horizon, GameEngine,
};
use crate::config::{
    data_dir, instance_dir, list_installed_mods, load_config, remove_mod, save_config,
    theme_css_path, toggle_mod, unique_instance_id, Instance, LauncherConfig, ModLoader,
};
use crate::horizon_mods::{self, HorizonModEntry, HorizonProject};
use crate::logo::{logo_color_image, preset_icon_png, preset_icon_rgba, IconPreset};
use crate::minecraft::{
    fetch_loader_versions, fetch_version_manifest, find_java, install_oneclient,
    prepare_and_launch, LaunchAuth, ManifestVersion,
};
use crate::modrinth::{
    build_client, fetch_oneclient_versions, install_mod, install_modpack, search_projects, FeedSort,
    ProjectKind, SearchHit,
};
use crate::themes::{
    kde_plasma_available, load_css_file, ThemeKind, SAMPLE_THEME_CSS,
};

/// Font configuration: prefer the desktop's sans-serif (KDE/fontconfig) and
/// fall back to common system UI fonts so text renders cleanly with proper
/// hinting instead of egui's tiny bundled default.
fn configure_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();

    let font_path = std::process::Command::new("fc-match")
        .args(["-f", "%{file}"])
        .arg("sans-serif")
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .filter(|path| !path.is_empty() && std::path::Path::new(path).is_file())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            [
                "/usr/share/fonts/google-noto/NotoSans-Regular.ttf",
                "/usr/share/fonts/noto/NotoSans-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                "/usr/share/fonts/TTF/DejaVuSans.ttf",
                "/usr/share/fonts/abattis-cantarell-fonts/Cantarell-Regular.otf",
                "C:/Windows/Fonts/segoeui.ttf",
                "/System/Library/Fonts/SFNS.ttf",
            ]
            .into_iter()
            .map(std::path::PathBuf::from)
            .find(|path| path.is_file())
        });

    if let Some(path) = font_path.as_ref() {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert("crafty-ui".to_owned(), egui::FontData::from_owned(bytes));
            if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
                family.insert(0, "crafty-ui".to_owned());
            }
            if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
                if !family.contains(&"crafty-ui".to_string()) {
                    family.push("crafty-ui".to_owned());
                }
            }
        }
    }

    // Add script/symbol fallbacks so CJK and math-heavy mod descriptions do
    // not render as tofu boxes with system sans fonts that lack those glyphs.
    let fallbacks = [
        ("crafty-cjk", "sans-serif:lang=zh-cn"),
        ("crafty-symbols", "Noto Sans Symbols"),
        ("crafty-math", "Noto Sans Math"),
    ];
    for (key, query) in fallbacks {
        let resolved = std::process::Command::new("fc-match")
            .args(["-f", "%{file}"])
            .arg(query)
            .output()
            .ok()
            .filter(|out| out.status.success())
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
            .filter(|path| !path.is_empty() && std::path::Path::new(path).is_file());
        let Some(path) = resolved else { continue };
        if font_path
            .as_ref()
            .is_some_and(|primary| primary.to_string_lossy() == path)
        {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else { continue };
        fonts
            .font_data
            .insert(key.to_owned(), egui::FontData::from_owned(bytes));
        for family_name in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            if let Some(family) = fonts.families.get_mut(&family_name) {
                if !family.contains(&key.to_string()) {
                    family.push(key.to_owned());
                }
            }
        }
    }
    ctx.set_fonts(fonts);

    ctx.style_mut(|style| {
        use egui::{FontFamily, FontId, TextStyle};
        style.text_styles = [
            (TextStyle::Heading, FontId::new(20.0, FontFamily::Proportional)),
            (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(14.0, FontFamily::Proportional)),
            (TextStyle::Small, FontId::new(11.5, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace)),
        ]
        .into();
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
    });
}

/// Normalize remote project icon URLs so Modrinth's resized WebP icons are
/// fetched as their original PNG when possible; other URLs are used as-is.
fn icon_cache_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let (path, query) = match trimmed.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (trimmed, None),
    };
    let converted = if let Some(stem) = path.strip_suffix(".webp") {
        let candidate = match stem.rsplit_once('_') {
            Some((base, suffix)) if !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()) => {
                format!("{base}.png")
            }
            _ => format!("{stem}.png"),
        };
        match query {
            Some(query) => format!("{candidate}?{query}"),
            None => candidate,
        }
    } else {
        trimmed.to_string()
    };
    converted
}

fn top_nav_tab(ui: &mut egui::Ui, label: &str, selected: bool, accent: Color32) -> egui::Response {
    let font = egui::FontId::proportional(14.0);
    let text_color = if selected {
        accent
    } else {
        ui.visuals().widgets.inactive.fg_stroke.color
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, text_color);
    let size = egui::vec2(galley.size().x + 26.0, 30.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let response = hand(response);
    let fill = if selected {
        accent.gamma_multiply(0.15)
    } else if response.hovered() {
        ui.visuals().widgets.hovered.bg_fill.gamma_multiply(0.65)
    } else {
        Color32::TRANSPARENT
    };
    let rounding = egui::Rounding::same(8.0);
    ui.painter().rect_filled(rect, rounding, fill);
    if selected {
        let underline = egui::Rect::from_min_size(
            egui::pos2(rect.left() + 10.0, rect.bottom() - 3.0),
            egui::vec2(rect.width() - 20.0, 2.0),
        );
        ui.painter()
            .rect_filled(underline, egui::Rounding::same(1.0), accent);
    }
    let text_pos = rect.center() - galley.size() / 2.0;
    ui.painter().galley(text_pos, galley, text_color);
    response
}

fn top_action_button(
    ui: &mut egui::Ui,
    label: &str,
    highlighted: bool,
    accent: Color32,
) -> egui::Response {
    let font = egui::FontId::proportional(13.5);
    let text_color = if highlighted {
        accent
    } else {
        ui.visuals().widgets.inactive.fg_stroke.color
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, text_color);
    let size = egui::vec2(galley.size().x + 24.0, 28.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let response = hand(response);
    let fill = if highlighted {
        accent.gamma_multiply(0.15)
    } else if response.hovered() {
        ui.visuals().widgets.hovered.bg_fill.gamma_multiply(0.65)
    } else {
        Color32::TRANSPARENT
    };
    let border_color = if highlighted {
        accent.gamma_multiply(0.75)
    } else {
        ui.visuals()
            .widgets
            .noninteractive
            .bg_stroke
            .color
            .gamma_multiply(0.9)
    };
    let rounding = egui::Rounding::same(8.0);
    ui.painter()
        .rect(rect, rounding, fill, egui::Stroke::new(1.0_f32, border_color));
    let text_pos = rect.center() - galley.size() / 2.0;
    ui.painter().galley(text_pos, galley, text_color);
    response
}

fn project_thumbnail(
    ui: &mut egui::Ui,
    textures: &HashMap<String, Option<TextureHandle>>,
    icon_url: Option<&str>,
    fallback: &str,
    size: f32,
    accent: Color32,
) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    let rounding = egui::Rounding::same(8.0);
    let texture = icon_url
        .map(icon_cache_url)
        .filter(|url| !url.is_empty())
        .and_then(|url| textures.get(&url))
        .and_then(|tex| tex.as_ref());
    if let Some(tex) = texture {
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        ui.painter().image(tex.id(), rect, uv, Color32::WHITE);
        ui.painter()
            .rect_stroke(rect, rounding, egui::Stroke::new(1.0_f32, accent.gamma_multiply(0.25)));
    } else {
        ui.painter().rect(
            rect,
            rounding,
            accent.gamma_multiply(0.14),
            egui::Stroke::new(1.0_f32, accent.gamma_multiply(0.4)),
        );
        let initial = fallback
            .chars()
            .find(|c| c.is_alphanumeric())
            .map(|c| c.to_uppercase().collect::<String>())
            .unwrap_or_else(|| "?".to_string());
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            initial,
            egui::FontId::proportional(size * 0.42),
            accent,
        );
    }
}

/// Draw a row of built-in default icon presets. Returns the preset clicked in
/// this frame, if any.
fn preset_choice_row(
    ui: &mut egui::Ui,
    preset_textures: &HashMap<IconPreset, TextureHandle>,
    accent: Color32,
) -> Option<IconPreset> {
    let mut chosen = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
        for preset in IconPreset::all() {
            let Some(tex) = preset_textures.get(preset) else {
                continue;
            };
            let tile_size = egui::vec2(68.0, 86.0);
            let (rect, response) = ui.allocate_exact_size(tile_size, egui::Sense::click());
            let response = hand(response);
            if response.hovered() || response.clicked() {
                ui.painter().rect_filled(
                    rect.shrink(1.0),
                    egui::Rounding::same(10.0),
                    accent.gamma_multiply(if response.clicked() { 0.22 } else { 0.14 }),
                );
            }
            let img_rect = egui::Rect::from_min_size(
                rect.min + egui::vec2(4.0, 2.0),
                egui::vec2(60.0, 60.0),
            );
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            ui.painter().image(tex.id(), img_rect, uv, Color32::WHITE);
            let label_color = if response.hovered() {
                accent
            } else {
                ui.visuals().text_color()
            };
            ui.painter().text(
                egui::pos2(rect.center().x, rect.bottom() - 12.0),
                egui::Align2::CENTER_CENTER,
                preset.label(),
                egui::FontId::proportional(10.5),
                label_color,
            );
            if response.on_hover_text(preset.label()).clicked() {
                chosen = Some(*preset);
            }
        }
    });
    chosen
}


fn hand(resp: egui::Response) -> egui::Response {
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn merge_horizon_rebuild_message(
    base_message: String,
    rebuild: Result<Result<Option<String>, anyhow::Error>, tokio::task::JoinError>,
) -> String {
    let note = match rebuild {
        Ok(Ok(Some(built))) => format!("Horizon native version rebuilt: {built}"),
        Ok(Ok(None)) => "No enabled native mods — Horizon uses the base version.".to_string(),
        Ok(Err(e)) => format!("Horizon native rebuild failed: {e:#}"),
        Err(e) => format!("Horizon native rebuild task failed: {e}"),
    };
    format!("{}\n{}", base_message.trim(), note)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActionButtonKind {
    Primary,
    Secondary,
    Ghost,
    Danger,
    Pill(bool),
}

fn blend_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| -> u8 {
        (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8
    };
    Color32::from_rgb(
        mix(a.r(), b.r()),
        mix(a.g(), b.g()),
        mix(a.b(), b.b()),
    )
}

fn danger_color(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(243, 139, 168)
    } else {
        Color32::from_rgb(185, 28, 48)
    }
}

/// Shared themed action button. Every static surface gets an explicit fill,
/// border and text color so buttons never fall back to egui's default gray
/// or pair a raw accent fill with dark text on dark cards.
fn action_button(
    ui: &mut egui::Ui,
    label: &str,
    kind: ActionButtonKind,
    accent: Color32,
) -> egui::Response {
    action_button_sized(ui, label, kind, accent, true, 0.0)
}

fn action_button_enabled(
    ui: &mut egui::Ui,
    label: &str,
    kind: ActionButtonKind,
    accent: Color32,
    enabled: bool,
) -> egui::Response {
    action_button_sized(ui, label, kind, accent, enabled, 0.0)
}

fn action_button_sized(
    ui: &mut egui::Ui,
    label: &str,
    kind: ActionButtonKind,
    accent: Color32,
    enabled: bool,
    min_width: f32,
) -> egui::Response {
    let enabled = enabled && ui.is_enabled();
    let visuals = ui.visuals().clone();
    let base_text = visuals.text_color();
    let dark = visuals.dark_mode;
    let inactive_fill = visuals.widgets.inactive.bg_fill;
    let hover_fill = visuals.widgets.hovered.bg_fill;
    let border_base = blend_color(inactive_fill, base_text, 0.22);
    let danger = danger_color(ui);

    let text_color = if !enabled {
        visuals.weak_text_color()
    } else {
        match kind {
            ActionButtonKind::Primary => crate::themes::readable_text_color(accent),
            ActionButtonKind::Danger => danger,
            ActionButtonKind::Pill(true) => crate::themes::readable_text_color(accent),
            ActionButtonKind::Pill(false)
            | ActionButtonKind::Secondary
            | ActionButtonKind::Ghost => base_text,
        }
    };

    let font = egui::FontId::proportional(13.5);
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        font.clone(),
        text_color,
    );
    let height = 30.0_f32;
    let padding_x = match kind {
        ActionButtonKind::Ghost => 10.0,
        ActionButtonKind::Pill(_) => 13.0,
        _ => 13.0,
    };
    let size = egui::vec2(
        (galley.size().x + padding_x * 2.0).max(min_width),
        height,
    );
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let response = if enabled {
        hand(response)
    } else {
        response
    };

    let (fill, stroke) = match kind {
        ActionButtonKind::Primary => {
            let fill = if !enabled {
                blend_color(inactive_fill, accent, 0.20)
            } else if response.is_pointer_button_down_on() {
                blend_color(accent, Color32::BLACK, 0.18)
            } else if response.hovered() {
                blend_color(accent, Color32::WHITE, 0.14)
            } else {
                accent
            };
            (
                fill,
                egui::Stroke::new(1.0_f32, blend_color(fill, Color32::BLACK, 0.15)),
            )
        }
        ActionButtonKind::Secondary => {
            let fill = if !enabled {
                blend_color(inactive_fill, visuals.panel_fill, 0.45)
            } else if response.is_pointer_button_down_on() {
                blend_color(inactive_fill, accent, 0.32)
            } else if response.hovered() {
                blend_color(inactive_fill, accent, 0.20)
            } else {
                inactive_fill
            };
            let stroke_color = if !enabled {
                blend_color(border_base, visuals.panel_fill, 0.5)
            } else if response.hovered() {
                blend_color(accent, border_base, 0.35)
            } else {
                border_base
            };
            (fill, egui::Stroke::new(1.0_f32, stroke_color))
        }
        ActionButtonKind::Ghost => {
            let fill = if !enabled {
                Color32::TRANSPARENT
            } else if response.is_pointer_button_down_on() {
                blend_color(visuals.panel_fill, accent, 0.24)
            } else if response.hovered() {
                blend_color(visuals.panel_fill, accent, 0.15)
            } else {
                Color32::TRANSPARENT
            };
            (fill, egui::Stroke::NONE)
        }
        ActionButtonKind::Danger => {
            let fill = if !enabled {
                blend_color(inactive_fill, visuals.panel_fill, 0.45)
            } else if response.is_pointer_button_down_on() {
                blend_color(inactive_fill, danger, 0.30)
            } else if response.hovered() {
                blend_color(inactive_fill, danger, 0.20)
            } else {
                inactive_fill
            };
            let stroke_color = if !enabled {
                blend_color(border_base, visuals.panel_fill, 0.5)
            } else {
                blend_color(danger, border_base, 0.35)
            };
            (fill, egui::Stroke::new(1.0_f32, stroke_color))
        }
        ActionButtonKind::Pill(selected) => {
            if selected {
                let fill = if response.is_pointer_button_down_on() {
                    blend_color(accent, Color32::BLACK, 0.18)
                } else if response.hovered() {
                    blend_color(accent, Color32::WHITE, 0.14)
                } else {
                    accent
                };
                (fill, egui::Stroke::new(1.0_f32, fill))
            } else {
                let fill = if !enabled {
                    Color32::TRANSPARENT
                } else if response.is_pointer_button_down_on() {
                    blend_color(visuals.panel_fill, accent, 0.24)
                } else if response.hovered() {
                    blend_color(visuals.panel_fill, accent, 0.16)
                } else {
                    Color32::TRANSPARENT
                };
                let stroke = if enabled {
                    egui::Stroke::new(1.0_f32, border_base)
                } else {
                    egui::Stroke::NONE
                };
                (fill, stroke)
            }
        }
    };

    if ui.is_rect_visible(rect) {
        let rounding = egui::Rounding::same(8.0);
        ui.painter().rect(rect, rounding, fill, stroke);
        let text_pos = rect.center() - galley.size() / 2.0;
        ui.painter().galley(text_pos, galley, text_color);
    }

    // Keep helper references used across themes; avoids dead-code warnings on
    // hover_fill while documenting the palette source.
    let _ = (hover_fill, dark);
    response
}

fn pill_button(ui: &mut egui::Ui, label: &str, selected: bool, accent: Color32) -> egui::Response {
    action_button(ui, label, ActionButtonKind::Pill(selected), accent)
}

fn is_image_path(path: &std::path::Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref(),
        Some("png" | "jpg" | "jpeg")
    )
}

fn default_icon_dir() -> PathBuf {
    if let Some(home) = std::env::var_os("HOME") {
        let pictures = PathBuf::from(&home).join("Pictures");
        if pictures.is_dir() {
            return pictures;
        }
        return PathBuf::from(home);
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn populate_version_combo(
    ui: &mut egui::Ui,
    accent: Color32,
    versions: &[crate::minecraft::ManifestVersion],
    show_snap: bool,
    show_bet: bool,
    show_alp: bool,
    show_clas: bool,
    selected: &mut String,
) {
    let ordered: Vec<&crate::minecraft::ManifestVersion> = versions
        .iter()
        .filter(|v| {
            let is_clas = is_classic_version(&v.id);
            if is_clas {
                return show_clas;
            }
            match v.version_type.as_str() {
                "release" => true,
                "snapshot" => show_snap,
                "old_beta" => show_bet,
                "old_alpha" => show_alp,
                _ => false,
            }
        })
        .collect();

    if !versions.is_empty() && !ordered.iter().any(|v| v.id == *selected) {
        hand(ui.selectable_value(selected, selected.clone(), format!("{selected} (selected)")));
        ui.separator();
    }

    let mut last_group = "";
    for v in ordered {
        let group = if is_classic_version(&v.id) {
            "Classic versions (c0.30)"
        } else {
            match v.version_type.as_str() {
                "release" => "Releases",
                "snapshot" => "Snapshots",
                "old_beta" => "Beta versions",
                "old_alpha" => "Alpha versions",
                other => other,
            }
        };
        if group != last_group {
            if !last_group.is_empty() {
                ui.separator();
            }
            ui.label(RichText::new(group).strong().color(accent));
            last_group = group;
        }
        hand(ui.selectable_value(selected, v.id.clone(), &v.id));
    }
    if versions.is_empty() {
        hand(ui.selectable_value(selected, "1.8.9".to_string(), "1.8.9 (loading versions...)"));
    }
}

fn horizon_kind_matches(kind: &str, filter: &str) -> bool {
    match filter {
        "" | "all" => true,
        "mod" => kind == "mod",
        "native-mod" => kind == "native-mod",
        "shader" => kind == "shader" || kind == "shaderpack",
        "resourcepack" => kind == "resourcepack" || kind == "resource-pack",
        "modpack" => kind == "modpack",
        "datapack" => kind == "datapack",
        other => kind == other,
    }
}

fn horizon_project_matches(project: &HorizonProject, query: &str, kind_filter: &str) -> bool {
    if !horizon_kind_matches(&project.kind, kind_filter) {
        return false;
    }
    let needle = query.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return true;
    }
    let haystack = format!(
        "{} {} {} {} {} {}",
        project.id,
        project.name,
        project.summary,
        project.description,
        project.authors.join(" "),
        project.categories.join(" ")
    )
    .to_ascii_lowercase();
    needle.split_whitespace().all(|term| haystack.contains(term))
}

fn instance_initial(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| "?".to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Play,
    Modrinth,
    News,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsSection {
    General,
    Account,
    Horizon,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NewInstanceMode {
    Loader,
    Modpack,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModSource {
    Modrinth,
    Horizon,
}

struct IconPickerState {
    instance_id: String,
    dir: PathBuf,
    manual_path: String,
    error: String,
}

#[derive(Debug, Clone)]
struct NewsItem {
    title: String,
    category: String,
    date: String,
    text: String,
    image_url: Option<String>,
    link: String,
}

#[derive(Debug, Deserialize)]
struct NewsFeed {
    entries: Vec<RawNewsEntry>,
}

#[derive(Debug, Clone, Deserialize)]
struct RawNewsEntry {
    title: String,
    #[serde(default)]
    category: String,
    #[serde(default)]
    date: String,
    #[serde(default)]
    text: String,
    #[serde(default, rename = "playPageImage")]
    play_page_image: Option<RawNewsImage>,
    #[serde(default, rename = "newsPageImage")]
    news_page_image: Option<RawNewsImage>,
    #[serde(default, rename = "readMoreLink")]
    read_more_link: String,
    #[serde(default, rename = "newsType")]
    news_type: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct RawNewsImage {
    url: String,
}

enum WorkerEvent {
    VersionsLoaded(Vec<ManifestVersion>),
    LoaderVersionsLoaded {
        mc_version: String,
        loader: ModLoader,
        versions: Vec<String>,
    },
    NewsLoaded(Vec<NewsItem>),
    NewsImage {
        index: usize,
        bytes: Vec<u8>,
    },
    FeedResults {
        for_new_instance: bool,
        hits: Vec<SearchHit>,
    },
    ProjectIcon {
        url: String,
        bytes: Vec<u8>,
    },
    OneClientVersionsLoaded(Vec<String>),
    HorizonRegistryLoaded(Vec<HorizonProject>),
    HorizonRegistryFailed(String),
    HorizonModInstalled(String),
    HorizonModActionDone(String),
    InstanceCreated(Instance),
    OneClientInstalled(Instance),
    ModInstalled(Vec<String>),
    LaunchFinished(String),
    EngineInstalled(GameEngine, String),
    DeviceCodeReady(DeviceCodeResponse),
    MicrosoftSignedIn(MicrosoftAccount),
    Progress(f32, String),
    Log(String),
    Error(String),
    Idle,
}

enum WorkerCmd {
    LoadVersions,
    LoadLoaderVersions {
        mc_version: String,
        loader: ModLoader,
    },
    LoadNews,
    Search {
        query: String,
        kind: ProjectKind,
        sort: FeedSort,
        mc_version: Option<String>,
        loader: Option<ModLoader>,
        for_new_instance: bool,
    },
    Launch {
        instance: Instance,
        auth: LaunchAuth,
        ms_refresh: Option<(String, String)>,
        ram_mb: u32,
        jvm_args: String,
        java_path: String,
    },
    LaunchHorizon {
        instance_id: String,
        version: String,
        game_dir: PathBuf,
        player_name: String,
    },
    InstallMod {
        project_id: String,
        instance: Instance,
    },
    InstallHorizonMod {
        project: String,
        source: String,
        instance_id: String,
        title: String,
    },
    HorizonModAction {
        instance_id: String,
        action: String,
        id: String,
        title: String,
    },
    RebuildHorizonVersion {
        instance_id: String,
        title: String,
    },
    InstallModpack {
        project_id: String,
        custom_name: Option<String>,
        existing_instances: Vec<Instance>,
        desired_mc_version: Option<String>,
    },
    InstallEngine {
        engine: GameEngine,
    },
    InstallOneClient {
        custom_name: Option<String>,
        existing_instances: Vec<Instance>,
        desired_mc_version: String,
    },
    InstallHorizonVersion {
        tag: String,
    },
    StartMicrosoftLogin {
        client_id: String,
    },
    LoadOneClientVersions,
    LoadHorizonRegistry,
    FetchProjectIcons {
        urls: Vec<String>,
    },
}

pub struct LauncherApp {
    config: LauncherConfig,
    tab: Tab,
    busy: bool,
    progress: f32,
    status_text: String,
    logs: Vec<String>,
    show_logs_window: bool,
    show_settings: bool,
    settings_section: SettingsSection,
    edit_instance_id: Option<String>,
    icon_picker: Option<IconPickerState>,
    icon_textures: HashMap<String, Option<TextureHandle>>,
    preset_textures: HashMap<IconPreset, TextureHandle>,

    // Theme, CSS & Logo
    applied_theme: ThemeKind,
    active_accent: Color32,
    custom_css_buf: String,
    logo_tex: Option<TextureHandle>,

    // Version list & Unified New Instance
    versions: Vec<ManifestVersion>,
    show_new_instance: bool,
    show_clients_window: bool,
    new_inst_mode: NewInstanceMode,
    new_inst_name: String,
    new_inst_mc_version: String,
    new_inst_loader: ModLoader,
    new_inst_loader_version: String,
    loader_versions: Vec<String>,
    loader_versions_key: String,
    horizon_versions: Vec<String>,
    horizon_version_choice: String,
    horizon_install_tag: String,
    horizon_versions_checked: bool,
    horizon_instance_name: String,
    show_snapshots: bool,
    show_betas: bool,
    show_alphas: bool,
    show_classic: bool,
    new_pack_query: String,
    new_pack_results: Vec<SearchHit>,
    oneclient_versions: Vec<String>,
    oneclient_versions_loaded: bool,
    oneclient_mc_version: String,

    // Minecraft news feed
    news_items: Vec<NewsItem>,
    news_textures: Vec<Option<TextureHandle>>,
    news_loading: bool,

    // Modrinth & Horizon mod registry state
    mod_source: ModSource,
    modrinth_kind: ProjectKind,
    feed_sort: FeedSort,
    search_query: String,
    filter_for_instance: bool,
    search_results: Vec<SearchHit>,
    horizon_projects: Vec<HorizonProject>,
    horizon_registry_loaded: bool,
    horizon_registry_loading: bool,
    horizon_registry_error: Option<String>,
    horizon_query: String,
    horizon_kind_filter: String,
    horizon_visible_limit: usize,
    project_icons: HashMap<String, Option<TextureHandle>>,
    requested_icons: HashSet<String>,
    last_mod_result: Option<String>,

    // Account / Device code state
    pending_device_code: Option<DeviceCodeResponse>,

    // Multi-instance running state
    running_instances: HashSet<String>,
    java_detected: Option<String>,

    // Async bridge
    cmd_tx: Sender<WorkerCmd>,
    evt_rx: Receiver<WorkerEvent>,
}

impl LauncherApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        configure_fonts(&cc.egui_ctx);
        let config = load_config();
        let custom_css_buf =
            load_css_file(&theme_css_path()).unwrap_or_else(|| SAMPLE_THEME_CSS.to_string());
        let active_accent = config.theme.apply(&cc.egui_ctx, Some(&custom_css_buf));
        let logo_tex = Some(cc.egui_ctx.load_texture(
            "crafty_logo",
            logo_color_image(active_accent),
            egui::TextureOptions::LINEAR,
        ));

        let java_detected = find_java(&config.java_path).map(|p| p.to_string_lossy().to_string());

        let (cmd_tx, cmd_rx) = mpsc::channel::<WorkerCmd>();
        let (evt_tx, evt_rx) = mpsc::channel::<WorkerEvent>();
        let ctx = cc.egui_ctx.clone();

        std::thread::spawn(move || {
            let rt = tokio::runtime::Runtime::new().expect("Failed to create tokio runtime");
            let handle = rt.handle().clone();
            let client = rt.block_on(async { build_client().unwrap_or_else(|_| Client::new()) });

            while let Ok(cmd) = cmd_rx.recv() {
                let evt_tx = evt_tx.clone();
                let ctx = ctx.clone();
                let client = client.clone();

                let send = move |ev: WorkerEvent| {
                    let _ = evt_tx.send(ev);
                    ctx.request_repaint();
                };

                match cmd {
                    WorkerCmd::LoadVersions => {
                        handle.spawn(async move {
                            match fetch_version_manifest(&client).await {
                                Ok(manifest) => send(WorkerEvent::VersionsLoaded(manifest.versions)),
                                Err(e) => {
                                    send(WorkerEvent::Log(format!("Failed to load versions: {e}")))
                                }
                            }
                        });
                    }
                    WorkerCmd::LoadLoaderVersions { mc_version, loader } => {
                        handle.spawn(async move {
                            match fetch_loader_versions(&client, loader, &mc_version).await {
                                Ok(versions) => send(WorkerEvent::LoaderVersionsLoaded {
                                    mc_version,
                                    loader,
                                    versions,
                                }),
                                Err(e) => send(WorkerEvent::Log(format!(
                                    "Could not load {} versions: {e}",
                                    loader.display_name()
                                ))),
                            }
                        });
                    }
                    WorkerCmd::LoadNews => {
                        handle.spawn(async move {
                            let resp = client
                                .get("https://launchercontent.mojang.com/v2/news.json")
                                .send()
                                .await
                                .and_then(|r| r.error_for_status());
                            let feed: Result<NewsFeed, reqwest::Error> = match resp {
                                Ok(r) => r.json().await,
                                Err(e) => Err(e),
                            };
                            let feed = match feed {
                                Ok(f) => f,
                                Err(e) => {
                                    send(WorkerEvent::Log(format!(
                                        "Could not load Minecraft news: {e}"
                                    )));
                                    return;
                                }
                            };
                            let mut entries: Vec<RawNewsEntry> = feed
                                .entries
                                .iter()
                                .filter(|e| {
                                    e.news_type.iter().any(|t| t == "Java")
                                        || e.category == "Minecraft: Java Edition"
                                })
                                .cloned()
                                .collect();
                            if entries.is_empty() {
                                // Fall back to the general Minecraft launcher news.
                                entries = feed.entries;
                            }
                            let items: Vec<NewsItem> = entries
                                .into_iter()
                                .take(15)
                                .map(|e| {
                                    let raw_url = e
                                        .play_page_image
                                        .as_ref()
                                        .or(e.news_page_image.as_ref())
                                        .map(|i| i.url.clone());
                                    let image_url = raw_url.map(|u| {
                                        if u.starts_with("//") {
                                            format!("https:{u}")
                                        } else if u.starts_with('/') {
                                            format!("https://launchercontent.mojang.com{u}")
                                        } else {
                                            u
                                        }
                                    });
                                    let link = if e.read_more_link.trim().is_empty() {
                                        "https://www.minecraft.net/".to_string()
                                    } else {
                                        e.read_more_link
                                    };
                                    NewsItem {
                                        title: e.title,
                                        category: e.category,
                                        date: e.date,
                                        text: e.text.trim().to_string(),
                                        image_url,
                                        link,
                                    }
                                })
                                .collect();
                            let image_jobs: Vec<(usize, String)> = items
                                .iter()
                                .enumerate()
                                .filter_map(|(i, item)| {
                                    let url = item.image_url.as_ref()?;
                                    let path = url
                                        .split(['?', '#'])
                                        .next()
                                        .unwrap_or(url)
                                        .to_ascii_lowercase();
                                    if path.ends_with(".png")
                                        || path.ends_with(".jpg")
                                        || path.ends_with(".jpeg")
                                        || path.ends_with(".webp")
                                    {
                                        Some((i, url.clone()))
                                    } else {
                                        None
                                    }
                                })
                                .collect();
                            send(WorkerEvent::NewsLoaded(items));
                            for (index, url) in image_jobs {
                                if let Ok(resp) = client.get(&url).send().await {
                                    if let Ok(bytes) = resp.bytes().await {
                                        send(WorkerEvent::NewsImage {
                                            index,
                                            bytes: bytes.to_vec(),
                                        });
                                    }
                                }
                            }
                        });
                    }
                    WorkerCmd::Search {
                        query,
                        kind,
                        sort,
                        mc_version,
                        loader,
                        for_new_instance,
                    } => {
                        handle.spawn(async move {
                            match search_projects(
                                &client,
                                &query,
                                kind,
                                sort,
                                mc_version.as_deref(),
                                loader,
                            )
                            .await
                            {
                                Ok(hits) => send(WorkerEvent::FeedResults {
                                    for_new_instance,
                                    hits,
                                }),
                                Err(e) => send(WorkerEvent::Error(format!("Modrinth error: {e}"))),
                            }
                            send(WorkerEvent::Idle);
                        });
                    }
                    WorkerCmd::Launch {
                        instance,
                        mut auth,
                        ms_refresh,
                        ram_mb,
                        jvm_args,
                        java_path,
                    } => {
                        handle.spawn(async move {
                            if let Some((cid, rtok)) = ms_refresh {
                                if !rtok.is_empty() {
                                    send(WorkerEvent::Progress(
                                        0.02,
                                        "Refreshing Microsoft session...".to_string(),
                                    ));
                                    match refresh_microsoft_account(&client, &cid, &rtok).await {
                                        Ok(acc) => {
                                            auth = LaunchAuth {
                                                username: acc.username.clone(),
                                                uuid: acc.uuid.clone(),
                                                access_token: acc.mc_access_token.clone(),
                                                user_type: "msa".to_string(),
                                            };
                                            send(WorkerEvent::MicrosoftSignedIn(acc));
                                        }
                                        Err(e) => {
                                            send(WorkerEvent::Log(format!(
                                                "Token refresh warning (trying cached token): {e}"
                                            )));
                                        }
                                    }
                                }
                            }

                            let inst_id = instance.id.clone();
                            let send_log = send.clone();
                            let send_prog = send.clone();
                            let res = prepare_and_launch(
                                &client,
                                &instance,
                                &auth,
                                ram_mb,
                                &jvm_args,
                                &java_path,
                                move |msg| send_log(WorkerEvent::Log(msg)),
                                move |p, s| send_prog(WorkerEvent::Progress(p, s)),
                            )
                            .await;
                            if let Err(e) = res {
                                send(WorkerEvent::Error(format!("Launch error: {e}")));
                            }
                            send(WorkerEvent::LaunchFinished(inst_id));
                            send(WorkerEvent::Idle);
                        });
                    }
                    WorkerCmd::LaunchHorizon {
                        instance_id,
                        version,
                        game_dir,
                        player_name,
                    } => {
                        handle.spawn(async move {
                            let send_log = send.clone();
                            let offline_name = horizon_offline_name(&player_name);
                            send_log(WorkerEvent::Log(format!(
                                "Starting Horizon {version} directly with offline username '{offline_name}' (account-free single-player mode; multiplayer servers and LAN are unavailable — joining a server shows 'Offline developer session: single-player only.')."
                            )));
                            match launch_horizon(&version, &game_dir, &player_name) {
                                Ok(mut child) => {
                                    let pid = child.id();
                                    send(WorkerEvent::Log(format!(
                                        "Horizon client started (PID {pid}); game folder: {}",
                                        game_dir.display()
                                    )));
                                    match tokio::task::spawn_blocking(move || child.wait()).await {
                                        Ok(Ok(status)) => send_log(WorkerEvent::Log(format!(
                                            "Horizon client exited ({status})."
                                        ))),
                                        Ok(Err(e)) => send_log(WorkerEvent::Log(format!(
                                            "Could not wait for Horizon client: {e}"
                                        ))),
                                        Err(e) => send_log(WorkerEvent::Log(format!(
                                            "Horizon wait task failed: {e}"
                                        ))),
                                    }
                                }
                                Err(e) => {
                                    send(WorkerEvent::Error(format!("Horizon launch failed: {e:#}")));
                                }
                            }
                            send(WorkerEvent::LaunchFinished(instance_id));
                            send(WorkerEvent::Idle);
                        });
                    }
                    WorkerCmd::InstallMod {
                        project_id,
                        instance,
                    } => {
                        handle.spawn(async move {
                            let send_log = send.clone();
                            match install_mod(&client, &project_id, &instance, move |msg| {
                                send_log(WorkerEvent::Log(msg))
                            })
                            .await
                            {
                                Ok(files) => send(WorkerEvent::ModInstalled(files)),
                                Err(e) => {
                                    send(WorkerEvent::Error(format!("Mod install error: {e}")))
                                }
                            }
                            send(WorkerEvent::Idle);
                        });
                    }
                    WorkerCmd::InstallHorizonMod {
                        project,
                        source,
                        instance_id,
                        title,
                    } => {
                        handle.spawn(async move {
                            let cfg = load_config();
                            let exe = cfg.engines.horizon_path;
                            let version = cfg
                                .instances
                                .iter()
                                .find(|inst| inst.id == instance_id)
                                .and_then(|inst| inst.loader_version.clone())
                                .unwrap_or_default();
                            let dir = instance_dir(&instance_id);
                            send(WorkerEvent::Progress(
                                0.25,
                                format!("Installing {title} with Horizon..."),
                            ));
                            let install_dir = dir.clone();
                            let install_exe = exe.clone();
                            let result = tokio::task::spawn_blocking(move || {
                                crate::engines::horizon_mods_install(
                                    &install_exe,
                                    &install_dir,
                                    &source,
                                    &project,
                                )
                            })
                            .await;
                            match result {
                                Ok(Ok(message)) => {
                                    send(WorkerEvent::Progress(
                                        0.7,
                                        "Rebuilding Horizon version with installed mods...".to_string(),
                                    ));
                                    let rebuild = tokio::task::spawn_blocking(move || {
                                        crate::engines::horizon_mods_rebuild(&exe, &dir, &version)
                                    })
                                    .await;
                                    let message = merge_horizon_rebuild_message(message, rebuild);
                                    send(WorkerEvent::HorizonModInstalled(message));
                                }
                                Ok(Err(e)) => send(WorkerEvent::Error(format!(
                                    "Horizon mod error: {e:#}"
                                ))),
                                Err(e) => send(WorkerEvent::Error(format!(
                                    "Horizon mod task failed: {e}"
                                ))),
                            }
                            send(WorkerEvent::Idle);
                        });
                    }
                    WorkerCmd::HorizonModAction {
                        instance_id,
                        action,
                        id,
                        title,
                    } => {
                        handle.spawn(async move {
                            let cfg = load_config();
                            let exe = cfg.engines.horizon_path;
                            let version = cfg
                                .instances
                                .iter()
                                .find(|inst| inst.id == instance_id)
                                .and_then(|inst| inst.loader_version.clone())
                                .unwrap_or_default();
                            let dir = instance_dir(&instance_id);
                            send(WorkerEvent::Progress(
                                0.4,
                                format!("Updating {title}..."),
                            ));
                            let action_dir = dir.clone();
                            let action_exe = exe.clone();
                            let result = tokio::task::spawn_blocking(move || {
                                crate::engines::horizon_mods_action(
                                    &action_exe,
                                    &action_dir,
                                    &action,
                                    &id,
                                )
                            })
                            .await;
                            match result {
                                Ok(Ok(message)) => {
                                    send(WorkerEvent::Progress(
                                        0.75,
                                        "Rebuilding Horizon version...".to_string(),
                                    ));
                                    let rebuild = tokio::task::spawn_blocking(move || {
                                        crate::engines::horizon_mods_rebuild(&exe, &dir, &version)
                                    })
                                    .await;
                                    let message = merge_horizon_rebuild_message(message, rebuild);
                                    send(WorkerEvent::HorizonModActionDone(message));
                                }
                                Ok(Err(e)) => send(WorkerEvent::Error(format!(
                                    "Horizon mod error: {e:#}"
                                ))),
                                Err(e) => send(WorkerEvent::Error(format!(
                                    "Horizon mod task failed: {e}"
                                ))),
                            }
                            send(WorkerEvent::Idle);
                        });
                    }
                    WorkerCmd::RebuildHorizonVersion {
                        instance_id,
                        title,
                    } => {
                        handle.spawn(async move {
                            let cfg = load_config();
                            let exe = cfg.engines.horizon_path;
                            let version = cfg
                                .instances
                                .iter()
                                .find(|inst| inst.id == instance_id)
                                .and_then(|inst| inst.loader_version.clone())
                                .unwrap_or_default();
                            let dir = instance_dir(&instance_id);
                            send(WorkerEvent::Progress(
                                0.5,
                                format!("Rebuilding Horizon version for {title}..."),
                            ));
                            let result = tokio::task::spawn_blocking(move || {
                                crate::engines::horizon_mods_rebuild(&exe, &dir, &version)
                            })
                            .await;
                            let message = match result {
                                Ok(Ok(Some(built))) => {
                                    format!("Horizon native version rebuilt: {built}")
                                }
                                Ok(Ok(None)) => {
                                    "No enabled native mods — Horizon uses the base version.".to_string()
                                }
                                Ok(Err(e)) => format!("Horizon native rebuild failed: {e:#}"),
                                Err(e) => format!("Horizon native rebuild task failed: {e}"),
                            };
                            send(WorkerEvent::HorizonModActionDone(message));
                            send(WorkerEvent::Idle);
                        });
                    }
                    WorkerCmd::InstallModpack {
                        project_id,
                        custom_name,
                        existing_instances,
                        desired_mc_version,
                    } => {
                        handle.spawn(async move {
                            let send_log = send.clone();
                            let send_prog = send.clone();
                            match install_modpack(
                                &client,
                                &project_id,
                                custom_name.as_deref(),
                                &existing_instances,
                                desired_mc_version.as_deref(),
                                move |msg| send_log(WorkerEvent::Log(msg)),
                                move |p, s| send_prog(WorkerEvent::Progress(p, s)),
                            )
                            .await
                            {
                                Ok(inst) => send(WorkerEvent::InstanceCreated(inst)),
                                Err(e) => send(WorkerEvent::Error(format!("Modpack error: {e}"))),
                            }
                            send(WorkerEvent::Idle);
                        });
                    }
                    WorkerCmd::InstallEngine { engine } => {
                        handle.spawn(async move {
                            let send_log = send.clone();
                            match install_engine(
                                &client,
                                engine,
                                &data_dir().join("engines"),
                                move |msg| send_log(WorkerEvent::Log(msg)),
                            )
                            .await
                            {
                                Ok(path) => send(WorkerEvent::EngineInstalled(
                                    engine,
                                    path.to_string_lossy().to_string(),
                                )),
                                Err(e) => send(WorkerEvent::Error(format!(
                                    "{} installation failed: {e:#}",
                                    engine.label()
                                ))),
                            }
                            send(WorkerEvent::Idle);
                        });
                    }
                    WorkerCmd::InstallOneClient {
                        custom_name,
                        existing_instances,
                        desired_mc_version,
                    } => {
                        handle.spawn(async move {
                            let send_log = send.clone();
                            let send_prog = send.clone();
                            match install_oneclient(
                                &client,
                                custom_name.as_deref(),
                                &existing_instances,
                                &desired_mc_version,
                                move |msg| send_log(WorkerEvent::Log(msg)),
                                move |p, s| send_prog(WorkerEvent::Progress(p, s)),
                            )
                            .await
                            {
                                Ok(inst) => send(WorkerEvent::OneClientInstalled(inst)),
                                Err(e) => {
                                    send(WorkerEvent::Error(format!("OneClient install error: {e:#}")))
                                }
                            }
                            send(WorkerEvent::Idle);
                        });
                    }
                    WorkerCmd::InstallHorizonVersion { tag } => {
                        handle.spawn(async move {
                            let send_log = send.clone();
                            let exe = load_config().engines.horizon_path;
                            match install_horizon_version(&exe, &tag) {
                                Ok(msg) => {
                                    for line in msg.lines() {
                                        send_log(WorkerEvent::Log(line.to_string()));
                                    }
                                    send(WorkerEvent::EngineInstalled(GameEngine::Horizon, exe));
                                }
                                Err(e) => send_log(WorkerEvent::Error(format!("{e:#}"))),
                            }
                            send(WorkerEvent::Idle);
                        });
                    }
                    WorkerCmd::LoadOneClientVersions => {
                        handle.spawn(async move {
                            if let Ok(versions) = fetch_oneclient_versions(&client).await {
                                send(WorkerEvent::OneClientVersionsLoaded(versions));
                            }
                        });
                    }
                    WorkerCmd::LoadHorizonRegistry => {
                        handle.spawn(async move {
                            match crate::horizon_mods::fetch_registry(&client).await {
                                Ok(registry) => {
                                    send(WorkerEvent::HorizonRegistryLoaded(registry.projects));
                                }
                                Err(e) => {
                                    let msg = format!("{e:#}");
                                    send(WorkerEvent::Log(format!(
                                        "Could not load Horizon mod registry: {msg}"
                                    )));
                                    send(WorkerEvent::HorizonRegistryFailed(msg));
                                }
                            }
                        });
                    }
                    WorkerCmd::FetchProjectIcons { urls } => {
                        handle.spawn(async move {
                            let mut stream = stream::iter(urls.into_iter().map(|url| {
                                let client = client.clone();
                                async move {
                                    let response = client
                                        .get(&url)
                                        .header("User-Agent", "Crafty-Launcher")
                                        .send()
                                        .await
                                        .ok()?;
                                    if !response.status().is_success() {
                                        return None;
                                    }
                                    let bytes = response.bytes().await.ok()?.to_vec();
                                    Some((url, bytes))
                                }
                            }))
                            .buffer_unordered(8);
                            while let Some(Some((url, bytes))) = stream.next().await {
                                send(WorkerEvent::ProjectIcon { url, bytes });
                            }
                        });
                    }
                    WorkerCmd::StartMicrosoftLogin { client_id } => {
                        handle.spawn(async move {
                            match start_device_code(&client, &client_id).await {
                                Ok(dc) => {
                                    let _ = open::that(&dc.verification_uri);
                                    send(WorkerEvent::DeviceCodeReady(dc.clone()));
                                    match poll_device_code_and_login(&client, &client_id, &dc).await
                                    {
                                        Ok(acc) => send(WorkerEvent::MicrosoftSignedIn(acc)),
                                        Err(e) => send(WorkerEvent::Error(format!(
                                            "Microsoft login failed: {e}"
                                        ))),
                                    }
                                }
                                Err(e) => send(WorkerEvent::Error(format!(
                                    "Failed to start Microsoft login: {e}"
                                ))),
                            }
                            send(WorkerEvent::Idle);
                        });
                    }
                }
            }
        });

        let _ = cmd_tx.send(WorkerCmd::LoadVersions);
        let _ = cmd_tx.send(WorkerCmd::LoadNews);
        let _ = cmd_tx.send(WorkerCmd::LoadOneClientVersions);
        let _ = cmd_tx.send(WorkerCmd::Search {
            query: String::new(),
            kind: ProjectKind::Mod,
            sort: FeedSort::Popular,
            mc_version: None,
            loader: None,
            for_new_instance: false,
        });
        let _ = cmd_tx.send(WorkerCmd::Search {
            query: String::new(),
            kind: ProjectKind::Modpack,
            sort: FeedSort::Popular,
            mc_version: None,
            loader: None,
            for_new_instance: true,
        });

        let show_logs_window = config.keep_logs_open;
        let applied_theme = config.theme;

        let mut app = Self {
            config,
            tab: Tab::Play,
            busy: false,
            progress: 0.0,
            status_text: "Ready".to_string(),
            logs: Vec::new(),
            show_logs_window,
            show_settings: false,
            settings_section: SettingsSection::General,
            edit_instance_id: None,
            icon_picker: None,
            icon_textures: HashMap::new(),
            preset_textures: HashMap::new(),
            applied_theme,
            active_accent,
            custom_css_buf,
            logo_tex,
            versions: Vec::new(),
            show_new_instance: false,
            show_clients_window: false,
            new_inst_mode: NewInstanceMode::Loader,
            new_inst_name: "My Instance".to_string(),
            new_inst_mc_version: "1.21.1".to_string(),
            new_inst_loader: ModLoader::Fabric,
            new_inst_loader_version: "Latest".to_string(),
            loader_versions: Vec::new(),
            loader_versions_key: String::new(),
            horizon_versions: Vec::new(),
            horizon_version_choice: String::new(),
            horizon_install_tag: "nightly".to_string(),
            horizon_versions_checked: false,
            horizon_instance_name: String::new(),
            show_snapshots: false,
            show_betas: false,
            show_alphas: false,
            show_classic: true,
            new_pack_query: String::new(),
            new_pack_results: Vec::new(),
            oneclient_versions: vec![
                "1.8.9".to_string(),
                "1.21.1".to_string(),
                "1.21.10".to_string(),
                "1.21.11".to_string(),
            ],
            oneclient_versions_loaded: false,
            oneclient_mc_version: "1.8.9".to_string(),
            news_items: Vec::new(),
            news_textures: Vec::new(),
            news_loading: true,
            mod_source: ModSource::Modrinth,
            modrinth_kind: ProjectKind::Mod,
            feed_sort: FeedSort::Popular,
            search_query: String::new(),
            filter_for_instance: false,
            search_results: Vec::new(),
            horizon_projects: Vec::new(),
            horizon_registry_loaded: false,
            horizon_registry_loading: false,
            horizon_registry_error: None,
            horizon_query: String::new(),
            horizon_kind_filter: "all".to_string(),
            horizon_visible_limit: 40,
            project_icons: HashMap::new(),
            requested_icons: HashSet::new(),
            last_mod_result: None,
            pending_device_code: None,
            running_instances: HashSet::new(),
            java_detected,
            cmd_tx,
            evt_rx,
        };
        if let Ok(screen) = std::env::var("CRAFTY_TEST_SCREEN") {
            match screen.as_str() {
                "mods" => app.tab = Tab::Modrinth,
                "mods-horizon" => {
                    app.tab = Tab::Modrinth;
                    app.mod_source = ModSource::Horizon;
                }
                "settings" => app.show_settings = true,
                "horizon" => {
                    app.show_settings = true;
                    app.settings_section = SettingsSection::Horizon;
                }
                "new" => app.show_new_instance = true,
                "new-modpack" => {
                    app.show_new_instance = true;
                    app.new_inst_mode = NewInstanceMode::Modpack;
                }
                "instance" => {
                    app.edit_instance_id = app.config.selected_instance_id.clone();
                }
                "logs" => app.show_logs_window = true,
                "news" => app.tab = Tab::News,
                "clients" => app.show_clients_window = true,
                _ => {}
            }
        }
        app
    }

    fn selected_instance(&self) -> Option<&Instance> {
        let id = self.config.selected_instance_id.as_deref()?;
        self.config.instances.iter().find(|i| i.id == id)
    }

    fn refresh_horizon_versions(&mut self) {
        self.horizon_versions_checked = true;
        self.horizon_versions =
            horizon_installed_versions(&self.config.engines.horizon_path);
        if !self.horizon_versions.contains(&self.horizon_version_choice) {
            self.horizon_version_choice = self.horizon_versions.first().cloned().unwrap_or_default();
        }
    }

    fn push_log(&mut self, msg: String) {
        self.logs.push(msg);
        if self.logs.len() > 500 {
            self.logs.remove(0);
        }
    }

    fn ensure_icon_textures(&mut self, ctx: &egui::Context) {
        let mut wanted: HashMap<String, Option<PathBuf>> = HashMap::new();
        for inst in &self.config.instances {
            if let Some(icon) = inst.icon.as_ref().filter(|s| !s.trim().is_empty()) {
                let key = format!("{}:{}", inst.id, icon);
                wanted.insert(key, Some(instance_dir(&inst.id).join(icon)));
            }
        }
        self.icon_textures.retain(|k, _| wanted.contains_key(k));
        for (key, path) in wanted {
            if self.icon_textures.contains_key(&key) {
                continue;
            }
            let texture = path.and_then(|p| {
                let bytes = std::fs::read(p).ok()?;
                let img = image::load_from_memory(&bytes).ok()?;
                let rgba = img.to_rgba8();
                let size = [rgba.width() as usize, rgba.height() as usize];
                let color = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                Some(ctx.load_texture(
                    format!("instance_icon_{key}"),
                    color,
                    egui::TextureOptions::LINEAR,
                ))
            });
            self.icon_textures.insert(key, texture);
        }
    }

    fn assign_instance_icon(&mut self, instance_id: &str, source: &std::path::Path) -> Result<(), String> {
        if !source.is_file() {
            return Err(format!("Not a file: {}", source.display()));
        }
        if !is_image_path(source) {
            return Err("Choose a PNG or JPEG image file (.png, .jpg or .jpeg).".to_string());
        }
        image::image_dimensions(source)
            .map_err(|e| format!("Could not read image {}: {e}", source.display()))?;
        let ext = source
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_else(|| "png".to_string());
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let filename = format!("icon-{stamp}.{ext}");
        let dir = instance_dir(instance_id);
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("Could not create instance folder: {e}"))?;
        let dest = dir.join(&filename);
        std::fs::copy(source, &dest)
            .map_err(|e| format!("Could not copy icon into the instance folder: {e}"))?;
        let Some(inst) = self
            .config
            .instances
            .iter_mut()
            .find(|i| i.id == instance_id)
        else {
            let _ = std::fs::remove_file(&dest);
            return Err("The target instance no longer exists.".to_string());
        };
        if let Some(old) = inst.icon.take() {
            if old != filename {
                let _ = std::fs::remove_file(dir.join(old));
            }
        }
        inst.icon = Some(filename);
        save_config(&self.config).map_err(|e| format!("Could not save config: {e}"))?;
        Ok(())
    }

    fn remove_instance_icon(&mut self, instance_id: &str) -> Result<(), String> {
        let dir = instance_dir(instance_id);
        let Some(inst) = self
            .config
            .instances
            .iter_mut()
            .find(|i| i.id == instance_id)
        else {
            return Err("The target instance no longer exists.".to_string());
        };
        if let Some(old) = inst.icon.take() {
            let _ = std::fs::remove_file(dir.join(old));
        }
        save_config(&self.config).map_err(|e| format!("Could not save config: {e}"))?;
        Ok(())
    }

    fn assign_instance_icon_preset(&mut self, instance_id: &str, preset: IconPreset) -> Result<(), String> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let filename = format!("icon-preset-{stamp}.png");
        let dir = instance_dir(instance_id);
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("Could not create instance folder: {e}"))?;
        let bytes = preset_icon_png(128, preset, self.active_accent);
        let dest = dir.join(&filename);
        std::fs::write(&dest, bytes)
            .map_err(|e| format!("Could not write preset icon: {e}"))?;
        let Some(inst) = self
            .config
            .instances
            .iter_mut()
            .find(|i| i.id == instance_id)
        else {
            let _ = std::fs::remove_file(&dest);
            return Err("The target instance no longer exists.".to_string());
        };
        if let Some(old) = inst.icon.take() {
            if old != filename {
                let _ = std::fs::remove_file(dir.join(old));
            }
        }
        inst.icon = Some(filename);
        save_config(&self.config).map_err(|e| format!("Could not save config: {e}"))?;
        Ok(())
    }

    fn ensure_preset_textures(&mut self, ctx: &egui::Context) {
        let accent = self.active_accent;
        for preset in IconPreset::all() {
            if self.preset_textures.contains_key(preset) {
                continue;
            }
            let rgba = preset_icon_rgba(64, *preset, accent);
            let color = egui::ColorImage::from_rgba_unmultiplied([64, 64], &rgba);
            let tex = ctx.load_texture(
                format!("instance_preset_{:?}_{:?}", preset, accent.to_array()),
                color,
                egui::TextureOptions::LINEAR,
            );
            self.preset_textures.insert(*preset, tex);
        }
    }

    fn ensure_project_icons(&mut self) {
        let mut urls: Vec<String> = Vec::new();
        let push_url = |raw: Option<&str>, urls: &mut Vec<String>| {
            if let Some(raw) = raw {
                let url = icon_cache_url(raw);
                if !url.is_empty() && !urls.iter().any(|existing| existing == &url) {
                    urls.push(url);
                }
            }
        };
        for hit in &self.search_results {
            push_url(hit.icon_url.as_deref(), &mut urls);
        }
        for hit in &self.new_pack_results {
            push_url(hit.icon_url.as_deref(), &mut urls);
        }
        if !self.horizon_projects.is_empty() {
            let query = self.horizon_query.as_str();
            let kind = self.horizon_kind_filter.as_str();
            let mut visible = 0usize;
            for project in &self.horizon_projects {
                if !horizon_project_matches(project, query, kind) {
                    continue;
                }
                if visible >= self.horizon_visible_limit {
                    break;
                }
                visible += 1;
                push_url(project.icon.as_deref(), &mut urls);
            }
        }
        let mut batch = Vec::new();
        for url in urls {
            if self.project_icons.contains_key(&url) || self.requested_icons.contains(&url) {
                continue;
            }
            self.requested_icons.insert(url.clone());
            batch.push(url);
            if batch.len() >= 64 {
                break;
            }
        }
        if !batch.is_empty() {
            let _ = self
                .cmd_tx
                .send(WorkerCmd::FetchProjectIcons { urls: batch });
        }
    }

    fn request_horizon_registry(&mut self) {
        if self.horizon_registry_loading {
            return;
        }
        self.horizon_registry_loading = true;
        self.horizon_registry_error = None;
        let _ = self.cmd_tx.send(WorkerCmd::LoadHorizonRegistry);
    }

    fn apply_theme_now(&mut self, ctx: &egui::Context) {
        self.applied_theme = self.config.theme;
        self.active_accent = self.config.theme.apply(ctx, Some(&self.custom_css_buf));
        self.preset_textures.clear();
        self.logo_tex = Some(ctx.load_texture(
            "crafty_logo",
            logo_color_image(self.active_accent),
            egui::TextureOptions::LINEAR,
        ));
        #[cfg(target_os = "linux")]
        {
            let accent = self.active_accent;
            std::thread::spawn(move || crate::install_linux_desktop_integration(accent));
        }
    }

    fn apply_theme_if_needed(&mut self, ctx: &egui::Context) {
        if self.applied_theme != self.config.theme {
            self.apply_theme_now(ctx);
        }
    }

    fn poll_events(&mut self, ctx: &egui::Context) {
        while let Ok(ev) = self.evt_rx.try_recv() {
            match ev {
                WorkerEvent::VersionsLoaded(vers) => {
                    if let Some(latest) = vers.iter().find(|v| v.version_type == "release") {
                        self.new_inst_mc_version = latest.id.clone();
                    }
                    self.versions = vers;
                    self.maybe_request_loader_versions();
                }
                WorkerEvent::LoaderVersionsLoaded {
                    mc_version,
                    loader,
                    versions,
                } => {
                    if self.new_inst_loader == loader && self.new_inst_mc_version == mc_version {
                        self.loader_versions = versions;
                        self.new_inst_loader_version = "Latest".to_string();
                    }
                }
                WorkerEvent::NewsLoaded(items) => {
                    self.news_items = items;
                    self.news_textures = vec![None; self.news_items.len()];
                    self.news_loading = false;
                }
                WorkerEvent::NewsImage { index, bytes } => {
                    if let Ok(img) = image::load_from_memory(&bytes) {
                        let rgba = img.to_rgba8();
                        let size = [rgba.width() as usize, rgba.height() as usize];
                        let color = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                        let tex = ctx.load_texture(
                            format!("news_{index}"),
                            color,
                            egui::TextureOptions::LINEAR,
                        );
                        if index < self.news_textures.len() {
                            self.news_textures[index] = Some(tex);
                        }
                    }
                }
                WorkerEvent::FeedResults {
                    for_new_instance,
                    hits,
                } => {
                    if for_new_instance {
                        self.new_pack_results = hits;
                    } else {
                        self.search_results = hits;
                        self.status_text =
                            format!("Showing {} Modrinth results", self.search_results.len());
                    }
                }
                WorkerEvent::InstanceCreated(inst) => {
                    self.status_text = format!("Created instance '{}'", inst.name);
                    self.config.selected_instance_id = Some(inst.id.clone());
                    self.config.instances.push(inst);
                    let _ = save_config(&self.config);
                    self.show_new_instance = false;
                    self.tab = Tab::Play;
                }
                WorkerEvent::OneClientInstalled(inst) => {
                    self.status_text = format!("Installed OneClient instance '{}'", inst.name);
                    let source = if inst.mc_version == "1.8.9" {
                        "official 1.8.9 MultiMC/Prism bundle"
                    } else {
                        "official Polyfrost Modrinth modpack"
                    };
                    self.push_log(format!(
                        "Installed OneClient for Minecraft {} as instance '{}' ({source}).",
                        inst.mc_version, inst.name
                    ));
                    self.config.selected_instance_id = Some(inst.id.clone());
                    self.config.instances.push(inst);
                    let _ = save_config(&self.config);
                    self.show_new_instance = false;
                    self.tab = Tab::Play;
                }
                WorkerEvent::OneClientVersionsLoaded(versions) => {
                    if !versions.is_empty() {
                        self.oneclient_versions = versions;
                    }
                    self.oneclient_versions_loaded = true;
                }
                WorkerEvent::HorizonRegistryLoaded(projects) => {
                    self.horizon_registry_loading = false;
                    self.horizon_registry_loaded = true;
                    self.horizon_registry_error = None;
                    self.horizon_projects = projects;
                    let count = self.horizon_projects.len();
                    if self.status_text == "Ready" || self.status_text.starts_with("Showing ") {
                        self.status_text = format!("Loaded {count} Horizon projects");
                    }
                }
                WorkerEvent::HorizonRegistryFailed(message) => {
                    self.horizon_registry_loading = false;
                    self.horizon_registry_error = Some(message);
                }
                WorkerEvent::HorizonModInstalled(message) => {
                    self.last_mod_result = Some(message.clone());
                    if let Some(first) = message.lines().find(|line| !line.trim().is_empty()) {
                        self.status_text = first.trim().to_string();
                    }
                    for line in message.lines() {
                        if !line.trim().is_empty() {
                            self.push_log(line.trim().to_string());
                        }
                    }
                }
                WorkerEvent::HorizonModActionDone(message) => {
                    self.last_mod_result = Some(message.clone());
                    if let Some(first) = message.lines().find(|line| !line.trim().is_empty()) {
                        self.status_text = first.trim().to_string();
                    }
                    for line in message.lines() {
                        if !line.trim().is_empty() {
                            self.push_log(line.trim().to_string());
                        }
                    }
                }
                WorkerEvent::ProjectIcon { url, bytes } => {
                    let texture = image::load_from_memory(&bytes)
                        .ok()
                        .map(|img| img.to_rgba8())
                        .and_then(|rgba| {
                            let size = [rgba.width() as usize, rgba.height() as usize];
                            if size[0] == 0 || size[1] == 0 {
                                return None;
                            }
                            let color =
                                egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                            Some(ctx.load_texture(
                                format!("project_icon_{url}"),
                                color,
                                egui::TextureOptions::LINEAR,
                            ))
                        });
                    self.project_icons.insert(url, texture);
                }
                WorkerEvent::EngineInstalled(engine, path) => {
                    self.config.engines.set_path(engine, path.clone());
                    let _ = save_config(&self.config);
                    self.status_text = format!("{} installed successfully.", engine.label());
                    self.push_log(format!("Installed {} at {}", engine.label(), path));
                    if engine == GameEngine::Horizon {
                        self.refresh_horizon_versions();
                    }
                }
                WorkerEvent::ModInstalled(files) => {
                    self.status_text = format!("Installed: {}", files.join(", "));
                    self.push_log(self.status_text.clone());
                }
                WorkerEvent::LaunchFinished(inst_id) => {
                    self.running_instances.remove(&inst_id);
                    if !self.status_text.starts_with("Horizon launch failed")
                        && !self.status_text.starts_with("Launch error")
                    {
                        self.status_text = "Ready".to_string();
                    }
                }
                WorkerEvent::DeviceCodeReady(dc) => {
                    self.status_text =
                        format!("Enter code {} at {}", dc.user_code, dc.verification_uri);
                    self.pending_device_code = Some(dc);
                }
                WorkerEvent::MicrosoftSignedIn(acc) => {
                    self.pending_device_code = None;
                    self.status_text = format!("Signed in as {}", acc.username);
                    self.config.ms_account = Some(acc);
                    self.config.use_microsoft = true;
                    let _ = save_config(&self.config);
                }
                WorkerEvent::Progress(p, text) => {
                    self.progress = p;
                    self.status_text = text;
                }
                WorkerEvent::Log(msg) => self.push_log(msg),
                WorkerEvent::Error(err) => {
                    self.pending_device_code = None;
                    self.status_text = err.clone();
                    self.push_log(format!("ERROR: {err}"));
                    self.show_logs_window = true;
                }
                WorkerEvent::Idle => {
                    self.busy = false;
                }
            }
        }
    }

    fn trigger_search(&mut self) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status_text = "Loading Modrinth...".to_string();
        let (mc_ver, loader) = if self.modrinth_kind == ProjectKind::Mod && self.filter_for_instance
        {
            if let Some(inst) = self.selected_instance() {
                (Some(inst.mc_version.clone()), Some(inst.loader))
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };
        let _ = self.cmd_tx.send(WorkerCmd::Search {
            query: self.search_query.clone(),
            kind: self.modrinth_kind,
            sort: self.feed_sort,
            mc_version: mc_ver,
            loader,
            for_new_instance: false,
        });
    }

    fn maybe_request_loader_versions(&mut self) {
        let loader = self.new_inst_loader;
        let mc_version = self.new_inst_mc_version.clone();
        if matches!(
            loader,
            ModLoader::Fabric | ModLoader::Quilt | ModLoader::Forge | ModLoader::NeoForge
        ) && !mc_version.trim().is_empty()
        {
            let key = format!("{:?}|{}", loader, mc_version);
            if self.loader_versions_key != key {
                self.loader_versions_key = key;
                self.loader_versions.clear();
                self.new_inst_loader_version = "Latest".to_string();
                let _ = self.cmd_tx.send(WorkerCmd::LoadLoaderVersions {
                    mc_version,
                    loader,
                });
            }
        } else if loader == ModLoader::Horizon {
            if self.loader_versions_key != "Horizon" {
                self.loader_versions_key = "Horizon".to_string();
                self.loader_versions.clear();
                self.refresh_horizon_versions();
            }
            if !self.horizon_versions.is_empty()
                && !self.horizon_versions.contains(&self.horizon_version_choice)
            {
                self.horizon_version_choice = self.horizon_versions[0].clone();
            }
        } else {
            self.loader_versions_key.clear();
            self.loader_versions.clear();
            self.new_inst_loader_version = "Latest".to_string();
        }
    }

    fn trigger_new_pack_search(&mut self) {
        let _ = self.cmd_tx.send(WorkerCmd::Search {
            query: self.new_pack_query.clone(),
            kind: ProjectKind::Modpack,
            sort: FeedSort::Popular,
            mc_version: None,
            loader: None,
            for_new_instance: true,
        });
    }

    fn launch_horizon_direct(&mut self, version: &str, game_dir: PathBuf) {
        let offline_name = horizon_offline_name(&self.config.username);
        match launch_horizon(version, &game_dir, &self.config.username) {
            Ok(mut child) => {
                let pid = child.id();
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                let shown_version = if version.trim().is_empty() {
                    "latest installed"
                } else {
                    version.trim()
                };
                self.status_text = format!(
                    "Started Horizon {shown_version} directly as offline player '{offline_name}'."
                );
                self.push_log(format!(
                    "Started Horizon {shown_version} directly (PID {pid}; offline player '{offline_name}'; game folder {}).",
                    game_dir.display()
                ));
            }
            Err(err) => {
                self.status_text = format!("Horizon launch failed: {err:#}");
                self.push_log(format!("Horizon launch failed: {err:#}"));
            }
        }
    }

    fn launch_instance(&mut self, inst: Instance) {
        if self.running_instances.contains(&inst.id) {
            return;
        }
        if inst.loader == ModLoader::Horizon {
            let installed = horizon_installed_versions(&self.config.engines.horizon_path);
            if installed.is_empty() {
                self.status_text =
                    "No Horizon version detected. Install Horizon in Settings → Horizon."
                        .to_string();
                self.push_log(self.status_text.clone());
                self.settings_section = SettingsSection::Horizon;
                self.horizon_versions_checked = false;
                self.show_settings = true;
                return;
            }
            let version = inst
                .loader_version
                .clone()
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| inst.mc_version.clone());
            let game_dir = instance_dir(&inst.id);
            let player_name = if !self.config.username.trim().is_empty() {
                self.config.username.trim().to_string()
            } else if let Some(acc) = &self.config.ms_account {
                acc.username.clone()
            } else {
                "Player".to_string()
            };
            let offline_name = horizon_offline_name(&player_name);
            self.running_instances.insert(inst.id.clone());
            self.progress = 0.1;
            self.status_text = format!(
                "Horizon instance '{}' is running directly as offline player '{}'.",
                inst.name, offline_name
            );
            self.push_log(format!(
                "Launching Horizon instance '{}' (version {version}) directly with offline username '{}'. Offline developer mode is single-player only; servers and LAN are unavailable.",
                inst.name, offline_name
            ));
            let _ = self.cmd_tx.send(WorkerCmd::LaunchHorizon {
                instance_id: inst.id.clone(),
                version,
                game_dir,
                player_name,
            });
            return;
        }
        let (auth, ms_refresh) = if self.config.use_microsoft {
            if let Some(acc) = &self.config.ms_account {
                (
                    LaunchAuth {
                        username: acc.username.clone(),
                        uuid: acc.uuid.clone(),
                        access_token: acc.mc_access_token.clone(),
                        user_type: "msa".to_string(),
                    },
                    Some((
                        self.config.ms_client_id.clone(),
                        acc.ms_refresh_token.clone(),
                    )),
                )
            } else {
                self.status_text = "Sign in with Microsoft or switch to Offline mode!".to_string();
                self.settings_section = SettingsSection::Account;
                self.show_settings = true;
                return;
            }
        } else {
            let username = if self.config.username.trim().is_empty() {
                "Player"
            } else {
                self.config.username.trim()
            };
            (LaunchAuth::offline(username), None)
        };

        self.running_instances.insert(inst.id.clone());
        self.progress = 0.05;
        self.status_text = format!("Launching {}...", inst.name);
        let ram_mb = inst.ram_mb.unwrap_or(self.config.ram_mb);
        let jvm_args = inst
            .jvm_args
            .clone()
            .unwrap_or_else(|| self.config.jvm_args.clone());
        let _ = self.cmd_tx.send(WorkerCmd::Launch {
            instance: inst,
            auth,
            ms_refresh,
            ram_mb,
            jvm_args,
            java_path: self.config.java_path.clone(),
        });
    }
}

impl eframe::App for LauncherApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.apply_theme_if_needed(ctx);
        self.poll_events(ctx);
        if self.config.keep_logs_open {
            self.show_logs_window = true;
        }
        self.ensure_icon_textures(ctx);
        self.ensure_preset_textures(ctx);
        self.ensure_project_icons();
        if self.tab == Tab::Modrinth
            && self.mod_source == ModSource::Horizon
            && !self.horizon_registry_loaded
            && !self.horizon_registry_loading
        {
            self.request_horizon_registry();
        }

        let accent = self.active_accent;

        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            ui.add_space(5.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                if let Some(tex) = &self.logo_tex {
                    ui.add(
                        egui::Image::new((tex.id(), egui::vec2(26.0, 26.0)))
                            .rounding(egui::Rounding::same(6.0)),
                    );
                }
                ui.label(RichText::new("Crafty").size(19.0).strong().color(accent));
                ui.add_space(6.0);
                if top_nav_tab(ui, "Play", self.tab == Tab::Play, accent).clicked() {
                    self.tab = Tab::Play;
                }
                if top_nav_tab(ui, "Mods", self.tab == Tab::Modrinth, accent).clicked() {
                    self.tab = Tab::Modrinth;
                }
                if top_nav_tab(ui, "News", self.tab == Tab::News, accent).clicked() {
                    self.tab = Tab::News;
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if top_action_button(ui, "Settings", self.show_settings, accent).clicked() {
                        self.show_settings = !self.show_settings;
                    }

                    let acct_label = if self.config.use_microsoft {
                        match &self.config.ms_account {
                            Some(acc) => format!("MS: {}", acc.username),
                            None => "MS: Sign In".to_string(),
                        }
                    } else {
                        format!("Offline: {}", self.config.username)
                    };
                    if top_action_button(
                        ui,
                        &acct_label,
                        self.show_settings && self.settings_section == SettingsSection::Account,
                        accent,
                    )
                    .clicked()
                    {
                        self.settings_section = SettingsSection::Account;
                        self.show_settings = true;
                    }
                });
            });
            ui.add_space(5.0);
        });

        egui::TopBottomPanel::bottom("bottom_bar").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if self.busy || !self.running_instances.is_empty() {
                    ui.add(
                        egui::ProgressBar::new(self.progress)
                            .desired_width(160.0)
                            .show_percentage(),
                    );
                }
                ui.label(&self.status_text);
                if !self.running_instances.is_empty() {
                    ui.colored_label(
                        accent,
                        format!("• {} running", self.running_instances.len()),
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = if self.show_logs_window {
                        "Close Logs Window"
                    } else {
                        "Open Logs Window"
                    };
                    if action_button(ui, label, ActionButtonKind::Secondary, accent).clicked() {
                        if self.show_logs_window && self.config.keep_logs_open {
                            self.config.keep_logs_open = false;
                            let _ = save_config(&self.config);
                        }
                        self.show_logs_window = !self.show_logs_window;
                    }
                    if self.config.keep_logs_open {
                        ui.small("Logs kept open");
                    }
                });
            });
            ui.add_space(4.0);
        });

        egui::CentralPanel::default().show(ctx, |ui| match self.tab {
            Tab::Play => self.render_play_tab(ui, accent),
            Tab::Modrinth => self.render_modrinth_tab(ui, accent),
            Tab::News => self.render_news_tab(ui, accent),
        });

        // Detached Settings Window (General + Account + Horizon + Modpacks)
        if self.show_settings {
            self.render_settings_window(ctx, accent);
        }

        // Detached New Instance Window
        if self.show_new_instance {
            self.render_new_instance_window(ctx, accent);
        }
        // Detached Clients Window
        if self.show_clients_window {
            self.render_clients_window(ctx, accent);
        }
        // Instance settings editor and icon picker
        if self.edit_instance_id.is_some() {
            self.render_instance_settings_window(ctx, accent);
        }
        if self.icon_picker.is_some() {
            self.render_icon_picker_window(ctx, accent);
        }
        // Detached Logs Window
        if self.show_logs_window {
            self.render_logs_window(ctx, accent);
        }
    }
}

impl LauncherApp {
    fn render_settings_window(&mut self, ctx: &egui::Context, accent: Color32) {
        let mut open = self.show_settings;
        let mut reapply_css = false;
        let viewport_id = egui::ViewportId::from_hash_of("crafty_settings_window");
        let builder = egui::ViewportBuilder::default()
            .with_title("Crafty — Settings")
            .with_inner_size([620.0, 580.0])
            .with_min_inner_size([480.0, 400.0]);

        ctx.show_viewport_immediate(viewport_id, builder, |ctx, _class| {
            if ctx.input(|i| i.viewport().close_requested()) {
                open = false;
            }
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.horizontal(|ui| {
                    for (section, label) in [
                        (SettingsSection::General, "General"),
                        (SettingsSection::Account, "Account"),
                        (SettingsSection::Horizon, "Horizon"),
                    ] {
                        if pill_button(ui, label, self.settings_section == section, accent)
                            .clicked()
                        {
                            self.settings_section = section;
                        }
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical().show(ui, |ui| match self.settings_section {
                    SettingsSection::General => {
                        self.render_settings_general(ui, accent, &mut reapply_css)
                    }
                    SettingsSection::Account => self.render_settings_account(ui, accent),
                    SettingsSection::Horizon => self.render_settings_horizon(ui, accent),
                });
            });
        });

        if !open {
            self.show_settings = false;
        }
        if reapply_css {
            self.apply_theme_now(ctx);
        }
    }

    fn render_settings_general(&mut self, ui: &mut egui::Ui, accent: Color32, reapply_css: &mut bool) {
        ui.heading("Memory & Java");
        ui.horizontal(|ui| {
            ui.label("RAM Allocation:");
            if hand(
                ui.add(
                    egui::Slider::new(&mut self.config.ram_mb, 512..=16384)
                        .suffix(" MB"),
                ),
            )
            .changed()
            {
                let _ = save_config(&self.config);
            }
        });

        ui.horizontal(|ui| {
            ui.label("Extra JVM Args:");
            if ui
                .add(
                    egui::TextEdit::singleline(&mut self.config.jvm_args)
                        .desired_width(300.0)
                        .hint_text("e.g. -XX:+UseG1GC"),
                )
                .changed()
            {
                let _ = save_config(&self.config);
            }
        });

        ui.horizontal(|ui| {
            ui.label("Java Path (optional):");
            if ui
                .add(
                    egui::TextEdit::singleline(&mut self.config.java_path)
                        .desired_width(280.0)
                        .hint_text("Auto-detect / Portable"),
                )
                .changed()
            {
                self.java_detected =
                    find_java(&self.config.java_path).map(|p| p.to_string_lossy().to_string());
                let _ = save_config(&self.config);
            }
        });

        match &self.java_detected {
            Some(p) => {
                ui.colored_label(accent, format!("Java: {p}"));
            }
            None => {
                ui.colored_label(
                    accent,
                    "Portable Java (Eclipse Temurin JRE) will auto-install on first launch.",
                );
            }
        }

        ui.separator();
        ui.heading("Theme & CSS");
        ui.horizontal_wrapped(|ui| {
            for theme in ThemeKind::all() {
                if pill_button(ui, theme.name(), self.config.theme == *theme, accent).clicked()
                    && self.config.theme != *theme
                {
                    self.config.theme = *theme;
                    let _ = save_config(&self.config);
                }
            }
        });

        if self.config.theme == ThemeKind::KdePlasma {
            ui.small(if kde_plasma_available() {
                "Using your KDE Plasma desktop colors from kdeglobals (accent, backgrounds, buttons and text)."
            } else {
                "No kdeglobals color scheme was found; using a Breeze-inspired fallback palette."
            });
        }

        if self.config.theme == ThemeKind::CustomCss {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if action_button(ui, "Apply CSS", ActionButtonKind::Secondary, accent).clicked() {
                    let path = theme_css_path();
                    if let Some(p) = path.parent() {
                        let _ = std::fs::create_dir_all(p);
                    }
                    let _ = std::fs::write(&path, &self.custom_css_buf);
                    *reapply_css = true;
                }
                if action_button(ui, "Reload theme.css", ActionButtonKind::Secondary, accent).clicked() {
                    if let Some(css) = load_css_file(&theme_css_path()) {
                        self.custom_css_buf = css;
                    }
                    *reapply_css = true;
                }
                if action_button(ui, "Reset Sample", ActionButtonKind::Secondary, accent).clicked() {
                    self.custom_css_buf = SAMPLE_THEME_CSS.to_string();
                    let path = theme_css_path();
                    if let Some(p) = path.parent() {
                        let _ = std::fs::create_dir_all(p);
                    }
                    let _ = std::fs::write(&path, &self.custom_css_buf);
                    *reapply_css = true;
                }
            });
            ui.add(
                egui::TextEdit::multiline(&mut self.custom_css_buf)
                    .code_editor()
                    .desired_rows(8)
                    .desired_width(f32::INFINITY),
            );
        }

        ui.separator();
        ui.heading("Logs");
        if hand(ui.checkbox(
            &mut self.config.keep_logs_open,
            "Keep the detached logs window open permanently",
        ))
        .changed()
        {
            if self.config.keep_logs_open {
                self.show_logs_window = true;
            }
            let _ = save_config(&self.config);
        }
        ui.small("The Logs Window button in the bottom bar opens a separate logs window.");

        ui.separator();
        ui.heading("Clients & Horizon");
        ui.label("Launch ClassiCube and Cinnabar from the Clients window. Horizon installation, updates and version management live in Settings → Horizon.");
        ui.horizontal(|ui| {
            if action_button(ui, "Open Clients Window", ActionButtonKind::Secondary, accent).clicked() {
                self.show_clients_window = true;
            }
            if action_button(ui, "Horizon Settings", ActionButtonKind::Secondary, accent).clicked() {
                self.settings_section = SettingsSection::Horizon;
                self.refresh_horizon_versions();
            }
        });

        ui.separator();
        ui.heading("Storage");
        ui.horizontal(|ui| {
            ui.label(format!("Data: {}", data_dir().display()));
            if action_button(ui, "Open Data Folder", ActionButtonKind::Secondary, accent).clicked() {
                let d = data_dir();
                let _ = std::fs::create_dir_all(&d);
                let _ = open::that(d);
            }
        });
    }

    fn render_settings_account(&mut self, ui: &mut egui::Ui, accent: Color32) {
        ui.heading("Account");
        ui.horizontal(|ui| {
            let mut changed = false;
            if hand(ui.radio_value(
                &mut self.config.use_microsoft,
                false,
                "Offline Mode",
            ))
            .changed()
            {
                changed = true;
            }
            if hand(ui.radio_value(
                &mut self.config.use_microsoft,
                true,
                "Microsoft Account",
            ))
            .changed()
            {
                changed = true;
            }
            if changed {
                let _ = save_config(&self.config);
            }
        });

        ui.separator();
        if !self.config.use_microsoft {
            ui.horizontal(|ui| {
                ui.label("Offline Username:");
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut self.config.username).desired_width(210.0),
                    )
                    .changed()
                {
                    let _ = save_config(&self.config);
                }
            });
        } else if let Some(acc) = self.config.ms_account.clone() {
            ui.colored_label(accent, format!("Signed in as {}", acc.username));
            ui.small(format!("UUID: {}", acc.uuid));
            ui.add_space(6.0);
            if action_button(ui, "Sign Out", ActionButtonKind::Danger, accent).clicked() {
                self.config.ms_account = None;
                let _ = save_config(&self.config);
            }
        } else if let Some(dc) = &self.pending_device_code {
            ui.label("Open this link in your browser:");
            if hand(ui.link(&dc.verification_uri)).clicked() {
                let _ = open::that(&dc.verification_uri);
            }
            ui.horizontal(|ui| {
                ui.label("Code:");
                ui.label(RichText::new(&dc.user_code).strong().size(18.0).color(accent));
                if action_button(ui, "Copy Code", ActionButtonKind::Secondary, accent).clicked() {
                    ui.ctx().copy_text(dc.user_code.clone());
                }
            });
        } else {
            if action_button_enabled(ui, "Sign in with Microsoft", ActionButtonKind::Secondary, accent, !self.busy)
                .clicked()
            {
                self.busy = true;
                self.status_text = "Starting Microsoft login...".to_string();
                let _ = self.cmd_tx.send(WorkerCmd::StartMicrosoftLogin {
                    client_id: self.config.ms_client_id.clone(),
                });
            }
            ui.small("Opens your browser for Microsoft / Xbox Live sign-in.");
        }

        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Microsoft Client ID:");
            if ui
                .add(
                    egui::TextEdit::singleline(&mut self.config.ms_client_id)
                        .desired_width(260.0)
                        .hint_text("Default Crafty Azure Client ID"),
                )
                .changed()
            {
                let _ = save_config(&self.config);
            }
        });
    }

    fn render_news_tab(&mut self, ui: &mut egui::Ui, accent: Color32) {
        let mut news_clicked: Option<String> = None;
        let mut refresh_news = false;
        ui.horizontal(|ui| {
            ui.heading("Minecraft News & Blog");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if action_button(ui, "Official Minecraft Site", ActionButtonKind::Secondary, accent).clicked() {
                    news_clicked = Some("https://www.minecraft.net/".to_string());
                }
                if action_button(ui, "Refresh News", ActionButtonKind::Secondary, accent).clicked() {
                    refresh_news = true;
                }
            });
        });
        ui.label("Latest Minecraft: Java Edition updates, drops, events, and community highlights fetched from Mojang's launcher content.");
        ui.separator();

        egui::ScrollArea::vertical()
            .id_salt("minecraft_news_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if self.news_items.is_empty() {
                    if self.news_loading {
                        ui.label("Loading the latest Minecraft news...");
                    } else {
                        ui.label("No news items available right now. Check your connection or click Refresh News.");
                    }
                } else {
                    // Featured picture of the latest news item.
                    if let Some(item) = self.news_items.first() {
                        egui::Frame::group(ui.style()).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.vertical(|ui| {
                                if let Some(tex) =
                                    self.news_textures.first().and_then(|t| t.as_ref())
                                {
                                    let src = tex.size_vec2();
                                    let aspect = if src.x > 0.0 && src.y > 0.0 {
                                        src.y / src.x
                                    } else {
                                        2.0 / 3.0
                                    };
                                    let mut width = ui.available_width().min(860.0).max(120.0);
                                    let mut height = width * aspect;
                                    if height > 440.0 {
                                        height = 440.0;
                                        width = height / aspect;
                                    }
                                    ui.add(
                                        egui::Image::new((tex.id(), egui::vec2(width, height)))
                                            .fit_to_exact_size(egui::vec2(width, height))
                                            .rounding(6.0),
                                    );
                                }
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(&item.title)
                                        .strong()
                                        .color(accent)
                                        .size(21.0),
                                );
                                ui.small(format!("{} • {}", item.date, item.category));
                                ui.label(&item.text);
                                if action_button(ui, "Read More", ActionButtonKind::Ghost, accent).clicked() {
                                    news_clicked = Some(item.link.clone());
                                }
                            });
                        });
                    }

                    ui.add_space(10.0);
                    ui.label(
                        RichText::new("Latest News")
                            .strong()
                            .color(accent)
                            .size(17.0),
                    );
                    ui.separator();

                    // Scrollable list of the remaining latest news entries.
                    for (i, item) in self.news_items.iter().enumerate().skip(1) {
                        egui::Frame::group(ui.style()).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                if let Some(tex) = self.news_textures.get(i).and_then(|t| t.as_ref()) {
                                    let src = tex.size_vec2();
                                    let src_aspect = if src.x > 0.0 && src.y > 0.0 {
                                        src.x / src.y
                                    } else {
                                        16.0 / 9.0
                                    };
                                    let box_size = egui::vec2(280.0, 158.0);
                                    let box_aspect = box_size.x / box_size.y;
                                    let fit = if src_aspect > box_aspect {
                                        egui::vec2(box_size.x, box_size.x / src_aspect)
                                    } else {
                                        egui::vec2(box_size.y * src_aspect, box_size.y)
                                    };
                                    ui.allocate_ui_with_layout(
                                        box_size,
                                        egui::Layout::centered_and_justified(egui::Direction::TopDown),
                                        |ui| {
                                            ui.add(
                                                egui::Image::new((tex.id(), fit))
                                                    .fit_to_exact_size(fit)
                                                    .rounding(4.0),
                                            );
                                        },
                                    );
                                }
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new(&item.title)
                                            .strong()
                                            .color(accent)
                                            .size(15.0),
                                    );
                                    ui.small(format!("{} • {}", item.date, item.category));
                                    let snippet: String = item.text.chars().take(240).collect();
                                    if !snippet.is_empty() {
                                        ui.label(snippet);
                                    }
                                    if action_button(ui, "Read More", ActionButtonKind::Ghost, accent).clicked() {
                                        news_clicked = Some(item.link.clone());
                                    }
                                });
                            });
                        });
                        ui.add_space(4.0);
                    }
                }
            });

        if refresh_news {
            self.news_loading = true;
            self.news_items.clear();
            self.news_textures.clear();
            let _ = self.cmd_tx.send(WorkerCmd::LoadNews);
        }
        if let Some(url) = news_clicked {
            let _ = open::that(url);
        }
    }

    fn render_play_tab(&mut self, ui: &mut egui::Ui, accent: Color32) {
        ui.horizontal(|ui| {
            ui.heading("Instances");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if action_button(ui, "+ New Instance", ActionButtonKind::Primary, accent).clicked() {
                    self.new_inst_mode = NewInstanceMode::Loader;
                    self.show_new_instance = true;
                }
            });
        });

        ui.add_space(8.0);

        let instances = self.config.instances.clone();
        if instances.is_empty() {
            ui.add_space(24.0);
            ui.label("No instances yet. Click + New Instance to create one.");
            return;
        }

        let mut to_launch: Option<Instance> = None;
        let mut to_delete: Option<String> = None;
        let mut to_edit: Option<String> = None;
        let mut selection_changed = false;

        egui::ScrollArea::horizontal().id_salt("inst_cards").show(ui, |ui| {
            ui.horizontal(|ui| {
                for inst in &instances {
                    let is_selected =
                        self.config.selected_instance_id.as_deref() == Some(&inst.id);
                    let is_running = self.running_instances.contains(&inst.id);
                    let icon_key = inst
                        .icon
                        .as_ref()
                        .map(|icon| format!("{}:{}", inst.id, icon));
                    let icon_tex = icon_key
                        .as_ref()
                        .and_then(|key| self.icon_textures.get(key))
                        .and_then(|tex| tex.as_ref());

                    let border_color = if is_selected {
                        accent
                    } else {
                        ui.visuals()
                            .widgets
                            .noninteractive
                            .bg_stroke
                            .color
                            .gamma_multiply(0.8)
                    };
                    let card_inner_width = 264.0;
                    let icon_size = egui::vec2(56.0, 56.0);
                    let icon_gap = 10.0;
                    let text_width = card_inner_width - icon_size.x - icon_gap;

                    let frame = egui::Frame::none()
                        .inner_margin(egui::Margin::same(10.0))
                        .rounding(egui::Rounding::same(10.0))
                        .stroke(egui::Stroke::new(
                            if is_selected { 2.0_f32 } else { 1.0_f32 },
                            border_color,
                        ));

                    frame.show(ui, |ui| {
                        ui.set_width(card_inner_width);
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = icon_gap;
                                if let Some(tex) = icon_tex {
                                    let src = tex.size_vec2();
                                    let scale = if src.x > 0.0 && src.y > 0.0 {
                                        (icon_size.x / src.x).min(icon_size.y / src.y)
                                    } else {
                                        1.0
                                    };
                                    let fit = (src * scale).min(icon_size);
                                    ui.allocate_ui_with_layout(
                                        icon_size,
                                        egui::Layout::centered_and_justified(
                                            egui::Direction::TopDown,
                                        ),
                                        |ui| {
                                            ui.add(
                                                egui::Image::new((tex.id(), fit))
                                                    .fit_to_exact_size(fit)
                                                    .rounding(egui::Rounding::same(8.0)),
                                            );
                                        },
                                    );
                                } else {
                                    let (rect, _) =
                                        ui.allocate_exact_size(icon_size, egui::Sense::hover());
                                    ui.painter().rect(
                                        rect,
                                        8.0,
                                        accent.gamma_multiply(0.16),
                                        egui::Stroke::new(
                                            1.0_f32,
                                            accent.gamma_multiply(0.55),
                                        ),
                                    );
                                    ui.painter().text(
                                        rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        instance_initial(&inst.name),
                                        egui::FontId::proportional(24.0),
                                        accent,
                                    );
                                }

                                ui.vertical(|ui| {
                                    ui.set_width(text_width);
                                    ui.set_max_width(text_width);
                                    let title_resp = ui.add(
                                        egui::Label::new(
                                            RichText::new(&inst.name).strong().size(15.0),
                                        )
                                        .truncate()
                                        .sense(egui::Sense::click()),
                                    );
                                    if hand(title_resp).clicked() {
                                        self.config.selected_instance_id = Some(inst.id.clone());
                                        selection_changed = true;
                                    }
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!(
                                                "{} • {}",
                                                inst.mc_version,
                                                inst.loader.display_name()
                                            ))
                                            .small(),
                                        )
                                        .truncate(),
                                    );
                                    if is_selected {
                                        ui.small(RichText::new("Selected").color(accent));
                                    }
                                    if is_running {
                                        ui.small(RichText::new("Running").strong());
                                    }
                                });
                            });

                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                let play_text = if is_running { "Running" } else { "Play" };
                                if action_button_sized(
                                    ui,
                                    play_text,
                                    ActionButtonKind::Primary,
                                    accent,
                                    !is_running,
                                    84.0,
                                )
                                .clicked()
                                {
                                    to_launch = Some(inst.clone());
                                }
                                if action_button_sized(
                                    ui,
                                    "Edit",
                                    ActionButtonKind::Secondary,
                                    accent,
                                    true,
                                    46.0,
                                )
                                .clicked()
                                {
                                    to_edit = Some(inst.id.clone());
                                }
                                if action_button_sized(
                                    ui,
                                    "Folder",
                                    ActionButtonKind::Secondary,
                                    accent,
                                    true,
                                    62.0,
                                )
                                .clicked()
                                {
                                    let dir = instance_dir(&inst.id);
                                    let _ = std::fs::create_dir_all(&dir);
                                    let _ = open::that(dir);
                                }
                                if action_button_sized(
                                    ui,
                                    "×",
                                    ActionButtonKind::Danger,
                                    accent,
                                    !is_running,
                                    30.0,
                                )
                                .on_hover_text("Delete instance")
                                .clicked()
                                {
                                    to_delete = Some(inst.id.clone());
                                }
                            });
                        });
                    });
                    ui.add_space(4.0);
                }
            });
        });

        if selection_changed {
            let _ = save_config(&self.config);
        }
        if let Some(id) = to_edit {
            self.config.selected_instance_id = Some(id.clone());
            let _ = save_config(&self.config);
            self.edit_instance_id = Some(id);
        }
        if let Some(inst) = to_launch {
            self.config.selected_instance_id = Some(inst.id.clone());
            let _ = save_config(&self.config);
            self.launch_instance(inst);
        }
        if let Some(del_id) = to_delete {
            self.config.instances.retain(|i| i.id != del_id);
            if self.config.selected_instance_id.as_deref() == Some(&del_id) {
                self.config.selected_instance_id =
                    self.config.instances.first().map(|i| i.id.clone());
            }
            if self.edit_instance_id.as_deref() == Some(&del_id) {
                self.edit_instance_id = None;
            }
            if self
                .icon_picker
                .as_ref()
                .is_some_and(|picker| picker.instance_id == del_id)
            {
                self.icon_picker = None;
            }
            let _ = save_config(&self.config);
        }

        ui.add_space(8.0);
        ui.small("Use Edit on an instance to change its name, icon, memory, JVM arguments, and mods.");
        if let Some(inst) = self.selected_instance() {
            if inst.loader == ModLoader::Horizon {
                ui.add_space(4.0);
                ui.colored_label(
                    accent,
                    "Horizon offline mode: single-player only. Multiplayer servers and LAN are unavailable; trying to join one shows Horizon's 'Failed to load world' dialog.",
                );
            }
        }
    }

    fn render_new_instance_window(&mut self, ctx: &egui::Context, accent: Color32) {
        let mut open = self.show_new_instance;
        let viewport_id = egui::ViewportId::from_hash_of("crafty_new_instance_window");
        let builder = egui::ViewportBuilder::default()
            .with_title("Crafty — New Instance")
            .with_inner_size([780.0, 640.0])
            .with_min_inner_size([600.0, 460.0]);

        ctx.show_viewport_immediate(viewport_id, builder, |ctx, _class| {
            if ctx.input(|i| i.viewport().close_requested()) {
                open = false;
            }
            egui::CentralPanel::default().show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    self.render_unified_new_instance(ui, accent);
                });
            });
        });
        if !open {
            self.show_new_instance = false;
        }
    }

    fn render_clients_window(&mut self, ctx: &egui::Context, accent: Color32) {
        let mut open = self.show_clients_window;
        let viewport_id = egui::ViewportId::from_hash_of("crafty_clients_window");
        let builder = egui::ViewportBuilder::default()
            .with_title("Crafty — Clients")
            .with_inner_size([720.0, 620.0])
            .with_min_inner_size([560.0, 440.0]);

        ctx.show_viewport_immediate(viewport_id, builder, |ctx, _class| {
            if ctx.input(|i| i.viewport().close_requested()) {
                open = false;
            }
            egui::CentralPanel::default().show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    self.render_clients_section(ui, accent);
                });
            });
        });
        self.show_clients_window = open;
    }

    fn render_unified_new_instance(&mut self, ui: &mut egui::Ui, accent: Color32) {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("New Instance").strong().size(15.0));
            ui.separator();
            if pill_button(
                ui,
                "Custom / Loader",
                self.new_inst_mode == NewInstanceMode::Loader,
                accent,
            )
            .clicked()
            {
                self.new_inst_mode = NewInstanceMode::Loader;
            }
            if pill_button(
                ui,
                "Modrinth Modpack",
                self.new_inst_mode == NewInstanceMode::Modpack,
                accent,
            )
            .clicked()
            {
                self.new_inst_mode = NewInstanceMode::Modpack;
            }
        });
        ui.separator();

        match self.new_inst_mode {
            NewInstanceMode::Loader => {
                ui.horizontal(|ui| {
                    ui.label("Name:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.new_inst_name)
                            .desired_width(240.0)
                            .hint_text("Instance name"),
                    );
                });

                if !ModLoader::all().contains(&self.new_inst_loader) {
                    self.new_inst_loader = ModLoader::Fabric;
                }
                let horizon_selected = self.new_inst_loader == ModLoader::Horizon;
                let oneclient_selected = self.new_inst_loader == ModLoader::OneClient;

                ui.horizontal_wrapped(|ui| {
                    ui.label("Loader:");
                    for loader in ModLoader::all() {
                        hand(ui.radio_value(&mut self.new_inst_loader, *loader, loader.display_name()));
                    }
                });

                if horizon_selected {
                    let horizon_versions = self.horizon_versions.clone();
                    if horizon_versions.is_empty() {
                        ui.colored_label(
                            Color32::from_rgb(235, 180, 70),
                            "No Horizon version detected. Install Horizon in Settings → Horizon.",
                        );
                        if action_button(ui, "Open Settings → Horizon", ActionButtonKind::Primary, accent).clicked() {
                            self.settings_section = SettingsSection::Horizon;
                            self.horizon_versions_checked = false;
                            self.show_settings = true;
                            self.show_new_instance = false;
                        }
                    } else {
                        ui.horizontal(|ui| {
                            ui.label("Horizon version:");
                            let selected = if self.horizon_version_choice.trim().is_empty() {
                                self.horizon_install_tag.trim().to_string()
                            } else {
                                self.horizon_version_choice.clone()
                            };
                            let combo = egui::ComboBox::from_id_salt("new_inst_horizon_ver")
                                .selected_text(if selected.is_empty() { "Select version" } else { &selected })
                                .show_ui(ui, |ui| {
                                    for tag in &horizon_versions {
                                        hand(ui.selectable_value(
                                            &mut self.horizon_version_choice,
                                            tag.clone(),
                                            tag,
                                        ));
                                    }
                                });
                            hand(combo.response);
                            if action_button(ui, "Refresh", ActionButtonKind::Secondary, accent).clicked() {
                                self.refresh_horizon_versions();
                            }
                        });
                        ui.small(format!(
                            "Runs horizon-client directly in account-free single-player mode as offline player '{}'; the Horizon launcher and Microsoft sign-in are skipped, and online/LAN play is disabled.",
                            horizon_offline_name(&self.config.username)
                        ));
                    }
                } else if oneclient_selected {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Version filters:");
                        hand(ui.checkbox(&mut self.show_snapshots, "Snapshots"));
                        hand(ui.checkbox(&mut self.show_betas, "Beta"));
                        hand(ui.checkbox(&mut self.show_alphas, "Alpha"));
                        hand(ui.checkbox(&mut self.show_classic, "Classic (c0.30)"));
                    });
                    ui.horizontal(|ui| {
                        ui.label("Minecraft:");
                        let versions = self.versions.clone();
                        let show_snap = self.show_snapshots;
                        let show_bet = self.show_betas;
                        let show_alp = self.show_alphas;
                        let show_clas = self.show_classic;
                        let combo = egui::ComboBox::from_id_salt("new_oneclient_mc_ver")
                            .selected_text(&self.oneclient_mc_version)
                            .show_ui(ui, |ui| {
                                populate_version_combo(
                                    ui,
                                    accent,
                                    &versions,
                                    show_snap,
                                    show_bet,
                                    show_alp,
                                    show_clas,
                                    &mut self.oneclient_mc_version,
                                );
                            });
                        hand(combo.response);
                        let selected = self.oneclient_mc_version.clone();
                        if selected == "1.8.9" {
                            ui.small("Official OneClient bundle (Ornithe / Fabric Loader, Java 25)");
                        } else if self.oneclient_versions.contains(&selected) {
                            ui.small("Official OneClient modpack (Fabric, Java 21)");
                        } else if self.oneclient_versions_loaded {
                            ui.colored_label(
                                Color32::from_rgb(235, 180, 70),
                                format!(
                                    "OneClient currently supports: {}",
                                    self.oneclient_versions.join(", ")
                                ),
                            );
                        } else {
                            ui.small("Loading supported OneClient versions...");
                        }
                    });
                    if self.oneclient_mc_version == "1.8.9" {
                        ui.small("Downloads the official OneClient 1.8.9 MultiMC/Prism bundle from Polyfrost and installs it as a normal Crafty instance.");
                    } else {
                        ui.small("Downloads Polyfrost's official OneClient modpack from Modrinth for the selected Minecraft version and installs it as a normal Crafty instance.");
                    }
                } else {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Version filters:");
                        hand(ui.checkbox(&mut self.show_snapshots, "Snapshots"));
                        hand(ui.checkbox(&mut self.show_betas, "Beta"));
                        hand(ui.checkbox(&mut self.show_alphas, "Alpha"));
                        hand(ui.checkbox(&mut self.show_classic, "Classic (c0.30)"));
                    });

                    ui.horizontal(|ui| {
                        ui.label("Minecraft:");
                        let versions = self.versions.clone();
                        let show_snap = self.show_snapshots;
                        let show_bet = self.show_betas;
                        let show_alp = self.show_alphas;
                        let show_clas = self.show_classic;

                        let combo = egui::ComboBox::from_id_salt("new_mc_ver")
                            .selected_text(&self.new_inst_mc_version)
                            .show_ui(ui, |ui| {
                                populate_version_combo(
                                    ui,
                                    accent,
                                    &versions,
                                    show_snap,
                                    show_bet,
                                    show_alp,
                                    show_clas,
                                    &mut self.new_inst_mc_version,
                                );
                            });
                        hand(combo.response);
                    });

                    let is_classic = is_classic_version(&self.new_inst_mc_version);
                    if is_classic {
                        egui::Frame::group(ui.style()).show(ui, |ui| {
                            ui.label("Classic version selected — create a Java instance, or launch ClassiCube:");
                            let exe = self.config.engines.path(GameEngine::ClassiCube).to_string();
                            if !exe.trim().is_empty() && std::path::Path::new(exe.trim()).is_file() {
                                if action_button(ui, "Open ClassiCube", ActionButtonKind::Secondary, accent).clicked() {
                                    match launch_engine(GameEngine::ClassiCube, &exe) {
                                        Ok(_) => self.push_log("Started ClassiCube.".to_string()),
                                        Err(err) => self.push_log(format!("ClassiCube launch failed: {err:#}")),
                                    }
                                }
                            } else if action_button_enabled(ui, "Install ClassiCube", ActionButtonKind::Secondary, accent, !self.busy).clicked() {
                                self.busy = true;
                                self.progress = 0.05;
                                self.status_text = "Installing ClassiCube...".to_string();
                                let _ = self.cmd_tx.send(WorkerCmd::InstallEngine {
                                    engine: GameEngine::ClassiCube,
                                });
                            }
                        });
                    }
                }

                if !horizon_selected {
                    ui.horizontal(|ui| {
                        ui.label("RAM Allocation:");
                        if hand(
                            ui.add(
                                egui::Slider::new(&mut self.config.ram_mb, 512..=16384)
                                    .suffix(" MB"),
                            ),
                        )
                        .changed()
                        {
                            let _ = save_config(&self.config);
                        }
                    });
                }

                self.maybe_request_loader_versions();

                if !horizon_selected
                    && !oneclient_selected
                    && matches!(
                        self.new_inst_loader,
                        ModLoader::Fabric | ModLoader::Quilt | ModLoader::Forge | ModLoader::NeoForge
                    )
                {
                    ui.horizontal(|ui| {
                        ui.label("Loader version:");
                        let versions = self.loader_versions.clone();
                        let combo = egui::ComboBox::from_id_salt("new_loader_ver")
                            .selected_text(&self.new_inst_loader_version)
                            .show_ui(ui, |ui| {
                                hand(ui.selectable_value(
                                    &mut self.new_inst_loader_version,
                                    "Latest".to_string(),
                                    "Latest (recommended)",
                                ));
                                for v in &versions {
                                    hand(ui.selectable_value(
                                        &mut self.new_inst_loader_version,
                                        v.clone(),
                                        v,
                                    ));
                                }
                            });
                        hand(combo.response);
                        if versions.is_empty() {
                            ui.small("Loading available loader versions...");
                        } else {
                            ui.small(format!(
                                "Newest {} releases compatible with Minecraft {}.",
                                versions.len(),
                                self.new_inst_mc_version
                            ));
                        }
                    });
                }

                ui.add_space(4.0);
                let horizon_ready =
                    !horizon_selected || !self.horizon_versions.is_empty();
                let oneclient_ready = !oneclient_selected
                    || self.oneclient_mc_version == "1.8.9"
                    || !self.oneclient_versions_loaded
                    || self.oneclient_versions.contains(&self.oneclient_mc_version);
                let mut create_clicked = false;
                ui.horizontal(|ui| {
                    if action_button_enabled(ui, "Create Instance", ActionButtonKind::Primary, accent, !self.busy && horizon_ready && oneclient_ready)
                    .clicked()
                    {
                        create_clicked = true;
                    }
                    if horizon_selected && !horizon_ready {
                        ui.small("Install a Horizon version in Settings → Horizon first.");
                    }
                    if oneclient_selected && !oneclient_ready {
                        ui.small("Choose a Minecraft version supported by the official OneClient modpack.");
                    }
                });
                if create_clicked {
                    if oneclient_selected {
                        let custom_name = if self.new_inst_name.trim().is_empty()
                            || self.new_inst_name.trim() == "My Instance"
                        {
                            None
                        } else {
                            Some(self.new_inst_name.trim().to_string())
                        };
                        let desired_mc_version = self.oneclient_mc_version.clone();
                        self.busy = true;
                        self.progress = 0.02;
                        self.status_text = if desired_mc_version == "1.8.9" {
                            "Downloading OneClient 1.8.9 bundle...".to_string()
                        } else {
                            format!("Downloading OneClient {desired_mc_version} modpack...")
                        };
                        let _ = self.cmd_tx.send(WorkerCmd::InstallOneClient {
                            custom_name,
                            existing_instances: self.config.instances.clone(),
                            desired_mc_version,
                        });
                        self.show_new_instance = false;
                        self.tab = Tab::Play;
                    } else if horizon_selected {
                        let selected_horizon_version = if !self.horizon_version_choice.trim().is_empty() {
                            self.horizon_version_choice.trim().to_string()
                        } else if !self.horizon_install_tag.trim().is_empty() {
                            self.horizon_install_tag.trim().to_string()
                        } else {
                            "nightly".to_string()
                        };
                        let name = if self.new_inst_name.trim().is_empty()
                            || self.new_inst_name.trim() == "My Instance"
                        {
                            format!("Horizon {selected_horizon_version}")
                        } else {
                            self.new_inst_name.trim().to_string()
                        };
                        let id = unique_instance_id(&name, &self.config.instances);
                        let inst = Instance::new(
                            id.clone(),
                            name,
                            selected_horizon_version.clone(),
                            ModLoader::Horizon,
                            Some(selected_horizon_version.clone()),
                        );
                        self.config.instances.push(inst);
                        self.config.selected_instance_id = Some(id);
                        let _ = save_config(&self.config);
                        self.show_new_instance = false;
                        self.tab = Tab::Play;
                        self.status_text = format!(
                            "Created Horizon instance for {selected_horizon_version}. Click Play to launch horizon-client directly."
                        );
                    } else {
                        let name = if self.new_inst_name.trim().is_empty() {
                            format!(
                                "{} {}",
                                self.new_inst_loader.display_name(),
                                self.new_inst_mc_version
                            )
                        } else {
                            self.new_inst_name.trim().to_string()
                        };
                        let id = unique_instance_id(&name, &self.config.instances);
                        let loader_version = if self.new_inst_loader_version == "Latest"
                            || self.new_inst_loader_version.trim().is_empty()
                        {
                            None
                        } else {
                            Some(self.new_inst_loader_version.clone())
                        };
                        let inst = Instance::new(
                            id.clone(),
                            name,
                            self.new_inst_mc_version.clone(),
                            self.new_inst_loader,
                            loader_version,
                        );
                        self.config.instances.push(inst);
                        self.config.selected_instance_id = Some(id);
                        let _ = save_config(&self.config);
                        self.show_new_instance = false;
                        self.tab = Tab::Play;
                    }
                }
            }
            NewInstanceMode::Modpack => {
                ui.horizontal(|ui| {
                    ui.label("Name:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.new_inst_name)
                            .desired_width(240.0)
                            .hint_text("Instance name (optional for modpacks)"),
                    );
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.new_pack_query)
                            .desired_width(260.0)
                            .hint_text("Search modpacks (e.g. Fabulously Optimized)..."),
                    );
                    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if action_button(ui, "Search Modpacks", ActionButtonKind::Primary, accent).clicked() || enter {
                        self.trigger_new_pack_search();
                    }
                });

                let mut install_pack_id: Option<String> = None;
                egui::ScrollArea::vertical()
                    .id_salt("new_pack_list")
                    .max_height(260.0)
                    .show(ui, |ui| {
                        if self.new_pack_results.is_empty() && self.busy {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label("Loading Modrinth modpacks...");
                            });
                        }
                        for hit in &self.new_pack_results {
                            ui.horizontal(|ui| {
                                project_thumbnail(
                                    ui,
                                    &self.project_icons,
                                    hit.icon_url.as_deref(),
                                    &hit.title,
                                    44.0,
                                    accent,
                                );
                                ui.vertical(|ui| {
                                    ui.set_max_width((ui.available_width() - 125.0).max(120.0));
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            RichText::new(&hit.title).strong().size(15.0).color(accent),
                                        );
                                        ui.label(format!(
                                            "by {} • {} downloads",
                                            hit.author,
                                            format_downloads(hit.downloads)
                                        ));
                                    });
                                    ui.label(&hit.description);
                                });
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if action_button_enabled(ui, "Install & Create", ActionButtonKind::Secondary, accent, !self.busy)
                                        .clicked()
                                        {
                                            install_pack_id = Some(hit.project_id.clone());
                                        }
                                    },
                                );
                            });
                            ui.separator();
                        }
                    });

                if let Some(pid) = install_pack_id {
                    self.busy = true;
                    self.progress = 0.05;
                    self.status_text = "Installing Modrinth modpack...".to_string();
                    let custom = if self.new_inst_name == "My Instance"
                        || self.new_inst_name.trim().is_empty()
                    {
                        None
                    } else {
                        Some(self.new_inst_name.clone())
                    };
                    let _ = self.cmd_tx.send(WorkerCmd::InstallModpack {
                        project_id: pid,
                        custom_name: custom,
                        existing_instances: self.config.instances.clone(),
                        desired_mc_version: None,
                    });
                }
            }
        }
    }

    fn render_settings_horizon(&mut self, ui: &mut egui::Ui, accent: Color32) {
        ui.heading("Horizon");
        ui.label("Crafty installs the official prebuilt Horizon game and launcher, prepares resources automatically, and launches the Rust game directly — skipping the Horizon launcher and Microsoft sign-in.");

        if !self.horizon_versions_checked {
            self.refresh_horizon_versions();
        }
        let exe = self.config.engines.path(GameEngine::Horizon).to_string();
        let launcher_installed =
            !exe.trim().is_empty() && std::path::Path::new(exe.trim()).is_file();
        let has_versions = !self.horizon_versions.is_empty();

        ui.horizontal(|ui| {
            ui.label("Launcher executable:");
            let mut path = exe.clone();
            let resp = ui.add(
                egui::TextEdit::singleline(&mut path)
                    .desired_width(320.0)
                    .hint_text("Path to horizon-launcher"),
            );
            if resp.changed() {
                self.config
                    .engines
                    .set_path(GameEngine::Horizon, path.clone());
                let _ = save_config(&self.config);
            }
            if action_button(ui, "Detect", ActionButtonKind::Secondary, accent).clicked() {
                if let Some(found) = detect_engine(GameEngine::Horizon) {
                    self.config
                        .engines
                        .set_path(GameEngine::Horizon, found.to_string_lossy().to_string());
                    let _ = save_config(&self.config);
                    self.refresh_horizon_versions();
                    self.push_log(format!(
                        "Found Horizon launcher at {}",
                        found.display()
                    ));
                } else {
                    self.push_log(
                        "Horizon launcher was not found in common install locations.".to_string(),
                    );
                }
            }
        });

        if launcher_installed {
            ui.colored_label(
                Color32::from_rgb(90, 190, 120),
                "Horizon launcher found — game resources are prepared automatically after install.",
            );
            ui.horizontal(|ui| {
                if action_button(ui, "Refresh Versions", ActionButtonKind::Secondary, accent).clicked() {
                    self.refresh_horizon_versions();
                }
                if has_versions {
                    let versions = self.horizon_versions.clone();
                    ui.label("Installed version:");
                    let combo = egui::ComboBox::from_id_salt("horizon_ver")
                        .selected_text(if self.horizon_version_choice.is_empty() {
                            "Select version"
                        } else {
                            &self.horizon_version_choice
                        })
                        .show_ui(ui, |ui| {
                            for tag in &versions {
                                hand(ui.selectable_value(
                                    &mut self.horizon_version_choice,
                                    tag.clone(),
                                    tag,
                                ));
                            }
                        });
                    hand(combo.response);
                } else {
                    ui.label("No installed Horizon game versions found.");
                }
            });
        } else {
            ui.colored_label(
                Color32::from_rgb(210, 170, 80),
                "Horizon launcher is not installed yet.",
            );
            if action_button_enabled(ui, "Install Horizon", ActionButtonKind::Secondary, accent, !self.busy).clicked() {
                self.busy = true;
                self.progress = 0.05;
                self.status_text = "Installing Horizon (launcher + game + prepare)...".to_string();
                let _ = self.cmd_tx.send(WorkerCmd::InstallEngine {
                    engine: GameEngine::Horizon,
                });
            }
        }

        ui.separator();
        ui.label(RichText::new("Install / Update Version").strong().color(accent));
        ui.horizontal(|ui| {
            ui.label("Version tag:");
            ui.add(
                egui::TextEdit::singleline(&mut self.horizon_install_tag)
                    .desired_width(150.0)
                    .hint_text("nightly or v0.2.97"),
            );
            if action_button_enabled(ui, "Install / Update", ActionButtonKind::Secondary, accent, !self.busy && launcher_installed)
            .clicked()
            {
                let tag = if self.horizon_install_tag.trim().is_empty() {
                    "nightly".to_string()
                } else {
                    self.horizon_install_tag.trim().to_string()
                };
                self.busy = true;
                self.status_text = format!("Installing Horizon {tag} and preparing...");
                let _ = self.cmd_tx.send(WorkerCmd::InstallHorizonVersion { tag });
            }
            if action_button_enabled(ui, "Launch Directly", ActionButtonKind::Primary, accent, has_versions && !self.busy)
            .clicked()
            {
                let version = if self.horizon_version_choice.trim().is_empty() {
                    self.horizon_install_tag.trim().to_string()
                } else {
                    self.horizon_version_choice.clone()
                };
                let game_dir = data_dir().join("horizon");
                self.launch_horizon_direct(&version, game_dir);
            }
        });
        if !launcher_installed {
            ui.small("Install Horizon above, or set/detect the horizon-launcher path, before installing a version.");
        }
        if !has_versions {
            ui.small("No installed Horizon versions were detected. Install a version above before creating an instance or pressing Play.");
        } else {
            ui.small(format!(
                "Direct launch runs horizon-client with --developer-single-player using Crafty's offline username '{}'. It skips Microsoft sign-in and the Horizon launcher; external servers and LAN hosting are disabled in this mode.",
                horizon_offline_name(&self.config.username)
            ));
        }

        ui.separator();
        ui.label(RichText::new("Create a Horizon Instance").strong().color(accent));
        ui.label("Creates a normal instance on the Play tab with its own Play button, using the selected Horizon version.");
        ui.horizontal(|ui| {
            ui.label("Instance name:");
            ui.add(
                egui::TextEdit::singleline(&mut self.horizon_instance_name)
                    .desired_width(240.0)
                    .hint_text("Horizon instance name (optional)"),
            );
        });
        ui.horizontal(|ui| {
            let version = if !self.horizon_version_choice.trim().is_empty() {
                self.horizon_version_choice.clone()
            } else if !self.horizon_install_tag.trim().is_empty() {
                self.horizon_install_tag.trim().to_string()
            } else {
                "nightly".to_string()
            };
            if action_button_enabled(
                ui,
                "Create Horizon Instance",
                ActionButtonKind::Primary,
                accent,
                !self.busy && has_versions,
            )
            .clicked()
            {
                let name = if self.horizon_instance_name.trim().is_empty()
                    || self.horizon_instance_name.trim() == "My Instance"
                {
                    format!("Horizon {version}")
                } else {
                    self.horizon_instance_name.trim().to_string()
                };
                let id = unique_instance_id(&name, &self.config.instances);
                let inst = Instance::new(
                    id.clone(),
                    name,
                    version.clone(),
                    ModLoader::Horizon,
                    Some(version.clone()),
                );
                self.config.instances.push(inst);
                self.config.selected_instance_id = Some(id);
                let _ = save_config(&self.config);
                self.tab = Tab::Play;
                self.status_text = format!(
                    "Created Horizon instance for {version}. Click Play to launch horizon-client directly."
                );
            }
            ui.label(format!("Selected version: {version}"));
        });
    }

    fn render_clients_section(&mut self, ui: &mut egui::Ui, accent: Color32) {
        ui.heading("Clients");
        ui.label("Launch standalone Minecraft clients directly. OneClient is available as a loader in New Instance (official 1.8.9 bundle and modern OneClient modpack versions). Horizon setup, version management and direct launch live in Settings → Horizon.");
        ui.add_space(8.0);

        let engines = [
            (GameEngine::ClassiCube, "Classic Minecraft", "Classic-compatible client with its own worlds and account handling."),
            (GameEngine::Cinnabar, "Bedrock Edition — Rust", "Cinnabar is an independent Bedrock-compatible client. It keeps its own Microsoft sign-in and data."),
        ];

        for (engine, subtitle, description) in engines {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let current = self.config.engines.path(engine).to_string();
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(engine.label()).strong().size(16.0).color(accent));
                        ui.label(RichText::new(subtitle).weak());
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if action_button(ui, "Launch", ActionButtonKind::Secondary, accent).clicked() {
                            match launch_engine(engine, &current) {
                                Ok(_) => self.push_log(format!("Started {}.", engine.label())),
                                Err(err) => {
                                    self.push_log(format!("{} launch failed: {err:#}", engine.label()))
                                }
                            }
                        }
                        if action_button_enabled(ui, "Install", ActionButtonKind::Secondary, accent, !self.busy).clicked() {
                            self.busy = true;
                            self.progress = 0.05;
                            self.status_text = format!("Installing {}...", engine.label());
                            let _ = self.cmd_tx.send(WorkerCmd::InstallEngine { engine });
                        }
                        if action_button(ui, "Detect", ActionButtonKind::Secondary, accent).clicked() {
                            if let Some(found) = detect_engine(engine) {
                                self.config.engines.set_path(engine, found.to_string_lossy().to_string());
                                let _ = save_config(&self.config);
                                self.push_log(format!("Found {} at {}", engine.label(), found.display()));
                            } else {
                                self.push_log(format!("{} was not found in common install locations.", engine.label()));
                            }
                        }
                        if action_button(ui, "Get client", ActionButtonKind::Secondary, accent).clicked() {
                            let url = match engine {
                                GameEngine::ClassiCube => "https://www.classicube.net/download/",
                                GameEngine::Horizon => "https://playhorizon.dev/",
                                GameEngine::Cinnabar => "https://github.com/cinnabar-mc/cinnabar/releases",
                            };
                            if let Err(err) = open::that(url) {
                                self.push_log(format!("Could not open {} download page: {err}", engine.label()));
                            }
                        }
                    });
                });
                ui.label(description);
                if !current.trim().is_empty() && std::path::Path::new(current.trim()).is_file() {
                    ui.colored_label(Color32::from_rgb(90, 190, 120), "Installed — executable found");
                } else {
                    ui.colored_label(Color32::from_rgb(210, 170, 80), "Not installed or executable path not set");
                }
                let mut path = current;
                ui.horizontal(|ui| {
                    ui.label("Executable");
                    let response = ui.add(egui::TextEdit::singleline(&mut path).desired_width(f32::INFINITY).hint_text("Path to the installed client executable"));
                    if response.changed() {
                        self.config.engines.set_path(engine, path.clone());
                        let _ = save_config(&self.config);
                    }
                });
            });
            ui.add_space(6.0);
        }

        ui.add_space(6.0);
        hand(ui.hyperlink_to("ClassiCube official downloads", "https://www.classicube.net/download/"));
        hand(ui.hyperlink_to("Cinnabar official releases", "https://github.com/cinnabar-mc/cinnabar/releases"));
        ui.small("Automatic client installation currently supports Linux x86_64. Crafty’s updater only updates Crafty Launcher itself.");
    }

    fn render_logs_window(&mut self, ctx: &egui::Context, accent: Color32) {
        let mut open = true;
        let viewport_id = egui::ViewportId::from_hash_of("crafty_logs_window");
        let builder = egui::ViewportBuilder::default()
            .with_title("Crafty — Logs")
            .with_inner_size([720.0, 460.0])
            .with_min_inner_size([480.0, 300.0]);

        ctx.show_viewport_immediate(viewport_id, builder, |ctx, _class| {
            if ctx.input(|i| i.viewport().close_requested()) {
                if self.config.keep_logs_open {
                    ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                } else {
                    open = false;
                }
            }
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.heading("Logs");
                    if self.config.keep_logs_open {
                        ui.small("Kept open permanently (Settings → General)");
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if action_button(ui, "Clear", ActionButtonKind::Secondary, accent).clicked() {
                            self.logs.clear();
                        }
                        if action_button(ui, "Copy", ActionButtonKind::Secondary, accent).clicked() {
                            ctx.copy_text(self.logs.join("\n"));
                        }
                    });
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        if self.logs.is_empty() {
                            ui.label("No logs yet.");
                        } else {
                            for line in &self.logs {
                                ui.monospace(line);
                            }
                        }
                    });
            });
        });
        if !open {
            self.show_logs_window = false;
        }
    }

    fn render_instance_settings_window(&mut self, ctx: &egui::Context, accent: Color32) {
        let Some(instance_id) = self.edit_instance_id.clone() else {
            return;
        };
        let Some(original) = self
            .config
            .instances
            .iter()
            .find(|i| i.id == instance_id)
            .cloned()
        else {
            self.edit_instance_id = None;
            return;
        };
        let mut inst = original.clone();
        let mut open = true;
        let installed_mods = list_installed_mods(&inst.id);
        let horizon_entries: Vec<(HorizonModEntry, bool)> = if inst.loader == ModLoader::Horizon {
            let enabled = horizon_mods::enabled_mod_ids(&instance_dir(&inst.id));
            horizon_mods::read_installed_entries(&inst.id)
                .into_iter()
                .map(|entry| {
                    let is_enabled = horizon_mods::is_entry_enabled(&entry, &enabled);
                    (entry, is_enabled)
                })
                .collect()
        } else {
            Vec::new()
        };
        let global_ram = self.config.ram_mb;
        let global_jvm = self.config.jvm_args.clone();
        let is_running = self.running_instances.contains(&inst.id);

        let mut to_toggle: Option<String> = None;
        let mut to_remove: Option<String> = None;
        let mut horizon_action: Option<(String, String, String)> = None;
        let mut rebuild_horizon = false;
        let mut pick_icon = false;
        let mut remove_icon = false;
        let mut chosen_preset: Option<IconPreset> = None;
        let mut open_folder = false;
        let mut browse_modrinth = false;
        let mut browse_horizon = false;

        let viewport_id = egui::ViewportId::from_hash_of("crafty_instance_settings_window");
        let builder = egui::ViewportBuilder::default()
            .with_title(format!("Crafty — {} Settings", inst.name))
            .with_inner_size([660.0, 640.0])
            .with_min_inner_size([500.0, 420.0]);

        ctx.show_viewport_immediate(viewport_id, builder, |ctx, _class| {
            if ctx.input(|i| i.viewport().close_requested()) {
                open = false;
            }
            egui::CentralPanel::default().show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.heading(format!("{} — Instance Settings", inst.name));
                    if is_running {
                        ui.colored_label(accent, "This instance is currently running.");
                    }

                    ui.separator();
                    ui.heading("Icon");
                    ui.horizontal(|ui| {
                        let (rect, _) = ui.allocate_exact_size(
                            egui::vec2(72.0, 72.0),
                            egui::Sense::hover(),
                        );
                        let rounding = egui::Rounding::same(12.0);
                        let tex = inst
                            .icon
                            .as_ref()
                            .and_then(|icon| self.icon_textures.get(&format!("{}:{}", inst.id, icon)))
                            .and_then(|t| t.as_ref());
                        if let Some(tex) = tex {
                            let uv = egui::Rect::from_min_max(
                                egui::pos2(0.0, 0.0),
                                egui::pos2(1.0, 1.0),
                            );
                            ui.painter().image(tex.id(), rect, uv, Color32::WHITE);
                            ui.painter().rect_stroke(
                                rect,
                                rounding,
                                egui::Stroke::new(1.0_f32, accent.gamma_multiply(0.35)),
                            );
                        } else {
                            ui.painter().rect(
                                rect,
                                rounding,
                                accent.gamma_multiply(0.16),
                                egui::Stroke::new(1.0_f32, accent.gamma_multiply(0.55)),
                            );
                            ui.painter().text(
                                rect.center(),
                                egui::Align2::CENTER_CENTER,
                                instance_initial(&inst.name),
                                egui::FontId::proportional(30.0),
                                accent,
                            );
                        }
                        ui.add_space(4.0);
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                if action_button(ui, "Change Icon...", ActionButtonKind::Secondary, accent).clicked() {
                                    pick_icon = true;
                                }
                                if inst.icon.is_some() && action_button(ui, "Remove Icon", ActionButtonKind::Danger, accent).clicked() {
                                    remove_icon = true;
                                }
                            });
                            ui.small("Pick a built-in icon below or choose a PNG/JPEG image in the picker.");
                        });
                    });
                    ui.add_space(4.0);
                    ui.label(RichText::new("Built-in default icons").strong());
                    if let Some(preset) = preset_choice_row(ui, &self.preset_textures, accent) {
                        chosen_preset = Some(preset);
                    }

                    ui.separator();
                    ui.heading("Instance");
                    ui.horizontal(|ui| {
                        ui.label("Name:");
                        ui.add(
                            egui::TextEdit::singleline(&mut inst.name)
                                .desired_width(320.0),
                        );
                    });
                    ui.label(format!(
                        "Minecraft {} • {}",
                        inst.mc_version,
                        inst.loader.display_name()
                    ));
                    if let Some(version) = inst.loader_version.as_ref().filter(|v| !v.trim().is_empty()) {
                        ui.small(format!("Loader version: {version}"));
                    }
                    if inst.loader == ModLoader::Horizon {
                        ui.small(format!(
                            "Horizon launches horizon-client directly in offline single-player mode as '{}'. Multiplayer servers and LAN are unavailable in this mode; joining a server shows Horizon's 'Failed to load world: Offline developer session: single-player only.' dialog.",
                            horizon_offline_name(&self.config.username)
                        ));
                    }
                    if inst.loader == ModLoader::OneClient {
                        if inst.mc_version == "1.8.9" {
                            ui.small("Official OneClient 1.8.9 bundle (Ornithe / Fabric launch profile).");
                        } else {
                            ui.small(format!(
                                "Official OneClient modpack (Minecraft {}, Fabric launch profile).",
                                inst.mc_version
                            ));
                        }
                    }

                    ui.separator();
                    ui.heading("Memory & Java");
                    let mut custom_ram = inst.ram_mb.is_some();
                    if hand(
                        ui.checkbox(
                            &mut custom_ram,
                            "Override global RAM allocation for this instance",
                        ),
                    )
                    .changed()
                    {
                        inst.ram_mb = if custom_ram { Some(global_ram) } else { None };
                    }
                    if let Some(ram) = inst.ram_mb.as_mut() {
                        ui.horizontal(|ui| {
                            ui.label("RAM Allocation:");
                            hand(ui.add(
                                egui::Slider::new(ram, 512..=16384).suffix(" MB"),
                            ));
                        });
                    } else {
                        ui.small(format!("Using global setting: {global_ram} MB"));
                    }

                    let mut custom_jvm = inst.jvm_args.is_some();
                    if hand(
                        ui.checkbox(
                            &mut custom_jvm,
                            "Override global JVM arguments for this instance",
                        ),
                    )
                    .changed()
                    {
                        inst.jvm_args = if custom_jvm {
                            Some(global_jvm.clone())
                        } else {
                            None
                        };
                    }
                    if let Some(args) = inst.jvm_args.as_mut() {
                        ui.add(
                            egui::TextEdit::singleline(args)
                                .desired_width(f32::INFINITY)
                                .hint_text("e.g. -XX:+UseG1GC"),
                        );
                    } else if !global_jvm.trim().is_empty() {
                        ui.small(format!("Using global arguments: {}", global_jvm));
                    }

                    ui.separator();
                    if inst.loader == ModLoader::Horizon {
                        ui.horizontal_wrapped(|ui| {
                            ui.heading(format!("Installed Horizon Content ({})", horizon_entries.len()));
                            if action_button(ui, "+ Browse Horizon Mods", ActionButtonKind::Secondary, accent).clicked() {
                                browse_horizon = true;
                            }
                            if action_button(ui, "+ Browse Modrinth", ActionButtonKind::Secondary, accent).clicked() {
                                browse_modrinth = true;
                            }
                            if action_button(ui, "Rebuild Horizon Version", ActionButtonKind::Secondary, accent).clicked() {
                                rebuild_horizon = true;
                            }
                        });
                        ui.small("Installed with Horizon's verified mod installer. Modrinth projects can be ported through Horizon's compatibility layer. Native mods rebuild the playable version automatically after changes; use Rebuild after a manual edit.");
                        if let Some(built) = crate::engines::horizon_native_version(&instance_dir(&inst.id)) {
                            ui.small(format!("Active native build: {built}"));
                        } else {
                            ui.small("Active build: base Horizon version (no enabled native mods).");
                        }
                        egui::ScrollArea::vertical()
                            .id_salt("instance_horizon_mods_list")
                            .max_height(220.0)
                            .show(ui, |ui| {
                                if horizon_entries.is_empty() {
                                    ui.label("No Horizon mods or content installed in this instance yet.");
                                } else {
                                    for (entry, is_enabled) in &horizon_entries {
                                        ui.horizontal(|ui| {
                                            ui.label(RichText::new(entry.display_title()).strong());
                                            if !entry.version.trim().is_empty() {
                                                ui.small(format!("v{}", entry.version));
                                            }
                                            ui.small(entry.kind_label());
                                            if !*is_enabled {
                                                ui.colored_label(Color32::GRAY, "Disabled");
                                            }
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if action_button(ui, "Remove", ActionButtonKind::Danger, accent).clicked() {
                                                        horizon_action = Some((
                                                            "remove".to_string(),
                                                            entry.cli_id().to_string(),
                                                            entry.display_title().to_string(),
                                                        ));
                                                    }
                                                    if entry.can_toggle() {
                                                        let (action, label) = if *is_enabled {
                                                            ("disable", "Disable")
                                                        } else {
                                                            ("enable", "Enable")
                                                        };
                                                        if action_button(ui, label, ActionButtonKind::Secondary, accent).clicked() {
                                                            horizon_action = Some((
                                                                action.to_string(),
                                                                entry.cli_id().to_string(),
                                                                entry.display_title().to_string(),
                                                            ));
                                                        }
                                                    }
                                                },
                                            );
                                        });
                                    }
                                }
                            });
                    } else {
                        ui.horizontal(|ui| {
                            ui.heading(format!("Installed Mods ({})", installed_mods.len()));
                            if inst.loader.supports_mods() {
                                if action_button(ui, "+ Browse Modrinth", ActionButtonKind::Secondary, accent).clicked() {
                                    browse_modrinth = true;
                                }
                            } else {
                                ui.small("Vanilla instance — switch to a modded loader for mods.");
                            }
                        });

                        egui::ScrollArea::vertical()
                            .id_salt("instance_mods_list")
                            .max_height(220.0)
                            .show(ui, |ui| {
                                if installed_mods.is_empty() {
                                    ui.label("No mods installed in this instance yet.");
                                } else {
                                    for mod_file in &installed_mods {
                                        let is_disabled = mod_file.ends_with(".disabled");
                                        ui.horizontal(|ui| {
                                            if is_disabled {
                                                ui.colored_label(Color32::GRAY, mod_file);
                                            } else {
                                                ui.label(mod_file);
                                            }
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if action_button(ui, "Remove", ActionButtonKind::Danger, accent).clicked() {
                                                        to_remove = Some(mod_file.clone());
                                                    }
                                                    let toggle_lbl = if is_disabled {
                                                        "Enable"
                                                    } else {
                                                        "Disable"
                                                    };
                                                    if action_button(ui, toggle_lbl, ActionButtonKind::Secondary, accent).clicked() {
                                                        to_toggle = Some(mod_file.clone());
                                                    }
                                                },
                                            );
                                        });
                                    }
                                }
                            });
                    }

                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label("Instance folder:");
                        ui.monospace(instance_dir(&inst.id).display().to_string());
                        if action_button(ui, "Open Folder", ActionButtonKind::Secondary, accent).clicked() {
                            open_folder = true;
                        }
                    });
                    ui.small("Changes are saved automatically.");
                });
            });
        });

        if !open {
            self.edit_instance_id = None;
        }

        if inst != original {
            if let Some(slot) = self.config.instances.iter_mut().find(|i| i.id == inst.id) {
                *slot = inst.clone();
                let _ = save_config(&self.config);
            }
        }
        if let Some(file) = to_toggle {
            let _ = toggle_mod(&inst.id, &file);
        }
        if let Some(file) = to_remove {
            let _ = remove_mod(&inst.id, &file);
        }
        if let Some((action, id, title)) = horizon_action {
            self.busy = true;
            self.progress = 0.4;
            self.status_text = format!("Updating {title} in Horizon...");
            let _ = self.cmd_tx.send(WorkerCmd::HorizonModAction {
                instance_id: inst.id.clone(),
                action,
                id,
                title,
            });
        }
        if rebuild_horizon {
            self.busy = true;
            self.progress = 0.5;
            self.status_text = "Rebuilding Horizon native version...".to_string();
            let _ = self.cmd_tx.send(WorkerCmd::RebuildHorizonVersion {
                instance_id: inst.id.clone(),
                title: inst.name.clone(),
            });
        }
        if let Some(preset) = chosen_preset {
            if let Err(err) = self.assign_instance_icon_preset(&inst.id, preset) {
                self.push_log(err);
            }
        }
        if remove_icon {
            if let Err(err) = self.remove_instance_icon(&inst.id) {
                self.push_log(err);
            }
        }
        if pick_icon && open {
            self.icon_picker = Some(IconPickerState {
                instance_id: inst.id.clone(),
                dir: default_icon_dir(),
                manual_path: String::new(),
                error: String::new(),
            });
        }
        if open_folder {
            let dir = instance_dir(&inst.id);
            let _ = std::fs::create_dir_all(&dir);
            let _ = open::that(dir);
        }
        if browse_modrinth && open {
            self.config.selected_instance_id = Some(inst.id.clone());
            let _ = save_config(&self.config);
            self.modrinth_kind = ProjectKind::Mod;
            self.mod_source = ModSource::Modrinth;
            self.tab = Tab::Modrinth;
            self.filter_for_instance = inst.loader != ModLoader::Horizon;
            self.edit_instance_id = None;
            self.trigger_search();
        }
        if browse_horizon && open {
            self.config.selected_instance_id = Some(inst.id.clone());
            let _ = save_config(&self.config);
            self.mod_source = ModSource::Horizon;
            self.tab = Tab::Modrinth;
            self.edit_instance_id = None;
            if !self.horizon_registry_loaded && !self.horizon_registry_loading {
                self.request_horizon_registry();
            }
        }
    }

    fn render_icon_picker_window(&mut self, ctx: &egui::Context, accent: Color32) {
        let Some(mut picker) = self.icon_picker.take() else {
            return;
        };
        if !self
            .config
            .instances
            .iter()
            .any(|i| i.id == picker.instance_id)
        {
            self.icon_picker = None;
            return;
        }
        let mut open = true;
        let mut chosen_dir: Option<PathBuf> = None;
        let mut chosen_image: Option<PathBuf> = None;
        let mut manual_submit: Option<PathBuf> = None;
        let mut chosen_preset: Option<IconPreset> = None;
        let mut remove_request = false;
        let mut close_request = false;

        let viewport_id = egui::ViewportId::from_hash_of("crafty_icon_picker_window");
        let builder = egui::ViewportBuilder::default()
            .with_title("Crafty — Choose Instance Icon")
            .with_inner_size([680.0, 600.0])
            .with_min_inner_size([500.0, 420.0]);

        ctx.show_viewport_immediate(viewport_id, builder, |ctx, _class| {
            if ctx.input(|i| i.viewport().close_requested()) {
                open = false;
            }
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.heading("Choose Instance Icon");
                ui.label(RichText::new("Built-in default icons").strong().color(accent));
                if let Some(preset) = preset_choice_row(ui, &self.preset_textures, accent) {
                    chosen_preset = Some(preset);
                }
                ui.separator();
                ui.label("Or pick a PNG or JPEG image from this folder or enter an image path. The image is copied into the instance folder.");
                ui.horizontal(|ui| {
                    if action_button(ui, "Up", ActionButtonKind::Secondary, accent).clicked() {
                        if let Some(parent) = picker.dir.parent() {
                            chosen_dir = Some(parent.to_path_buf());
                        }
                    }
                    if action_button(ui, "Home", ActionButtonKind::Secondary, accent).clicked() {
                        chosen_dir = Some(default_icon_dir());
                    }
                    ui.monospace(picker.dir.display().to_string());
                });
                ui.horizontal(|ui| {
                    ui.label("Image path:");
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut picker.manual_path)
                            .desired_width(f32::INFINITY)
                            .hint_text("/path/to/icon.png"),
                    );
                    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if action_button(ui, "Use Path", ActionButtonKind::Secondary, accent).clicked() || enter {
                        let trimmed = picker.manual_path.trim();
                        if !trimmed.is_empty() {
                            manual_submit = Some(PathBuf::from(trimmed));
                        }
                    }
                });
                if !picker.error.is_empty() {
                    ui.colored_label(Color32::from_rgb(235, 90, 90), &picker.error);
                }
                ui.separator();

                let mut dirs: Vec<(String, PathBuf)> = Vec::new();
                let mut images: Vec<(String, PathBuf)> = Vec::new();
                if let Ok(entries) = std::fs::read_dir(&picker.dir) {
                    for entry in entries.flatten() {
                        let path = entry.path();
                        let name = entry.file_name().to_string_lossy().to_string();
                        if name.starts_with('.') {
                            continue;
                        }
                        if path.is_dir() {
                            dirs.push((name, path));
                        } else if is_image_path(&path) {
                            images.push((name, path));
                        }
                    }
                } else {
                    ui.colored_label(
                        Color32::from_rgb(235, 90, 90),
                        format!("Could not read folder: {}", picker.dir.display()),
                    );
                }
                dirs.sort_by(|a, b| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()));
                images.sort_by(|a, b| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()));

                egui::ScrollArea::vertical()
                    .id_salt("icon_picker_list")
                    .max_height(190.0)
                    .show(ui, |ui| {
                        for (name, path) in &dirs {
                            if action_button(
                                ui,
                                &format!("📁 {name}"),
                                ActionButtonKind::Secondary,
                                accent,
                            )
                            .clicked()
                            {
                                chosen_dir = Some(path.clone());
                            }
                        }
                        if !dirs.is_empty() && !images.is_empty() {
                            ui.separator();
                        }
                        for (name, path) in &images {
                            if action_button(
                                ui,
                                &format!("🖼 {name}"),
                                ActionButtonKind::Secondary,
                                accent,
                            )
                            .clicked()
                            {
                                chosen_image = Some(path.clone());
                            }
                        }
                    });

                ui.separator();
                ui.horizontal(|ui| {
                    if action_button(ui, "Remove Current Icon", ActionButtonKind::Danger, accent).clicked() {
                        remove_request = true;
                    }
                    if action_button(ui, "Cancel", ActionButtonKind::Secondary, accent).clicked() {
                        close_request = true;
                    }
                });
            });
        });

        if !open || close_request {
            self.icon_picker = None;
            return;
        }
        if let Some(dir) = chosen_dir {
            picker.dir = dir;
            picker.error.clear();
        }
        if let Some(preset) = chosen_preset {
            match self.assign_instance_icon_preset(&picker.instance_id, preset) {
                Ok(()) => {
                    self.icon_picker = None;
                    return;
                }
                Err(err) => picker.error = err,
            }
        }
        if remove_request {
            if let Err(err) = self.remove_instance_icon(&picker.instance_id) {
                picker.error = err;
            } else {
                self.icon_picker = None;
                return;
            }
        }
        if let Some(path) = chosen_image {
            match self.assign_instance_icon(&picker.instance_id, &path) {
                Ok(()) => {
                    self.icon_picker = None;
                    return;
                }
                Err(err) => picker.error = err,
            }
        }
        if let Some(path) = manual_submit {
            if path.is_dir() {
                picker.dir = path;
                picker.error.clear();
                picker.manual_path.clear();
            } else {
                match self.assign_instance_icon(&picker.instance_id, &path) {
                    Ok(()) => {
                        self.icon_picker = None;
                        return;
                    }
                    Err(err) => picker.error = err,
                }
            }
        }
        self.icon_picker = Some(picker);
    }

    fn render_modrinth_tab(&mut self, ui: &mut egui::Ui, accent: Color32) {
        ui.horizontal_wrapped(|ui| {
            ui.heading("Mods");
            ui.separator();
            if pill_button(
                ui,
                "Modrinth",
                self.mod_source == ModSource::Modrinth,
                accent,
            )
            .clicked()
                && self.mod_source != ModSource::Modrinth
            {
                self.mod_source = ModSource::Modrinth;
            }
            if pill_button(
                ui,
                "Horizon Registry",
                self.mod_source == ModSource::Horizon,
                accent,
            )
            .clicked()
                && self.mod_source != ModSource::Horizon
            {
                self.mod_source = ModSource::Horizon;
                if !self.horizon_registry_loaded && !self.horizon_registry_loading {
                    self.request_horizon_registry();
                }
            }
            ui.separator();
            match self.mod_source {
                ModSource::Modrinth => {
                    ui.small("Community mods and modpacks from Modrinth");
                }
                ModSource::Horizon => {
                    ui.small("Official Horizon mod registry");
                    ui.hyperlink_to(
                        "Browse playhorizon.dev/mods",
                        crate::horizon_mods::HORIZON_REGISTRY_PAGE,
                    );
                }
            }
        });
        ui.add_space(4.0);

        let selected_inst = self.selected_instance().cloned();
        match self.mod_source {
            ModSource::Modrinth => {
                ui.horizontal_wrapped(|ui| {
                    if pill_button(
                        ui,
                        "Mods",
                        self.modrinth_kind == ProjectKind::Mod,
                        accent,
                    )
                    .clicked()
                        && self.modrinth_kind != ProjectKind::Mod
                    {
                        self.modrinth_kind = ProjectKind::Mod;
                        self.trigger_search();
                    }
                    if pill_button(
                        ui,
                        "Modpacks",
                        self.modrinth_kind == ProjectKind::Modpack,
                        accent,
                    )
                    .clicked()
                        && self.modrinth_kind != ProjectKind::Modpack
                    {
                        self.modrinth_kind = ProjectKind::Modpack;
                        self.trigger_search();
                    }
                    ui.separator();
                    for sort in [FeedSort::Popular, FeedSort::Updated, FeedSort::Newest] {
                        if pill_button(ui, sort.label(), self.feed_sort == sort, accent).clicked()
                            && self.feed_sort != sort
                        {
                            self.feed_sort = sort;
                            self.trigger_search();
                        }
                    }
                });

                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.search_query)
                            .desired_width(300.0)
                            .hint_text("Search Modrinth (leave empty for feed)..."),
                    );
                    let enter =
                        resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if action_button_enabled(ui, "Search / Refresh", ActionButtonKind::Primary, accent, !self.busy)
                    .clicked()
                        || enter
                    {
                        self.trigger_search();
                    }

                    if self.modrinth_kind == ProjectKind::Mod {
                        let horizon_target = selected_inst
                            .as_ref()
                            .is_some_and(|inst| inst.loader == ModLoader::Horizon);
                        if horizon_target {
                            ui.small("Horizon target: search is not filtered by loader; installs are ported by Horizon.");
                        } else if hand(
                            ui.checkbox(&mut self.filter_for_instance, "Match selected instance"),
                        )
                        .changed()
                        {
                            self.trigger_search();
                        }
                    }
                });

                if self.modrinth_kind == ProjectKind::Mod {
                    if let Some(inst) = &selected_inst {
                        ui.label(format!(
                            "Target instance: {} ({} - {})",
                            inst.name,
                            inst.mc_version,
                            inst.loader.display_name()
                        ));
                        if inst.loader == ModLoader::Horizon {
                            ui.small("Installing a Modrinth mod on a Horizon instance uses Horizon's verified compatibility installer and reports its verdict.");
                        }
                    } else {
                        ui.colored_label(
                            Color32::from_rgb(235, 180, 70),
                            "Create or select an instance in the Play tab first to install mods.",
                        );
                    }
                } else {
                    ui.label("Installing a modpack will automatically create a new instance.");
                }
            }
            ModSource::Horizon => {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Type:");
                    for (value, label) in [
                        ("all", "All"),
                        ("mod", "Mods"),
                        ("native-mod", "Native mods"),
                        ("shader", "Shaders"),
                        ("resourcepack", "Resource packs"),
                        ("modpack", "Modpacks"),
                        ("datapack", "Data packs"),
                    ] {
                        if pill_button(
                            ui,
                            label,
                            self.horizon_kind_filter == value,
                            accent,
                        )
                        .clicked()
                            && self.horizon_kind_filter != value
                        {
                            self.horizon_kind_filter = value.to_string();
                            self.horizon_visible_limit = 40;
                        }
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.horizon_query)
                            .desired_width(300.0)
                            .hint_text("Search the Horizon mod registry..."),
                    );
                    if resp.changed() {
                        self.horizon_visible_limit = 40;
                    }
                    let refresh = action_button_enabled(ui, "Refresh Registry", ActionButtonKind::Secondary, accent, !self.horizon_registry_loading)
                    .clicked();
                    if refresh {
                        self.horizon_visible_limit = 40;
                        self.request_horizon_registry();
                    }
                    if self.horizon_registry_loading {
                        ui.spinner();
                        ui.small("Loading...");
                    }
                });

                let horizon_target = selected_inst
                    .as_ref()
                    .is_some_and(|inst| inst.loader == ModLoader::Horizon);
                if let Some(inst) = &selected_inst {
                    ui.label(format!(
                        "Target instance: {} ({} - {})",
                        inst.name,
                        inst.mc_version,
                        inst.loader.display_name()
                    ));
                    if !horizon_target {
                        ui.colored_label(
                            Color32::from_rgb(235, 180, 70),
                            "Horizon Registry content installs into Horizon instances. Select one on the Play tab or create one in New Instance → Horizon.",
                        );
                    }
                } else {
                    ui.colored_label(
                        Color32::from_rgb(235, 180, 70),
                        "Select a Horizon instance on the Play tab to install Horizon Registry content. You can still browse the registry.",
                    );
                }
                if let Some(err) = &self.horizon_registry_error {
                    ui.colored_label(
                        Color32::from_rgb(235, 90, 90),
                        format!("Registry error: {err}"),
                    );
                }
            }
        }

        if let Some(message) = &self.last_mod_result {
            ui.add_space(4.0);
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.label(RichText::new("Last install result").strong().color(accent));
                for line in message.lines() {
                    ui.monospace(line);
                }
            });
        }

        ui.separator();

        let mut install_mod_id: Option<String> = None;
        let mut install_pack_id: Option<String> = None;
        let mut install_horizon: Option<(String, String, String)> = None;
        let mut show_more_horizon = false;

        match self.mod_source {
            ModSource::Modrinth => {
                egui::ScrollArea::vertical()
                    .id_salt("modrinth_results")
                    .show(ui, |ui| {
                        if self.search_results.is_empty() {
                            if self.busy {
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    ui.label("Loading Modrinth results...");
                                });
                            } else {
                                ui.label("No Modrinth results yet. Search above to load projects.");
                            }
                        }
                        for hit in &self.search_results {
                            egui::Frame::group(ui.style()).show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    project_thumbnail(
                                        ui,
                                        &self.project_icons,
                                        hit.icon_url.as_deref(),
                                        &hit.title,
                                        56.0,
                                        accent,
                                    );
                                    ui.vertical(|ui| {
                                        ui.set_max_width((ui.available_width() - 105.0).max(120.0));
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(
                                                RichText::new(&hit.title)
                                                    .strong()
                                                    .size(15.0)
                                                    .color(accent),
                                            );
                                            ui.label(format!("by {}", hit.author));
                                            ui.label(format!(
                                                "• {} downloads",
                                                format_downloads(hit.downloads)
                                            ));
                                        });
                                        if !hit.categories.is_empty() {
                                            ui.horizontal_wrapped(|ui| {
                                                for cat in hit.categories.iter().take(4) {
                                                    ui.small(format!("[{cat}]"));
                                                }
                                            });
                                        }
                                        ui.label(&hit.description);
                                    });
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            let target_is_horizon = selected_inst
                                                .as_ref()
                                                .is_some_and(|inst| {
                                                    inst.loader == ModLoader::Horizon
                                                });
                                            let can_install = !self.busy
                                                && (self.modrinth_kind == ProjectKind::Modpack
                                                    || selected_inst.is_some());
                                            if action_button_enabled(ui, "Install", ActionButtonKind::Secondary, accent, can_install)
                                            .clicked()
                                            {
                                                match self.modrinth_kind {
                                                    ProjectKind::Mod => {
                                                        if target_is_horizon {
                                                            let project = if !hit
                                                                .slug
                                                                .trim()
                                                                .is_empty()
                                                            {
                                                                hit.slug.clone()
                                                            } else {
                                                                hit.project_id.clone()
                                                            };
                                                            install_horizon = Some((
                                                                project,
                                                                "modrinth".to_string(),
                                                                hit.title.clone(),
                                                            ));
                                                        } else {
                                                            install_mod_id =
                                                                Some(hit.project_id.clone());
                                                        }
                                                    }
                                                    ProjectKind::Modpack => {
                                                        install_pack_id =
                                                            Some(hit.project_id.clone())
                                                    }
                                                }
                                            }
                                        },
                                    );
                                });
                            });
                            ui.add_space(4.0);
                        }
                    });
            }
            ModSource::Horizon => {
                let query = self.horizon_query.clone();
                let kind_filter = self.horizon_kind_filter.clone();
                let limit = self.horizon_visible_limit;
                let total = self
                    .horizon_projects
                    .iter()
                    .filter(|project| {
                        horizon_project_matches(project, &query, &kind_filter)
                    })
                    .count();
                let is_horizon_target = selected_inst
                    .as_ref()
                    .is_some_and(|inst| inst.loader == ModLoader::Horizon);

                if self.horizon_registry_loaded {
                    ui.small(format!(
                        "{total} matching project(s) in the Horizon registry (showing up to {limit})"
                    ));
                } else if self.horizon_registry_loading {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Loading Horizon registry...");
                    });
                } else if !self.horizon_registry_error.is_some() {
                    ui.small("Horizon registry has not been loaded yet.");
                }

                egui::ScrollArea::vertical()
                    .id_salt("horizon_registry_results")
                    .show(ui, |ui| {
                        if self.horizon_projects.is_empty()
                            && !self.horizon_registry_loading
                        {
                            ui.label(
                                "No Horizon projects loaded yet. Use Refresh Registry to load them.",
                            );
                        }
                        for project in self
                            .horizon_projects
                            .iter()
                            .filter(|project| {
                                horizon_project_matches(project, &query, &kind_filter)
                            })
                            .take(limit)
                        {
                            egui::Frame::group(ui.style()).show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    project_thumbnail(
                                        ui,
                                        &self.project_icons,
                                        project.icon.as_deref(),
                                        &project.name,
                                        56.0,
                                        accent,
                                    );
                                    ui.vertical(|ui| {
                                        ui.set_max_width((ui.available_width() - 115.0).max(120.0));
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(
                                                RichText::new(&project.name)
                                                    .strong()
                                                    .size(15.0)
                                                    .color(accent),
                                            );
                                            ui.small(project.kind_label());
                                            if let Some(version) = project.latest_version() {
                                                if !version.version.trim().is_empty() {
                                                    ui.small(format!("v{}", version.version));
                                                }
                                                if !version.game.trim().is_empty() {
                                                    ui.small(format!("MC {}", version.game));
                                                }
                                            }
                                            ui.small(format!(
                                                "{} downloads",
                                                format_downloads(project.downloads)
                                            ));
                                        });
                                        if !project.summary.trim().is_empty() {
                                            ui.label(&project.summary);
                                        }
                                        ui.small(format!("by {}", project.author_label()));
                                    });
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            let resp = action_button_enabled(
                                                ui,
                                                "Install",
                                                ActionButtonKind::Primary,
                                                accent,
                                                !self.busy && is_horizon_target,
                                            );
                                            let resp = if !is_horizon_target {
                                                resp.on_disabled_hover_text(
                                                    "Select a Horizon instance in Play to install.",
                                                )
                                            } else {
                                                resp
                                            };
                                            if resp.clicked() {
                                                install_horizon = Some((
                                                    project.id.clone(),
                                                    "horizon".to_string(),
                                                    project.name.clone(),
                                                ));
                                            }
                                        },
                                    );
                                });
                            });
                            ui.add_space(4.0);
                        }
                        if total > limit {
                            if action_button(
                                ui,
                                &format!("Show more ({} remaining)", total - limit),
                                ActionButtonKind::Secondary,
                                accent,
                            )
                            .clicked()
                            {
                                show_more_horizon = true;
                            }
                        }
                        if total == 0 && self.horizon_registry_loaded {
                            ui.label("No Horizon projects match your search/filter.");
                        }
                    });
            }
        }

        if show_more_horizon {
            self.horizon_visible_limit += 60;
        }
        if let Some((project, source, title)) = install_horizon {
            if let Some(inst) = selected_inst {
                if inst.loader == ModLoader::Horizon {
                    self.busy = true;
                    self.progress = 0.2;
                    self.last_mod_result = None;
                    self.status_text = format!("Installing {title} with Horizon...");
                    let _ = self.cmd_tx.send(WorkerCmd::InstallHorizonMod {
                        project,
                        source,
                        instance_id: inst.id,
                        title,
                    });
                }
            }
        } else if let Some(pid) = install_mod_id {
            if let Some(inst) = selected_inst {
                self.busy = true;
                self.progress = 0.3;
                self.last_mod_result = None;
                self.status_text = "Installing mod from Modrinth...".to_string();
                let _ = self.cmd_tx.send(WorkerCmd::InstallMod {
                    project_id: pid,
                    instance: inst,
                });
            }
        } else if let Some(pid) = install_pack_id {
            self.busy = true;
            self.progress = 0.05;
            self.last_mod_result = None;
            self.status_text = "Installing modpack from Modrinth...".to_string();
            let _ = self.cmd_tx.send(WorkerCmd::InstallModpack {
                project_id: pid,
                custom_name: None,
                existing_instances: self.config.instances.clone(),
                desired_mc_version: None,
            });
        }
    }
}

fn is_classic_version(id: &str) -> bool {
    id.starts_with("c0.") || id.starts_with("c1.")
}

fn format_downloads(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}
