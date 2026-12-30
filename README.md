# Crafty Launcher 3

**Version 3.0.0** — A lightweight, portable Minecraft launcher written in Rust, with Java Edition instances, standalone game clients, Modrinth integration, Microsoft and offline authentication, automatic Java installation, and customizable themes. Available for Windows and Linux.

## What's new in v3

- Added a detached **Clients** window for installing, preparing, and launching **ClassiCube**, **Horizon**, and **Cinnabar**.
- Added **OneClient** as a loader choice that installs the OneClient Modrinth modpack as a normal Crafty instance.
- Added a dedicated **News** tab with the live Minecraft News & Blog feed and images from Mojang's launcher content.
- Added **Horizon** as a normal loader choice and Play-tab instance type. Crafty launches horizon-client directly; its account-free single-player mode uses Crafty's offline username.
- Added **KDE Plasma** theme detection using the desktop's current colors from kdeglobals, with a Breeze-inspired fallback.
- Moved account management into **Settings** and kept the automatic updater limited to Crafty Launcher itself.

## Features

- **Portable & Self-Contained**: The Windows portable build keeps crafty_data/ next to crafty.exe. The Linux AppImage keeps crafty_data/ next to the AppImage. Installed Linux packages use ~/.local/share/crafty.
- **Auto-Install Java**: Automatically downloads and extracts the required Eclipse Temurin JRE (8, 16, 17, or 21) on first launch. Linux tar.gz JREs are extracted natively; no system Java is required.
- **Multi-Instance**: Create, manage, and launch multiple Java Edition instances simultaneously.
- **Clients**: Install, prepare, and launch ClassiCube, Horizon, and Cinnabar from a separate Clients window. External clients keep their own update process.
- **Loaders & Modpacks**: Vanilla, Fabric, Quilt, Forge, NeoForge, OneClient, and Horizon, plus Classic, snapshot, and classic-version lists and Modrinth mrpack installation.
- **Modrinth Integration**: Built-in Popular, Recently Updated, and Newest feeds, search, one-click mod and dependency installation, and mod enable/disable toggling.
- **Accounts**: Microsoft OAuth Device Code login and offline mode, managed from Settings.
- **News**: A dedicated Minecraft News & Blog feed.
- **Themes & Custom CSS**: Crafty Dark, Midnight, Mocha, Light, KDE Plasma, and live custom CSS through crafty_data/theme.css.

## Download

Windows and Linux release builds are published on the [GitHub Releases](https://github.com/whyfle/Crafty-Launcher/releases/latest) page.

### Windows

- **Installer** — crafty-installer.exe: per-user install with Start Menu and optional desktop shortcuts. Uninstalling keeps your user data unless you choose to delete it.
- **Portable** — crafty-windows-portable.exe: single executable, no installation. Keeps all data in crafty_data/ next to the executable.

### Linux

- **AppImage** — Crafty-Launcher-3.0.0-x86_64.AppImage: portable build. Make it executable and run it; crafty_data/ is created next to the AppImage.
- **Fedora / RHEL** — crafty-launcher-3.0.0-1.x86_64.rpm: install with sudo dnf install ./crafty-launcher-3.0.0-1.x86_64.rpm.
- **Debian / Ubuntu** — crafty-launcher_3.0.0_amd64.deb: install with sudo apt install ./crafty-launcher_3.0.0_amd64.deb.
- **Flatpak** — can be built separately with ./scripts/build-flatpak.sh; it is not included in the standard release workflow.

Installed packages store data in ~/.local/share/crafty (override with CRAFTY_DATA_DIR). The AppImage keeps data next to the .AppImage file.

Run the AppImage:

    chmod +x Crafty-Launcher-3.0.0-x86_64.AppImage
    ./Crafty-Launcher-3.0.0-x86_64.AppImage

Install the RPM on Fedora:

    sudo dnf install ./crafty-launcher-3.0.0-1.x86_64.rpm

## Build

Build the launcher from source:

    cargo build --release --locked
    ./target/release/crafty

On Windows, the standalone binary is built at target/release/crafty.exe.

## Package

### Windows

Build the portable executable and NSIS installer into dist/:

    .\scripts\build-release.ps1

Requires NSIS with makensis on PATH, or set the MAKENSIS environment variable.

### Linux

Build the AppImage, .deb, and .rpm into dist/linux/:

    ./scripts/build-linux.sh

The script builds the RPM when rpmbuild is installed and downloads appimagetool automatically for the AppImage. It also builds a .deb when dpkg-deb is available. On Fedora, install the RPM build tools first:

    sudo dnf install rpm-build curl

Linux builds target the current architecture by default. Set ARCH=arm64 for an aarch64 build. Set SKIP_APPIMAGE=1 or SKIP_RPM=1 to skip an individual package. For broad glibc compatibility, use USE_ZIGBUILD=1 GLIBC_VERSION=2.17 with cargo-zigbuild and Zig installed.

The Flatpak is built separately (requires flatpak and flatpak-builder):

    ./scripts/build-flatpak.sh

packaging/flatpak/cargo-sources.json pins every crate from Cargo.lock so the Flatpak can build offline. Regenerate it whenever dependencies in Cargo.lock change.

## License

MIT
