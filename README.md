# AtlasTerm for Windows

A native Windows terminal for running **many AI coding agents at once** — see which Claude Code, Codex, Gemini, Copilot, or OpenCode session needs you, jump to it in one keystroke, and keep a searchable command log and saved commands for every shell.

Built in pure **Rust + Win32 + Direct2D/DirectWrite** (no WebView) as the Windows counterpart to the macOS Swift application ([AtlasTerm](https://github.com/dogbewX/AtlasTerm)).

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — system architecture, Windows OS designs, keyboard map, and 6-phase build plan
- [docs/SPEC-MAPPING.md](docs/SPEC-MAPPING.md) — parity matrix mapping macOS AtlasTerm specs (01–30) to Windows milestones
- [AGENTS.md](AGENTS.md) — workspace conventions, verification rules, and contributor/agent guide

AtlasTerm ships under the Atlas Suite End User License Agreement ([crates/atlasterm-core/assets/eula/atlas-suite-eula.md](crates/atlasterm-core/assets/eula/atlas-suite-eula.md)), shown on first launch. Windows releases are published to AtlasSuite with `scripts/sync-suite.ps1`; see [docs/RELEASING.md](docs/RELEASING.md).

## Prerequisites

**Running** AtlasTerm needs nothing beyond Windows 10 1809+ or Windows 11: the release zip and installer contain only
`AtlasTerm.exe` and `atlas.exe`, which link the VC++ runtime statically and import only Windows system DLLs.

**Building** from source needs only Rust and the MSVC Build Tools:

1. **Rust toolchain (MSVC target):**
   ```powershell
   winget install Rustlang.Rustup
   ```
2. **Visual Studio 2022 C++ Build Tools** (Desktop development with C++ + Windows 11 SDK; the SDK's `rc.exe`
   embeds the icon and application manifest):
   ```powershell
   winget install Microsoft.VisualStudio.2022.BuildTools
   ```
3. *(Optional, recommended)* **PowerShell 7+ (`pwsh`)** alongside Windows PowerShell 5.1:
   ```powershell
   winget install Microsoft.PowerShell
   ```

## Development

```powershell
# Full check (cargo test, clippy, sync-suite script tests)
pwsh -NoProfile -File scripts/check.ps1

# Rust workspace tests
cargo test --workspace

# Run the desktop app (AtlasTerm.exe)
cargo run -p atlasterm-app

# Run the standalone CLI
cargo run -p atlas-cli -- --help

# Portable release zip (dist\AtlasTerm-<version>-win-x64.zip) without publishing or the installer
pwsh -NoProfile -File scripts/release.ps1 -SkipPublish -SkipInstaller
```

## Workspace Layout

```text
├── crates/
│   ├── atlasterm-core/   # Pure Rust domain logic: sessions, manifests, detection, SQLite, RPC, CLI parser
│   ├── atlasterm-win/    # Windows OS adapters: ConPTY, Toolhelp32/PEB process tree, Job Objects, Named Pipes
│   ├── atlas-cli/        # Standalone `atlas.exe` CLI & agent hook entrypoint
│   └── atlasterm-app/    # AtlasTerm.exe: native Win32 + Direct2D shell, keymap, tray, notifications;
│                         # build.rs embeds icons/icon.ico + AtlasTerm.manifest (PerMonitorV2) via rc.exe
├── docs/                 # Architecture, build plan, spec parity mapping, releasing
├── installer/            # Inno Setup 6 script (AtlasTerm.exe + atlas.exe)
├── scripts/              # check.ps1, release.ps1, sync-suite.ps1
└── resources/            # Icon source art
```
