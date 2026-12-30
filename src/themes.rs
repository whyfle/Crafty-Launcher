use eframe::egui::{self, Color32, Rounding, Stroke, Visuals};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const SAMPLE_THEME_CSS: &str = r#"/* Crafty Custom CSS Theme
 * Edit this file and click "Reload CSS" in Settings!
 * Supports :root variables, body, button, button:hover, .card, .accent
 */
:root {
  --bg: #12131a;
  --surface: #191b24;
  --panel: #202330;
  --extreme-bg: #0c0d12;
  --accent: #a855f7;
  --text: #f1f5f9;
  --button: #2a2e3f;
  --button-hover: #383e54;
  --border: #3a3f54;
  --border-radius: 8px;
}
"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeKind {
    CraftyDark,
    Midnight,
    Mocha,
    Light,
    KdePlasma,
    CustomCss,
}

impl Default for ThemeKind {
    fn default() -> Self {
        Self::CraftyDark
    }
}

impl ThemeKind {
    pub fn all() -> &'static [ThemeKind] {
        &[
            ThemeKind::CraftyDark,
            ThemeKind::Midnight,
            ThemeKind::Mocha,
            ThemeKind::Light,
            ThemeKind::KdePlasma,
            ThemeKind::CustomCss,
        ]
    }

    pub fn name(&self) -> &'static str {
        match self {
            ThemeKind::CraftyDark => "Crafty Dark",
            ThemeKind::Midnight => "Midnight",
            ThemeKind::Mocha => "Mocha",
            ThemeKind::Light => "Light",
            ThemeKind::KdePlasma => "KDE Plasma",
            ThemeKind::CustomCss => "Custom CSS",
        }
    }

    pub fn accent(&self) -> Color32 {
        match self {
            ThemeKind::CraftyDark => Color32::from_rgb(38, 186, 115),
            ThemeKind::Midnight => Color32::from_rgb(76, 148, 255),
            ThemeKind::Mocha => Color32::from_rgb(235, 160, 82),
            ThemeKind::Light => Color32::from_rgb(28, 150, 92),
            ThemeKind::KdePlasma => load_kde_plasma_colors()
                .map(|colors| colors.accent)
                .unwrap_or_else(|| KdePlasmaColors::fallback().accent),
            ThemeKind::CustomCss => Color32::from_rgb(168, 85, 247),
        }
    }

    pub fn apply(&self, ctx: &egui::Context, css_text: Option<&str>) -> Color32 {
        if *self == ThemeKind::CustomCss {
            if let Some(css) = css_text {
                let parsed = parse_css_theme(css);
                return apply_parsed_css(ctx, &parsed);
            }
        }

        let kde = if *self == ThemeKind::KdePlasma {
            Some(load_kde_plasma_colors().unwrap_or_else(KdePlasmaColors::fallback))
        } else {
            None
        };
        let accent = kde.map(|colors| colors.accent).unwrap_or_else(|| self.accent());
        let mut visuals = match self {
            ThemeKind::Light => Visuals::light(),
            ThemeKind::KdePlasma if kde.is_some_and(|colors| colors.is_light()) => Visuals::light(),
            _ => Visuals::dark(),
        };

        visuals.selection.bg_fill = accent;
        visuals.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);

        match self {
            ThemeKind::CraftyDark => {
                visuals.panel_fill = Color32::from_rgb(20, 23, 27);
                visuals.window_fill = Color32::from_rgb(26, 30, 36);
                visuals.extreme_bg_color = Color32::from_rgb(14, 16, 19);
                visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(28, 32, 38);
                visuals.widgets.inactive.bg_fill = Color32::from_rgb(38, 43, 52);
                visuals.widgets.hovered.bg_fill = Color32::from_rgb(48, 56, 68);
                visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(224, 230, 238));
                visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(240, 244, 250));
                visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(214, 222, 232));
            }
            ThemeKind::Midnight => {
                visuals.panel_fill = Color32::from_rgb(13, 17, 28);
                visuals.window_fill = Color32::from_rgb(18, 24, 38);
                visuals.extreme_bg_color = Color32::from_rgb(9, 12, 20);
                visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(22, 29, 46);
                visuals.widgets.inactive.bg_fill = Color32::from_rgb(30, 40, 62);
                visuals.widgets.hovered.bg_fill = Color32::from_rgb(42, 56, 86);
                visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(224, 232, 246));
                visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(240, 246, 255));
                visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(214, 224, 240));
            }
            ThemeKind::Mocha => {
                visuals.panel_fill = Color32::from_rgb(28, 24, 22);
                visuals.window_fill = Color32::from_rgb(36, 31, 28);
                visuals.extreme_bg_color = Color32::from_rgb(20, 17, 15);
                visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(40, 34, 31);
                visuals.widgets.inactive.bg_fill = Color32::from_rgb(54, 46, 42);
                visuals.widgets.hovered.bg_fill = Color32::from_rgb(70, 60, 54);
                visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(240, 230, 222));
                visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(250, 242, 236));
                visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(232, 220, 210));
            }
            ThemeKind::Light => {
                visuals.panel_fill = Color32::from_rgb(245, 247, 250);
                visuals.window_fill = Color32::from_rgb(255, 255, 255);
                visuals.extreme_bg_color = Color32::from_rgb(232, 236, 242);
                visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(238, 242, 247);
                visuals.widgets.inactive.bg_fill = Color32::from_rgb(226, 232, 240);
                visuals.widgets.hovered.bg_fill = Color32::from_rgb(214, 224, 238);
                visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(26, 32, 44));
                visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(16, 20, 28));
                visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(34, 40, 52));
            }
            ThemeKind::KdePlasma => {
                let colors = kde.unwrap_or_else(KdePlasmaColors::fallback);
                let border = mix_color(colors.window_bg, colors.window_fg, 0.22);
                let hover = mix_color(colors.button_bg, colors.accent, 0.18);
                visuals.override_text_color = Some(colors.window_fg);
                visuals.hyperlink_color = colors.accent;
                visuals.panel_fill = colors.window_bg;
                visuals.window_fill = colors.window_bg;
                visuals.extreme_bg_color = colors.view_bg;
                visuals.faint_bg_color = colors.button_alt;
                visuals.window_stroke = Stroke::new(1.0_f32, border);
                visuals.widgets.noninteractive.bg_fill = colors.window_bg;
                visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, border);
                visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, colors.window_fg);
                visuals.widgets.inactive.bg_fill = colors.button_bg;
                visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, colors.button_fg);
                visuals.widgets.hovered.bg_fill = hover;
                visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, colors.window_fg);
                visuals.widgets.active.bg_fill = colors.accent;
                visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, colors.selection_fg);
                visuals.selection.bg_fill = colors.accent;
                visuals.selection.stroke = Stroke::new(1.0_f32, colors.selection_fg);
            }
            ThemeKind::CustomCss => {}
        }

        // Use a hand pointer for all clickable widgets. Keep active/pressed
        // surfaces as a readable accent tint rather than raw accent, because
        // egui derives `strong_text_color()` from `widgets.active.fg_stroke`.
        // Raw bright accents previously produced dark `.strong()` text on
        // dark cards (KDE Breeze purple, Crafty green, Light green, etc.).
        visuals.interact_cursor = Some(egui::CursorIcon::PointingHand);

        let base_text = visuals
            .override_text_color
            .unwrap_or(visuals.widgets.noninteractive.fg_stroke.color);
        let active_bg = active_tint_bg(visuals.widgets.inactive.bg_fill, accent, base_text);
        visuals.widgets.active.bg_fill = active_bg;
        visuals.widgets.active.weak_bg_fill = active_bg;
        // `strong_text_color()` reads this value, so it must always be the
        // theme's main text color, never a color derived from the accent.
        visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, base_text);
        visuals.widgets.active.bg_stroke =
            Stroke::new(1.0_f32, mix_color(active_bg, accent, 0.65));
        visuals.widgets.hovered.bg_stroke =
            Stroke::new(1.0_f32, mix_color(visuals.widgets.hovered.bg_fill, accent, 0.55));
        visuals.widgets.inactive.bg_stroke = Stroke::new(
            1.0_f32,
            mix_color(visuals.widgets.inactive.bg_fill, base_text, 0.16),
        );
        let selected_text = readable_text_color(accent);
        visuals.selection.stroke = Stroke::new(1.0_f32, selected_text);

        ctx.set_visuals(visuals);
        accent
    }
}

