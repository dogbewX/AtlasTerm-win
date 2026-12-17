# Releasing AtlasTerm for Windows

Windows builds are published to the public [dogbewX/AtlasSuite](https://github.com/dogbewX/AtlasSuite) repo, the
download hub shared by every Atlas app. AtlasSuite holds no GitHub releases or tags: binaries live under
`releases/<platform>/<slug>/` and `versions.json` at its root tells each app about new versions.

## Sync to AtlasSuite

`scripts/sync-suite.ps1` (PowerShell 7) is the merge-only Windows counterpart of the macOS `scripts/sync-suite.sh`. It
consumes artifacts that already exist (for example the NSIS installer from a Tauri release build); it does not build,
sign or download anything.

```powershell
# Real sync: clone AtlasSuite, replace releases/windows/atlasterm/, merge versions.json, commit and push
pwsh -NoProfile -File scripts/sync-suite.ps1

# Show the plan without copying, committing or pushing anything
pwsh -NoProfile -File scripts/sync-suite.ps1 -DryRun

# Print the merged versions.json for a local file (no git, no network)
pwsh -NoProfile -File scripts/sync-suite.ps1 -RenderVersions <current-versions.json> -Installer <exe>
```

| Parameter | Default |
| --- | --- |
| `-Version` | `version` from `crates/atlasterm-app/tauri.conf.json` |
| `-Installer <path>` | newest `*.exe` under `<CARGO_TARGET_DIR or target>\release\bundle\nsis\` whose name contains the version |
| `-Zip <path>` | none (optional portable zip) |
| `-Released <yyyy-MM-dd>` | today (UTC) |
| `-SuiteRepo` | `https://github.com/dogbewX/AtlasSuite.git` |
| `-Branch` | `main` |
| `-DryRun` | off |
| `-RenderVersions <file>` | off |

What a sync changes, and nothing else:

- `releases/windows/atlasterm/` is deleted and recreated with the installer (and zip).
- `versions.json`: only `apps.atlasterm.windows` is set. A missing or unparsable file counts as
  `{"schema":1,"apps":{}}`; `apps.atlasterm` is created as `{"name":"AtlasTerm"}` (appended) when absent. The mac
  fields of `apps.atlasterm` (`version`, `released`, `dmg`, `zip`, …), every other app (including apps the script does
  not know) and key order are kept exactly. The file is written with 2-space indent, relaxed escaping and a trailing
  newline, so an unchanged sync produces no diff.
- `README.md`, `releases/mac/` and other apps' folders are never touched. Before committing, `git status --porcelain`
  may list only `releases/windows/atlasterm/` and `versions.json`; anything else aborts with exit 1 and no push.
- The commit is `Sync AtlasSuite: AtlasTerm for Windows <version>`; when nothing changed the script prints
  `AtlasSuite is up to date` and neither commits nor pushes.
- A missing installer fails with `error: AtlasTerm for Windows: installer not found; nothing synced` (exit 1).

### `apps.atlasterm.windows`

```json
{
  "schema": 1,
  "apps": {
    "atlasterm": {
      "name": "AtlasTerm",
      "version": "2.0.6",
      "released": "2026-11-20",
      "dmg": "https://github.com/dogbewX/AtlasSuite/raw/main/releases/mac/atlasterm/AtlasTerm-2.0.6.dmg",
      "zip": "https://github.com/dogbewX/AtlasSuite/raw/main/releases/mac/atlasterm/AtlasTerm-2.0.6.zip",
      "windows": {
        "version": "0.2.0",
        "released": "2026-12-20",
        "installer": "https://github.com/dogbewX/AtlasSuite/raw/main/releases/windows/atlasterm/AtlasTerm_0.2.0_x64-setup.exe",
        "zip": "https://github.com/dogbewX/AtlasSuite/raw/main/releases/windows/atlasterm/AtlasTerm_0.2.0_x64.zip"
      }
    }
  }
}
```

- The top-level `version`, `released`, `dmg` and `zip` belong to the macOS app and are written by its own sync.
- `windows.version` (no `v`) and `windows.released` (`YYYY-MM-DD`) take precedence over the mac fields, so the two
  platforms can ship different versions. `windows.installer` is required; `windows.zip` appears only with `-Zip`.
- The app's update checker only offers URLs under `https://github.com/dogbewX/AtlasSuite/` and only opens them in the
  browser (see `docs/ARCHITECTURE.md` §4.4).

### Dry-run output

```text
AtlasTerm for Windows 0.2.0 (2026-12-20): releases/windows/atlasterm/AtlasTerm_0.2.0_x64-setup.exe
remove: releases/windows/atlasterm/AtlasTerm_0.1.0_x64-setup.exe
add: releases/windows/atlasterm/AtlasTerm_0.2.0_x64-setup.exe
keep: atlasimage, atlastext

versions.json:
{ …merged JSON… }

dry run: nothing copied or pushed
```

There is one `remove:` line per file currently in `releases/windows/atlasterm/`, one `add:` line per artifact, and
`keep: none` when AtlasSuite lists no other app.

### Tests

`scripts/test-sync-suite.ps1` needs only `git` and `pwsh` (no network, no `gh`). It renders
`scripts/fixtures/sync-suite/versions.json`, then runs a dry run and two real syncs against a local bare repo, and
prints `sync-suite tests: ok`. `scripts/check.ps1` runs it in the full (non-`-Quick`) path.

## License agreement

The Atlas Suite End User License Agreement shipped with the app is
`crates/atlasterm-core/assets/eula/atlas-suite-eula.md` (EULA version 1). Bumping `EULA_VERSION` in
`crates/atlasterm-core/src/eula.rs` makes every user accept the agreement again on next launch.
