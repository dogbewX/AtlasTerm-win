# Parity Specifications (`AtlasTerm-win` ↔ macOS `AtlasTerm` `v2.0.6`+)

One spec per `aiFactory` job, closing every gap between `AtlasTerm-win` (Phases 1–4 baseline) and macOS `AtlasTerm` `v2.0.6` (plus the remaining macOS specs `06`, `07`, `09`, `19`). Reference macOS source and specs live read-only at `C:\workspaces\AtlasTerm`.

## Dependency Graph

```text
01-mac-v206-drift-sync ─────────────────────────────┐
                                                    ├──► 04-settings-eula-and-updates ──► 05-notifications-and-system-tray
02-ipc-router-and-atlas-cli ──► 03-agent-hooks-and-path-install ─┤
                                                    └──► 06-git-worktrees-and-bootstrap
```

| Spec | Scope | macOS Parity Targets |
|---|---|---|
| `01-mac-v206-drift-sync.md` | SQLite Migration v5 & global ranked command history, Inspector Commands order + saved bookmark delete/undo, Sidebar 3s press-and-hold rename, PEB `ATLASTERM_AGENT` env reader, negative screen fixtures | Mac `v2.0.3`–`v2.0.6` changelog & Specs `13`, `20`, `26`, `27`, `29` |
| `02-ipc-router-and-atlas-cli.md` | Named Pipe IPC server/client (`\\.\pipe\atlasterm-<user>`), full NDJSON `APIRouter` + `APIEventHub`, short public IDs (`w1`, `w1:t2`, `w1:p3`), standalone `atlas.exe` CLI + offline SQLite queries, `docs/agent-skill/ATLASTERM.md` | Specs `11`, `12`, `16`, `27`, `29`, `30` |
| `03-agent-hooks-and-path-install.md` | Bundled agent hook targets (`claude`, `codex`, `antigravity`, `copilot`) with zero-shell-dependency `atlas.exe` invocation, `HKCU\Environment` `PATH` installer, `atlas integration` CLI, first-launch Integration Offer modal | Specs `10`, `14`, `18`, `23` |
| `04-settings-eula-and-updates.md` | Durable `config.json` preferences, first-run Atlas Suite EULA gate + About credits, first-launch Default Folder prompt, Settings window (`General`, `Mouse`, `Agents`, `Shortcuts`), `AtlasSuite` `versions.json` Update Checker + 28pt Update Banner + `scripts/sync-suite.ps1` | Specs `08`, `15`, `28` & Mac `v2.0.6` LicenseGate |
| `05-notifications-and-system-tray.md` | `NotificationPolicy` (background/unfocused `blocked`/`done` transitions, delay & coalescing), stackable in-app `ToastView` + Windows Toast notifications + audio cues, Windows System Tray icon/menu & blocked badge | Specs `06`, `09` |
| `06-git-worktrees-and-bootstrap.md` | `GitWorktrees` (`list`/`create`/`remove`/`status`), `WorktreeBootstrap` (`.atlasterm.yaml` / `.aifactory/project.yaml` `copy`, junction/symlink `link`, `setup`, `env`), `New Worktree…` (`Ctrl+Alt+G`) & `Remove Worktree…` modals, `atlas worktree` CLI/RPC | Specs `07`, `19` |
