#!/usr/bin/env pwsh
# Unified Rust workspace verification script for AtlasTerm-win.
# Used by local devs and aiFactory (`checks` and `quick_check`).

param(
    [switch]$Quick
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path

# Ensure user-installed Rust (`~/.cargo/bin`) is on PATH even for background services
# started prior to toolchain installation.
$cargoBin = Join-Path $env:USERPROFILE '.cargo\bin'
if ((Test-Path $cargoBin) -and ($env:PATH -notlike "*$cargoBin*")) {
    $env:PATH = "$cargoBin;$env:PATH"
}

# Share a single Cargo target cache across isolated git worktrees when not overridden,
# avoiding redundant multi-GB rebuilds of Win32 crates per worktree.
if (-not $env:CARGO_TARGET_DIR) {
    $baseCache = if ($env:LOCALAPPDATA) { $env:LOCALAPPDATA } else { Join-Path $env:USERPROFILE 'AppData\Local' }
    $env:CARGO_TARGET_DIR = Join-Path $baseCache 'AtlasTerm-build-cache\target'
}

function Invoke-Step {
    param([string]$Name, [scriptblock]$Command)
    Write-Host "== $Name"
    & $Command
    if ($LASTEXITCODE -ne 0) {
        Write-Error "$Name failed with exit code $LASTEXITCODE"
        exit $LASTEXITCODE
    }
}

# Cargo hashes workspace crates by their repo-relative path, so every worktree sharing the
# target cache writes the same artifact slots. Another worktree's newer build then looks
# fresh here. Bumping each crate root's mtime forces the workspace crates (not crates.io
# dependencies) to rebuild from this checkout.
Get-ChildItem -Path (Join-Path $root 'crates\*\src\*.rs') -File |
    Where-Object { $_.Name -in 'lib.rs', 'main.rs' } |
    ForEach-Object { $_.LastWriteTime = Get-Date }

if ($Quick) {
    Invoke-Step 'Rust quick typecheck (cargo check)' {
        Push-Location $root
        try {
            cargo check --workspace --all-targets
        } finally {
            Pop-Location
        }
    }
} else {
    # Another worktree sharing the target cache can briefly hold the same test executable open,
    # making Windows refuse to launch it (os error 32) or the linker refuse to overwrite it
    # (LNK1104). Retry only those failures.
    Invoke-Step 'Rust workspace unit & fixture tests (cargo test)' {
        Push-Location $root
        try {
            for ($attempt = 1; $attempt -le 3; $attempt++) {
                $locked = $false
                cargo test --workspace 2>&1 | ForEach-Object {
                    $line = "$_"
                    Write-Host $line
                    if ($line -match 'os error 32|LNK1104') { $locked = $true }
                }
                if ($LASTEXITCODE -eq 0 -or -not $locked -or $attempt -eq 3) { break }
                Write-Host "== cargo test hit a locked test executable; retrying ($attempt/3)"
                Start-Sleep -Seconds (10 * $attempt)
            }
        } finally {
            Pop-Location
        }
    }

    Invoke-Step 'Rust lints (cargo clippy)' {
        Push-Location $root
        try {
            cargo clippy --workspace --all-targets -- -D warnings
        } finally {
            Pop-Location
        }
    }

    Invoke-Step 'AtlasSuite sync script tests (test-sync-suite.ps1)' {
        pwsh -NoProfile -File (Join-Path $PSScriptRoot 'test-sync-suite.ps1')
    }
}

Write-Host 'AtlasTerm-win check: ok'
