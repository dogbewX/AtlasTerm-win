# AtlasTerm shell integration for PowerShell (5.1 and 7+) — Phase 4 placeholder.
# Will emit OSC 133 (A/B/C/D), OSC 9133 (cmd/cwd base64), and OSC 7 (cwd)
# matching the macOS zsh/bash/fish protocol so CommandLogParser works identically.
if ($env:ATLASTERM_SHELL_INTEGRATION) { return }
$env:ATLASTERM_SHELL_INTEGRATION = "1"
