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
