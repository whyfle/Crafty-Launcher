use eframe::egui::{self, Color32, Rounding, Stroke, Visuals};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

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
            ThemeKind::CustomCss,
        ]
    }

    pub fn name(&self) -> &'static str {
        match self {
            ThemeKind::CraftyDark => "Crafty Dark",
            ThemeKind::Midnight => "Midnight",
            ThemeKind::Mocha => "Mocha",
            ThemeKind::Light => "Light",
            ThemeKind::CustomCss => "Custom CSS",
        }
    }

    pub fn accent(&self) -> Color32 {
        match self {
            ThemeKind::CraftyDark => Color32::from_rgb(38, 186, 115),
            ThemeKind::Midnight => Color32::from_rgb(76, 148, 255),
            ThemeKind::Mocha => Color32::from_rgb(235, 160, 82),
            ThemeKind::Light => Color32::from_rgb(28, 150, 92),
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

        let mut visuals = match self {
            ThemeKind::Light => Visuals::light(),
            _ => Visuals::dark(),
        };

        let accent = self.accent();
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
                visuals.widgets.active.bg_fill = accent;
            }
            ThemeKind::Midnight => {
                visuals.panel_fill = Color32::from_rgb(13, 17, 28);
                visuals.window_fill = Color32::from_rgb(18, 24, 38);
                visuals.extreme_bg_color = Color32::from_rgb(9, 12, 20);
                visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(22, 29, 46);
                visuals.widgets.inactive.bg_fill = Color32::from_rgb(30, 40, 62);
                visuals.widgets.hovered.bg_fill = Color32::from_rgb(42, 56, 86);
                visuals.widgets.active.bg_fill = accent;
            }
            ThemeKind::Mocha => {
                visuals.panel_fill = Color32::from_rgb(28, 24, 22);
                visuals.window_fill = Color32::from_rgb(36, 31, 28);
                visuals.extreme_bg_color = Color32::from_rgb(20, 17, 15);
                visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(40, 34, 31);
                visuals.widgets.inactive.bg_fill = Color32::from_rgb(54, 46, 42);
                visuals.widgets.hovered.bg_fill = Color32::from_rgb(70, 60, 54);
                visuals.widgets.active.bg_fill = accent;
            }
            ThemeKind::Light => {
                visuals.panel_fill = Color32::from_rgb(245, 247, 250);
                visuals.window_fill = Color32::from_rgb(255, 255, 255);
                visuals.extreme_bg_color = Color32::from_rgb(232, 236, 242);
                visuals.widgets.active.bg_fill = accent;
            }
            ThemeKind::CustomCss => {}
        }

        ctx.set_visuals(visuals);
        accent
    }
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
    visuals.selection.bg_fill = accent;
    visuals.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.active.bg_fill = accent;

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
