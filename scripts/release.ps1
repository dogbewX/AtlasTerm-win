#!/usr/bin/env pwsh
# Builds AtlasTerm for Windows portable release archive + Inno Setup installer (AtlasTerm.exe + atlas.exe + bundled agent hooks).
# Emits aiFactory step markers (::step / ::step-done / ::step-skipped) for tests, build, sign, package, tag, publish and sync.
# Skips the tests step when $env:AIFACTORY_SUITE_PASSED_SHA equals the current HEAD.
param(
    [string]$Version = '',
    [string]$Runtime = 'win-x64',
    [switch]$SkipInstaller,
    [switch]$Publish,
    [switch]$SkipPublish,
    [string]$Repo = 'dogbewX/AtlasTerm-win',
    [string]$CertPath = $env:ATLAS_SIGN_PFX,
    [string]$CertPassword = $env:ATLAS_SIGN_PASSWORD,
    [string]$TimestampUrl = 'http://timestamp.digicert.com'
)

$ErrorActionPreference = 'Stop'
$shouldPublish = (-not $SkipPublish) -and ($Publish.IsPresent -or ($env:AIFACTORY_RELEASE -eq '1'))
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$uiDir = Join-Path $repoRoot 'ui'
$distDir = Join-Path $repoRoot 'dist'
$stageDir = Join-Path $repoRoot ("build.noindex\publish-" + $Runtime + "-" + [Guid]::NewGuid().ToString('N').Substring(0, 8))

$cargoBin = Join-Path $env:USERPROFILE '.cargo\bin'
if ((Test-Path $cargoBin) -and ($env:PATH -notlike "*$cargoBin*")) {
    $env:PATH = "$cargoBin;$env:PATH"
}
$nodeDir = 'C:\Program Files\nodejs'
if ((Test-Path $nodeDir) -and ($env:PATH -notlike "*$nodeDir*")) {
    $env:PATH = "$nodeDir;$env:PATH"
}

function Resolve-GhExe {
    $cmd = Get-Command gh -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    foreach ($cand in @(
        "$env:LOCALAPPDATA\Microsoft\WinGet\Packages\GitHub.cli_Microsoft.Winget.Source_8wekyb3d8bbwe\bin\gh.exe",
        "$env:LOCALAPPDATA\Microsoft\WinGet\Links\gh.exe",
        'C:\Program Files\GitHub CLI\gh.exe'
    )) {
        if (Test-Path $cand) { return $cand }
    }
    throw 'GitHub CLI (gh.exe) not found on PATH.'
}

if ([string]::IsNullOrWhiteSpace($Version)) {
    if (-not [string]::IsNullOrWhiteSpace($env:AIFACTORY_RELEASE_VERSION)) {
        $Version = $env:AIFACTORY_RELEASE_VERSION.Trim().TrimStart('v')
    } else {
        $conf = Join-Path $repoRoot 'crates\atlasterm-app\tauri.conf.json'
        $Version = [string]((Get-Content -Raw -LiteralPath $conf | ConvertFrom-Json).version)
    }
}

$tag = "v$Version"
$zipPath = Join-Path $distDir "AtlasTerm-$Version-$Runtime.zip"
$installerPath = Join-Path $distDir "AtlasTerm-$Version-setup-x64.exe"

if (-not $env:CARGO_TARGET_DIR) {
    $baseCache = if ($env:LOCALAPPDATA) { $env:LOCALAPPDATA } else { Join-Path $env:USERPROFILE 'AppData\Local' }
    $env:CARGO_TARGET_DIR = Join-Path $baseCache 'AtlasTerm-build-cache\target'
}

New-Item -ItemType Directory -Force -Path $distDir | Out-Null

function Invoke-SignTool([string]$FilePath) {
    if ([string]::IsNullOrWhiteSpace($CertPath) -or -not (Test-Path $CertPath)) { return $false }
    $signtool = Get-Command signtool.exe -ErrorAction SilentlyContinue
    if (-not $signtool) {
        Write-Warning "signtool.exe not found on PATH; skipping Authenticode signing for $FilePath"
        return $false
    }
    $signArgs = @('sign', '/fd', 'SHA256', '/f', $CertPath, '/tr', $TimestampUrl, '/td', 'SHA256')
    if (-not [string]::IsNullOrWhiteSpace($CertPassword)) {
        $signArgs += @('/p', $CertPassword)
    }
    $signArgs += $FilePath
    & $signtool.Source @signArgs | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "signtool failed for $FilePath" }
    return $true
}

# --- tests ---
Write-Output '::step tests'
$headSha = (git -C $repoRoot rev-parse HEAD 2>$null)
if (-not [string]::IsNullOrWhiteSpace($env:AIFACTORY_SUITE_PASSED_SHA) -and $env:AIFACTORY_SUITE_PASSED_SHA.Trim() -eq "$headSha".Trim()) {
    Write-Output "Suite already passed at $headSha; skipping tests"
    Write-Output "::step-skipped tests reused suite from $headSha"
} else {
    & pwsh -NoProfile -File (Join-Path $PSScriptRoot 'check.ps1')
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    Write-Output '::step-done tests'
}