#[derive(Debug, Clone, Copy)]
struct KdePlasmaColors {
    window_bg: Color32,
    window_fg: Color32,
    view_bg: Color32,
    button_bg: Color32,
    button_alt: Color32,
    button_fg: Color32,
    selection_fg: Color32,
    accent: Color32,
}

impl KdePlasmaColors {
    fn fallback() -> Self {
        Self {
            window_bg: Color32::from_rgb(49, 54, 59),
            window_fg: Color32::from_rgb(252, 252, 252),
            view_bg: Color32::from_rgb(35, 38, 41),
            button_bg: Color32::from_rgb(53, 59, 64),
            button_alt: Color32::from_rgb(61, 68, 74),
            button_fg: Color32::from_rgb(252, 252, 252),
            selection_fg: Color32::from_rgb(252, 252, 252),
            accent: Color32::from_rgb(61, 174, 233),
        }
    }

    fn is_light(self) -> bool {
        let luminance = 0.2126 * self.window_bg.r() as f32
            + 0.7152 * self.window_bg.g() as f32
            + 0.0722 * self.window_bg.b() as f32;
        luminance > 150.0
    }
}

/// Pick a readable text/foreground color for the given background color.
pub fn readable_text_color(bg: Color32) -> Color32 {
    fn channel_linear(v: u8) -> f32 {
        let c = v as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }
    let lum = 0.2126 * channel_linear(bg.r())
        + 0.7152 * channel_linear(bg.g())
        + 0.0722 * channel_linear(bg.b());
    let white_contrast = 1.05 / (lum + 0.05);
    let black_contrast = (lum + 0.05) / 0.05;
    if white_contrast >= black_contrast {
        Color32::from_rgb(250, 250, 252)
    } else {
        Color32::from_rgb(18, 20, 26)
    }
}

