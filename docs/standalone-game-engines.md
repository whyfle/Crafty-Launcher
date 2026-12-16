# Standalone game engines

Crafty keeps the existing Java Edition instance system intact and exposes separate launch adapters for clients that do not use the Mojang Java launcher format.

## Supported clients

| Client | Edition | Crafty integration |
| --- | --- | --- |
| ClassiCube | Classic-compatible | Detect executable, remember path, launch |
| Horizon | Java Edition reimplementation | Detect and launch the official Horizon launcher |
| Cinnabar | Bedrock-compatible | Detect and launch the official Cinnabar client |

The clients are intentionally separate from Java instances. Crafty must not try to place their data into `instances/`, reuse Java launch arguments, or substitute Crafty's Microsoft tokens for their own authentication flows.

## Current implementation

- A Games tab lists all three clients.
- Executable paths are stored in the existing configuration file. Older configuration files remain compatible because the new config section has defaults.
- Detect searches PATH and common per-user installation locations.
- Launch starts the selected executable with its own installation directory as the working directory.
- The UI links to upstream download pages; Crafty does not mirror or redistribute game binaries.

## Next integration stages

1. Add platform-aware official release discovery and managed installation for ClassiCube and Cinnabar, validating published checksums before installation. These are explicit install actions, not automatic game-client updates.
2. Integrate Horizon through its official launcher/installer and supported command interface. Horizon's own launcher handles its own update process; Crafty should preserve that trust chain rather than downloading unsigned game builds itself.
3. Add per-client profiles, install status, logs, and launch options. Do not add game-client auto-update controls: Crafty's automatic updater is for Crafty Launcher itself only.
4. Add integration tests for executable discovery, config migration, and process launching.

## Upstream requirements and licensing

- **ClassiCube:** obtain builds from the [official download page](https://www.classicube.net/download/) or [official GitHub releases](https://github.com/ClassiCube/ClassiCube/releases).
- **Horizon:** obtain the launcher only from [playhorizon.dev](https://playhorizon.dev/) or the official [horizon-rust/horizon repository](https://github.com/horizon-rust/horizon). Horizon requires the user's own Java Edition copy. Its launcher manages preparation and signed updates.
- **Cinnabar:** use the [official Cinnabar repository](https://github.com/cinnabar-mc/cinnabar) and its releases. Cinnabar is licensed under PolyForm Noncommercial 1.0.0; Crafty links to upstream downloads and does not bundle or redistribute Cinnabar.

None of these projects is an official Mojang or Microsoft product. Crafty does not include Minecraft game assets.
