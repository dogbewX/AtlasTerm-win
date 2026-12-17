# Worktree Bootstrap (`.atlasterm.yaml`)

AtlasTerm can create a managed git worktree for an agent (New Worktree, `Ctrl+Alt+G`, or `atlas worktree create`) and prepare it from a small config in the repository. This page covers the config format and the safety rules. Code: `crates/atlasterm-core/src/git/{worktrees,bootstrap,mini_yaml}.rs` and `crates/atlasterm-win/src/{git_runner,worktree_fs}.rs`.

## Where worktrees go

The default location is `%USERPROFILE%\.atlasterm\worktrees\<repo>\<branch-slug>`. `<repo>` is the leaf name of the main checkout. `<branch-slug>` is the branch with `/`, `\` and `< > : " | ? *` replaced by `-`, so `agent/claude-20261216-0918` becomes `agent-claude-20261216-0918`. An existing destination is never overwritten. A new branch is created from the base branch (`git worktree add -b`), and an existing branch is checked out as it is.

## Config file

AtlasTerm reads the `worktree:` key from the first of these files that exists at the repository root:

1. `.atlasterm.yaml`
2. `.aifactory/project.yaml` (fallback, so aiFactory projects can share one file)

If the file is missing, or has no `worktree:` key, the worktree is created without bootstrap. Other top-level keys are ignored.

```yaml
worktree:
  copy:  [".env", ".env.local", "config/local.json"]
  link:
    - node_modules
    - target
  setup: "npm ci"
  env:   { ATLASTERM_WORKTREE: "1", MODE: "dev" }
```

| Key | Type | Meaning |
|---|---|---|
| `copy` | list of paths | Files or directories copied from the main checkout into the worktree. Directories are copied recursively without following reparse points. |
| `link` | list of paths | Files or directories linked into the worktree instead of copied (large, shareable folders such as `node_modules` or `target`). |
| `setup` | string | Command typed into the new pane's shell, so you see its output. The agent launch, if any, runs after it on the same line (`setup; agent` in PowerShell and Git Bash, `setup & agent` in CMD), whatever setup's exit code. |
| `env` | map of strings | Environment variables added to every pane spawned in the worktree section, including after restart. Variables AtlasTerm sets itself (`ATLASTERM_*`) win. |

Unknown keys under `worktree:` produce a warning and are otherwise ignored.

### YAML subset

The parser (MiniYAML) is hand-written and supports only what the config needs: nested maps by indentation, block lists (`- x`), flow lists (`[a, "b"]`), flow maps (`{ K: "v" }`), single- and double-quoted strings, and `#` comments. Tab indentation and duplicate keys in one map are errors.

### Literal paths only

Entries are literal paths relative to the repository root. Globs (`*`, `**`, `?`) are not supported in v1; `"*.env"` means a file named `*.env`.

## Path safety

Each entry is normalized from `/` to `\` and then skipped with reason `escapesRepo` if it is:

- absolute or rooted (`\x`, `/etc`);
- drive-prefixed (`C:\x`, `C:x`);
- a UNC path (`\\server\share`);
- contains a `..` component;
- contains a `:` (blocks NTFS alternate data streams).

A source whose canonical path leaves the repository (through a symlink or junction) is also `escapesRepo`. Other skip reasons are `sourceMissing` and `destinationExists`. Bootstrap never overwrites an existing file or folder in the worktree.

## Linking order

For `link:` entries AtlasTerm tries, in order:

- **Directories:** a relative directory symlink, then an NTFS junction to the absolute source. Symlinks need Developer Mode or admin rights (`ERROR_PRIVILEGE_NOT_HELD`, 1314); junctions do not, so the junction fallback works for every user.
- **Files:** a file symlink, then a hardlink, then a plain copy.

The bootstrap report lists what was copied, how each link was made (`symlink`, `junction`, `hardlink`, `copy`) and what was skipped and why. The New Worktree modal shows the same plan as a preview before you create.

## Remove safety

Removing a worktree (Remove Worktree, or `atlas worktree remove`):

1. Refuses the main worktree.
2. Refuses a worktree with uncommitted changes unless you pass force (`Force (discard uncommitted changes)` / `--force`). A forced removal deletes the worktree folder, including uncommitted changes and copied files such as `.env`.
3. Closes the section's terminals first, because Windows will not delete a folder that is a process's working directory.
4. **Unlinks every bootstrap symlink and junction before `git worktree remove`.** Only the link itself is removed; its target is never entered, so a forced removal can never delete the main checkout's `node_modules` or `target`.
5. Runs `git worktree remove [--force]`. If git fails, the section stays and the error is shown.

The git branch is **never deleted**. Delete or merge it yourself when you are done.
