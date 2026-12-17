#!/usr/bin/env pwsh
#Requires -Version 7
# Syncs a locally built AtlasTerm for Windows release into the public dogbewX/AtlasSuite repo and merges it
# with what is there: only releases/windows/atlasterm/ and apps.atlasterm.windows in versions.json change.
# Every other app, every other key of apps.atlasterm (the mac version/released/dmg/zip), README.md and
# releases/mac/ are kept exactly as they are. Windows counterpart of the macOS scripts/sync-suite.sh.
#
# Usage: scripts/sync-suite.ps1 [-Version <v>] [-Installer <exe>] [-Zip <zip>] [-Released <yyyy-MM-dd>]
#                               [-SuiteRepo <url>] [-Branch <name>] [-DryRun]
#        scripts/sync-suite.ps1 -RenderVersions <current-versions.json> [-Version ...] [-Installer ...] ...
#
# -RenderVersions prints the merged versions.json to stdout (no git, no network). -DryRun clones AtlasSuite
# read-only and prints the plan; neither ever commits or pushes.
param(
    [string]$Version,
    [string]$Installer,
    [string]$Zip,
    [string]$Released,
    [string]$SuiteRepo = 'https://github.com/dogbewX/AtlasSuite.git',
    [string]$Branch = 'main',
    [switch]$DryRun,
    [string]$RenderVersions
)

$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)

$SelfSlug = 'atlasterm'
$SelfName = 'AtlasTerm'
$DisplayName = 'AtlasTerm for Windows'
$ReleaseDir = "releases/windows/$SelfSlug"
$EmptyVersions = '{"schema":1,"apps":{}}'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path

function Write-Line([string]$Text) {
    [Console]::Out.Write($Text + "`n")
}

function Stop-Sync([string]$Message) {
    [Console]::Error.WriteLine("error: $Message")
    exit 1
}

function Resolve-AppVersion {
    # [workspace.package] version in the root Cargo.toml.
    $manifest = Join-Path $root 'Cargo.toml'
    $m = [regex]::Match((Get-Content -Raw -LiteralPath $manifest), '(?ms)^\[workspace\.package\][^\[]*?^version\s*=\s*"([^"]+)"')
    if (-not $m.Success) { Stop-Sync "no [workspace.package] version in $manifest" }
    return $m.Groups[1].Value
}

function Resolve-Installer([string]$Ver) {
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
    $nsis = Join-Path $target 'release/bundle/nsis'
    if (-not (Test-Path -LiteralPath $nsis -PathType Container)) { return $null }
    $found = Get-ChildItem -LiteralPath $nsis -Filter '*.exe' -File |
        Where-Object { $_.Name.Contains($Ver) } |
        Sort-Object LastWriteTimeUtc -Descending |
        Select-Object -First 1
    if ($found) { return $found.FullName }
    return $null
}

# Parses versions.json text; a missing, unparsable or apps-less file counts as {"schema":1,"apps":{}}.
function Read-Versions([string]$Text) {
    $node = $null
    if ($Text) {
        try {
            $node = [System.Text.Json.Nodes.JsonNode]::Parse($Text)
        } catch {
            $node = $null
        }
    }
    if (-not ($node -is [System.Text.Json.Nodes.JsonObject]) -or
        -not ($node['apps'] -is [System.Text.Json.Nodes.JsonObject])) {
        $node = [System.Text.Json.Nodes.JsonNode]::Parse($EmptyVersions)
    }
    # The leading comma stops PowerShell from enumerating the JsonObject into key/value pairs.
    return , $node
}

function New-JsonString([string]$Value) {
    return [System.Text.Json.Nodes.JsonValue]::Create($Value)
}

# Returns the merged versions.json text (2-space indent, relaxed escaping, LF, trailing newline).
function Merge-Versions([string]$CurrentText, [string]$InstallerName, [string]$ZipName) {
    $doc = Read-Versions $CurrentText
    $apps = $doc['apps']
    $rawBase = "https://github.com/dogbewX/AtlasSuite/raw/$Branch/$ReleaseDir"

    $app = $apps[$SelfSlug]
    if (-not ($app -is [System.Text.Json.Nodes.JsonObject])) {
        $app = [System.Text.Json.Nodes.JsonObject]::new()
        $app['name'] = New-JsonString $SelfName
        # Assigning through the indexer replaces in place, or appends a new entry at the end.
        $apps[$SelfSlug] = $app
    }

    $windows = [System.Text.Json.Nodes.JsonObject]::new()
    $windows['version'] = New-JsonString $Version
    $windows['released'] = New-JsonString $Released
    $windows['installer'] = New-JsonString "$rawBase/$InstallerName"
    if ($ZipName) {
        $windows['zip'] = New-JsonString "$rawBase/$ZipName"
    }
    $app['windows'] = $windows

    $options = [System.Text.Json.JsonSerializerOptions]::new()
    $options.WriteIndented = $true
    $options.IndentSize = 2
    $options.NewLine = "`n"
    $options.Encoder = [System.Text.Encodings.Web.JavaScriptEncoder]::UnsafeRelaxedJsonEscaping
    return $doc.ToJsonString($options) + "`n"
}

function Get-KeepLine([string]$CurrentText) {
    $doc = Read-Versions $CurrentText
    $others = @()
    foreach ($pair in $doc['apps']) {
        if ($pair.Key -ne $SelfSlug) { $others += $pair.Key }
    }
    if ($others.Count -eq 0) { return 'keep: none' }
    return 'keep: ' + ($others -join ', ')
}