try {
    # --- build ---
    Write-Output '::step build'
    Write-Output "=== Building AtlasTerm $Version ($Runtime) ==="
    if (-not (Test-Path (Join-Path $uiDir 'node_modules'))) {
        npm --prefix $uiDir ci --no-audit --no-fund
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    }
    npm --prefix $uiDir run build
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    Push-Location $repoRoot
    try {
        cargo build --release -p atlasterm-app -p atlas-cli
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    } finally {
        Pop-Location
    }

    New-Item -ItemType Directory -Force -Path $stageDir | Out-Null
    $releaseBinDir = Join-Path $env:CARGO_TARGET_DIR 'release'
    Copy-Item (Join-Path $releaseBinDir 'AtlasTerm.exe') (Join-Path $stageDir 'AtlasTerm.exe') -Force
    Copy-Item (Join-Path $releaseBinDir 'atlas.exe') (Join-Path $stageDir 'atlas.exe') -Force
    $hooksSrc = Join-Path $repoRoot 'resources\hooks'
    if (Test-Path $hooksSrc) {
        Copy-Item $hooksSrc (Join-Path $stageDir 'hooks') -Recurse -Force
    }
    Write-Output '::step-done build'

    # --- sign ---
    Write-Output '::step sign'
    $s1 = Invoke-SignTool (Join-Path $stageDir 'AtlasTerm.exe')
    $s2 = Invoke-SignTool (Join-Path $stageDir 'atlas.exe')
    if ($s1 -or $s2) {
        Write-Output '::step-done sign'
    } else {
        Write-Output '::step-skipped sign'
    }

    # --- package ---
    Write-Output '::step package'
    if (Test-Path $zipPath) { Remove-Item -Force $zipPath }
    Compress-Archive -Path "$stageDir\*" -DestinationPath $zipPath -CompressionLevel Optimal
    Write-Output "RELEASE VERSION: $Version"
    Write-Output "RELEASE ARTIFACT: $zipPath"
    $releaseAssets = @($zipPath)

    if (-not $SkipInstaller) {
        $iscc = @(
            "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
            'C:\Program Files (x86)\Inno Setup 6\ISCC.exe',
            'C:\Program Files\Inno Setup 6\ISCC.exe'
        ) | Where-Object { Test-Path $_ } | Select-Object -First 1

        if (-not $iscc) {
            $cmd = Get-Command ISCC.exe -ErrorAction SilentlyContinue
            if ($cmd) { $iscc = $cmd.Source }
        }

        if (-not $iscc) {
            throw 'Inno Setup 6 (ISCC.exe) not found. Install via: winget install --id JRSoftware.InnoSetup --scope user'
        }

        $issPath = Join-Path $repoRoot 'installer\AtlasTerm.iss'
        Write-Output '=== Building Inno Setup Installer ==='
        & $iscc "/DAppVersion=$Version" "/DPublishDir=$stageDir" "/DOutputDir=$distDir" $issPath
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

        Invoke-SignTool $installerPath | Out-Null
        Write-Output "RELEASE ARTIFACT: $installerPath"
        $releaseAssets += $installerPath
    }
    Write-Output '::step-done package'

    if ($shouldPublish) {
        # --- tag ---
        Write-Output '::step tag'
        $existingTag = (git -C $repoRoot tag -l $tag)
        if (-not $existingTag) {
            git -C $repoRoot tag -a $tag -m "Release $tag"
            if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        }
        $env:GIT_TERMINAL_PROMPT = '0'
        git -C $repoRoot push origin $tag
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        Write-Output "RELEASE TAG: $tag"
        Write-Output '::step-done tag'

        # --- publish ---
        Write-Output '::step publish'
        $ghExe = Resolve-GhExe
        $releaseUrl = "https://github.com/$Repo/releases/tag/$tag"
        & $ghExe release view $tag --repo $Repo *> $null
        if ($LASTEXITCODE -eq 0) {
            & $ghExe release upload $tag @releaseAssets --repo $Repo --clobber
            if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        } else {
            & $ghExe release create $tag @releaseAssets --repo $Repo --title "AtlasTerm $tag" --generate-notes
            if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        }
        Write-Output "RELEASE URL: $releaseUrl"
        Write-Output "::link GitHub Release $releaseUrl"
        Write-Output '::step-done publish'

        # --- sync ---
        if (-not $SkipInstaller -and (Test-Path $installerPath)) {
            Write-Output '::step sync'
            & pwsh -NoProfile -File (Join-Path $PSScriptRoot 'sync-suite.ps1') -Version $Version -Installer $installerPath -Zip $zipPath
            if ($LASTEXITCODE -ne 0) {
                Start-Sleep -Seconds 3
                & pwsh -NoProfile -File (Join-Path $PSScriptRoot 'sync-suite.ps1') -Version $Version -Installer $installerPath -Zip $zipPath
                if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
            }
            Write-Output '::link AtlasSuite https://github.com/dogbewX/AtlasSuite'
            Write-Output '::step-done sync'
        }
    }
} finally {
    if (Test-Path $stageDir) {
        Remove-Item -Recurse -Force $stageDir -ErrorAction SilentlyContinue
    }
}
