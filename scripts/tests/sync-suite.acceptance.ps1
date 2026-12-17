#Requires -Version 7
# Acceptance tests for scripts/sync-suite.ps1 (spec 04 §G, items 38-40; acceptance criteria 1-2).
# Self-contained: no network, no gh. Uses local bare git repos under a temp dir.
# Usage: pwsh -NoProfile -File scripts/tests/sync-suite.acceptance.ps1
# Prints "sync-suite acceptance: ok" and exits 0, or prints every failure and exits 1.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..' '..')).Path
$SyncScript = Join-Path $RepoRoot 'scripts' 'sync-suite.ps1'
$SelfTest = Join-Path $RepoRoot 'scripts' 'test-sync-suite.ps1'
$BuilderFixture = Join-Path $RepoRoot 'scripts' 'fixtures' 'sync-suite' 'versions.json'
$Fixture = Join-Path $PSScriptRoot 'fixtures' 'versions.json'
$FixtureNoTerm = Join-Path $PSScriptRoot 'fixtures' 'versions-no-atlasterm.json'
$RawBase = 'https://github.com/dogbewX/AtlasSuite/raw'

$script:Failures = [System.Collections.Generic.List[string]]::new()
$script:Passed = 0

function Check([bool]$Condition, [string]$Message) {
    if ($Condition) { $script:Passed++ } else { $script:Failures.Add($Message); Write-Host "FAIL: $Message" }
}

function Invoke-Pwsh {
    param([string]$Script, [string[]]$Arguments, [string]$WorkDir = $RepoRoot)
    $psi = [System.Diagnostics.ProcessStartInfo]::new('pwsh')
    foreach ($a in @('-NoProfile', '-NonInteractive', '-File', $Script) + $Arguments) { $psi.ArgumentList.Add($a) }
    $psi.WorkingDirectory = $WorkDir
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.UseShellExecute = $false
    $psi.StandardOutputEncoding = [System.Text.Encoding]::UTF8
    $psi.StandardErrorEncoding = [System.Text.Encoding]::UTF8
    # Commits made by sync-suite.ps1 must not depend on the machine's git identity.
    $psi.Environment['GIT_AUTHOR_NAME'] = 'sync-suite-test'
    $psi.Environment['GIT_AUTHOR_EMAIL'] = 'sync-suite-test@example.invalid'
    $psi.Environment['GIT_COMMITTER_NAME'] = 'sync-suite-test'
    $psi.Environment['GIT_COMMITTER_EMAIL'] = 'sync-suite-test@example.invalid'
    $psi.Environment['GIT_TERMINAL_PROMPT'] = '0'
    $p = [System.Diagnostics.Process]::Start($psi)
    $errTask = $p.StandardError.ReadToEndAsync()
    $out = $p.StandardOutput.ReadToEnd()
    $p.WaitForExit()
    [pscustomobject]@{ ExitCode = $p.ExitCode; Out = $out; Err = $errTask.Result; All = $out + "`n" + $errTask.Result }
}

function Invoke-Git {
    param([string]$Dir, [Parameter(ValueFromRemainingArguments)][string[]]$GitArgs)
    $out = & git -C $Dir -c user.name=sync-suite-test -c user.email=sync-suite-test@example.invalid -c core.autocrlf=false @GitArgs 2>&1
    if ($LASTEXITCODE -ne 0) { throw "git $($GitArgs -join ' ') failed in ${Dir}: $out" }
    ($out | ForEach-Object { "$_" }) -join "`n"
}

function Parse-Json([string]$Text) {
    # Unary comma: a JsonObject is IEnumerable and would otherwise be unrolled by the pipeline.
    try { , [System.Text.Json.Nodes.JsonNode]::Parse($Text) } catch { $null }
}

function Get-Node($Node, [string[]]$Path) {
    $n = $Node
    foreach ($k in $Path) {
        $v = $null
        if ($null -eq $n -or $n -isnot [System.Text.Json.Nodes.JsonObject] -or -not $n.TryGetPropertyValue($k, [ref]$v)) { return $null }
        $n = $v
    }
    , $n
}

