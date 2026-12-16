//! `atlas integration ...`: runs locally, without connecting to the app's pipe.

use std::collections::HashMap;
use std::io::{BufRead, IsTerminal, Write};
use std::sync::Arc;

use atlasterm_core::integrations::{IntegrationCli, IntegrationInstaller, LocalFileSystem};
use atlasterm_win::path_install::{default_bin_dir, AtlasPathInstaller, RegistryUserEnvironment};

/// Runs `atlas integration <args...>` and returns the exit code. `args` are the tokens after
/// `integration`.
pub fn run(args: &[String]) -> u8 {
    let bin_dir = default_bin_dir();

    let mut positional = args.iter().filter(|a| !a.starts_with('-'));
    let is_install = positional.next().is_some_and(|c| c == "install");
    let has_target = positional.next().is_some() || args.iter().any(|a| a == "--detected");
    let path_installer = match std::env::current_exe() {
        Ok(exe) => AtlasPathInstaller::new(
            Box::new(RegistryUserEnvironment),
            Arc::new(LocalFileSystem),
            bin_dir,
            Some(exe),
        ),
        Err(err) => {
            eprintln!("error: cannot locate atlas.exe: {err}");
            return 1;
        }
    };
    let atlas_path = path_installer.installed_atlas_path();
    if is_install && has_target {
        if let Err(err) = path_installer.ensure_binary() {
            eprintln!("error: could not copy atlas.exe to {}: {err}", atlas_path.display());
            return 1;
        }
    }

    let env: HashMap<String, String> = std::env::vars().collect();
    let installer = IntegrationInstaller::new(Arc::new(LocalFileSystem), env, atlas_path);
    let ask = |question: &str| -> bool {
        let mut out = std::io::stdout().lock();
        let _ = write!(out, "{question}");
        let _ = out.flush();
        let mut line = String::new();
        if std::io::stdin().lock().read_line(&mut line).is_err() {
            return false;
        }
        matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes")
    };
    let confirm: Option<&dyn Fn(&str) -> bool> = if std::io::stdin().is_terminal() {
        Some(&ask)
    } else {
        None
    };

    let (output, code) = IntegrationCli::run(args, &installer, confirm, false);
    print_result(&output, code);
    code.clamp(0, 255) as u8
}

fn print_result(output: &str, code: i32) {
    if output.is_empty() {
        return;
    }
    if code == 0 {
        println!("{output}");
    } else {
        eprintln!("{output}");
    }
}
