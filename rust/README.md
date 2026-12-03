# Inkcove · Rust Native Desktop

Windows native desktop application built with **Rust**, **Win32**, **Direct2D**, and **DirectWrite** — no Electron or Chromium runtime.

For product overview and downloads, see the [Chinese README](../README.md) or [English README](../README.en.md).

## Workspace Layout

| Crate | Responsibility |
| --- | --- |
| `mochi-i18n` | Bilingual (`zh-CN` / `en`) localization catalogs and runtime locale switching |
| `mochi-platform` | Atomic file publication, child process configuration, Windows string conversion and COM apartment lifetimes |
| `mochi-blocks` | Block-structured document model, stable block/object references, edit approval, Git & vector retrieval |
| `mochi-sync` | Local-first end-to-end encrypted cloud sync engine |
| `mochi-core` | Workspaces, file watching, full-text & metadata indexing, AI providers/tools, schedule, workflows, MCP & CLI host |
| `mochi-plugin-host` | Sandboxed QuickJS third-party plugin runtime, event bus, and capability guards (including SSRF-hardened `net.fetch`) |
| `mochi-ui-kit` | Shared Win32 / Direct2D native UI primitives and layout components |
| `inkcove-surface-pack` | SDK reference implementation of a native self-drawn slot DLL (`inkcove_surface_pack.dll`); excluded from application releases and official extension packs |
| `mochi-app` | Win32 windowing, input/IME, Direct2D rendering, Windows UI Automation (UIA) accessibility bridge, and UI state |
| `mochi-installer` | Native installer bootstrapper |

Dependency direction: `mochi-app -> mochi-plugin-host / mochi-sync / mochi-core -> mochi-blocks`, with `mochi-i18n` shared across all layers.

Windows host modules live in [`../windows/host/`](../windows/host/) and compile as part of `mochi-app`.

## Key Engineering Highlights

- **Hardware-First Direct2D Rendering**: Uses hardware-accelerated Direct2D (`D2D1_RENDER_TARGET_TYPE_DEFAULT`) by default and automatically falls back to WARP software rasterization if a graphics driver fails to initialize. Idle background timers avoid unnecessary full-window repaints.
- **Windows UI Automation (UIA)**: Exposes semantic UI regions (`Navigation`, `Sidebar`, `Main`, `Assistant`, `StatusBar`, `Dialog`) via `WM_GETOBJECT` and COM UIA providers for Narrator, NVDA, Voice Access, and Magnifier, building accessibility snapshots only while a client is listening or a UIA provider has been exposed.
- **Crash Resilience**: Release builds keep `panic = "unwind"` so background-worker `catch_unwind` boundaries stay active, paired with a global panic hook that writes diagnostics to `%LOCALAPPDATA%\Inkcove\crashes\`.
- **Sandboxed Plugins**: Third-party plugins run inside QuickJS with explicit manifest capabilities; outbound `net.fetch` disables automatic redirects and blocks loopback, private, link-local, and cloud-metadata IP ranges.
- The first workspace you create with **New workspace** gets a copy of the Chinese user manual and its illustrations in `知识库/Inkcove/`.

## Prerequisites

- Windows 10 / 11 (x64)
- Rustup and the toolchain pinned in [`rust-toolchain.toml`](rust-toolchain.toml) (`1.89.0`, with `rustfmt` and `clippy`)
- Visual Studio Build Tools (Desktop development with C++) & Windows SDK
- Node.js 22 with npm (for the browser extension and icon generation)
- Inno Setup 6 or newer (for compiling the installer)

> **Note**: Keep the parent repository's `shared/` and `tests/fixtures/` directories intact — crates reference them at compile time.

## Build & Run

```powershell
cd rust
cargo build --locked -p mochi-app
cargo run --locked -p mochi-app
```

Development builds log a warning if `build/icon.ico` has not been generated yet.
To configure external MCP clients from a development build, run `cargo build --locked -p mochi-core --bin inkcove-mcp` into the same target directory as the app.

## Checks & Tests

Run from `rust/`:

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked
cargo test --workspace --all-targets --all-features --locked
cargo test --workspace --doc --all-features --locked
node tools/check-module-size.cjs
node tools/check-shared-primitives.cjs
node tools/check-versions.cjs
python crates/mochi-i18n/tools/check_catalogs.py
```

Some interactive tests (Direct2D painting, system clipboard, native window focus) require an interactive desktop session; if background-task tests contend under high concurrency, re-run the affected suite with `--test-threads=1`.

## Packaging a Release

From a clean Windows checkout, install the prerequisites above, open PowerShell at the repository root, then build the browser extension before the native installer. The extension build creates the ZIP archives required by the publishing-artifact step; `package-native.ps1` then builds the release binaries, installer, checksum, official packs, and publishing artifacts.

```powershell
# From the repository root:
Push-Location browser-extension
try {
    npm ci
    if ($LASTEXITCODE -ne 0) { throw 'npm ci failed.' }
    npm run package
    if ($LASTEXITCODE -ne 0) { throw 'npm run package failed.' }
}
finally {
    Pop-Location
}

Push-Location rust
try {
    .\tools\package-native.ps1
}
finally {
    Pop-Location
}
```

The installer is written to `release/Inkcove-<version>-x64-Setup.exe`; publishing files go under `release/publish/`, and the Chrome and Edge extension ZIPs go under `browser-extension/artifacts/`.

To package an existing build from `build-release-binaries.ps1`, pass `-UseBuiltBinaries` and the same `-TargetDir`. CI uses this option to package the binaries it verified.