function Get-Str($Node, [string[]]$Path) {
    $n = $Node
    foreach ($k in $Path) {
        $v = $null
        if ($null -eq $n -or $n -isnot [System.Text.Json.Nodes.JsonObject] -or -not $n.TryGetPropertyValue($k, [ref]$v)) { return $null }
        $n = $v
    }
    if ($null -eq $n) { return $null }
    if ($n -is [System.Text.Json.Nodes.JsonValue]) { return $n.ToString() }
    $n.ToJsonString()
}

function Get-Keys($Node) {
    if ($Node -isnot [System.Text.Json.Nodes.JsonObject]) { return @() }
    @($Node | ForEach-Object { $_.Key })
}

function Get-Raw($Node, [string[]]$Path) {
    $n = $Node
    foreach ($k in $Path) {
        $v = $null
        if ($null -eq $n -or $n -isnot [System.Text.Json.Nodes.JsonObject] -or -not $n.TryGetPropertyValue($k, [ref]$v)) { return $null }
        $n = $v
    }
    if ($null -eq $n) { return 'null' }
    $n.ToJsonString()
}

function Normalize([string]$Text) { ($Text -replace "`r`n", "`n").TrimEnd() }

function Seed-BareRepo {
    param([string]$Root, [string]$Name, [string]$VersionsFile)
    $bare = Join-Path $Root "$Name.git"
    $seed = Join-Path $Root "$Name-seed"
    & git init --quiet --bare --initial-branch=main $bare | Out-Null
    & git init --quiet --initial-branch=main $seed | Out-Null
    New-Item -ItemType Directory -Force -Path (Join-Path $seed 'releases/mac/atlasterm'), (Join-Path $seed 'releases/windows/atlasimage'), (Join-Path $seed 'releases/windows/atlasterm') | Out-Null
    [System.IO.File]::WriteAllBytes((Join-Path $seed 'versions.json'), [System.IO.File]::ReadAllBytes($VersionsFile))
    [System.IO.File]::WriteAllText((Join-Path $seed 'README.md'), "# AtlasSuite`n`nDo not touch.`n")
    [System.IO.File]::WriteAllText((Join-Path $seed 'releases/mac/atlasterm/AtlasTerm-2.0.6.dmg'), "mac dmg bytes`n")
    [System.IO.File]::WriteAllText((Join-Path $seed 'releases/windows/atlasimage/x.exe'), "atlasimage exe bytes`n")
    [System.IO.File]::WriteAllText((Join-Path $seed 'releases/windows/atlasterm/AtlasTerm_0.1.0_x64-setup.exe'), "old installer`n")
    [System.IO.File]::WriteAllText((Join-Path $seed 'releases/windows/atlasterm/stale-notes.txt'), "stale`n")
    Invoke-Git $seed add -A | Out-Null
    Invoke-Git $seed commit --quiet -m 'Seed suite' | Out-Null
    Invoke-Git $seed push --quiet $bare main | Out-Null
    $bare
}

function Get-BareHead([string]$Bare) { (Invoke-Git $Bare rev-parse refs/heads/main).Trim() }

$Tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("sync-suite-acc-" + [guid]::NewGuid().ToString('N').Substring(0, 8))
New-Item -ItemType Directory -Force -Path $Tmp | Out-Null

