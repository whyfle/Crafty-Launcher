use eframe::egui::{self, Color32};

/// Generates a crisp 128x128 RGBA Crafty logo (isometric emerald-and-obsidian voxel cube on a rounded dark tile).
pub fn generate_logo_rgba(size: usize, accent: Color32) -> Vec<u8> {
    let mut buf = vec![0u8; size * size * 4];
    let s = size as f32;
    let cx = s * 0.5;
    let cy = s * 0.5;

    let r_bg = s * 0.46;
    let corner_r = s * 0.18;

    let top_col = accent;
    let left_col = Color32::from_rgb(
        (accent.r() as f32 * 0.62) as u8,
        (accent.g() as f32 * 0.62) as u8,
        (accent.b() as f32 * 0.62) as u8,
    );
    let right_col = Color32::from_rgb(
        (accent.r() as f32 * 0.40) as u8,
        (accent.g() as f32 * 0.40) as u8,
        (accent.b() as f32 * 0.40) as u8,
    );

    // Isometric cube vertices around center (cx, cy)
    let rad = s * 0.31;
    let dx = rad * 0.866_025_4; // cos(30 deg)
    let dy = rad * 0.5; // sin(30 deg)

    let p_center = (cx, cy);
    let p_top = (cx, cy - rad);
    let p_top_right = (cx + dx, cy - dy);
    let p_bot_right = (cx + dx, cy + dy);
    let p_bot = (cx, cy + rad);
    let p_bot_left = (cx - dx, cy + dy);
    let p_top_left = (cx - dx, cy - dy);

    for y in 0..size {
        for x in 0..size {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;

            // Rounded-rect SDF for background tile
            let qx = (px - cx).abs() - (r_bg - corner_r);
            let qy = (py - cy).abs() - (r_bg - corner_r);
            let dist = (qx.max(0.0).hypot(qy.max(0.0))) + qx.max(qy).min(0.0) - corner_r;

            if dist > 1.0 {
                continue;
            }
            let bg_alpha = (1.0 - dist.clamp(0.0, 1.0)).clamp(0.0, 1.0);

            // Subtle radial glow in background
            let d_center = ((px - cx).hypot(py - cy) / (s * 0.5)).clamp(0.0, 1.0);
            let glow = (1.0 - d_center).powf(2.2) * 0.22;
            let mut col = Color32::from_rgb(
                (22.0 + accent.r() as f32 * glow).min(255.0) as u8,
                (26.0 + accent.g() as f32 * glow).min(255.0) as u8,
                (34.0 + accent.b() as f32 * glow).min(255.0) as u8,
            );

            // Check isometric faces
            if point_in_quad((px, py), p_top, p_top_right, p_center, p_top_left) {
                // Top face with subtle highlight gradient
                let t = ((cy - py) / rad).clamp(0.0, 1.0) * 0.18;
                col = lerp_color(top_col, Color32::WHITE, t);
            } else if point_in_quad((px, py), p_top_left, p_center, p_bot, p_bot_left) {
                col = left_col;
            } else if point_in_quad((px, py), p_center, p_top_right, p_bot_right, p_bot) {
                col = right_col;
            }

            // Crisp inner edge highlight along top-to-center seams
            let edge_d = dist_to_segment((px, py), p_center, p_top_left)
                .min(dist_to_segment((px, py), p_center, p_top_right))
                .min(dist_to_segment((px, py), p_center, p_bot));
            if edge_d < 1.35 {
                let f = (1.0 - edge_d / 1.35) * 0.45;
                col = lerp_color(col, Color32::WHITE, f);
            }

            let idx = (y * size + x) * 4;
            buf[idx] = col.r();
            buf[idx + 1] = col.g();
            buf[idx + 2] = col.b();
            buf[idx + 3] = (bg_alpha * 255.0) as u8;
        }
    }

    buf
}

