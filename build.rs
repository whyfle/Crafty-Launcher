fn main() {
    println!("cargo:rerun-if-changed=assets/logo.ico");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".into());
        let file_version = format!("{version}.0");
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/logo.ico");
        res.set("ProductName", "Crafty Launcher");
        res.set("FileDescription", "Crafty Launcher");
        res.set("CompanyName", "whyfle");
        res.set("LegalCopyright", "whyfle");
        res.set("OriginalFilename", "crafty.exe");
        res.set("ProductVersion", &version);
        res.set("FileVersion", &file_version);
        res.compile()
            .expect("failed to compile Windows resources");
    }
}
