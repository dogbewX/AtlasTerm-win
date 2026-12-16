# 06 — Managed Git Worktrees & `.atlasterm.yaml` Bootstrap (Phase 6C)

**Goal:** Deliver macOS Specs 07 and 19 parity on Windows: 1-shortcut isolated git worktree creation per agent (`Ctrl+Alt+G`), automatic `.atlasterm.yaml` (or `.aifactory/project.yaml`) bootstrap (`copy`, Windows junction/symlink `link`, `setup` command, `env`), safe worktree removal with dirty-tree protection, live git branch/ahead/behind/dirty status in Inspector, and `atlas worktree` CLI/RPC commands.

**Reference:** `C:\workspaces\AtlasTerm\docs\specs\07-worktrees.md` and `19-worktree-bootstrap.md`.

**Depends on:** `02-ipc-router-and-atlas-cli.md`, `03-agent-hooks-and-path-install.md`.

---

## 1. `GitWorktrees` (`crates/atlasterm-core/src/git/worktrees.rs` & `crates/atlasterm-win/`)

1. **Trait-Injected `CommandRunner`:**
   - All git subprocess invocations go through a `CommandRunner` trait so porcelain parsing and error paths are unit-tested headlessly.
   - The real Windows runner in `atlasterm-win` executes `git.exe` with `CREATE_NO_WINDOW` (`0x0800_0000`) so zero console windows ever flash!
2. **Operations:**
   - `repo_root(path) -> Option<PathBuf>` and `current_branch(path) -> Option<String>`
   - `status(path) -> GitStatus { branch, ahead, behind, dirty_count }` (parsed from `git status --porcelain=v2 --branch`)
   - `list(repo_root) -> Result<Vec<WorktreeInfo>>` (parsed from `git worktree list --porcelain`, normalizing Windows `/` and `\` paths)
   - `create(repo_root, branch, base: Option<&str>, location: Option<&Path>) -> Result<PathBuf>`:
     - Default location: `%USERPROFILE%\.atlasterm\worktrees\<repo-name>\<branch-slug>` (mapping `/` and `\` in branch names to `-`,configurable via `AppConfig.worktree_dir`).
     - Uses `git worktree add -b <branch> <dest> [<base>]` when the branch does not exist yet, or `git worktree add <dest> <branch>` when it already exists.
   - `remove(path, force: bool) -> Result<()>`:
     - Checks `status(path).dirty_count`; refuses with a typed `DirtyWorktree` error when `dirty_count > 0 && !force`.
     - Runs `git worktree remove [--force] <path>`; **never** deletes the git branch.

---

## 2. `WorktreeBootstrap` & Windows Junction Support (`crates/atlasterm-core/src/git/bootstrap.rs`)

1. **Config Loader (`MiniYAML`):**
   - Reads `<repo_root>\.atlasterm.yaml` if present; otherwise falls back to `<repo_root>\.aifactory\project.yaml` (`worktree:` section). Missing file or missing `worktree:` key = no bootstrap.
   - Schema:
     ```yaml
     worktree:
       copy:  [".env", ".env.local", "config/local.json"]
       link:  ["node_modules", "target", ".build"]
       setup: "npm ci"
       env:   { ATLASTERM_WORKTREE: "1" }
     ```
2. **Path Safety & Plan (`plan` + `apply`):**
   - Reject absolute paths, drive prefixes (`C:`), UNC paths, and `..` traversal components (recording `SkipReason::EscapesRepo`); skip missing sources and already-existing destinations without overwriting.
   - **Windows Directory Linking Without Admin Elevation:** On Windows, directory `symlink_dir` requires Developer Mode or `SeCreateSymbolicLinkPrivilege`, whereas **NTFS Directory Junctions** work for every standard Windows user without admin elevation! For directory entries in `link:`, attempt relative directory symlink first and automatically fall back to creating an NTFS junction (and file hardlink/copy fallback for files if symlink privilege is unavailable).

---

## 3. UI (`NewWorktreeModal`, `RemoveWorktreeModal`, Inspector Git Status) & RPC/CLI

1. **`New Worktree…` Modal (`Ctrl+Alt+G` — `ui/src/shell/NewWorktreeModal.tsx`):**
   - Bind `Ctrl+Alt+G` in `keymap.ts` and add *New Worktree…* to section context menus.
   - Fields: Repository picker (open sections that are git repos), Branch name input (auto-suggested `agent/<kind>-<yyyymmdd-hhmm>`), Base branch input (defaults to current branch), optional *Launch agent* picker (`None (plain shell)` or any manifest), and *Bootstrap from `.atlasterm.yaml`* checkbox with collapsible preview of planned copies/links/setup command.
   - On Create: creates the worktree → applies `copy`/`link` bootstrap → creates a new worktree Section grouped under its parent repo with one pane (`env` applied) → runs `setup` command first if configured, then launches the chosen agent!
2. **Sidebar `Remove Worktree…` & Inspector Git Status:**
   - Sidebar context menu on worktree sections offers *Remove Worktree…* (confirmation modal showing dirty file count & ahead commits, *Force (discard uncommitted changes)* checkbox; closes the section's panes and removes the worktree) and *Reveal in File Explorer* (`explorer.exe`).
   - Inspector ▸ Info ▸ Section displays live `branch`, `ahead/behind`, `dirty count` (refreshed every 10 s and on command end), plus bootstrap summary & *Re-run setup* button when applicable.
3. **RPC & `atlas worktree` CLI:**
   - Replace the `"worktrees arrive with spec 07"` placeholder in `APIRouter` with `worktree.list`, `worktree.create { repo, branch, base?, location?, bootstrap?, agent? }`, `worktree.open { path, label? }`, and `worktree.remove { path, force? }`, plus `atlas worktree list|create|open|remove` in `atlas-cli`.

---

## Acceptance & Verification

- Unit tests with scripted `CommandRunner` and temp directories verify porcelain parsing (Windows paths with spaces), branch slugging, dirty refusal vs force removal, `MiniYAML` parsing + `.aifactory/project.yaml` fallback, path-traversal rejection, Windows NTFS junction creation without admin privileges, and `APIRouter` `worktree.*` methods.
- `pwsh -NoProfile -File scripts/check.ps1` passes cleanly.