function Read-TextOrEmpty([string]$Path) {
    if ($Path -and (Test-Path -LiteralPath $Path -PathType Leaf)) {
        return [System.IO.File]::ReadAllText($Path)
    }
    return ''
}

function Invoke-Git {
    & git @args
    if ($LASTEXITCODE -ne 0) { Stop-Sync "git $($args[0]) failed with exit code $LASTEXITCODE" }
}

# ---- Inputs ----
if (-not $Version) { $Version = Resolve-AppVersion }
if (-not $Released) { $Released = [DateTime]::UtcNow.ToString('yyyy-MM-dd') }
if ($Released -notmatch '^\d{4}-\d{2}-\d{2}$') { Stop-Sync "-Released must be yyyy-MM-dd: $Released" }

if (-not $Installer) { $Installer = Resolve-Installer $Version }
if (-not $Installer -or -not (Test-Path -LiteralPath $Installer -PathType Leaf)) {
    Stop-Sync "${DisplayName}: installer not found; nothing synced"
}
if ($Zip -and -not (Test-Path -LiteralPath $Zip -PathType Leaf)) {
    Stop-Sync "${DisplayName}: zip not found; nothing synced"
}
$installerName = Split-Path -Leaf $Installer
$zipName = if ($Zip) { Split-Path -Leaf $Zip } else { '' }

# ---- Render mode: no git, no network ----
if ($PSBoundParameters.ContainsKey('RenderVersions')) {
    [Console]::Out.Write((Merge-Versions (Read-TextOrEmpty $RenderVersions) $installerName $zipName))
    exit 0
}

# ---- Dry run and real run ----
if (-not (Get-Command git -ErrorAction SilentlyContinue)) { Stop-Sync 'missing: git' }

$work = Join-Path ([System.IO.Path]::GetTempPath()) ('atlasterm-sync-suite-' + [Guid]::NewGuid().ToString('N'))
$clone = Join-Path $work 'suite'
try {
    New-Item -ItemType Directory -Force -Path $work | Out-Null
    & git -c advice.detachedHead=false clone --quiet --depth 1 --branch $Branch -c core.autocrlf=false $SuiteRepo $clone
    if ($LASTEXITCODE -ne 0) { Stop-Sync "could not clone $SuiteRepo ($Branch)" }

    $releasePath = Join-Path $clone $ReleaseDir
    $versionsPath = Join-Path $clone 'versions.json'
    $currentText = Read-TextOrEmpty $versionsPath
    $merged = Merge-Versions $currentText $installerName $zipName

    $existing = @()
    if (Test-Path -LiteralPath $releasePath -PathType Container) {
        $existing = @(Get-ChildItem -LiteralPath $releasePath -Recurse -File |
            ForEach-Object { [System.IO.Path]::GetRelativePath($clone, $_.FullName).Replace('\', '/') } |
            Sort-Object -CaseSensitive)
    }

    if ($DryRun) {
        Write-Line "$DisplayName $Version ($Released): $ReleaseDir/$installerName$(if ($zipName) { ", $ReleaseDir/$zipName" })"
        foreach ($file in $existing) { Write-Line "remove: $file" }
        Write-Line "add: $ReleaseDir/$installerName"
        if ($zipName) { Write-Line "add: $ReleaseDir/$zipName" }
        Write-Line (Get-KeepLine $currentText)
        Write-Line ''
        Write-Line 'versions.json:'
        [Console]::Out.Write($merged)
        Write-Line ''
        Write-Line 'dry run: nothing copied or pushed'
        exit 0
    }

    # Delete and recreate only releases/windows/atlasterm/, then copy the artifacts there.
    if (Test-Path -LiteralPath $releasePath) { Remove-Item -LiteralPath $releasePath -Recurse -Force }
    New-Item -ItemType Directory -Force -Path $releasePath | Out-Null
    Copy-Item -LiteralPath $Installer -Destination (Join-Path $releasePath $installerName)
    if ($Zip) { Copy-Item -LiteralPath $Zip -Destination (Join-Path $releasePath $zipName) }
    [System.IO.File]::WriteAllText($versionsPath, $merged, [System.Text.UTF8Encoding]::new($false))

    # Guard: nothing outside releases/windows/atlasterm/ and versions.json may have changed.
    $status = @(& git -C $clone status --porcelain --untracked-files=all)
    if ($LASTEXITCODE -ne 0) { Stop-Sync 'git status failed' }
    foreach ($line in $status) {
        if (-not $line) { continue }
        $paths = $line.Substring(3) -split ' -> '
        foreach ($p in $paths) {
            $p = $p.Trim('"')
            if ($p -ne 'versions.json' -and -not $p.StartsWith("$ReleaseDir/")) {
                Stop-Sync "unexpected change outside $ReleaseDir/ and versions.json: $p; nothing pushed"
            }
        }
    }

    Invoke-Git -C $clone add -A -- $ReleaseDir versions.json
    & git -C $clone diff --cached --quiet
    if ($LASTEXITCODE -eq 0) {
        Write-Line 'AtlasSuite is up to date'
        exit 0
    }

    Invoke-Git -C $clone commit --quiet -m "Sync AtlasSuite: $DisplayName $Version"
    & git -C $clone push --quiet origin "HEAD:$Branch"
    if ($LASTEXITCODE -ne 0) { Stop-Sync "could not push to $SuiteRepo ($Branch)" }
    Write-Line (& git -C $clone rev-parse HEAD)
    Write-Line 'https://github.com/dogbewX/AtlasSuite'
} finally {
    if (Test-Path -LiteralPath $work) {
        Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
    }
}
exit 0
