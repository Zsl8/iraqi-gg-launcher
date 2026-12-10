# iraqi.gg launcher

The desktop game launcher of [iraqi.gg](https://iraqi.gg), and of the stores built on it (AssemBoost, SWAT Store).
Players sign in, see the games their account was given, install them, get delta updates and press Play.

Built with [Tauri 2](https://tauri.app) (Rust) and plain TypeScript. Windows only.

## What it does

- **Sign-in** with an account made by the store. An account works on one PC.
- **Store and library**: featured games, trailers, screenshots, game details, and a check of the PC against each game's requirements.
- **Delta downloads**: games are split into content-defined chunks (FastCDC, BLAKE3, zstd). An update downloads only the
  chunks that changed, pieces already on disk are reused, and a download resumes exactly where it stopped.
- **Fast and gentle**: up to 16 connections with stall detection, an optional speed limit, and all download work at
  background priority so the PC stays responsive. Pieces are written in file order, which suits hard drives.
- **Verify and repair**: re-hashes every file and downloads only what is damaged or missing.
- **Runner and per-PC files**: an optional second part (the app that runs the game, per graphics card) and text files
  written with each PC's own values (`{gamePath}`, `{username}`, …).
- **Self-update**: signed launcher updates from the store's server.

The server (API, game storage, dashboard) is a separate, private project. This repository holds only the launcher and the
download format it shares with the server (`crates/core`).

## Layout

| Path | What |
|---|---|
| `client/src` | The interface (TypeScript, no framework) |
| `client/src-tauri/src` | The app: sign-in, catalog, download engine, launching games |
| `crates/core` | Chunking, manifests and paths, shared with the server |
| `brands/<id>` | Look of each launcher (name, logo, colours, texts) |
| `client/src-tauri/tauri.<id>.json` | App name, id and icons of each brand |
| `scripts/release-launcher.ps1` | Builds and signs the installers |

## Building

Needs Rust (stable), Node.js 20+ and the [Tauri prerequisites](https://tauri.app/start/prerequisites/) for Windows.

```powershell
cd client
npm ci
npx tauri dev                 # run against a local server (http://127.0.0.1:8080)
```

Release builds for every brand, signed with the updater key:

```powershell
.\scripts\release-launcher.ps1 -Version 0.3.7 -Api https://api.iraqi.gg -Brand all
```

The update key is private and never part of this repository. Launchers only accept updates signed with the key whose
public half is in `client/src-tauri/tauri.conf.json`.

**Fonts:** the official builds use the Technor and Supreme fonts, which are licensed separately and not included here.
Put `Technor-Black.woff2`, `Technor-Bold.woff2` and `Supreme-Variable.woff2` in `client/public/fonts/` to use them;
without them the launcher falls back to the system font.

## Official releases

1. GitHub builds the installers of all three brands: **Actions → Build launchers → Run workflow** (give the version),
   or push a tag such as `v0.3.8`. With SignPath set up, the installers are code-signed in the same run
   (see the [code signing policy](CODE_SIGNING_POLICY.md)).
2. On the publisher's PC, `.\scripts\finish-release.ps1` downloads the signed installers and adds the update signature
   with the private update key, which never goes to GitHub.
3. The installer and its `.sig` are published on the store's dashboard.

## Tests

```powershell
cargo test --workspace
```

## License

The code is under the [MIT License](LICENSE). The names, logos and artwork of iraqi.gg, AssemBoost and SWAT Store
(`brands/`, `client/public`, `client/src-tauri/icons`) belong to their owners and are not covered by it.
