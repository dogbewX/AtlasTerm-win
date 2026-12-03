//! Command log parsing, ANSI stripping, secret redaction, selection helpers, and shell integration.

pub mod ansi_stripper;
pub mod parser;
pub mod redactor;
pub mod selection;
pub mod shell_integration;
pub mod types;

pub use ansi_stripper::{AnsiStripper, StripOutput, MAX_OSC_BYTES};
pub use parser::{normalize_shell_cwd, CommandLogParser};
pub use redactor::{SecretRedactor, SECRET_MASK};
pub use selection::SelectionToCommand;
pub use shell_integration::{
    IntegrationShellKind, MaterializedShims, ShellIntegration, BASH_SNIPPET, FISH_SNIPPET,
    POWERSHELL_SNIPPET, ZSH_SNIPPET,
};
pub use types::{
    CapturedOutput, CommandLogEvent, OutputCapture, DEFAULT_HEAD_BYTES, DEFAULT_OUTPUT_LIMIT_KB,
    DEFAULT_TAIL_BYTES, OUTPUT_LIMIT_CHOICES_KB,
};

#[cfg(test)]
mod tests {
    use super::*;
    use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
    use base64::Engine;
    use std::collections::BTreeMap;

    fn b64(s: &str) -> String {
        BASE64_STANDARD.encode(s.as_bytes())
    }

    #[test]
    fn parser_captures_command_output_exit_code_and_windows_osc7() {
        let mut parser = CommandLogParser::with_output_limit(1024);
        assert!(!parser.is_active());

        let stream = format!(
            "\x1b]7;file://DESKTOP/C:/Users/Gary%20Dev/project\x1b\\\
             \x1b]133;A\x1b\\PS C:\\Users\\Gary Dev\\project> \x1b]133;B\x1b\\\
             \x1b]9133;cmd={}:cwd={}\x1b\\\x1b]133;C\x1b\\\
             \x1b[32mCompiling\x1b[0m atlasterm\r\nDone\r\n\
             \x1b]133;D;0\x1b\\\x1b]133;A\x1b\\",
            b64("cargo test"),
            b64("C:\\Users\\Gary Dev\\project")
        );

        let events = parser.feed_at(stream.as_bytes(), 100.0);
        assert!(parser.is_active());
        assert_eq!(
            parser.current_directory(),
            Some("C:\\Users\\Gary Dev\\project")
        );

        assert!(matches!(
            &events[0],
            CommandLogEvent::CwdChanged { cwd } if cwd == "C:\\Users\\Gary Dev\\project"
        ));
        assert!(matches!(&events[1], CommandLogEvent::PromptShown));
        assert!(matches!(
            &events[2],
            CommandLogEvent::CommandStarted {
                cmd: Some(c),
                cwd: Some(d),
                ..
            } if c == "cargo test" && d == "C:\\Users\\Gary Dev\\project"
        ));
        match &events[3] {
            CommandLogEvent::CommandEnded {
                exit_code, output, ..
            } => {
                assert_eq!(*exit_code, Some(0));
                assert_eq!(output.text, "Compiling atlasterm\r\nDone\r\n");
                assert!(!output.truncated);
            }
            other => panic!("expected CommandEnded, got {other:?}"),
        }
    }

    #[test]
    fn parser_handles_git_bash_msys_paths_leading_space_and_truncation() {
        let mut parser = CommandLogParser::with_output_limit(100); // 25 head + 75 tail

        // Leading-space command sends empty cmd.
        let lead = format!(
            "\x1b]7;file://HOST/c/Workspace/AtlasTerm-win\x1b\\\
             \x1b]9133;cmd=:cwd={}\x1b\\\x1b]133;C\x1b\\secret\n\x1b]133;D;0\x1b\\",
            b64("/c/Workspace/AtlasTerm-win")
        );
        let events = parser.feed_at(lead.as_bytes(), 10.0);
        assert_eq!(
            parser.current_directory(),
            Some("C:\\Workspace\\AtlasTerm-win")
        );
        assert!(events.iter().any(|e| matches!(
            e,
            CommandLogEvent::CommandStarted {
                cmd: Some(c),
                cwd: Some(d),
                ..
            } if c.is_empty() && d == "C:\\Workspace\\AtlasTerm-win"
        )));

        // Large output truncates cleanly to head + tail.
        let big_body = "A".repeat(40) + &"B".repeat(200) + &"Z".repeat(80);
        let big = format!(
            "\x1b]9133;cmd={}\x1b\\\x1b]133;C\x1b\\{big_body}\x1b]133;D;2\x1b\\",
            b64("cat big.log")
        );
        let events = parser.feed_at(big.as_bytes(), 20.0);
        let ended = events
            .iter()
            .find_map(|e| match e {
                CommandLogEvent::CommandEnded {
                    exit_code, output, ..
                } => Some((*exit_code, output)),
                _ => None,
            })
            .expect("ended event");
        assert_eq!(ended.0, Some(2));
        assert!(ended.1.truncated);
        assert_eq!(ended.1.total_bytes, 320);
        assert!(ended.1.text.starts_with(&"A".repeat(25)));
        assert!(ended.1.text.ends_with(&"Z".repeat(75)));
    }

