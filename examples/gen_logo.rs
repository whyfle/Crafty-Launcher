#[path = "../src/logo.rs"]
mod logo;

use eframe::egui::Color32;
use image::ImageEncoder;

fn main() {
    std::fs::create_dir_all("assets").unwrap();

    let png_rgba = logo::generate_logo_rgba(512, Color32::from_rgb(38, 186, 115));
    image::RgbaImage::from_raw(512, 512, png_rgba)
        .unwrap()
        .save("assets/logo.png")
        .unwrap();

    let size = 256u32;
    let rgba = logo::generate_logo_rgba(size as usize, Color32::from_rgb(38, 186, 115));
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(&rgba, size, size, image::ExtendedColorType::Rgba8)
        .unwrap();

    let mut ico = Vec::new();
    ico.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
    ico.push(0);
    ico.push(0);
    ico.push(0);
    ico.push(0);
    ico.extend_from_slice(&1u16.to_le_bytes());
    ico.extend_from_slice(&32u16.to_le_bytes());
    ico.extend_from_slice(&(png.len() as u32).to_le_bytes());
    ico.extend_from_slice(&22u32.to_le_bytes());
    ico.extend_from_slice(&png);
    std::fs::write("assets/logo.ico", ico).unwrap();

    println!("wrote assets/logo.png and assets/logo.ico");
}
