<p align="center">
  <img src="assets/logo.png" alt="Crafty Launcher logo" width="160">
</p>

# Crafty Launcher Stable 2.1

**Version 2.1.0** — A lightweight, portable, self-contained Minecraft launcher written in Rust — like Prism Launcher, but faster and cooler — with Modrinth integration, multi-instance support, Microsoft + Offline authentication, automatic Java installation, and CSS theming. Available for Windows and Linux.

## What’s new in 2.1

- Added a detached **New Instance** window and a separate detached **Clients** window (with a **Horizon** version picker and automatic install/prepare), and moved **Accounts** into **Settings**.
- Added **OneClient** as a loader choice that installs the OneClient Modrinth modpack automatically as a normal Crafty instance, with Minecraft versions filtered to those OneClient supports. The separate OneClient launcher is not installed.
- Added Prism-style version filters, loader-version selection, and a dedicated **News** tab with a live Minecraft News & Blog feed and images fetched from Mojang’s launcher content.
- Horizon is now a normal loader choice and Play-tab instance type: clicking Play launches `horizon-client` directly, skipping the Horizon launcher GUI and Microsoft sign-in. Horizon uses Crafty's offline username with upstream's account-free single-player mode (online servers and LAN hosting are disabled in that mode).
- Added a **KDE Plasma** theme option that reads the desktop's current colors from `kdeglobals` without requiring Qt, with a Breeze-inspired fallback when no KDE color scheme is present.
- Keeps Crafty’s automatic updater limited to Crafty Launcher itself.

Crafty introduces the Clients section for ClassiCube, Horizon, and Cinnabar alongside the existing Java Edition launcher. It also installs the OneClient Modrinth modpack directly as a Crafty instance, without installing OneClient's separate launcher. External clients and modpacks retain their own update process. Crafty's automatic updater is exclusively for Crafty Launcher itself.

## Features

- **Portable & Self-Contained**: On Windows, stores all data (`crafty_data/`) next to `crafty.exe`; the Linux AppImage keeps `crafty_data/` next to the `.AppImage` — move it between PCs with zero setup.
- **Auto-Install Java**: Automatically downloads and extracts the required Eclipse Temurin JRE (`8`, `16`, `17`, or `21`) on first launch. Linux `.tar.gz` JREs are extracted natively; no system Java required.
- **Multi-Instance**: Create, manage, and launch multiple instances simultaneously.
- **Clients**: Detect, install and launch ClassiCube, Horizon, and Cinnabar from the detached **Clients** window, including a Horizon version picker, automatic install/prepare, and direct `horizon-client` launch. External clients and modpacks retain their own data and update process. Crafty's automatic updater updates Crafty Launcher only.
- **Loaders & Modpacks**:
  - **Vanilla**, **Fabric**, **Quilt**, **Forge**, **NeoForge**, **OneClient** (installs the OneClient Modrinth modpack automatically as a Crafty instance), and **Horizon** (launches the installed Rust Horizon client directly in offline single-player)
  - Detached **+ New Instance** creator with Classic (c0.30), snapshot and classic version lists and **Modrinth Modpack** (`.mrpack`) installation
- **Modrinth Integration**: Built-in Modrinth feed (Popular, Recently Updated, Newest), search, one-click mod & dependency installation, and one-click mod Enable/Disable toggling.
- **Accounts**: Microsoft OAuth Device Code login + Offline mode.
- **Themes & Custom CSS**: Built-in themes (**Crafty Dark**, **Midnight**, **Mocha**, **Light**, **KDE Plasma**) plus live **Custom CSS** (`crafty_data/theme.css`).

## Download

Builds for Windows and Linux are on the [Releases](https://github.com/whyfle/Crafty-Launcher/releases/latest) page. Linux packages are built against glibc 2.17 for broad distribution compatibility.

### Windows

- **Installer** — `crafty-installer.exe`: per-user install with Start Menu and optional desktop shortcuts. Uninstalling keeps your `crafty_data/` folder unless you choose to delete it.
- **Portable** — `crafty-windows-portable.exe`: single executable, no installation. Keeps all data in `crafty_data/` next to the exe.

### Linux

- **AppImage** — `Crafty-Launcher-<version>-x86_64.AppImage`: portable build for any distribution. Make it executable and run it; `crafty_data/` is created next to the AppImage.
- **Debian / Ubuntu** — `crafty-launcher_<version>_amd64.deb`: install with `sudo apt install ./crafty-launcher_<version>_amd64.deb`.
- **Fedora / RHEL** — `crafty-launcher-<version>-1.x86_64.rpm`: install with `sudo dnf install ./crafty-launcher-<version>-1.x86_64.rpm`.
- **Flatpak** — `Crafty-Launcher-<version>-x86_64.flatpak`: install with `flatpak install --user ./Crafty-Launcher-<version>-x86_64.flatpak`, then run `flatpak run io.github.whyfle.Crafty`. The runtime is fetched from Flathub.

Installed packages store data in `~/.local/share/crafty` (override with `CRAFTY_DATA_DIR`); the Flatpak keeps it in `~/.var/app/io.github.whyfle.Crafty/data/crafty`. You can also right-click the AppImage and choose *Integrate and run* in desktop environments that support it.

```bash
chmod +x Crafty-Launcher-*.AppImage
./Crafty-Launcher-*.AppImage
```

## Build

```powershell
cargo build --release
```

The standalone binary is built at `target/release/crafty.exe` (Windows GUI subsystem, no console window).

On Linux:

```bash
cargo build --release
./target/release/crafty
```

## Package

### Windows

Builds the portable exe and the NSIS installer into `dist/`:

```powershell
.\scripts\build-release.ps1
```

Requires [NSIS](https://nsis.sourceforge.io/) with `makensis` on `PATH`, or set the `MAKENSIS` environment variable.

### Linux

Builds the AppImage, `.deb`, and `.rpm` into `dist/linux/`:

```bash
./scripts/build-linux.sh
```

The script needs `dpkg-deb` (Debian/Ubuntu) and `rpmbuild` (Fedora/RHEL or the `rpm` package) for the native packages, and downloads `appimagetool` automatically. If FUSE is unavailable, it falls back to extract-and-run mode. Set `ARCH=arm64` to package an aarch64 build, or `SKIP_APPIMAGE=1` to build only the native packages.

The Flatpak is built separately into the same folder (needs `flatpak` and `flatpak-builder`):

```bash
./scripts/build-flatpak.sh
```

`packaging/flatpak/cargo-sources.json` pins every crate from `Cargo.lock` so the Flatpak builds offline. Regenerate it whenever `Cargo.lock` changes — the command is at the top of the manifest.

The logo and Linux icon sizes can be regenerated with:

```powershell
cargo run --release --example gen_logo
cargo run --release --example gen_icons
```

## License

MIT