    #[test]
    fn parser_ignores_unmatched_d_and_idle_shell() {
        let mut parser = CommandLogParser::default();
        let events = parser.feed_at(b"hello world\r\n", 1.0);
        assert!(events.is_empty());
        assert!(!parser.is_active());

        let events = parser.feed_at(b"\x1b]133;D;0\x1b\\", 2.0);
        assert!(events.is_empty());
        assert!(parser.is_active());
    }

    #[test]
    fn secret_redactor_masks_tokens_and_preserves_normal_text() {
        assert_eq!(
            SecretRedactor::redact("export GITHUB_TOKEN=ghp_123456789012345678901234567890123456"),
            format!("export GITHUB_TOKEN={SECRET_MASK}")
        );
        assert_eq!(
            SecretRedactor::redact("curl -H 'Authorization: Bearer secret123' https://u:pw@api.example.com"),
            format!("curl -H 'Authorization: {SECRET_MASK} https://u:{SECRET_MASK}@api.example.com")
        );
        assert_eq!(
            SecretRedactor::redact("AWS=AKIA1234567890ABCDEF sk-abcdefghijklmnopqrstuvwxyz"),
            format!("AWS={SECRET_MASK} {SECRET_MASK}")
        );
        assert_eq!(
            SecretRedactor::redact("mysql -uroot -pmysecret mydb"),
            format!("mysql -uroot -p{SECRET_MASK} mydb")
        );
        assert_eq!(
            SecretRedactor::redact("cargo test --features=foo PATH=C:\\bin"),
            "cargo test --features=foo PATH=C:\\bin"
        );
    }

    #[test]
    fn selection_to_command_strips_powershell_and_unix_prompts() {
        assert_eq!(
            SelectionToCommand::strip("PS C:\\Workspace\\AtlasTerm-win> cargo test --workspace  \r\n"),
            "cargo test --workspace"
        );
        assert_eq!(
            SelectionToCommand::strip("user@host:~/app$ git status  \n  git diff  "),
            "git status\n  git diff"
        );
        assert_eq!(
            SelectionToCommand::strip("❯ npm run build"),
            "npm run build"
        );
        assert_eq!(
            SelectionToCommand::default_name("\n  cargo clippy --workspace --all-targets -- -D warnings\n"),
            "cargo clippy --workspace --all-t"
        );
    }

    #[test]
    fn shell_integration_wraps_powershell_and_git_bash_and_respects_guard() {
        let dir = std::env::temp_dir().join(format!("atlasterm-shims-{}", uuid::Uuid::new_v4()));
        let shims = ShellIntegration::materialize(&dir).expect("materialize shims");
        assert!(shims.powershell.exists());
        assert!(shims.bash.exists());
        assert!(shims.bash_rcfile.exists());
        assert!(POWERSHELL_SNIPPET.contains("133;A"));
        assert!(POWERSHELL_SNIPPET.contains("133;B"));
        assert!(POWERSHELL_SNIPPET.contains("133;C"));
        assert!(POWERSHELL_SNIPPET.contains("133;D;"));
        assert!(POWERSHELL_SNIPPET.contains("ATLASTERM_SHELL_INTEGRATION"));

        let env = BTreeMap::new();
        let ps_args = ShellIntegration::wrap_launch_args("C:\\Program Files\\PowerShell\\7\\pwsh.exe", None, &shims, &env)
            .expect("ps args");
        assert!(ps_args.iter().any(|a| a == "-NoExit"));
        assert!(ps_args.iter().any(|a| a.contains("atlasterm.ps1")));

        let bash_args = ShellIntegration::wrap_launch_args(
            "C:\\Program Files\\Git\\bin\\bash.exe",
            Some(vec!["--login".into(), "-i".into()]),
            &shims,
            &env,
        )
        .expect("bash args");
        assert_eq!(bash_args[0], "--rcfile");
        assert!(bash_args[1].contains("bash-rcfile.sh"));

        let mut guarded = BTreeMap::new();
        guarded.insert("ATLASTERM_SHELL_INTEGRATION".into(), "1".into());
        assert!(ShellIntegration::wrap_launch_args("pwsh.exe", None, &shims, &guarded).is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
