# AtlasTerm Agent Skill (Windows)

Short, imperative instructions for an AI coding agent running inside an AtlasTerm-Win terminal pane. Use the `atlas` CLI (`atlas.exe`) to inspect panes, coordinate sibling agents, query command/session history, subscribe to events, and send notifications.

## 1. Detect AtlasTerm (`ATLASTERM_PANE`)

Check whether you are running inside an AtlasTerm pane using the syntax for your shell:

```powershell
# PowerShell 5.1 / 7
$env:ATLASTERM_PANE
```

```cmd
:: Command Prompt (CMD)
echo %ATLASTERM_PANE%
```

```bash
# Git Bash / WSL
echo "$ATLASTERM_PANE"
```

- When `ATLASTERM_PANE` is set (for example `w1:p2`), pane-scoped commands (`pane read`, `pane run`, `pane send-text`, `pane send-keys`, `pane wait-for-output`, `pane split`, `pane zoom`, `pane process-info`, `pane processes`, `pane signal`, `pane report-agent`, `pane report-agent-session`, `pane report-metadata`, `ps`, `stop`) automatically default to your current pane when no pane ID is passed.
- AtlasTerm also exports `ATLASTERM_SOCKET` (default `\\.\pipe\atlasterm-<USERNAME>`). `atlas` connects to this Windows Named Pipe automatically.
- If `ATLASTERM_PANE` is unset, pass an explicit pane ID (`w<N>:p<K>`).

## 2. Public ID Format

AtlasTerm identifies workspaces/sections, tabs, and panes with short monotonic public IDs:

| Entity | Format | Example |
|---|---|---|
| Workspace / Section | `w<N>` | `w1` |
| Tab | `w<N>:t<M>` | `w1:t2` |
| Pane | `w<N>:p<K>` | `w1:p3` |

- Numbers are monotonic per workspace and are never reused after closing within a session.
- Moving a tab to another section (`atlas tab move w1:t2 w2`) assigns fresh tab and pane IDs under the destination section (for example `w1:t2` -> `w2:t1`); re-read IDs after a move.
- All API methods also accept internal UUIDs, and `--json` responses include both `id` (public ID) and `uuid`.

## 3. Common Recipes

### Panes

```powershell
# List all panes
atlas pane list

# Split the current pane (or a specific pane) right or down
atlas pane split right
atlas pane split w1:p1 down

# Run a command in a pane (appends Enter)
atlas pane run w1:p2 "cargo test -p atlasterm-core"

# Read terminal output (sources: visible, recent, detection)
atlas pane read --lines 40
atlas pane read w1:p2 --lines 100 --source recent
atlas pane read w1:p2 --lines 20 --source detection

# Wait for text or a regex pattern in pane output
atlas pane wait-for-output w1:p2 "test result: ok" --timeout 120

# Inspect or signal running processes in a pane
atlas ps w1:p2
atlas stop w1:p2 --signal interrupt
```

### Sibling Agents

`<agent>` resolves by pane public ID (`w1:p2`), custom label, or agent kind ID (when unique).

```powershell
# List detected agents
atlas agent list
atlas agent list --json

# Send a prompt to a sibling agent
atlas agent prompt w1:p2 "Run the linter and report failures."

# Prompt and wait synchronously until the agent finishes (state = done)
atlas agent prompt w1:p2 "Fix the build errors." --wait --timeout 600

# Wait until an agent reaches done, blocked, or idle
atlas agent wait w1:p2 --state done --timeout 600
atlas agent wait w1:p2 --state blocked --timeout 300
```

- If the agent is already `blocked`, `atlas agent prompt` fails immediately with exit code `1` and error code `agent_blocked` without sending text.
- `atlas agent wait` is pinned to the initial occupant PID observed when the call starts; if that process exits or is replaced, it fails with `not_found`.
- `--timeout` is in seconds (default 30 s).

### Report Own State & Session

```powershell
# Report agent state: working, blocked, done, idle, or none
atlas pane report-agent --agent claude --state working
atlas pane report-agent --agent claude --state done

# Report a resumable session ID
atlas pane report-agent-session --agent claude --session <session-id>
```

### Command Log & Session History

AtlasTerm records shell commands and agent sessions in `%LOCALAPPDATA%\AtlasTerm\sessions.db`.

```powershell
# Last 5 commands across all shells (newest first)
atlas commands --last 5

# Commands for a specific session or pane, with grep and captured output
atlas commands --session <id-prefix> --last 20 --output
atlas commands --pane w1:p1 --grep "cargo" --json

# List and inspect recorded sessions
atlas sessions list
atlas sessions list --agent claude --since 7d --resumable --json
atlas sessions show <id-prefix>
atlas sessions rename <id-prefix> "Feature work"
atlas sessions forget <id-prefix>
atlas sessions prune --older-than 30d
atlas sessions resume <id-prefix> --split
```

### Worktrees