/// Mix a small accent tint into a surface while keeping the theme's main text
/// readable on top. Used for pressed/active widget surfaces.
fn active_tint_bg(base_bg: Color32, accent: Color32, text: Color32) -> Color32 {
    for t in [0.20_f32, 0.14, 0.09, 0.05, 0.0] {
        let candidate = mix_color(base_bg, accent, t);
        if contrast_ratio(candidate, text) >= 4.5 {
            return candidate;
        }
    }
    base_bg
}

/// WCAG relative contrast ratio between two opaque colors.
pub fn contrast_ratio(a: Color32, b: Color32) -> f32 {
    fn channel_linear(v: u8) -> f32 {
        let c = v as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }
    let lum = |c: Color32| {
        0.2126 * channel_linear(c.r())
            + 0.7152 * channel_linear(c.g())
            + 0.0722 * channel_linear(c.b())
    };
    let la = lum(a);
    let lb = lum(b);
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

fn mix_color(a: Color32, b: Color32, t: f32) -> Color32 {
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

fn kde_config_path() -> Option<PathBuf> {
    if let Some(config_home) = std::env::var_os("XDG_CONFIG_HOME") {
        if !config_home.is_empty() {
            return Some(PathBuf::from(config_home).join("kdeglobals"));
        }
    }
    let home = std::env::var_os("HOME")?;
    (!home.is_empty()).then(|| PathBuf::from(home).join(".config/kdeglobals"))
}

fn parse_kde_color(raw: &str) -> Option<Color32> {
    let trimmed = raw.trim();
    if trimmed.contains(',') {
        let components: Vec<u8> = trimmed
            .split(',')
            .map(str::trim)
            .filter_map(|part| part.parse::<u8>().ok())
            .collect();
        if components.len() >= 3 {
            return Some(Color32::from_rgb(
                components[0],
                components[1],
                components[2],
            ));
        }
    }
    parse_css_color(trimmed)
}

fn parse_kde_globals(text: &str) -> HashMap<(String, String), String> {
    let mut values = HashMap::new();
    let mut section = String::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')) {
            section = name.trim().to_ascii_lowercase();
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            if !section.is_empty() {
                values.insert(
                    (section.clone(), key.trim().to_ascii_lowercase()),
                    value.trim().to_string(),
                );
            }
        }
    }
    values
}

