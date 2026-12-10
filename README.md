<p align="center">
  <img src="assets/logo.png" alt="Crafty Launcher logo" width="160">
</p>

# Crafty Launcher

A lightweight, portable, self-contained, Windows Minecraft launcher written in Rust — like Prism Launcher, but faster and cooler — with Modrinth integration, multi-instance support, Microsoft + Offline authentication, automatic Java installation, and CSS theming.

## Features

- **Portable & Self-Contained**: Stores all data (`crafty_data/`) next to `crafty.exe` — move it between PCs with zero setup.
- **Auto-Install Java**: Automatically downloads and extracts the required Eclipse Temurin JRE (`8`, `16`, `17`, or `21`) on first launch.
- **Multi-Instance**: Create, manage, and launch multiple instances simultaneously.
- **Loaders & Modpacks**:
  - **Vanilla**, **Fabric**, **Quilt**, **Forge**, **NeoForge**, and **Evil Forge**
  - Unified **+ New Instance** creator with **Modrinth Modpack** (`.mrpack`) installation
- **Modrinth Integration**: Built-in Modrinth feed (Popular, Recently Updated, Newest), search, one-click mod & dependency installation, and one-click mod Enable/Disable toggling.
- **Accounts**: Microsoft OAuth Device Code login + Offline mode.
- **Themes & Custom CSS**: Built-in themes (**Crafty Dark**, **Midnight**, **Mocha**, **Light**) plus live **Custom CSS** (`crafty_data/theme.css`).

## Download

Windows x64 builds are on the [Releases](https://github.com/whyfle/Crafty-Launcher/releases/latest) page:

- **Installer** — `crafty-installer.exe`: per-user install with Start Menu and optional desktop shortcuts. Uninstalling keeps your `crafty_data/` folder unless you choose to delete it.
- **Portable** — `crafty-windows-portable.exe`: single executable, no installation. Keeps all data in `crafty_data/` next to the exe.

## Build

```powershell
cargo build --release
```

The standalone binary is built at `target/release/crafty.exe` (Windows GUI subsystem, no console window).

## Package

Builds the portable exe and the NSIS installer into `dist/`:

```powershell
.\scripts\build-release.ps1
```

Requires [NSIS](https://nsis.sourceforge.io/) with `makensis` on `PATH`, or set the `MAKENSIS` environment variable.

The logo assets can be regenerated with:

```powershell
cargo run --release --example gen_logo
```
