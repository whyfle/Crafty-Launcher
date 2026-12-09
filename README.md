<p align="center">
  <img src="assets/logo.png" alt="Crafty Launcher logo" width="160">
</p>

# Crafty Launcher

A lightweight, portable, self-contained Minecraft launcher written in Rust — like Prism Launcher, but faster and cooler — with Modrinth integration, multi-instance support, Microsoft + Offline authentication, automatic Java installation, and CSS theming.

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

## Build

```powershell
cargo build --release
```

The standalone binary is built at `target/release/crafty.exe` (Windows GUI subsystem, no console window).