`package-native.ps1` generates `build/icon.ico` from `public/logo.svg`, builds the release binaries, and checks the selected app binary's `--distribution-info` version and standalone channel. The installer includes `Inkcove.exe`, `inkcove-mcp.exe`, and `inkcove-clipper-host.exe`. Inkcove AI and Agenda are built into the application; their availability does not depend on an installed extension.

Before Inno Setup runs, `package-official-packs.ps1` writes three version-matched extension ZIPs—Automations (`automations`), Pomodoro (`pomodoro`), and Desktop Cards (`desktop-cards`)—plus `packs-manifest.json`; the installer includes that catalog and all three ZIPs under `{app}/official-packs`. Automations carries `inkcove-workflow.exe`; Pomodoro and Desktop Cards use manifest-only packages with their UI implemented in the app. The sample `inkcove_surface_pack.dll` is excluded from all release payloads. The output goes to `<OutputDir>/official-packs/`, or to `<OutputDir>/official-packs-<version>/` if the former contains retired pack artifacts. The catalog records each archive's size and SHA-256 plus a SHA-256 map for every file inside each ZIP, including `manifest.json`. `inkcove-sdk-tools.zip` (`inkcove-plugin.exe` and `inkcove-community.exe`) is emitted in `<OutputDir>/` (with the version in its filename when the fallback pack directory is used) and is excluded from the installer.

- A new installation starts with the three optional extensions disabled (`InstalledPacks::EMPTY`), while AI, model-provider settings, and Agenda remain available. Peers is unavailable in this release. Scripts use `python` or `python3` on the system PATH when needed. Pass `-IncludePythonRuntime` or `-PythonArchivePath <zip>` to bundle Python into `inkcove-pack-automations.zip`.
- Both standalone and Microsoft Store builds include `inkcove-mcp.exe` beside the app.

### Microsoft Store package

From `rust/`, run `.\tools\build-release-binaries.ps1 -Distribution microsoft-store`. Copy `Inkcove.exe`, `inkcove-workflow.exe`, `inkcove-community.exe`, `inkcove-mcp.exe`, `inkcove-plugin.exe`, `inkcove-store-startup.exe` and the `licenses/` directory from `target/release/` into an empty staging directory.

The Store build uses the system Python by default. To bundle Python, run [prepare-python-runtime.ps1](tools/prepare-python-runtime.ps1) with `-Destination <stage>/runtime/python`, then copy its `LICENSE.txt` to `<stage>/licenses/Python-LICENSE.txt`.

Run [package-msix.ps1](tools/package-msix.ps1) with `-StageDirectory` pointing to the staged files, `-OutputDirectory` set to a new directory and `-LogoPath` pointing to a PNG. The script uses the [package manifest](installer/msix/AppxManifest.xml) and the Windows SDK's MakeAppx to produce an unsigned `.msix` and its SHA-256 checksum.

### Standalone updates

The Cloudflare publishing output includes `publish/r2/inkcove.zip` for the browser extension and an identical `publish/r2/inkcove.vsix` alias for older links and clients. The public extension download is [`https://download.inkcove.org/inkcove.zip`](https://download.inkcove.org/inkcove.zip). The Native Rust workflow uploads both files in its `inkcove-cloudflare-r2` artifact.

Update checks fetch only the static manifest at [`https://inkcove.org/updates/latest.json`](https://inkcove.org/updates/latest.json). After the user confirms the update, the app downloads the immutable, versioned installer from Cloudflare R2 at `https://download.inkcove.org/releases/<version>/Inkcove-<version>-x64-Setup.exe`. The client rejects redirects and validates the expected size, SHA-256, and any configured Ed25519 signature before launching the installer. Microsoft Store builds use Store updates.

### Official extension development

- AI and Agenda always use the built-in Rust implementations. Build `inkcove-mcp.exe` beside `Inkcove.exe` to configure external MCP clients.
- In a debug build, `INKCOVE_DEV_BUILTIN_PACKS=1` skips the optional extension catalog. Automations requires a non-empty `inkcove-workflow.exe` beside the launched `Inkcove.exe`; Pomodoro and Desktop Cards have no companion executable requirement. This mode never loads native surface DLLs.
- Without that opt-in, development builds use the normal catalog checks. `INKCOVE_PACK_CACHE_DIR` can select a local catalog and ZIP directory for debug builds. Release builds ignore this override and read the catalog from the installed application's `official-packs/` directory.
- Microsoft Store builds use the built-in implementation path and do not load external surface DLLs or install external pack ZIPs. Store packaging includes the required companion executables beside the app.

## Useful Environment Variables

| Variable | Effect |
| --- | --- |
| `INKCOVE_SOFTWARE_RENDER=1` or `INKCOVE_LOW_MEMORY=1` | Force WARP software rendering for lower memory usage |
| `INKCOVE_GPU=1` | Override software-render flags and prefer hardware Direct2D |
| `INKCOVE_GFX_LOG=<path>` | Write Direct2D device/target diagnostic logs to a file |
| `INKCOVE_SETTINGS_FILE=<path>` | Use an isolated settings file for testing |
| `INKCOVE_UPDATE_PUBLIC_KEY=<base64>` | Verify the installer signature in the manifest. A compiled Ed25519 key takes precedence over a runtime setting. |

## License

MIT License — see [`../LICENSE`](../LICENSE). Third-party notices (including the complete crate inventory and MPL-2.0 source availability notice generated via `python tools/generate-third-party-notices.py`) live in [`crates/mochi-app/assets/licenses/`](crates/mochi-app/assets/licenses/).