fn load_kde_plasma_colors() -> Option<KdePlasmaColors> {
    let text = fs::read_to_string(kde_config_path()?).ok()?;
    let values = parse_kde_globals(&text);
    let get = |section: &str, key: &str| {
        values
            .get(&(section.to_string(), key.to_string()))
            .and_then(|value| parse_kde_color(value))
    };

    let fallback = KdePlasmaColors::fallback();
    let window_bg = get("colors:window", "backgroundnormal")?;
    let window_fg = get("colors:window", "foregroundnormal").unwrap_or(fallback.window_fg);
    let view_bg = get("colors:view", "backgroundnormal").unwrap_or(window_bg);
    let button_bg = get("colors:button", "backgroundnormal")
        .unwrap_or_else(|| mix_color(window_bg, window_fg, 0.08));
    let button_alt = get("colors:button", "backgroundalternate")
        .unwrap_or_else(|| mix_color(button_bg, window_fg, 0.08));
    let button_fg = get("colors:button", "foregroundnormal").unwrap_or(window_fg);
    let accent = get("colors:selection", "backgroundnormal")
        .or_else(|| get("colors:window", "decorationfocus"))
        .unwrap_or(fallback.accent);
    let selection_fg = get("colors:selection", "foregroundnormal").unwrap_or(Color32::WHITE);

    Some(KdePlasmaColors {
        window_bg,
        window_fg,
        view_bg,
        button_bg,
        button_alt,
        button_fg,
        selection_fg,
        accent,
    })
}

/// Whether a readable KDE Plasma `kdeglobals` color scheme is available.
pub fn kde_plasma_available() -> bool {
    load_kde_plasma_colors().is_some()
}

#[derive(Debug, Default)]
pub struct ParsedCssTheme {
    pub bg: Option<Color32>,
    pub surface: Option<Color32>,
    pub panel: Option<Color32>,
    pub extreme_bg: Option<Color32>,
    pub accent: Option<Color32>,
    pub text: Option<Color32>,
    pub button: Option<Color32>,
    pub button_hover: Option<Color32>,
    pub border: Option<Color32>,
    pub border_radius: Option<f32>,
    pub light_mode: bool,
}

fn strip_css_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        if let Some(end) = rest[start + 2..].find("*/") {
            rest = &rest[start + 2 + end + 2..];
        } else {
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out
}

