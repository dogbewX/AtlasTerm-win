# AtlasTerm shell integration for PowerShell 5.1 & 7+ (spec 27).
# Emits OSC 133 semantic-prompt marks (A prompt, B input, C command start, D;<exit> command end),
# a private OSC 9133;cmd=<base64>:cwd=<base64> payload before C, and OSC 7 on directory change.
# Harmless in other terminals. Guards with ATLASTERM_SHELL_INTEGRATION so nested shells skip it.

if ($env:ATLASTERM_SHELL_INTEGRATION) {
    return
}
$env:ATLASTERM_SHELL_INTEGRATION = '1'

$script:__AtlasTerm_Esc = [char]27
$script:__AtlasTerm_Running = $false
$script:__AtlasTerm_LastPwd = ''
$script:__AtlasTerm_UserPrompt = if (Test-Path Function:\prompt) { $function:prompt } else { $null }

function script:__AtlasTerm_Base64 {
    param([string]$Text)
    if ([string]::IsNullOrEmpty($Text)) {
        return ''
    }
    return [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($Text))
}

function script:__AtlasTerm_UrlEncodePath {
    param([string]$Path)
    $normalized = $Path -replace '\\', '/'
    if (-not $normalized.StartsWith('/')) {
        $normalized = '/' + $normalized
    }
    $sb = New-Object System.Text.StringBuilder
    foreach ($ch in $normalized.ToCharArray()) {
        if ($ch -match '[A-Za-z0-9\-/\._~:]') {
            [void]$sb.Append($ch)
        } else {
            foreach ($b in [Text.Encoding]::UTF8.GetBytes([string]$ch)) {
                [void]$sb.AppendFormat('%{0:X2}', $b)
            }
        }
    }
    return $sb.ToString()
}

function script:__AtlasTerm_EmitOsc7 {
    param([string]$Path)
    if ([string]::IsNullOrEmpty($Path)) {
        return ''
    }
    $hostName = if ($env:COMPUTERNAME) { $env:COMPUTERNAME } else { 'localhost' }
    $encoded = __AtlasTerm_UrlEncodePath $Path
    return "$($script:__AtlasTerm_Esc)]7;file://$hostName$encoded$($script:__AtlasTerm_Esc)\"
}

function global:prompt {
    $lastSuccess = $?
    $lastExit = $global:LASTEXITCODE
    $exitCode = if ($lastSuccess) {
        0
    } elseif ($null -ne $lastExit -and $lastExit -ne 0) {
        [int]$lastExit
    } else {
        1
    }

    $prefix = New-Object System.Text.StringBuilder
    if ($script:__AtlasTerm_Running) {
        [void]$prefix.Append("$($script:__AtlasTerm_Esc)]133;D;$exitCode$($script:__AtlasTerm_Esc)\")
        $script:__AtlasTerm_Running = $false
    }

    $cwd = ''
    try {
        $cwd = (Get-Location).ProviderPath
    } catch {
        $cwd = (Get-Location).Path
    }
    if ($cwd -and $cwd -ne $script:__AtlasTerm_LastPwd) {
        $script:__AtlasTerm_LastPwd = $cwd
        [void]$prefix.Append((__AtlasTerm_EmitOsc7 $cwd))
    }

    [void]$prefix.Append("$($script:__AtlasTerm_Esc)]133;A$($script:__AtlasTerm_Esc)\")

    $userText = ''
    if ($null -ne $script:__AtlasTerm_UserPrompt) {
        try {
            $userText = & $script:__AtlasTerm_UserPrompt
        } catch {
            $userText = "PS $cwd> "
        }
    } else {
        $userText = "PS $($executionContext.SessionState.Path.CurrentLocation)$('>' * ($nestedPromptLevel + 1)) "
    }

    $global:LASTEXITCODE = $lastExit
    return "$($prefix.ToString())$userText$($script:__AtlasTerm_Esc)]133;B$($script:__AtlasTerm_Esc)\"
}

if (Get-Command Set-PSReadLineKeyHandler -ErrorAction SilentlyContinue) {
    try {
        Set-PSReadLineKeyHandler -Key Enter -BriefDescription 'AtlasTermAcceptLine' -ScriptBlock {
            $line = $null
            $cursor = $null
            [Microsoft.PowerShell.PSConsoleReadLine]::GetBufferState([ref]$line, [ref]$cursor)
            if ($null -ne $line -and $line.Trim().Length -gt 0) {
                $cmd = if ($line.StartsWith(' ')) { '' } else { $line }
                $cwd = ''
                try {
                    $cwd = (Get-Location).ProviderPath
                } catch {
                    $cwd = (Get-Location).Path
                }
                $cmdB64 = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($cmd))
                $cwdB64 = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($cwd))
                $esc = [char]27
                [Console]::Write("$esc]9133;cmd=${cmdB64}:cwd=${cwdB64}$esc\$esc]133;C$esc\")
                $script:__AtlasTerm_Running = $true
            }
            [Microsoft.PowerShell.PSConsoleReadLine]::AcceptLine()
        }
    } catch {
        # Ignore if PSReadLine is unavailable in a restricted host.
    }
}