Give each agent its own git worktree and section. `--repo` defaults to the current directory; relative paths resolve against it. Bootstrap from `.atlasterm.yaml` (or `.aifactory/project.yaml`) runs by default when a `worktree:` config exists; see [worktree-bootstrap.md](../worktree-bootstrap.md).

```powershell
# List worktrees of the current repo (PATH, BRANCH, HEAD, SECTION)
atlas worktree list
atlas worktree list --repo C:\src\app

# Create a worktree + section on a new branch and launch an agent in it
atlas worktree create agent/claude-20261216-0918 --base main --agent claude

# Create without bootstrap, at an explicit location
atlas worktree create fix/login --no-bootstrap --location "D:\wt\fix-login"

# Open an existing worktree as a section (focuses it if already open)
atlas worktree open ..\app-fix-login --label "Login fix"

# Remove a worktree (refused when dirty or main; branch is always kept)
atlas worktree remove ..\app-fix-login
atlas worktree remove ..\app-fix-login --force   # discards uncommitted changes
```

A dirty worktree returns `conflict` (`worktree has N uncommitted changes; pass force`). Worktree commands need AtlasTerm running.

### Notifications

```powershell
# General notice
atlas notify "Build complete"

# Notice with body, sound (none|done|request), and target pane
atlas notify "Build failed" --body "Check failures in w1:p2" --sound request --pane w1:p2
```

### Event Streaming

Subscribe to live NDJSON events over the Named Pipe:

```powershell
# Stream all events
atlas events subscribe

# Filter by exact event name or prefix.* wildcard
atlas events subscribe --filter "pane.*" --filter "tab.moved"
```

Events include `workspace.created|closed|renamed|focused`, `tab.created|closed|renamed|focused|moved`, `pane.created|closed|focused|agent_detected|agent_status_changed`, and `layout.updated`. If a subscriber falls behind by more than 1,000 events, the server emits `{"event":"events_lost","data":{}}` and closes the stream.

## 4. Machine-Readable Output (`--json`) and Exit Codes

Pass `--json` to any non-streaming command to print the raw RPC `result` as formatted JSON on stdout (no tables, no emoji).

Every `atlas` invocation returns a standard exit code:

| Exit code | Meaning | Details |
|:---:|---|---|
| `0` | OK | Command succeeded; output written to stdout. |
| `1` | API / I/O error | Server returned an error (`error: <code>: <message>` on stderr) or the pipe broke (`error: io_error: ...`). Error codes: `not_found`, `invalid_params`, `unsupported`, `conflict`, `agent_blocked`, `timeout`. |
| `2` | Usage error | Unknown command/flag or missing required argument; usage message printed to stderr. (`--help` exits `0`.) |
| `3` | Not running | Could not connect to the AtlasTerm Named Pipe; prints `AtlasTerm is not running` to stderr. |

## 5. Offline Behaviour

When AtlasTerm is not running (the Named Pipe does not exist), `atlas` automatically falls back to reading `%LOCALAPPDATA%\AtlasTerm\sessions.db` directly (and `%LOCALAPPDATA%\AtlasTerm\session.json` read-only when resolving `--pane <wN:pK>`):

- **Works offline (exit `0`):**
  - `atlas sessions list`
  - `atlas sessions show <id>`
  - `atlas sessions rename <id> <title>`
  - `atlas sessions forget <id>`
  - `atlas sessions prune --older-than <age>`
  - `atlas commands [--session <id>|--pane <id>] [--last N] [--grep <text>] [--output] [--json]`
- **Requires AtlasTerm running (exit `3`, `AtlasTerm is not running`):**
  - `atlas sessions resume <id>`
  - `atlas commands saved|save|delete|run`
  - All live `pane`, `tab`, `section`, `workspace`, `agent`, `snapshot`, `ps`, `stop`, `notify`, `server`, `events`, and `worktree` commands.

## 6. Windows Shell Quoting Notes

Commands sent to `atlas` pass through your current shell before reaching `atlas.exe`:

- **PowerShell 5.1 / 7:**
  - Use single quotes (`'...'`) for literal text containing `$`, `` ` ``, or double quotes so PowerShell does not expand variables (e.g. `atlas pane run w1:p2 'echo $env:PATH'`).
  - Inside double quotes (`"..."`), escape literal quotes as `` `" `` and literal dollar signs as `` `$ ``.
  - Note: Windows PowerShell 5.1 does not support `&&`; use `;` when chaining commands in a pane.
- **Command Prompt (CMD):**
  - CMD uses double quotes (`"..."`) for grouping; single quotes are passed literally as characters.
  - Escape special characters (`&`, `|`, `<`, `>`, `^`) outside quotes with `^`, and escape `%VAR%` inside batch scripts as `%%VAR%%`.
- **Git Bash / MSYS2:**
  - Standard POSIX quoting applies (`'...'` literal, `"..."` expands `$VAR`).
  - Prefix commands with `MSYS_NO_PATHCONV=1` when passing arguments that look like POSIX paths or Windows switches (for example `/c`) so MSYS2 does not rewrite them into Windows paths.
