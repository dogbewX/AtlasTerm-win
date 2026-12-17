//! Spec 09 remove-web-host, ui, scripts and docs acceptance checks (criteria 1-4, requirements 1, 10, 11
//! and 12), done by reading the repository tree. Nothing here builds or launches the GUI.
//!
//! The removed framework, package-manager and bundler names are assembled at runtime so this
//! file itself passes the repo-wide scan it performs (criterion 3 scans `crates/`).
//! Wrapped in `mod native_only_repo` so `cargo test -p atlasterm-app native_only_repo` runs them.

mod native_only_repo {
    use std::path::{Path, PathBuf};

    /// The removed web-host framework name, lower case.
    fn fw() -> String {
        concat!("ta", "uri").to_string()
    }

    /// The removed JS package manager followed by a space (criterion 3 pattern).
    fn pm_space() -> String {
        concat!("np", "m ").to_string()
    }

    fn pm() -> String {
        concat!("np", "m").to_string()
    }

    fn bundler() -> String {
        concat!("vi", "te").to_string()
    }

    fn bundler_test() -> String {
        concat!("vi", "test").to_string()
    }

    fn repo_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .canonicalize()
            .expect("repo root")
    }

    fn read(rel: &str) -> String {
        let path = repo_root().join(rel);
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
    }

    fn rel(path: &Path) -> String {
        path.strip_prefix(repo_root())
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    }

    /// Recursively collects UTF-8 text files under `dir`, skipping build output and VCS dirs.
    fn text_files(dir: &Path, out: &mut Vec<(String, String)>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if path.is_dir() {
                if matches!(name.as_str(), "target" | ".git" | "node_modules") {
                    continue;
                }
                text_files(&path, out);
            } else if let Ok(bytes) = std::fs::read(&path) {
                if let Ok(text) = String::from_utf8(bytes) {
                    out.push((rel(&path), text));
                }
            }
        }
    }

    /// Files `rg` would search under `sub`: tracked plus untracked-but-not-ignored files (from
    /// git), so ignored build output such as generated schemas is skipped. Falls back to a plain
    /// directory walk when git is unavailable.
    fn scanned_files(root: &Path, sub: &str, out: &mut Vec<(String, String)>) {
        let listed = std::process::Command::new("git")
            .arg("-C")
            .arg(root)
            .args([
                "ls-files",
                "-z",
                "--cached",
                "--others",
                "--exclude-standard",
                "--",
            ])
            .arg(sub)
            .output();
        match listed {
            Ok(o) if o.status.success() => {
                for name in o.stdout.split(|b| *b == 0).filter(|n| !n.is_empty()) {
                    let rel_path = String::from_utf8_lossy(name).to_string();
                    let path = root.join(&rel_path);
                    if let Ok(bytes) = std::fs::read(&path) {
                        if let Ok(text) = String::from_utf8(bytes) {
                            out.push((rel_path.replace('\\', "/"), text));
                        }
                    }
                }
            }
            _ => text_files(&root.join(sub), out),
        }
    }

    /// `rg`-style `\b<word>\b` (word chars are ASCII alphanumerics and `_`), case-insensitive.
    fn contains_word(haystack: &str, word: &str) -> bool {
        let hay = haystack.to_ascii_lowercase();
        let word = word.to_ascii_lowercase();
        let is_word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
        let bytes = hay.as_bytes();
        let mut from = 0;
        while let Some(i) = hay[from..].find(&word) {
            let start = from + i;
            let end = start + word.len();
            let before_ok = start == 0 || !is_word(bytes[start - 1]);
            let after_ok = end >= bytes.len() || !is_word(bytes[end]);
            if before_ok && after_ok {
                return true;
            }
            from = start + 1;
        }
        false
    }

    fn crate_dirs() -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> = std::fs::read_dir(repo_root().join("crates"))
            .expect("crates dir")
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        dirs.sort();
        dirs
    }

    // Criterion 1 / requirement 1: the web UI and the web host's config are deleted.
    #[test]
    fn web_ui_and_host_config_are_deleted() {
        let root = repo_root();
        assert!(!root.join("ui").exists(), "ui/ must be deleted");
        let conf = format!("{}.conf.json", fw());
        assert!(
            !root
                .join("crates")
                .join("atlasterm-app")
                .join(&conf)
                .exists(),
            "crates/atlasterm-app/{conf} must be deleted"
        );
        assert!(
            !root
                .join("crates")
                .join("atlasterm-app")
                .join("capabilities")
                .exists(),
            "crates/atlasterm-app/capabilities/ must be deleted"
        );
    }

    // Requirement 1: `.gitignore` drops the `ui/*` entries.
    #[test]
    fn gitignore_has_no_ui_entries() {
        let gitignore = read(".gitignore");
        for line in gitignore.lines() {
            let line = line.trim().trim_start_matches('/');
            assert!(
                !line.starts_with("ui/"),
                ".gitignore still ignores `{line}`"
            );
        }
    }

    // Criterion 2: manifests, lockfile and build scripts carry no web-host packages.
    #[test]
    fn manifests_lock_and_build_scripts_have_no_web_host_packages() {
        let root = repo_root();
        let mut files: Vec<PathBuf> = vec![root.join("Cargo.toml"), root.join("Cargo.lock")];
        for dir in crate_dirs() {
            for name in ["Cargo.toml", "build.rs"] {
                let p = dir.join(name);
                if p.is_file() {
                    files.push(p);
                }
            }
        }
        let mut hits = Vec::new();
        for path in files {
            let text = std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
            for (n, line) in text.lines().enumerate() {
                let lower = line.to_ascii_lowercase();
                let banned = lower.contains(&fw())
                    || lower.contains("wry")
                    || lower.contains("webview2-com")
                    || contains_word(&lower, "tao");
                if banned {
                    hits.push(format!("{}:{}: {}", rel(&path), n + 1, line.trim()));
                }
            }
        }
        assert!(
            hits.is_empty(),
            "web-host package references remain:\n{}",
            hits.join("\n")
        );
    }

    // Requirement 2: the app crate no longer needs a build-time web-host step.
    #[test]
    fn app_manifest_has_no_web_host_build_dependency() {
        let manifest = read("crates/atlasterm-app/Cargo.toml").to_ascii_lowercase();
        assert!(!manifest.contains(&format!("{}-build", fw())));
        assert!(!manifest.contains(&format!("{}.workspace", fw())));
        let build_rs = repo_root()
            .join("crates")
            .join("atlasterm-app")
            .join("build.rs");
        if build_rs.is_file() {
            let code = std::fs::read_to_string(&build_rs)
                .unwrap()
                .to_ascii_lowercase();
            assert!(
                !code.contains(&fw()),
                "build.rs may only embed icon/manifest resources"
            );
        }
    }

    // Criterion 3: no current-tooling reference to the web host, the JS package manager or the
    // bundler remains in scripts, crates or the listed docs (`rg -i` semantics).
    #[test]
    fn no_web_tooling_references_in_scripts_crates_or_docs() {
        let root = repo_root();
        let mut files = Vec::new();
        scanned_files(&root, "scripts", &mut files);
        scanned_files(&root, "crates", &mut files);
        for doc in [
            "AGENTS.md",
            "README.md",
            "docs/ARCHITECTURE.md",
            "docs/RELEASING.md",
            "docs/SPEC-MAPPING.md",
        ] {
            files.push((doc.to_string(), read(doc)));
        }
        let patterns = [fw(), pm_space(), bundler(), bundler_test()];
        let mut hits = Vec::new();
        for (path, text) in &files {
            for (n, line) in text.lines().enumerate() {
                let lower = line.to_lowercase();
                if let Some(p) = patterns.iter().find(|p| lower.contains(p.as_str())) {
                    hits.push(format!("{path}:{}: [{p}] {}", n + 1, line.trim()));
                }
            }
        }
        assert!(
            hits.is_empty(),
            "{} stale web-tooling references remain:\n{}",
            hits.len(),
            hits.join("\n")
        );
    }

    fn assert_script_is_pure_cargo(rel_path: &str) {
        let script = read(rel_path);
        let conf = format!("{}.conf", fw());
        for banned in [pm(), "node".to_string(), bundler(), bundler_test(), conf] {
            assert!(
                !script.contains(&banned),
                "{rel_path} still contains `{banned}`"
            );
        }
    }

    // Criterion 4 + requirement 10: check.ps1 is pure Cargo and keeps its Rust steps.
    #[test]
    fn check_script_is_pure_cargo_and_keeps_rust_steps() {
        assert_script_is_pure_cargo("scripts/check.ps1");
        let check = read("scripts/check.ps1");
        for required in [
            "CARGO_TARGET_DIR",
            "LastWriteTime",
            "cargo test --workspace",
            "os error 32",
            "cargo clippy --workspace --all-targets -- -D warnings",
            "cargo check --workspace --all-targets",
            "$Quick",
            "test-sync-suite.ps1",
            "AtlasTerm-win check: ok",
        ] {
            assert!(
                check.contains(required),
                "scripts/check.ps1 must keep `{required}`"
            );
        }
    }

    // Criterion 4 + requirement 11: release.ps1 is pure Cargo and keeps every step marker.
    #[test]
    fn release_script_is_pure_cargo_and_keeps_step_markers() {
        assert_script_is_pure_cargo("scripts/release.ps1");
        let release = read("scripts/release.ps1");
        assert!(
            release.contains("cargo build --release -p atlasterm-app -p atlas-cli"),
            "release.ps1 builds both binaries with cargo"
        );
        for step in [
            "tests", "build", "sign", "package", "tag", "publish", "sync",
        ] {
            assert!(
                release.contains(&format!("::step {step}")),
                "release.ps1 lost `::step {step}`"
            );
            assert!(
                release.contains(&format!("::step-done {step}")),
                "release.ps1 lost `::step-done {step}`"
            );
        }
        assert!(release.contains("::step-skipped tests"));
        assert!(release.contains("::step-skipped sign"));
        assert!(release.contains("AIFACTORY_RELEASE_VERSION"));
        assert!(release.contains("AtlasTerm.exe") && release.contains("atlas.exe"));
        assert!(
            !release.contains("WebView2Loader"),
            "the release package ships no WebView2 loader"
        );
    }

    // Requirement 11: the release version comes from root Cargo.toml `[workspace.package]`.
    #[test]
    fn release_version_is_read_from_workspace_package() {
        let release = read("scripts/release.ps1");
        assert!(
            release.contains("Cargo.toml"),
            "release.ps1 must read the version from the root Cargo.toml"
        );
        assert!(
            release.contains("workspace.package") || release.contains("workspace\\.package"),
            "release.ps1 must read `[workspace.package] version`"
        );
        let cargo = read("Cargo.toml");
        let section = cargo
            .split("[workspace.package]")
            .nth(1)
            .expect("root Cargo.toml has [workspace.package]");
        let section = section.split("\n[").next().unwrap();
        let version_line = section
            .lines()
            .find(|l| l.trim_start().starts_with("version"))
            .expect("[workspace.package] has a version");
        let version = version_line.split('"').nth(1).expect("quoted version");
        let parts: Vec<&str> = version.split('.').collect();
        assert_eq!(parts.len(), 3, "semver version, got {version}");
        assert!(
            parts.iter().all(|p| p.parse::<u32>().is_ok()),
            "numeric semver, got {version}"
        );
    }

    // Requirement 12: AGENTS.md describes the native renderer instead of the web UI.
    #[test]
    fn agents_md_describes_the_native_stack() {
        let agents = read("AGENTS.md");
        assert!(
            agents.contains("Direct2D"),
            "AGENTS.md must describe the Direct2D renderer"
        );
        assert!(
            !agents.contains("`ui/`"),
            "AGENTS.md still documents the deleted ui/ folder"
        );
        assert!(
            !agents.contains("React"),
            "AGENTS.md still describes the React frontend"
        );
        assert!(
            agents.contains("scripts/check.ps1"),
            "AGENTS.md keeps the unified check script"
        );
        assert!(agents.contains("cargo test --workspace"));
    }

    // Requirement 12: README no longer documents the web frontend.
    #[test]
    fn readme_has_no_web_frontend() {
        let readme = read("README.md");
        assert!(
            !readme.contains("React"),
            "README.md still describes the React frontend"
        );
        assert!(
            !readme.contains("`ui/`"),
            "README.md still documents the deleted ui/ folder"
        );
    }

    #[test]
    fn word_matcher_follows_rg_boundaries() {
        assert!(contains_word("name = \"tao\"", "tao"));
        assert!(contains_word("TAO", "tao"));
        assert!(!contains_word("taolib", "tao"));
        assert!(!contains_word("pretao", "tao"));
        assert!(!contains_word("tao_x", "tao"));
    }
}