pub fn parse_css_color(raw: &str) -> Option<Color32> {
    let s = raw.trim().to_ascii_lowercase();
    if let Some(hex) = s.strip_prefix('#') {
        let bytes = hex.as_bytes();
        match bytes.len() {
            3 => {
                let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
                let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
                let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
                return Some(Color32::from_rgb(r, g, b));
            }
            6 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                return Some(Color32::from_rgb(r, g, b));
            }
            8 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
                return Some(Color32::from_rgba_unmultiplied(r, g, b, a));
            }
            _ => return None,
        }
    }

    if let Some(inner) = s.strip_prefix("rgb(").and_then(|v| v.strip_suffix(')')) {
        let nums: Vec<u8> = inner
            .split(',')
            .filter_map(|p| p.trim().parse::<u8>().ok())
            .collect();
        if nums.len() == 3 {
            return Some(Color32::from_rgb(nums[0], nums[1], nums[2]));
        }
    }

    if let Some(inner) = s.strip_prefix("rgba(").and_then(|v| v.strip_suffix(')')) {
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        if parts.len() == 4 {
            let r = parts[0].parse::<u8>().ok()?;
            let g = parts[1].parse::<u8>().ok()?;
            let b = parts[2].parse::<u8>().ok()?;
            let a_f = parts[3].parse::<f32>().ok()?;
            let a = if a_f <= 1.0 {
                (a_f * 255.0).round() as u8
            } else {
                a_f as u8
            };
            return Some(Color32::from_rgba_unmultiplied(r, g, b, a));
        }
    }

    None
}

fn parse_px(raw: &str) -> Option<f32> {
    raw.trim()
        .trim_end_matches("px")
        .trim()
        .parse::<f32>()
        .ok()
}

pub fn parse_css_theme(css: &str) -> ParsedCssTheme {
    let clean = strip_css_comments(css);
    let mut theme = ParsedCssTheme::default();
    let mut vars: HashMap<String, String> = HashMap::new();

    // First pass: collect CSS custom properties (--var: val)
    for block in clean.split('}') {
        let Some((selector_raw, body)) = block.split_once('{') else {
            continue;
        };
        let selector = selector_raw.trim().to_ascii_lowercase();
        for decl in body.split(';') {
            let Some((prop_raw, val_raw)) = decl.split_once(':') else {
                continue;
            };
            let prop = prop_raw.trim().to_ascii_lowercase();
            let val = val_raw.trim().to_string();
            if prop.starts_with("--") {
                vars.insert(prop.clone(), val.clone());
            }

            let resolved = if let Some(inner) = val.strip_prefix("var(").and_then(|s| s.strip_suffix(')')) {
                vars.get(&inner.trim().to_ascii_lowercase())
                    .cloned()
                    .unwrap_or(val)
            } else {
                val
            };

            match prop.as_str() {
                "--bg" | "--background" => theme.bg = parse_css_color(&resolved),
                "--surface" | "--window-bg" => theme.surface = parse_css_color(&resolved),
                "--panel" | "--card" => theme.panel = parse_css_color(&resolved),
                "--extreme-bg" => theme.extreme_bg = parse_css_color(&resolved),
                "--accent" | "--primary" => theme.accent = parse_css_color(&resolved),
                "--text" | "--fg" => theme.text = parse_css_color(&resolved),
                "--button" | "--button-bg" => theme.button = parse_css_color(&resolved),
                "--button-hover" => theme.button_hover = parse_css_color(&resolved),
                "--border" => theme.border = parse_css_color(&resolved),
                "--border-radius" | "--radius" => theme.border_radius = parse_px(&resolved),
                "--color-scheme" if resolved.eq_ignore_ascii_case("light") => {
                    theme.light_mode = true
                }
                "background" | "background-color" => {
                    if selector.contains("body") {
                        theme.bg = parse_css_color(&resolved);
                    } else if selector.contains("button:hover") {
                        theme.button_hover = parse_css_color(&resolved);
                    } else if selector.contains("button") {
                        theme.button = parse_css_color(&resolved);
                    } else if selector.contains(".card") || selector.contains(".panel") {
                        theme.panel = parse_css_color(&resolved);
                    } else if selector.contains(".window") {
                        theme.surface = parse_css_color(&resolved);
                    }
                }
                "color" => {
                    if selector.contains(".accent") {
                        theme.accent = parse_css_color(&resolved);
                    } else if selector.contains("body") {
                        theme.text = parse_css_color(&resolved);
                    }
                }
                "border-color" => {
                    theme.border = parse_css_color(&resolved);
                }
                "border-radius" => {
                    theme.border_radius = parse_px(&resolved);
                }
                _ => {}
            }
        }
    }

    theme
}

