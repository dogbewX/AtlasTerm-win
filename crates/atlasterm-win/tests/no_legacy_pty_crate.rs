//! Job 049 criterion 1: the legacy PTY crate is gone from manifests, the lockfile and all crate
//! sources (equivalent to `rg -i "portable[-_]pty" Cargo.toml Cargo.lock crates`).
//!
//! The needle is assembled at runtime so this file never matches its own search.

use std::path::{Path, PathBuf};

fn needles() -> [String; 2] {
    let stem = ["port", "able"].concat();
    [format!("{stem}-pty"), format!("{stem}_pty")]
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("workspace root above crates/atlasterm-win")
        .to_path_buf()
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if path.is_dir() {
            if name == "target" || name == "node_modules" || name.starts_with('.') {
                continue;
            }
            collect(&path, out);
        } else {
            out.push(path);
        }
    }
}

fn offenders(files: &[PathBuf]) -> Vec<String> {
    let needles = needles();
    let mut hits = Vec::new();
    for file in files {
        let Ok(bytes) = std::fs::read(file) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes).to_lowercase();
        for (i, line) in text.lines().enumerate() {
            if needles.iter().any(|n| line.contains(n.as_str())) {
                hits.push(format!("{}:{}: {}", file.display(), i + 1, line.trim()));
            }
        }
    }
    hits
}

#[test]
fn legacy_pty_crate_absent_from_root_manifest_and_lockfile() {
    let root = workspace_root();
    let files = vec![root.join("Cargo.toml"), root.join("Cargo.lock")];
    assert!(files[0].is_file(), "root Cargo.toml must exist");
    let hits = offenders(&files);
    assert!(hits.is_empty(), "legacy PTY crate still referenced:\n{}", hits.join("\n"));
}

#[test]
fn legacy_pty_crate_absent_from_all_crates() {
    let root = workspace_root();
    let mut files = Vec::new();
    collect(&root.join("crates"), &mut files);
    assert!(!files.is_empty(), "crates/ should contain files");
    let hits = offenders(&files);
    assert!(hits.is_empty(), "legacy PTY crate still referenced:\n{}", hits.join("\n"));
}

#[test]
fn windows_crate_enables_clipboard_and_memory_features() {
    let manifest = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"),
    )
    .expect("read crates/atlasterm-win/Cargo.toml");
    for feature in ["Win32_System_DataExchange", "Win32_System_Memory", "Win32_System_Console"] {
        assert!(
            manifest.contains(&format!("\"{feature}\"")),
            "windows crate feature {feature} must be enabled"
        );
    }
}
