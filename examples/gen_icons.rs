use image::imageops::FilterType;
use std::fs;

const SIZES: &[u32] = &[16, 24, 32, 48, 64, 128, 256, 512];

fn main() {
    let logo = image::open("assets/logo.png").expect("failed to open assets/logo.png");
    let rgba = logo.to_rgba8();

    for &size in SIZES {
        let resized = if rgba.width() == size && rgba.height() == size {
            rgba.clone()
        } else {
            image::imageops::resize(&rgba, size, size, FilterType::Lanczos3)
        };
        let dir = format!("assets/icons/{size}x{size}");
        fs::create_dir_all(&dir).unwrap();
        resized
            .save(format!("{dir}/crafty-launcher.png"))
            .unwrap();
    }

    println!("wrote assets/icons/<size>/crafty-launcher.png");
}
