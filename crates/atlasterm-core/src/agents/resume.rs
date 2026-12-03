//! Windows-safe shell command quoting for launching and resuming AI agents.

use crate::agents::manifest::AgentManifest;
use crate::terminal::ShellKind;

/// Quoting dialect matching the target pane's shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellQuotingStyle {
    PowerShell,
    Cmd,
    Posix,
}

impl From<ShellKind> for ShellQuotingStyle {
    fn from(kind: ShellKind) -> Self {
        match kind {
            ShellKind::PowerShell7 | ShellKind::WindowsPowerShell => Self::PowerShell,
            ShellKind::Cmd => Self::Cmd,
            ShellKind::GitBash | ShellKind::Wsl | ShellKind::Custom => Self::Posix,
        }
    }
}

/// Quotes a single command argument safely for PowerShell, CMD, or POSIX sh/bash.
pub fn quote_arg(arg: &str, style: ShellQuotingStyle) -> String {
    if arg.is_empty() {
        return match style {
            ShellQuotingStyle::PowerShell | ShellQuotingStyle::Posix => "''".to_string(),
            ShellQuotingStyle::Cmd => "\"\"".to_string(),
        };
    }

    let needs_quote = arg.chars().any(|c| {
        c.is_whitespace()
            || matches!(
                c,
                '"' | '\'' | '$' | '`' | '&' | '|' | ';' | '<' | '>' | '(' | ')' | '^' | '%'
            )
    });
    if !needs_quote {
        return arg.to_string();
    }

    match style {
        ShellQuotingStyle::PowerShell => {
            format!("'{}'", arg.replace('\'', "''"))
        }
        ShellQuotingStyle::Posix => {
            format!("'{}'", arg.replace('\'', "'\\''"))
        }
        ShellQuotingStyle::Cmd => {
            format!("\"{}\"", arg.replace('"', "\"\""))
        }
    }
}

/// Formats an argument vector into a single command line ready to send to a shell prompt.
pub fn format_command(argv: &[String], style: ShellQuotingStyle) -> String {
    argv.iter()
        .map(|arg| quote_arg(arg, style))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Builds the launch command string for an [`AgentManifest`].
pub fn build_launch_command(manifest: &AgentManifest, style: ShellQuotingStyle) -> String {
    format_command(&manifest.launch_command, style)
}

/// Renders an agent's `resumeCommand` template by replacing `{id}` with `session_id`.
pub fn build_resume_command(
    manifest: &AgentManifest,
    session_id: &str,
    style: ShellQuotingStyle,
) -> Option<String> {
    let template = manifest.resume_command.as_ref()?;
    let trimmed = session_id.trim();
    if trimmed.is_empty() {
        return None;
    }
    let rendered: Vec<String> = template
        .iter()
        .map(|part| part.replace("{id}", trimmed))
        .collect();
    Some(format_command(&rendered, style))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::manifest::bundled_manifests;

    #[test]
    fn quotes_arguments_per_windows_shell_dialect() {
        assert_eq!(
            quote_arg("fix it's $bug", ShellQuotingStyle::PowerShell),
            "'fix it''s $bug'"
        );
        assert_eq!(
            quote_arg("fix it's $bug", ShellQuotingStyle::Posix),
            "'fix it'\\''s $bug'"
        );
        assert_eq!(
            quote_arg("fix \"bug\" & run", ShellQuotingStyle::Cmd),
            "\"fix \"\"bug\"\" & run\""
        );
        assert_eq!(quote_arg("--resume", ShellQuotingStyle::PowerShell), "--resume");
    }

    #[test]
    fn builds_launch_and_resume_commands_for_bundled_manifests() {
        let manifests = bundled_manifests().unwrap();
        let claude = manifests.iter().find(|m| m.id == "claude").unwrap();
        assert_eq!(
            build_launch_command(claude, ShellQuotingStyle::PowerShell),
            "claude"
        );
        assert_eq!(
            build_resume_command(claude, "abc-123", ShellQuotingStyle::PowerShell).as_deref(),
            Some("claude --resume abc-123")
        );
    }
}