try {
    Check (Test-Path $SyncScript) 'scripts/sync-suite.ps1 exists'
    if (-not (Test-Path $SyncScript)) { throw 'scripts/sync-suite.ps1 is missing; remaining checks skipped' }
    $head = (Get-Content -LiteralPath $SyncScript -TotalCount 20) -join "`n"
    Check ($head -match '#Requires\s+-Version\s+7') 'sync-suite.ps1 declares #Requires -Version 7'

    # Dummy artifacts (file names matter, contents do not).
    $art = Join-Path $Tmp 'artifacts'
    New-Item -ItemType Directory -Force -Path $art | Out-Null
    $installer = Join-Path $art 'AtlasTerm_0.2.0_x64-setup.exe'
    $zip = Join-Path $art 'AtlasTerm_0.2.0_x64.zip'
    [System.IO.File]::WriteAllText($installer, "new installer 0.2.0`n")
    [System.IO.File]::WriteAllText($zip, "new zip 0.2.0`n")

    $fixtureText = [System.IO.File]::ReadAllText($Fixture)
    $fixtureNode = Parse-Json $fixtureText

    # ---------- Criterion 2: -RenderVersions against the builder fixture ----------
    Check (Test-Path $BuilderFixture) 'scripts/fixtures/sync-suite/versions.json exists'
    if (Test-Path $BuilderFixture) {
        $bf = Parse-Json ([System.IO.File]::ReadAllText($BuilderFixture))
        Check ($null -ne (Get-Str $bf @('apps', 'atlasterm', 'dmg'))) 'builder fixture has apps.atlasterm.dmg'
        Check ($null -ne (Get-Str $bf @('apps', 'atlasterm', 'zip'))) 'builder fixture has apps.atlasterm.zip'
        Check ($null -ne (Get-Str $bf @('apps', 'atlasterm', 'version'))) 'builder fixture has apps.atlasterm.version'
        Check ($null -ne (Get-Str $bf @('apps', 'atlasterm', 'released'))) 'builder fixture has apps.atlasterm.released'
        Check ((Get-Keys (Get-Node $bf @('apps'))) -contains 'atlasimage') 'builder fixture has atlasimage'
        Check ((Get-Keys (Get-Node $bf @('apps'))) -contains 'atlastext') 'builder fixture has atlastext'
        $r = Invoke-Pwsh $SyncScript @('-RenderVersions', 'scripts/fixtures/sync-suite/versions.json', '-Version', '0.2.0', '-Released', '2026-12-20', '-Installer', $installer)
        Check ($r.ExitCode -eq 0) "criterion 2: -RenderVersions exits 0 (got $($r.ExitCode); stderr: $($r.Err.Trim()))"
        $j = Parse-Json $r.Out
        Check ($null -ne $j) 'criterion 2: -RenderVersions stdout is JSON'
        $inst = Get-Str $j @('apps', 'atlasterm', 'windows', 'installer')
        Check ($null -ne $inst -and $inst.EndsWith('/releases/windows/atlasterm/AtlasTerm_0.2.0_x64-setup.exe')) "criterion 2: windows.installer ends with the release path (got '$inst')"
        Check ((Get-Str $j @('apps', 'atlasterm', 'dmg')) -eq (Get-Str $bf @('apps', 'atlasterm', 'dmg'))) 'criterion 2: apps.atlasterm.dmg equals fixture value'
    }

    # ---------- -RenderVersions merge semantics (own fixture) ----------
    $r = Invoke-Pwsh $SyncScript @('-RenderVersions', $Fixture, '-Version', '0.2.0', '-Released', '2026-12-20', '-Installer', $installer)
    Check ($r.ExitCode -eq 0) "render: exits 0 (got $($r.ExitCode); stderr: $($r.Err.Trim()))"
    $rendered = $r.Out
    $j = Parse-Json $rendered
    Check ($null -ne $j) 'render: stdout is exactly one JSON document (no extra chatter)'
    if ($null -ne $j) {
        $w = (Get-Node $j @('apps', 'atlasterm', 'windows'))
        Check ($w -is [System.Text.Json.Nodes.JsonObject]) 'render: apps.atlasterm.windows is an object'
        Check ((Get-Str $j @('apps', 'atlasterm', 'windows', 'version')) -eq '0.2.0') 'render: windows.version = -Version'
        Check ((Get-Str $j @('apps', 'atlasterm', 'windows', 'released')) -eq '2026-12-20') 'render: windows.released = -Released'
        Check ((Get-Str $j @('apps', 'atlasterm', 'windows', 'installer')) -eq "$RawBase/main/releases/windows/atlasterm/AtlasTerm_0.2.0_x64-setup.exe") 'render: windows.installer is the raw/main release URL'
        $wkeys = Get-Keys $w
        Check (-not ($wkeys -contains 'zip')) 'render: no windows.zip without -Zip'
        Check (-not ($wkeys -contains 'msi')) 'render: previous windows object is replaced, not merged (msi dropped)'
        Check (($wkeys -join ',') -eq 'version,released,installer') "render: windows keys are version,released,installer (got $($wkeys -join ','))"

        foreach ($k in 'name', 'version', 'released', 'dmg', 'zip', 'notes') {
            Check ((Get-Raw $j @('apps', 'atlasterm', $k)) -eq (Get-Raw $fixtureNode @('apps', 'atlasterm', $k))) "render: apps.atlasterm.$k unchanged"
        }
        $termKeysOut = @(Get-Keys (Get-Node $j @('apps', 'atlasterm')) | Where-Object { $_ -ne 'windows' })
        $termKeysIn = @(Get-Keys (Get-Node $fixtureNode @('apps', 'atlasterm')) | Where-Object { $_ -ne 'windows' })
        Check (($termKeysOut -join ',') -eq ($termKeysIn -join ',')) "render: apps.atlasterm key order kept (got $($termKeysOut -join ','))"
        Check (((Get-Keys (Get-Node $j @('apps'))) -join ',') -eq 'atlasimage,atlasterm,atlastext') "render: app order kept (got $((Get-Keys (Get-Node $j @('apps'))) -join ','))"
        Check ((Get-Raw $j @('apps', 'atlasimage')) -eq (Get-Raw $fixtureNode @('apps', 'atlasimage'))) 'render: atlasimage entry unchanged (including its own windows object)'
        Check ((Get-Raw $j @('apps', 'atlastext')) -eq (Get-Raw $fixtureNode @('apps', 'atlastext'))) 'render: unknown app atlastext unchanged'
        Check ((Get-Str $j @('schema')) -eq '1') 'render: schema stays 1'
    }
    # Literal text survival: ConvertFrom-Json would rewrite dates and numbers; default escaping would emit \u0026 etc.
    Check ($rendered.Contains('"released": "2026-11-02"')) 'render: atlasterm released kept as literal string'
    Check ($rendered.Contains('"released": "2026-10-05T08:00:00Z"')) 'render: ISO timestamp kept verbatim (no ConvertFrom-Json date rewrite)'
    Check ($rendered.Contains('"released": "2026-08-15T23:59:59+02:00"')) 'render: offset timestamp kept verbatim'
    Check ($rendered.Contains('"size_mb": 12.50')) 'render: number literal 12.50 kept verbatim'
    Check ($rendered.Contains('"name": "AtlasImage & Co <beta>"')) 'render: relaxed escaping keeps & < > literal'
    Check ($rendered.Contains("it's new")) "render: relaxed escaping keeps ' literal"
    Check ($rendered -match '(?m)^  "schema": 1,?\r?$') 'render: 2-space indentation'
    Check ($rendered -match '(?m)^    "atlasterm": \{\r?$') 'render: nested 2-space indentation'

    # Idempotent: own output fed back in renders identically.
    $round1 = Join-Path $Tmp 'round1.json'
    [System.IO.File]::WriteAllText($round1, (Normalize $rendered) + "`n")
    $r2 = Invoke-Pwsh $SyncScript @('-RenderVersions', $round1, '-Version', '0.2.0', '-Released', '2026-12-20', '-Installer', $installer)
    Check ($r2.ExitCode -eq 0) 'render idempotence: second render exits 0'
    Check ((Normalize $r2.Out) -eq (Normalize $rendered)) 'render idempotence: output unchanged when fed back in'

    # Deterministic: same inputs twice give the same output.
    $r3 = Invoke-Pwsh $SyncScript @('-RenderVersions', $Fixture, '-Version', '0.2.0', '-Released', '2026-12-20', '-Installer', $installer)
    Check ($r3.Out -ceq $rendered) 'render determinism: identical output for identical inputs'

    # -Zip adds windows.zip.
    $r = Invoke-Pwsh $SyncScript @('-RenderVersions', $Fixture, '-Version', '0.2.0', '-Released', '2026-12-20', '-Installer', $installer, '-Zip', $zip)
    $jz = Parse-Json $r.Out
    Check ($r.ExitCode -eq 0 -and $null -ne $jz) 'render -Zip: exits 0 with JSON'
    Check ((Get-Str $jz @('apps', 'atlasterm', 'windows', 'zip')) -eq "$RawBase/main/releases/windows/atlasterm/AtlasTerm_0.2.0_x64.zip") 'render -Zip: windows.zip is the raw release URL'
    Check ((Get-Raw $jz @('apps', 'atlasterm', 'zip')) -eq (Get-Raw $fixtureNode @('apps', 'atlasterm', 'zip'))) 'render -Zip: mac apps.atlasterm.zip untouched'

    # -Branch flows into the URL.
    $r = Invoke-Pwsh $SyncScript @('-RenderVersions', $Fixture, '-Version', '0.2.0', '-Released', '2026-12-20', '-Installer', $installer, '-Branch', 'staging')
    $jb = Parse-Json $r.Out
    Check ((Get-Str $jb @('apps', 'atlasterm', 'windows', 'installer')) -eq "$RawBase/staging/releases/windows/atlasterm/AtlasTerm_0.2.0_x64-setup.exe") 'render -Branch: installer URL uses the branch'

    # Missing atlasterm: created as {"name":"AtlasTerm", ...} and appended last; other top-level keys kept.
    $r = Invoke-Pwsh $SyncScript @('-RenderVersions', $FixtureNoTerm, '-Version', '0.2.0', '-Released', '2026-12-20', '-Installer', $installer)
    $jn = Parse-Json $r.Out
    Check ($r.ExitCode -eq 0 -and $null -ne $jn) 'render new entry: exits 0 with JSON'
    if ($null -ne $jn) {
        Check (((Get-Keys (Get-Node $jn @('apps'))) -join ',') -eq 'atlasimage,atlasterm') 'render new entry: atlasterm appended after existing apps'
        Check ((Get-Str $jn @('apps', 'atlasterm', 'name')) -eq 'AtlasTerm') 'render new entry: name is AtlasTerm'
        Check (((Get-Keys (Get-Node $jn @('apps', 'atlasterm'))) -join ',') -eq 'name,windows') "render new entry: only name + windows (got $((Get-Keys (Get-Node $jn @('apps', 'atlasterm'))) -join ','))"
        Check ((Get-Str $jn @('extra_top_level')) -eq 'true') 'render new entry: unknown top-level keys kept'
    }

    # Missing and unparsable files count as {"schema":1,"apps":{}}.
    $garbage = Join-Path $Tmp 'garbage.json'
    [System.IO.File]::WriteAllText($garbage, "{ not json")
    foreach ($case in @(@{ Name = 'unparsable'; Path = $garbage }, @{ Name = 'missing'; Path = (Join-Path $Tmp 'does-not-exist.json') })) {
        $r = Invoke-Pwsh $SyncScript @('-RenderVersions', $case.Path, '-Version', '0.2.0', '-Released', '2026-12-20', '-Installer', $installer)
        $je = Parse-Json $r.Out
        Check ($r.ExitCode -eq 0 -and $null -ne $je) "render $($case.Name) file: exits 0 with JSON"
        Check ((Get-Str $je @('schema')) -eq '1') "render $($case.Name) file: schema 1"
        Check (((Get-Keys (Get-Node $je @('apps'))) -join ',') -eq 'atlasterm') "render $($case.Name) file: apps holds only atlasterm"
        Check ((Get-Str $je @('apps', 'atlasterm', 'name')) -eq 'AtlasTerm') "render $($case.Name) file: atlasterm.name = AtlasTerm"
        Check ((Get-Str $je @('apps', 'atlasterm', 'windows', 'version')) -eq '0.2.0') "render $($case.Name) file: windows.version set"
    }

    # Defaults: -Version from root Cargo.toml [workspace.package] version, -Released = today UTC.
    $cargoToml = Get-Content -Raw (Join-Path $RepoRoot 'Cargo.toml')
    $wsPackage = [regex]::Match($cargoToml, '(?ms)^\[workspace\.package\]\s*$(.*?)(?=^\[|\z)').Groups[1].Value
    $appVersion = [regex]::Match($wsPackage, '(?m)^\s*version\s*=\s*"([^"]+)"').Groups[1].Value
    Check (-not [string]::IsNullOrEmpty($appVersion)) "render defaults: root Cargo.toml has [workspace.package] version"
    $today = [DateTime]::UtcNow.ToString('yyyy-MM-dd')
    $defInstaller = Join-Path $art "AtlasTerm_${appVersion}_x64-setup.exe"
    [System.IO.File]::WriteAllText($defInstaller, "default installer`n")
    $r = Invoke-Pwsh $SyncScript @('-RenderVersions', $Fixture, '-Installer', $defInstaller)
    $jd = Parse-Json $r.Out
    Check ($r.ExitCode -eq 0 -and $null -ne $jd) 'render defaults: exits 0 with JSON'
    Check ((Get-Str $jd @('apps', 'atlasterm', 'windows', 'version')) -eq $appVersion) "render defaults: version defaults to [workspace.package] version ($appVersion)"
    $relDefault = Get-Str $jd @('apps', 'atlasterm', 'windows', 'released')
    Check ($relDefault -eq $today -or $relDefault -eq [DateTime]::UtcNow.AddMinutes(-2).ToString('yyyy-MM-dd')) "render defaults: released defaults to today UTC (got '$relDefault')"

    # ---------- -DryRun against a local bare repo ----------
    $bare = Seed-BareRepo $Tmp 'dry' $Fixture
    $headBefore = Get-BareHead $bare
    $r = Invoke-Pwsh $SyncScript @('-DryRun', '-SuiteRepo', $bare, '-Version', '0.2.0', '-Released', '2026-12-20', '-Installer', $installer, '-Zip', $zip)
    Check ($r.ExitCode -eq 0) "dry run: exits 0 (got $($r.ExitCode); stderr: $($r.Err.Trim()))"
    $lines = @((Normalize $r.Out) -split "`n" | ForEach-Object { $_.TrimEnd() })
    Check ($lines -contains 'remove: releases/windows/atlasterm/AtlasTerm_0.1.0_x64-setup.exe') 'dry run: plans removal of the old installer'
    Check ($lines -contains 'remove: releases/windows/atlasterm/stale-notes.txt') 'dry run: plans removal of every existing atlasterm windows file'
    Check ($lines -contains 'add: releases/windows/atlasterm/AtlasTerm_0.2.0_x64-setup.exe') 'dry run: plans adding the installer'
    Check ($lines -contains 'add: releases/windows/atlasterm/AtlasTerm_0.2.0_x64.zip') 'dry run: plans adding the zip'
    Check (-not ($lines | Where-Object { $_ -match '^(remove|add): ' -and $_ -notmatch '^(remove|add): releases/windows/atlasterm/' })) 'dry run: plan touches only releases/windows/atlasterm/'
    $keep = @($lines | Where-Object { $_ -like 'keep: *' })
    Check ($keep.Count -eq 1) 'dry run: prints one keep: line'
    if ($keep.Count -ge 1) {
        Check ($keep[0] -match '\batlasimage\b') "dry run: keep line lists atlasimage (got '$($keep[0])')"
        Check ($keep[0] -notmatch '\batlasterm\b') 'dry run: keep line does not list atlasterm'
    }
    $vIdx = [Array]::IndexOf($lines, 'versions.json:')
    Check ($vIdx -ge 0) 'dry run: prints versions.json: header'
    Check (($lines | Where-Object { $_ -ne '' } | Select-Object -Last 1) -eq 'dry run: nothing copied or pushed') 'dry run: ends with "dry run: nothing copied or pushed"'
    if ($vIdx -ge 0) {
        $endIdx = [Array]::LastIndexOf($lines, 'dry run: nothing copied or pushed')
        if ($endIdx -gt $vIdx) {
            $dryJson = Parse-Json (($lines[($vIdx + 1)..($endIdx - 1)]) -join "`n")
            Check ($null -ne $dryJson) 'dry run: merged versions.json between header and footer parses'
            Check ((Get-Str $dryJson @('apps', 'atlasterm', 'windows', 'installer')) -eq "$RawBase/main/releases/windows/atlasterm/AtlasTerm_0.2.0_x64-setup.exe") 'dry run: merged JSON has the windows installer URL'
            Check ((Get-Raw $dryJson @('apps', 'atlasterm', 'dmg')) -eq (Get-Raw $fixtureNode @('apps', 'atlasterm', 'dmg'))) 'dry run: merged JSON keeps the mac dmg'
        }
    }
    Check ((Get-BareHead $bare) -eq $headBefore) 'dry run: bare repo HEAD unchanged'

    # ---------- Missing installer ----------
    $r = Invoke-Pwsh $SyncScript @('-DryRun', '-SuiteRepo', $bare, '-Version', '0.2.0', '-Released', '2026-12-20', '-Installer', (Join-Path $art 'nope_0.2.0_x64-setup.exe'))
    Check ($r.ExitCode -eq 1) "missing installer: exits 1 (got $($r.ExitCode))"
    Check ($r.All.Contains('error: AtlasTerm for Windows: installer not found; nothing synced')) 'missing installer: prints the spec error message'
    $r = Invoke-Pwsh $SyncScript @('-SuiteRepo', $bare, '-Version', '0.2.0', '-Released', '2026-12-20', '-Installer', (Join-Path $art 'nope_0.2.0_x64-setup.exe'))
    Check ($r.ExitCode -eq 1) 'missing installer (real run): exits 1'
    Check ((Get-BareHead $bare) -eq $headBefore) 'missing installer: bare repo HEAD unchanged'

    # ---------- Real run against a local bare repo ----------
    $bare2 = Seed-BareRepo $Tmp 'real' $Fixture
    $head0 = Get-BareHead $bare2
    $macBlob = (Invoke-Git $bare2 rev-parse "main:releases/mac/atlasterm/AtlasTerm-2.0.6.dmg").Trim()
    $imgBlob = (Invoke-Git $bare2 rev-parse "main:releases/windows/atlasimage/x.exe").Trim()
    $readmeBlob = (Invoke-Git $bare2 rev-parse "main:README.md").Trim()
    $runArgs = @('-SuiteRepo', $bare2, '-Version', '0.2.0', '-Released', '2026-12-20', '-Installer', $installer, '-Zip', $zip)
    $r = Invoke-Pwsh $SyncScript $runArgs
    Check ($r.ExitCode -eq 0) "real run: exits 0 (got $($r.ExitCode); stderr: $($r.Err.Trim()))"
    $head1 = Get-BareHead $bare2
    Check ($head1 -ne $head0) 'real run: pushed a new commit'
    if ($head1 -ne $head0) {
        $count = (Invoke-Git $bare2 rev-list --count "$head0..$head1").Trim()
        Check ($count -eq '1') "real run: exactly one commit pushed (got $count)"
        $msg = (Invoke-Git $bare2 log -1 --format=%s $head1).Trim()
        Check ($msg -eq 'Sync AtlasSuite: AtlasTerm for Windows 0.2.0') "real run: commit message (got '$msg')"
        $changed = @((Invoke-Git $bare2 diff --name-only $head0 $head1) -split "`n" | Where-Object { $_ })
        $bad = @($changed | Where-Object { $_ -ne 'versions.json' -and -not $_.StartsWith('releases/windows/atlasterm/') })
        Check ($bad.Count -eq 0) "real run: only releases/windows/atlasterm/* and versions.json changed (unexpected: $($bad -join ', '))"
        Check ($changed -contains 'versions.json') 'real run: versions.json changed'
        $files = @((Invoke-Git $bare2 ls-tree -r --name-only $head1 -- releases/windows/atlasterm) -split "`n" | Where-Object { $_ } | Sort-Object)
        Check (($files -join ',') -eq 'releases/windows/atlasterm/AtlasTerm_0.2.0_x64-setup.exe,releases/windows/atlasterm/AtlasTerm_0.2.0_x64.zip') "real run: releases/windows/atlasterm holds only the new artifacts (got $($files -join ','))"
        $instContent = Invoke-Git $bare2 show "${head1}:releases/windows/atlasterm/AtlasTerm_0.2.0_x64-setup.exe"
        Check ($instContent.Trim() -eq 'new installer 0.2.0') 'real run: installer bytes copied'
        Check ((Invoke-Git $bare2 rev-parse "${head1}:releases/mac/atlasterm/AtlasTerm-2.0.6.dmg").Trim() -eq $macBlob) 'real run: releases/mac untouched'
        Check ((Invoke-Git $bare2 rev-parse "${head1}:releases/windows/atlasimage/x.exe").Trim() -eq $imgBlob) 'real run: releases/windows/atlasimage untouched'
        Check ((Invoke-Git $bare2 rev-parse "${head1}:README.md").Trim() -eq $readmeBlob) 'real run: README.md untouched'

        # Committed versions.json: raw bytes via a clone (git show strips nothing but keep it simple).
        $chk = Join-Path $Tmp 'real-check'
        & git -c core.autocrlf=false clone --quiet $bare2 $chk 2>&1 | Out-Null
        $committed = [System.IO.File]::ReadAllText((Join-Path $chk 'versions.json'))
        Check ($committed.EndsWith("`n") -and -not $committed.EndsWith("`n`n") -and -not $committed.EndsWith("`r`n`r`n")) 'real run: versions.json ends with a single trailing newline'
        $cj = Parse-Json $committed
        Check ((Get-Str $cj @('apps', 'atlasterm', 'windows', 'zip')) -eq "$RawBase/main/releases/windows/atlasterm/AtlasTerm_0.2.0_x64.zip") 'real run: committed versions.json has windows.zip'
        Check ((Get-Raw $cj @('apps', 'atlastext')) -eq (Get-Raw $fixtureNode @('apps', 'atlastext'))) 'real run: committed versions.json keeps unknown apps'
        Check ($committed.Contains('"released": "2026-10-05T08:00:00Z"')) 'real run: committed versions.json keeps literal timestamps'
        $rr = Invoke-Pwsh $SyncScript @('-RenderVersions', $Fixture, '-Version', '0.2.0', '-Released', '2026-12-20', '-Installer', $installer, '-Zip', $zip)
        Check ((Normalize $committed) -eq (Normalize $rr.Out)) 'real run: committed versions.json equals -RenderVersions output for the same inputs'
    }

    # Second identical run: no commit.
    $r = Invoke-Pwsh $SyncScript $runArgs
    Check ($r.ExitCode -eq 0) "second identical run: exits 0 (got $($r.ExitCode); stderr: $($r.Err.Trim()))"
    Check ((Get-BareHead $bare2) -eq $head1) 'second identical run: no new commit'

    # ---------- Builder's self-test and check.ps1 wiring (criteria 1 and 3) ----------
    Check (Test-Path $SelfTest) 'scripts/test-sync-suite.ps1 exists'
    if (Test-Path $SelfTest) {
        $r = Invoke-Pwsh $SelfTest @()
        Check ($r.ExitCode -eq 0) "criterion 1: test-sync-suite.ps1 exits 0 (got $($r.ExitCode); output tail: $(($r.All.Trim() -split "`n" | Select-Object -Last 5) -join ' | '))"
        Check ($r.Out -match '(?m)^sync-suite tests: ok\r?$') 'criterion 1: test-sync-suite.ps1 prints "sync-suite tests: ok"'
    }
    $checkPs1 = Get-Content -Raw (Join-Path $RepoRoot 'scripts/check.ps1')
    Check ($checkPs1 -match 'Invoke-Step[^\r\n]*test-sync-suite\.ps1|test-sync-suite\.ps1[^\r\n]*Invoke-Step|Invoke-Step[\s\S]{0,200}test-sync-suite\.ps1') 'check.ps1 runs test-sync-suite.ps1 via Invoke-Step'

    # ---------- Docs (§G item 41) ----------
    $releasing = Join-Path $RepoRoot 'docs/RELEASING.md'
    Check (Test-Path $releasing) 'docs/RELEASING.md exists'
    if (Test-Path $releasing) {
        $rel = Get-Content -Raw $releasing
        Check ($rel.Contains('sync-suite.ps1')) 'RELEASING.md documents sync-suite.ps1'
        Check ($rel.Contains('"windows"')) 'RELEASING.md shows the apps.atlasterm.windows JSON contract'
        Check ($rel.Contains('dry run: nothing copied or pushed') -or $rel.Contains('-DryRun')) 'RELEASING.md describes the dry-run output'
    }
    $readme = Get-Content -Raw (Join-Path $RepoRoot 'README.md')
    Check ($readme.Contains('RELEASING.md')) 'README.md points to docs/RELEASING.md'
    $arch = Get-Content -Raw (Join-Path $RepoRoot 'docs/ARCHITECTURE.md')
    Check ($arch.Contains('offered_integrations')) 'ARCHITECTURE.md lists config.json keys incl. offered_integrations'
    Check ($arch.Contains('--accept-eula') -and $arch.Contains('ATLASTERM_ACCEPT_EULA')) 'ARCHITECTURE.md documents --accept-eula / ATLASTERM_ACCEPT_EULA'
}
catch {
    $script:Failures.Add("unexpected error: $($_.Exception.Message)")
    Write-Host "FAIL: unexpected error: $($_.Exception.Message)"
}
finally {
    Remove-Item -LiteralPath $Tmp -Recurse -Force -ErrorAction SilentlyContinue
}

if ($script:Failures.Count -gt 0) {
    Write-Host "sync-suite acceptance: $($script:Failures.Count) failed, $($script:Passed) passed"
    exit 1
}
Write-Host "sync-suite acceptance: ok ($($script:Passed) checks)"
exit 0
