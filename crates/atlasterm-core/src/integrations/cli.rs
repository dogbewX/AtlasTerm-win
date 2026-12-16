//! `atlas integration ...`, run locally without the app's pipe.

use serde_json::{json, Value};

use super::installer::{sorted_value, IntegrationError, IntegrationInstaller, IntegrationMechanism, IntegrationStatus};

pub const USAGE: &str = "usage: atlas integration status [--json]\n       atlas integration install <kind> [--json]\n       atlas integration install --detected [--yes] [--json]\n       atlas integration uninstall <kind> [--restore-backup] [--json]";

pub struct IntegrationCli;

fn pretty(value: Value) -> String {
    serde_json::to_string_pretty(&sorted_value(value)).unwrap_or_default()
}

impl IntegrationCli {
    /// Runs one `atlas integration` command. `args` are the tokens after `integration`. `confirm`
    /// asks the user a question on an interactive stdin; `None` when stdin is not interactive.
    /// Returns the output text and the exit code.
    pub fn run(
        args: &[String],
        installer: &IntegrationInstaller,
        confirm: Option<&dyn Fn(&str) -> bool>,
        json: bool,
    ) -> (String, i32) {
        let json = json || args.iter().any(|a| a == "--json");
        let has = |flag: &str| args.iter().any(|a| a == flag);
        let mut positional = args.iter().filter(|a| !a.starts_with("--"));
        let Some(command) = positional.next() else {
            return (USAGE.to_string(), 2);
        };
        let kind = positional.next().map(String::as_str);

        match command.as_str() {
            "status" => {
                let statuses = installer.status();
                if json {
                    let value = serde_json::to_value(&statuses).unwrap_or(Value::Array(Vec::new()));
                    (pretty(value), 0)
                } else {
                    (Self::status_table(&statuses), 0)
                }
            }
            "install" if has("--detected") => {
                let always_yes = |_: &str| true;
                let confirm: Option<&dyn Fn(&str) -> bool> = if has("--yes") || has("-y") {
                    Some(&always_yes)
                } else {
                    confirm
                };
                Self::install_detected(installer, confirm, json)
            }
            "install" | "uninstall" => {
                let Some(kind) = kind.filter(|k| !k.is_empty()) else {
                    return (format!("Missing kind for 'integration {command}'"), 2);
                };
                let result = if command == "install" {
                    installer.install(kind)
                } else {
                    installer.uninstall(kind, has("--restore-backup"))
                };
                Self::action_output(installer, kind, result, json)
            }
            other => (format!("Unknown integration command '{other}'\n{USAGE}"), 2),
        }
    }

    fn action_value(installer: &IntegrationInstaller, kind: &str, result: &Result<String, IntegrationError>) -> Value {
        match result {
            Ok(message) => json!({
                "ok": true,
                "kind": kind,
                "message": message,
                "configPath": installer.config_path(kind).map(|p| p.display().to_string()),
            }),
            Err(error) => json!({ "ok": false, "kind": kind, "error": error.to_string() }),
        }
    }

    fn action_output(
        installer: &IntegrationInstaller,
        kind: &str,
        result: Result<String, IntegrationError>,
        json: bool,
    ) -> (String, i32) {
        let code = if result.is_ok() { 0 } else { 1 };
        if json {
            return (pretty(Self::action_value(installer, kind, &result)), code);
        }
        match result {
            Ok(message) => (message, 0),
            Err(error) => (format!("error: {error}"), 1),
        }
    }

    /// Installs every hook kind whose CLI is found. A failing kind does not stop the others, and
    /// makes the exit code 1.
    pub fn install_detected(
        installer: &IntegrationInstaller,
        confirm: Option<&dyn Fn(&str) -> bool>,
        json: bool,
    ) -> (String, i32) {
        let detected: Vec<IntegrationStatus> = installer
            .status()
            .into_iter()
            .filter(|s| s.mechanism == IntegrationMechanism::Hook && s.cli_path.is_some())
            .collect();
        if detected.is_empty() {
            if json {
                return ("[]".to_string(), 0);
            }
            return ("No agent CLIs found; nothing to install".to_string(), 0);
        }
        let Some(confirm) = confirm else {
            return ("pass --yes to install without asking".to_string(), 2);
        };
        let plan = detected
            .iter()
            .map(|s| format!("  {}  {}", s.kind, s.config_path.as_deref().unwrap_or("—")))
            .collect::<Vec<_>>()
            .join("\n");
        if !confirm(&format!("Will install session hooks for:\n{plan}\nInstall? [y/N] ")) {
            if json {
                return ("[]".to_string(), 0);
            }
            return ("Nothing installed".to_string(), 0);
        }

        let mut failed = false;
        let mut lines = Vec::new();
        let mut values = Vec::new();
        for status in &detected {
            let result = installer.install(&status.kind);
            failed |= result.is_err();
            values.push(Self::action_value(installer, &status.kind, &result));
            match result {
                Ok(message) => lines.push(message),
                Err(error) => lines.push(format!("{}: error: {error}", status.kind)),
            }
        }
        let output = if json {
            pretty(Value::Array(values))
        } else {
            lines.join("\n")
        };
        (output, if failed { 1 } else { 0 })
    }

    /// Kind, mechanism, state, CLI `found`/`not found`, config path.
    pub fn status_table(statuses: &[IntegrationStatus]) -> String {
        const PADDED: usize = 4;
        let rows: Vec<[String; 5]> = statuses
            .iter()
            .map(|s| {
                [
                    s.kind.clone(),
                    s.mechanism.as_str().to_string(),
                    s.state_text(),
                    if s.cli_path.is_some() { "found" } else { "not found" }.to_string(),
                    s.config_path.clone().unwrap_or_else(|| "—".to_string()),
                ]
            })
            .collect();
        let mut widths = [0usize; PADDED];
        for row in &rows {
            for (column, width) in widths.iter_mut().enumerate() {
                *width = (*width).max(row[column].chars().count());
            }
        }
        rows.iter()
            .zip(statuses)
            .map(|(row, status)| {
                let mut line = (0..PADDED)
                    .map(|c| {
                        let pad = widths[c] - row[c].chars().count();
                        format!("{}{}", row[c], " ".repeat(pad))
                    })
                    .collect::<Vec<_>>()
                    .join("  ");
                line.push_str("  ");
                line.push_str(&row[PADDED]);
                if let Some(note) = &status.note {
                    line.push_str(&format!("  ({note})"));
                }
                line
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}
