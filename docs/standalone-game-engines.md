# Standalone game engines

Crafty keeps the existing Java Edition instance system intact and exposes separate launch adapters for clients that do not use the Mojang Java launcher format.

## Supported clients

| Client | Edition | Crafty integration |
| --- | --- | --- |
| ClassiCube | Classic-compatible | Detect executable, remember path, launch |
| Horizon | Java Edition reimplementation | Install/prepare via official launcher, then launch `horizon-client` directly as a normal instance |
| Cinnabar | Bedrock-compatible | Detect and launch the official Cinnabar client |

ClassiCube and Cinnabar remain standalone clients, while Horizon can also be selected as a normal instance loader on the Play tab. Crafty must not try to reuse Java launch arguments or substitute Crafty's Microsoft tokens for these clients' own authentication flows. Horizon instances store their game folder under Crafty's `instances/` directory, and their Play button launches `horizon-client` directly.

## Current implementation

- The Clients section of the detached New Instance & Clients window lists all three clients, with a separate Horizon setup/version picker. Horizon is also available as a loader option in New Instance → Custom / Loader, producing a normal Play-tab instance with its own Play button.
- Horizon Play launches the installed `horizon-client` binary directly with `--developer-single-player`, `--game-dir`/`--home` pointing at the instance folder, and `--name` set from Crafty's offline username. This skips the Horizon launcher UI and Microsoft sign-in. Upstream's account-free mode is single-player only: external servers and LAN hosting are disabled.
- Executable paths are stored in the existing configuration file. Older configuration files remain compatible because the new config section has defaults.
- Detect searches PATH and common per-user installation locations.
- Launch starts ClassiCube/Cinnabar with their own installation directory as the working directory. Horizon launch resolves the installed version folder from Horizon's data directory and runs `horizon-client` there so its default prepared-resources path works without extra runtime leases.
- On Linux x86_64, explicit Install actions download from upstream GitHub releases: ClassiCube and Cinnabar binaries, and for Horizon the official launcher plus the prebuilt game release installed through `horizon-launcher install nightly` (with the launcher verifying the signed release, so players do not build it themselves). Crafty then automatically runs `horizon-launcher prepare` to prepare game resources from the player's Java Edition files. The launcher remains responsible for signed version installation/updates, while Play skips its account gate and GUI.
- The UI links to upstream download pages; Crafty does not mirror or redistribute game binaries.

## Next integration stages

1. Add platform-aware official release discovery and managed installation for other platforms, validating published checksums before installation. These are explicit install actions, not automatic game-client updates.
2. Add per-client profiles, install status, logs, and launch options. Do not add game-client auto-update controls: Crafty's automatic updater is for Crafty Launcher itself only.
3. Add integration tests for executable discovery, config migration, and process launching.

## Upstream requirements and licensing

- **ClassiCube:** obtain builds from the [official download page](https://www.classicube.net/download/) or [official GitHub releases](https://github.com/ClassiCube/ClassiCube/releases).
- **Horizon:** obtain the launcher only from [playhorizon.dev](https://playhorizon.dev/) or the official [horizon-rust/horizon repository](https://github.com/horizon-rust/horizon). Horizon requires the user's own Java Edition copy for resource preparation, and its launcher manages signed installs/updates. Crafty's direct launch uses the game binary's account-free single-player developer flag, so it does not provide online-play authentication or a Microsoft-owned Java Edition license.
- **Cinnabar:** use the [official Cinnabar repository](https://github.com/cinnabar-mc/cinnabar) and its releases. Cinnabar is licensed under PolyForm Noncommercial 1.0.0; Crafty links to upstream downloads and does not bundle or redistribute Cinnabar.

None of these projects is an official Mojang or Microsoft product. Crafty does not include Minecraft game assets.
