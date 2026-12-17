# AtlasTerm for Windows

A native Windows terminal for running **many AI coding agents at once** — see which Claude Code, Codex, Gemini, Copilot, or OpenCode session needs you, jump to it in one keystroke, and keep a searchable command log and saved commands for every shell.

Built with **Rust + Tauri v2 + React/TypeScript + `xterm.js` (WebGL)** as the Windows counterpart to the macOS Swift application ([AtlasTerm](https://github.com/dogbewX/AtlasTerm)).

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — system architecture, Windows OS designs, keyboard map, and 6-phase build plan
- [docs/SPEC-MAPPING.md](docs/SPEC-MAPPING.md) — parity matrix mapping macOS AtlasTerm specs (01–30) to Windows milestones
- [AGENTS.md](AGENTS.md) — workspace conventions, verification rules, and contributor/agent guide

AtlasTerm ships under the Atlas Suite End User License Agreement ([crates/atlasterm-core/assets/eula/atlas-suite-eula.md](crates/atlasterm-core/assets/eula/atlas-suite-eula.md)), shown on first launch. Windows releases are published to AtlasSuite with `scripts/sync-suite.ps1`; see [docs/RELEASING.md](docs/RELEASING.md).

## Prerequisites (Windows 10 1803+ / Windows 11)

1. **Rust toolchain (MSVC target):**
   ```powershell
   winget install Rustlang.Rustup
   ```
2. **Visual Studio 2022 C++ Build Tools** (Desktop development with C++ + Windows 11 SDK):
   ```powershell
   winget install Microsoft.VisualStudio.2022.BuildTools
   ```
3. **Node.js 20+** (`npm` included) and **WebView2 Runtime** (pre-installed on Windows 11).
4. *(Optional, recommended)* **PowerShell 7+ (`pwsh`)** alongside Windows PowerShell 5.1:
   ```powershell
   winget install Microsoft.PowerShell
   ```

## Development

```powershell
# Install frontend dependencies
npm --prefix ui install

# Frontend typecheck & production build
npm --prefix ui run typecheck
npm --prefix ui run build

# Rust workspace checks & tests
cargo test --workspace

# Run the Tauri desktop app in dev mode (once Rust toolchain is installed)
npm --prefix ui run tauri:dev

# Run the standalone CLI
cargo run -p atlas-cli -- --help
```

## Workspace Layout

```text
├── crates/
│   ├── atlasterm-core/   # Pure Rust domain logic: sessions, manifests, detection, SQLite, RPC, CLI parser
│   ├── atlasterm-win/    # Windows OS adapters: ConPTY, Toolhelp32/PEB process tree, Job Objects, Named Pipes
│   ├── atlas-cli/        # Standalone `atlas.exe` CLI & agent hook entrypoint
│   └── atlasterm-app/    # Tauri v2 desktop backend (commands, binary PTY channels, tray, notifications)
├── ui/                   # React + TypeScript + Vite shell & xterm.js (WebGL) terminal panes
├── docs/                 # Architecture, build plan, and spec parity mapping
└── resources/            # App icons and branding assets
```