pub fn window_icon(accent: Color32) -> egui::IconData {
    let size = 64;
    let rgba = generate_logo_rgba(size, accent);
    egui::IconData {
        rgba,
        width: size as u32,
        height: size as u32,
    }
}

pub fn logo_color_image(accent: Color32) -> egui::ColorImage {
    let size = 64;
    let rgba = generate_logo_rgba(size, accent);
    egui::ColorImage::from_rgba_unmultiplied([size, size], &rgba)
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    Color32::from_rgb(
        (a.r() as f32 + (b.r() as f32 - a.r() as f32) * t) as u8,
        (a.g() as f32 + (b.g() as f32 - a.g() as f32) * t) as u8,
        (a.b() as f32 + (b.b() as f32 - a.b() as f32) * t) as u8,
    )
}

fn point_in_quad(
    p: (f32, f32),
    a: (f32, f32),
    b: (f32, f32),
    c: (f32, f32),
    d: (f32, f32),
) -> bool {
    point_in_tri(p, a, b, c) || point_in_tri(p, a, c, d)
}

fn point_in_tri(p: (f32, f32), a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> bool {
    let sign = |p1: (f32, f32), p2: (f32, f32), p3: (f32, f32)| -> f32 {
        (p1.0 - p3.0) * (p2.1 - p3.1) - (p2.0 - p3.0) * (p1.1 - p3.1)
    };
    let d1 = sign(p, a, b);
    let d2 = sign(p, b, c);
    let d3 = sign(p, c, a);
    let has_neg = (d1 < 0.0) || (d2 < 0.0) || (d3 < 0.0);
    let has_pos = (d1 > 0.0) || (d2 > 0.0) || (d3 > 0.0);
    !(has_neg && has_pos)
}

fn dist_to_segment(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let vx = b.0 - a.0;
    let vy = b.1 - a.1;
    let wx = p.0 - a.0;
    let wy = p.1 - a.1;
    let len_sq = vx * vx + vy * vy;
    if len_sq <= 1e-6 {
        return wx.hypot(wy);
    }
    let t = ((wx * vx + wy * vy) / len_sq).clamp(0.0, 1.0);
    let proj_x = a.0 + t * vx;
    let proj_y = a.1 + t * vy;
    (p.0 - proj_x).hypot(p.1 - proj_y)
}

/// Built-in default instance icon presets. They are drawn procedurally so they
/// stay crisp at every size and pick up the active Crafty accent in their tile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconPreset {
    Default,
    Grass,
    Creeper,
    Diamond,
    Emerald,
    Gold,
    Star,
    Flame,
    Heart,
    Moon,
}

impl IconPreset {
    pub fn all() -> &'static [IconPreset] {
        &[
            IconPreset::Default,
            IconPreset::Grass,
            IconPreset::Creeper,
            IconPreset::Diamond,
            IconPreset::Emerald,
            IconPreset::Gold,
            IconPreset::Star,
            IconPreset::Flame,
            IconPreset::Heart,
            IconPreset::Moon,
        ]
    }

    pub fn label(self) -> &'static str {
        match self {
            IconPreset::Default => "Crafty Cube",
            IconPreset::Grass => "Grass Block",
            IconPreset::Creeper => "Creeper",
            IconPreset::Diamond => "Diamond",
            IconPreset::Emerald => "Emerald",
            IconPreset::Gold => "Gold Coin",
            IconPreset::Star => "Star",
            IconPreset::Flame => "Flame",
            IconPreset::Heart => "Heart",
            IconPreset::Moon => "Moon",
        }
    }

    fn pixels(self) -> (&'static [&'static str; 16], u8) {
        // Second tuple field picks the palette for this preset.
        match self {
            IconPreset::Default => (GRASS_PATTERN, 0),
            IconPreset::Grass => (GRASS_PATTERN, 1),
            IconPreset::Creeper => (CREEPER_PATTERN, 2),
            IconPreset::Diamond => (DIAMOND_PATTERN, 3),
            IconPreset::Emerald => (EMERALD_PATTERN, 4),
            IconPreset::Gold => (GOLD_PATTERN, 5),
            IconPreset::Star => (STAR_PATTERN, 6),
            IconPreset::Flame => (FLAME_PATTERN, 7),
            IconPreset::Heart => (HEART_PATTERN, 8),
            IconPreset::Moon => (MOON_PATTERN, 9),
        }
    }
}

