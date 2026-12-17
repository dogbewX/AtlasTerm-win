#!/usr/bin/env pwsh
#Requires -Version 7
# Self-contained test for scripts/sync-suite.ps1: no network, no gh. Uses the fixture
# scripts/fixtures/sync-suite/versions.json and a local bare AtlasSuite repo in a temp dir.
# Prints `sync-suite tests: ok` and exits 0, or exits 1 on the first failure.

$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)

$sync = Join-Path $PSScriptRoot 'sync-suite.ps1'
$fixture = Join-Path $PSScriptRoot 'fixtures/sync-suite/versions.json'
$ReleaseDir = 'releases/windows/atlasterm'
$gitId = @('-c', 'user.name=AtlasTerm Test', '-c', 'user.email=atlasterm-test@example.invalid')

function Fail([string]$Message) {
    [Console]::Error.WriteLine("sync-suite tests: FAIL: $Message")
    exit 1
}

function Assert([bool]$Condition, [string]$Message) {
    if (-not $Condition) { Fail $Message }
}

function Invoke-TestGit {
    $out = & git @gitId @args 2>&1
    if ($LASTEXITCODE -ne 0) { Fail "git $($args -join ' ') failed: $($out -join "`n")" }
    return $out
}

# Runs sync-suite.ps1 in a child pwsh and returns @{ Code; Out } with stdout joined by LF.
function Invoke-Sync {
    $lines = & pwsh -NoProfile -File $sync @args
    $code = $LASTEXITCODE
    $text = (@($lines) -join "`n")
    if (@($lines).Count -gt 0) { $text += "`n" }
    return @{ Code = $code; Out = $text }
}

function Read-Json([string]$Text) {
    return , [System.Text.Json.Nodes.JsonNode]::Parse($Text)
}

function Get-Keys($Obj) {
    $keys = @()
    foreach ($pair in $Obj) { $keys += $pair.Key }
    return , $keys
}

$tmp = Join-Path ([System.IO.Path]::GetTempPath()) ('atlasterm-sync-suite-test-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $tmp | Out-Null

# Author/committer identity for the commit sync-suite.ps1 makes in its own clone.
$env:GIT_AUTHOR_NAME = 'AtlasTerm Test'
$env:GIT_AUTHOR_EMAIL = 'atlasterm-test@example.invalid'
$env:GIT_COMMITTER_NAME = 'AtlasTerm Test'
$env:GIT_COMMITTER_EMAIL = 'atlasterm-test@example.invalid'

try {
    $art = Join-Path $tmp 'artifacts'
    New-Item -ItemType Directory -Force -Path $art | Out-Null
    $installer = Join-Path $art 'AtlasTerm_0.2.0_x64-setup.exe'
    $zip = Join-Path $art 'AtlasTerm_0.2.0_x64.zip'
    [System.IO.File]::WriteAllText($installer, 'dummy installer')
    [System.IO.File]::WriteAllText($zip, 'dummy zip')
    $common = @('-Version', '0.2.0', '-Released', '2026-12-20', '-Installer', $installer)

    # ---- (a) -RenderVersions ----
    $fixtureText = [System.IO.File]::ReadAllText($fixture)
    $r = Invoke-Sync -RenderVersions $fixture @common
    Assert ($r.Code -eq 0) "render exited $($r.Code)"
    $before = Read-Json $fixtureText
    $after = Read-Json $r.Out
    $win = $after['apps']['atlasterm']['windows']
    Assert ($null -ne $win) 'render: apps.atlasterm.windows missing'
    Assert ($win['version'].GetValue[string]() -eq '0.2.0') 'render: windows.version'
    Assert ($win['released'].GetValue[string]() -eq '2026-12-20') 'render: windows.released'
    Assert ($win['installer'].GetValue[string]() -eq
        'https://github.com/dogbewX/AtlasSuite/raw/main/releases/windows/atlasterm/AtlasTerm_0.2.0_x64-setup.exe') 'render: windows.installer'
    Assert ($null -eq $win['zip']) 'render: windows.zip present without -Zip'
    foreach ($key in 'name', 'version', 'released', 'dmg', 'zip') {
        Assert ($after['apps']['atlasterm'][$key].ToJsonString() -eq $before['apps']['atlasterm'][$key].ToJsonString()) "render: atlasterm.$key changed"
    }
    Assert ($r.Out.Contains('"released": "2026-11-20",')) 'render: mac released is not the literal string'
    Assert ((Get-Keys $after['apps']['atlasterm']) -join ',' -eq 'name,version,released,dmg,zip,windows') 'render: atlasterm key order'
    foreach ($slug in 'atlasimage', 'atlastext') {
        Assert ($after['apps'][$slug].ToJsonString() -eq $before['apps'][$slug].ToJsonString()) "render: $slug changed"
    }
    Assert ((Get-Keys $after['apps']) -join ',' -eq 'atlasterm,atlasimage,atlastext') 'render: app order'
    $renderedPath = Join-Path $tmp 'rendered.json'
    [System.IO.File]::WriteAllText($renderedPath, $r.Out)
    $again = Invoke-Sync -RenderVersions $renderedPath @common
    Assert ($again.Code -eq 0 -and $again.Out -eq $r.Out) 'render: not idempotent'

    $missingErr = & pwsh -NoProfile -File $sync -RenderVersions $fixture -Version 0.2.0 -Installer (Join-Path $art 'nope.exe') 2>&1
    Assert ($LASTEXITCODE -eq 1) 'missing installer did not exit 1'
    Assert (($missingErr -join "`n").Contains('error: AtlasTerm for Windows: installer not found; nothing synced')) 'missing installer: error message'

    # ---- Seed a local bare AtlasSuite repo ----
    $bare = Join-Path $tmp 'suite.git'
    $seed = Join-Path $tmp 'seed'
    Invoke-TestGit init --quiet --bare --initial-branch=main $bare | Out-Null
    Invoke-TestGit init --quiet --initial-branch=main $seed | Out-Null
    Invoke-TestGit -C $seed config core.autocrlf false | Out-Null
    Copy-Item -LiteralPath $fixture -Destination (Join-Path $seed 'versions.json')
    [System.IO.File]::WriteAllText((Join-Path $seed 'README.md'), "# AtlasSuite`n")
    foreach ($rel in 'releases/mac/atlasterm/AtlasTerm-2.0.6.dmg', 'releases/windows/atlasimage/x.exe',
        "$ReleaseDir/AtlasTerm_0.1.0_x64-setup.exe") {
        $p = Join-Path $seed $rel
        New-Item -ItemType Directory -Force -Path (Split-Path -Parent $p) | Out-Null
        [System.IO.File]::WriteAllText($p, "seed $rel")
    }
    Invoke-TestGit -C $seed add -A | Out-Null
    Invoke-TestGit -C $seed commit --quiet -m 'Seed' | Out-Null
    Invoke-TestGit -C $seed push --quiet $bare HEAD:main | Out-Null
    $suiteUrl = ([Uri]$bare).AbsoluteUri
    $head0 = (Invoke-TestGit --git-dir $bare rev-parse refs/heads/main | Select-Object -First 1).Trim()

    # ---- (b) -DryRun ----
    $d = Invoke-Sync -DryRun -SuiteRepo $suiteUrl @common
    Assert ($d.Code -eq 0) "dry run exited $($d.Code)"
    $dl = $d.Out -split "`n"
    Assert ($dl -contains "remove: $ReleaseDir/AtlasTerm_0.1.0_x64-setup.exe") 'dry run: remove line'
    Assert ($dl -contains "add: $ReleaseDir/AtlasTerm_0.2.0_x64-setup.exe") 'dry run: add line'
    Assert ($dl -contains 'keep: atlasimage, atlastext') 'dry run: keep line'
    Assert ($dl -contains 'versions.json:') 'dry run: versions.json label'
    Assert ($d.Out.Contains($r.Out)) 'dry run: merged JSON differs from render'
    Assert ($d.Out.TrimEnd().EndsWith('dry run: nothing copied or pushed')) 'dry run: final line'
    $headDry = (Invoke-TestGit --git-dir $bare rev-parse refs/heads/main | Select-Object -First 1).Trim()
    Assert ($headDry -eq $head0) 'dry run: bare repo HEAD changed'

    # ---- (c) Real run ----
    $real = Invoke-Sync -SuiteRepo $suiteUrl -Zip $zip @common
    Assert ($real.Code -eq 0) "real run exited $($real.Code)"
    $head1 = (Invoke-TestGit --git-dir $bare rev-parse refs/heads/main | Select-Object -First 1).Trim()
    Assert ($head1 -ne $head0) 'real run: no commit pushed'
    $count = (Invoke-TestGit --git-dir $bare rev-list --count "$head0..$head1" | Select-Object -First 1).Trim()
    Assert ($count -eq '1') "real run: pushed $count commits"
    $msg = (Invoke-TestGit --git-dir $bare log -1 --format=%s $head1 | Select-Object -First 1).Trim()
    Assert ($msg -eq 'Sync AtlasSuite: AtlasTerm for Windows 0.2.0') "real run: commit message '$msg'"
    $changed = @(Invoke-TestGit --git-dir $bare diff --name-only $head0 $head1)
    Assert ($changed.Count -gt 0) 'real run: no changed paths'
    foreach ($p in $changed) {
        Assert ($p -eq 'versions.json' -or $p.StartsWith("$ReleaseDir/")) "real run: unexpected path $p"
    }
    Assert ($changed -contains "$ReleaseDir/AtlasTerm_0.2.0_x64-setup.exe") 'real run: installer not added'
    Assert ($changed -contains "$ReleaseDir/AtlasTerm_0.2.0_x64.zip") 'real run: zip not added'
    Assert ($changed -contains "$ReleaseDir/AtlasTerm_0.1.0_x64-setup.exe") 'real run: old installer not removed'
    $untouched = @(Invoke-TestGit --git-dir $bare diff --name-only $head0 $head1 '--' releases/mac releases/windows/atlasimage README.md)
    Assert ($untouched.Count -eq 0) 'real run: touched releases/mac, atlasimage or README.md'
    $pushedVersions = (@(Invoke-TestGit --git-dir $bare show "${head1}:versions.json") -join "`n") + "`n"
    $pushed = Read-Json $pushedVersions
    Assert ($pushed['apps']['atlasterm']['windows']['zip'].GetValue[string]().EndsWith("/$ReleaseDir/AtlasTerm_0.2.0_x64.zip")) 'real run: windows.zip'
    Assert ($pushed['apps']['atlasterm']['dmg'].ToJsonString() -eq $before['apps']['atlasterm']['dmg'].ToJsonString()) 'real run: dmg changed'

    $second = Invoke-Sync -SuiteRepo $suiteUrl -Zip $zip @common
    Assert ($second.Code -eq 0) "second run exited $($second.Code)"
    $head2 = (Invoke-TestGit --git-dir $bare rev-parse refs/heads/main | Select-Object -First 1).Trim()
    Assert ($head2 -eq $head1) 'second identical run created a commit'
} finally {
    if (Test-Path -LiteralPath $tmp) {
        Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
    }
}

Write-Output 'sync-suite tests: ok'
exit 0