fn apply_parsed_css(ctx: &egui::Context, parsed: &ParsedCssTheme) -> Color32 {
    let mut visuals = if parsed.light_mode {
        Visuals::light()
    } else {
        Visuals::dark()
    };

    let accent = parsed.accent.unwrap_or_else(|| ThemeKind::CustomCss.accent());
    let selected_text = readable_text_color(accent);
    visuals.selection.bg_fill = accent;
    visuals.selection.stroke = Stroke::new(1.0_f32, selected_text);
    visuals.interact_cursor = Some(egui::CursorIcon::PointingHand);

    if let Some(c) = parsed.bg {
        visuals.panel_fill = c;
    }
    if let Some(c) = parsed.surface {
        visuals.window_fill = c;
    }
    if let Some(c) = parsed.extreme_bg {
        visuals.extreme_bg_color = c;
    }
    if let Some(c) = parsed.panel {
        visuals.widgets.noninteractive.bg_fill = c;
    }
    if let Some(c) = parsed.button {
        visuals.widgets.inactive.bg_fill = c;
    }
    if let Some(c) = parsed.button_hover {
        visuals.widgets.hovered.bg_fill = c;
    }
    if let Some(c) = parsed.text {
        visuals.override_text_color = Some(c);
    }
    if let Some(c) = parsed.border {
        visuals.widgets.noninteractive.bg_stroke.color = c;
        visuals.window_stroke.color = c;
    }
    if let Some(r) = parsed.border_radius {
        let rounding = Rounding::same(r.clamp(0.0, 24.0));
        visuals.window_rounding = rounding;
        visuals.widgets.noninteractive.rounding = rounding;
        visuals.widgets.inactive.rounding = rounding;
        visuals.widgets.hovered.rounding = rounding;
        visuals.widgets.active.rounding = rounding;
    }

    let base_text = visuals
        .override_text_color
        .unwrap_or(visuals.widgets.noninteractive.fg_stroke.color);
    let active_bg = active_tint_bg(visuals.widgets.inactive.bg_fill, accent, base_text);
    visuals.widgets.active.bg_fill = active_bg;
    visuals.widgets.active.weak_bg_fill = active_bg;
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, base_text);
    visuals.widgets.active.bg_stroke =
        Stroke::new(1.0_f32, mix_color(active_bg, accent, 0.65));

    ctx.set_visuals(visuals);
    accent
}

pub fn load_css_file(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_css_colors() {
        assert_eq!(parse_css_color("#ff00aa"), Some(Color32::from_rgb(255, 0, 170)));
        assert_eq!(parse_kde_color("49,54,59"), Some(Color32::from_rgb(49, 54, 59)));
        assert_eq!(parse_css_color("#0f8"), Some(Color32::from_rgb(0, 255, 136)));
        assert_eq!(
            parse_css_color("rgb(12, 34, 56)"),
            Some(Color32::from_rgb(12, 34, 56))
        );
    }

    #[test]
    fn test_parse_css_theme_vars() {
        let css = r#"
            :root {
                --bg: #101010;
                --accent: #00ff88;
                --border-radius: 10px;
            }
            button { background-color: #222222; }
        "#;
        let parsed = parse_css_theme(css);
        assert_eq!(parsed.bg, Some(Color32::from_rgb(16, 16, 16)));
        assert_eq!(parsed.accent, Some(Color32::from_rgb(0, 255, 136)));
        assert_eq!(parsed.button, Some(Color32::from_rgb(34, 34, 34)));
        assert_eq!(parsed.border_radius, Some(10.0));
    }
}