const GRASS_PATTERN: &[&str; 16] = &[
    "................",
    "................",
    "...gGgggggGggg..",
    "..gGGgggGggGGg..",
    "..gGGGGgggGGgg..",
    "..gGgggggGGggg..",
    "..ggggGggggggg..",
    "..GGgggGGggGgg..",
    "..ddDddddddDdd..",
    "..dDdddddddddD..",
    "..dddddDdddddd..",
    "..ddDddddddddd..",
    "..ddddddDddddd..",
    "..dDdddddddddd..",
    "..ddddddddDddd..",
    "................",
];

const CREEPER_PATTERN: &[&str; 16] = &[
    "................",
    "...gggggggggg...",
    "..ggGggggggGgg..",
    "..gggggggggggg..",
    "..g##gggggg##g..",
    "..g##gggggg##g..",
    "..g##gggggg##g..",
    "..g##gggggg##g..",
    "..gggg####gggg..",
    "..gggg####gggg..",
    "..ggg######ggg..",
    "..ggg######ggg..",
    "..gg##gggg##gg..",
    "..gg##gggg##gg..",
    "..gggggggggggg..",
    "................",
];

const DIAMOND_PATTERN: &[&str; 16] = &[
    "................",
    "................",
    "......####......",
    ".....dDDDDd.....",
    "....dDDWWDDd....",
    "...dDDWWDDDDd...",
    "..dDDDWDDDDDDd..",
    "..dDDDDDDDDDDd..",
    "..dDDDDDDDDDDd..",
    "...dDDDDDDDDd...",
    "....dDDDDDDd....",
    ".....dDDDDd.....",
    "......dDDd......",
    ".......dd.......",
    "................",
    "................",
];

const EMERALD_PATTERN: &[&str; 16] = &[
    "................",
    "................",
    "......####......",
    ".....dDDDDd.....",
    "....dDDWDDDd....",
    "...dDDWWDDDDd...",
    "..dDDDWDDDDDDd..",
    "..dDDDDDDDDDDd..",
    "..dDDDDDDDDDDd..",
    "...dDDDDDDDDd...",
    "....dDDDDDDd....",
    ".....dDDDDd.....",
    "......dDDd......",
    ".......dd.......",
    "................",
    "................",
];

const GOLD_PATTERN: &[&str; 16] = &[
    "................",
    "................",
    ".....######.....",
    "...##YYYYYY##...",
    "..#YYyyyyyyYY#..",
    "..#YyyYYYYyyY#..",
    ".#YyYYyyyyYYyY#.",
    ".#YyYyWWyyyYyY#.",
    ".#YyYyWWyyyYyY#.",
    ".#YyYYyyyyYYyY#.",
    "..#YyyYYYYyyY#..",
    "..#YYyyyyyyYY#..",
    "...##YYYYYY##...",
    ".....######.....",
    "................",
    "................",
];

const STAR_PATTERN: &[&str; 16] = &[
    "................",
    ".......##.......",
    "......#YY#......",
    "......#YY#......",
    ".....#YYYY#.....",
    ".....#YYYY#.....",
    "#####YYYYYY#####",
    "#YYYYYYYYYYYYYY#",
    ".#YYYYYYYYYYYY#.",
    "..#YYYYYYYYYY#..",
    "...#YYYYYYYY#...",
    "...#YYY##YYY#...",
    "..#YYY#..#YYY#..",
    "..#YY#....#YY#..",
    "..###......###..",
    "................",
];

const FLAME_PATTERN: &[&str; 16] = &[
    "................",
    ".......##.......",
    "......#OO#......",
    ".....#OOOO#.....",
    "....#OOYYOO#....",
    "...#OOYYYYOO#...",
    "...#OYYWWYYO#...",
    "..#OOYYWWYYOO#..",
    "..#OYYYWWYYYO#..",
    "..#OYYWWWWYYO#..",
    "...#OYYWWYYO#...",
    "...#OOYYYYOO#...",
    "....#OOYYOO#....",
    ".....#OOOO#.....",
    "......####......",
    "................",
];

const HEART_PATTERN: &[&str; 16] = &[
    "................",
    "................",
    "..####....####..",
    ".#RRRR#..#RRRR#.",
    "#RWRRRR##RRRRRR#",
    "#RWRRRRRRRRRRRR#",
    "#RRRRRRRRRRRRRR#",
    ".#RRRRRRRRRRRR#.",
    "..#RRRRRRRRRR#..",
    "...#RRRRRRRR#...",
    "....#RRRRRR#....",
    ".....#RRRR#.....",
    "......#RR#......",
    ".......##.......",
    "................",
    "................",
];

const MOON_PATTERN: &[&str; 16] = &[
    "......####......",
    "....##MMMM##....",
    "...#MMMMMM#.....",
    "..#MMMMM#.......",
    "..#MMMM#........",
    ".#MMMM#.........",
    ".#MMMM#.........",
    ".#MMMM#.........",
    ".#MMMM#.........",
    ".#MMMM#.........",
    "..#MMMM#........",
    "..#MMMMM#.......",
    "...#MMMMMM#.....",
    "....##MMMM##....",
    "......####......",
    "................",
];

fn preset_pixel_color(palette: u8, ch: u8) -> Option<[u8; 3]> {
    match (palette, ch as char) {
        (1, 'g') => Some([0x57, 0xAB, 0x45]),
        (1, 'G') => Some([0x72, 0xC5, 0x5E]),
        (1, 'd') => Some([0x7B, 0x52, 0x33]),
        (1, 'D') => Some([0x93, 0x62, 0x40]),
        (2, 'g') => Some([0x4C, 0xAF, 0x50]),
        (2, 'G') => Some([0x66, 0xBB, 0x6A]),
        (2, '#') => Some([0x14, 0x20, 0x18]),
        (3, 'd') => Some([0x1E, 0x88, 0xA8]),
        (3, 'D') => Some([0x4D, 0xD0, 0xE1]),
        (3, 'W') => Some([0xD9, 0xFB, 0xFF]),
        (3, '#') => Some([0x16, 0x31, 0x3B]),
        (4, 'd') => Some([0x1B, 0x7A, 0x43]),
        (4, 'D') => Some([0x3D, 0xDC, 0x84]),
        (4, 'W') => Some([0xD7, 0xFF, 0xE8]),
        (4, '#') => Some([0x15, 0x33, 0x22]),
        (5, '#') => Some([0x7A, 0x5A, 0x12]),
        (5, 'Y') => Some([0xFF, 0xD5, 0x4F]),
        (5, 'y') => Some([0xE0, 0xA8, 0x25]),
        (5, 'W') => Some([0xFF, 0xF6, 0xC7]),
        (6, '#') => Some([0x8A, 0x64, 0x10]),
        (6, 'Y') => Some([0xFF, 0xD4, 0x47]),
        (7, '#') => Some([0x7A, 0x24, 0x10]),
        (7, 'O') => Some([0xFF, 0x6D, 0x2E]),
        (7, 'Y') => Some([0xFF, 0xB3, 0x00]),
        (7, 'W') => Some([0xFF, 0xF3, 0xB0]),
        (8, '#') => Some([0x6E, 0x14, 0x23]),
        (8, 'R') => Some([0xF0, 0x54, 0x6A]),
        (8, 'W') => Some([0xFF, 0xD0, 0xD8]),
        (9, '#') => Some([0x22, 0x2B, 0x4A]),
        (9, 'M') => Some([0xC9, 0xD6, 0xFF]),
        _ => None,
    }
}

/// Render a built-in default preset icon (RGBA, size x size).
pub fn preset_icon_rgba(size: usize, preset: IconPreset, accent: Color32) -> Vec<u8> {
    if preset == IconPreset::Default {
        return generate_logo_rgba(size, accent);
    }
    let (rows, palette) = preset.pixels();
    let mut buf = vec![0u8; size * size * 4];
    let s = size as f32;
    let cx = s * 0.5;
    let cy = s * 0.5;
    let r_bg = s * 0.46;
    let corner_r = s * 0.18;
    let cell = s * 0.76 / 16.0;
    let offset = (s - cell * 16.0) * 0.5;

    for y in 0..size {
        for x in 0..size {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;

            let qx = (px - cx).abs() - (r_bg - corner_r);
            let qy = (py - cy).abs() - (r_bg - corner_r);
            let dist = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - corner_r;
            if dist > 1.0 {
                continue;
            }
            let bg_alpha = (1.0 - dist.clamp(0.0, 1.0)).clamp(0.0, 1.0);
            let d_center = ((px - cx).hypot(py - cy) / (s * 0.5)).clamp(0.0, 1.0);
            let glow = (1.0 - d_center).powf(2.2) * 0.14;
            let shade = (py / s) * 8.0;
            let mut col = [
                (24.0 + accent.r() as f32 * glow + shade).min(255.0) as u8,
                (27.0 + accent.g() as f32 * glow + shade).min(255.0) as u8,
                (33.0 + accent.b() as f32 * glow + shade).min(255.0) as u8,
            ];

            let gx = (px - offset) / cell;
            let gy = (py - offset) / cell;
            if gx >= 0.0 && gy >= 0.0 && gx < 16.0 && gy < 16.0 {
                let col_i = gx.floor() as usize;
                let row_j = gy.floor() as usize;
                if let Some(rgb) = rows
                    .get(row_j)
                    .and_then(|row| row.as_bytes().get(col_i))
                    .and_then(|ch| preset_pixel_color(palette, *ch))
                {
                    col = rgb;
                }
            }

            let idx = (y * size + x) * 4;
            buf[idx] = col[0];
            buf[idx + 1] = col[1];
            buf[idx + 2] = col[2];
            buf[idx + 3] = (bg_alpha * 255.0) as u8;
        }
    }
    buf
}


/// Encode an RGBA buffer as a PNG byte vector.
pub fn encode_png(size: usize, rgba: &[u8]) -> Vec<u8> {
    use image::ImageEncoder;
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(
            rgba,
            size as u32,
            size as u32,
            image::ExtendedColorType::Rgba8,
        )
        .expect("PNG encoding should succeed for in-memory pixel data");
    out
}

/// Render and encode the Crafty logo as PNG bytes for desktop/taskbar icons.
pub fn png_bytes(size: usize, accent: Color32) -> Vec<u8> {
    let rgba = generate_logo_rgba(size, accent);
    encode_png(size, &rgba)
}

/// Render and encode a built-in default icon preset as PNG bytes.
pub fn preset_icon_png(size: usize, preset: IconPreset, accent: Color32) -> Vec<u8> {
    let rgba = preset_icon_rgba(size, preset, accent);
    encode_png(size, &rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_rows_are_16_cells_wide() {
        for preset in IconPreset::all() {
            if *preset == IconPreset::Default {
                continue;
            }
            let (rows, _) = preset.pixels();
            for (i, row) in rows.iter().enumerate() {
                assert_eq!(row.len(), 16, "{preset:?} row {i}");
            }
        }
    }
}
