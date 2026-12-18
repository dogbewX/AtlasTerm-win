//! Acceptance tests for `git::mini_yaml` and `git::bootstrap`
//! (spec Requirements 5–10, criterion 2). Filesystem access goes through a fake
//! `BootstrapFs`.

#[path = "support/git.rs"]
mod support;

use atlasterm_core::agents::ShellQuotingStyle;
use atlasterm_core::git::{
    apply, load_config, parse_config, plan, sequence_commands, unlink_bootstrap_links,
    BootstrapAction, BootstrapConfig, BootstrapError, BootstrapPlan, LinkKind, LinkedEntry,
    MiniYaml, MiniYamlError, SkipReason, YamlValue,
};
use std::path::{Path, PathBuf};
use support::{fixture, key, FakeFs};

const ROOT: &str = r"C:\r";
const WT: &str = r"C:\w";

fn parse(text: &str) -> Option<BootstrapConfig> {
    parse_config(text, Path::new(r"C:\r\.atlasterm.yaml")).expect("config parses")
}

// --- MiniYAML ---------------------------------------------------------------

#[test]
fn mini_yaml_parses_brief_example() {
    let doc = MiniYaml::parse(&fixture("atlasterm_example.yaml")).unwrap();
    let wt = doc.get("worktree").unwrap();
    let copy: Vec<&str> = wt
        .get("copy")
        .and_then(YamlValue::as_list)
        .unwrap()
        .iter()
        .filter_map(YamlValue::as_str)
        .collect();
    assert_eq!(copy, vec![".env", ".env.local", "config/local.json"]);
    assert_eq!(wt.get("setup").and_then(YamlValue::as_str), Some("yarn install"));
    assert_eq!(
        wt.get("env")
            .and_then(|e| e.get("MODE"))
            .and_then(YamlValue::as_str),
        Some("dev")
    );
}

#[test]
fn config_from_brief_example() {
    let config = parse(&fixture("atlasterm_example.yaml")).unwrap();
    assert_eq!(config.copy, vec![".env", ".env.local", "config/local.json"]);
    assert_eq!(config.link, vec!["node_modules", "target", ".build"]);
    assert_eq!(config.setup.as_deref(), Some("yarn install"));
    assert_eq!(
        config.env.get("ATLASTERM_WORKTREE").map(String::as_str),
        Some("1")
    );
    assert_eq!(config.env.get("MODE").map(String::as_str), Some("dev"));
    assert!(config.warnings.is_empty());
    assert_eq!(config.source, PathBuf::from(r"C:\r\.atlasterm.yaml"));
}

#[test]
fn mini_yaml_rejects_tabs() {
    assert!(matches!(
        MiniYaml::parse("worktree:\n\tsetup: x\n"),
        Err(MiniYamlError::TabIndentation { line: 2 })
    ));
    let err = parse_config("version: 1\nworktree:\n\tsetup: x\n", Path::new("c.yaml")).unwrap_err();
    assert!(
        matches!(
            err,
            BootstrapError::Yaml {
                source: MiniYamlError::TabIndentation { line: 3 },
                ..
            }
        ),
        "{err:?}"
    );
}

#[test]
fn mini_yaml_rejects_duplicate_keys() {
    assert!(matches!(
        MiniYaml::parse("a: 1\nb: 2\na: 3\n"),
        Err(MiniYamlError::DuplicateKey { .. })
    ));
    assert!(matches!(
        parse_config("worktree:\n  setup: a\n  setup: b\n", Path::new("c.yaml")),
        Err(BootstrapError::Yaml {
            source: MiniYamlError::DuplicateKey { .. },
            ..
        })
    ));
    assert!(matches!(
        parse_config(
            "worktree:\n  setup: a\nother: 1\nworktree:\n  setup: b\n",
            Path::new("c.yaml")
        ),
        Err(BootstrapError::Yaml {
            source: MiniYamlError::DuplicateKey { .. },
            ..
        })
    ));
}

#[test]
fn unknown_worktree_keys_warn() {
    let config =
        parse("worktree:\n  setup: yarn install\n  globs: [\"*.x\"]\n  hooks:\n    pre: a\n").unwrap();
    assert_eq!(config.setup.as_deref(), Some("yarn install"));
    assert_eq!(config.warnings.len(), 2, "{:?}", config.warnings);
    assert!(config.warnings.iter().any(|w| w.contains("globs")));
    assert!(config.warnings.iter().any(|w| w.contains("hooks")));
}

#[test]
fn unrelated_blocks_of_any_shape_are_skipped() {
    let text = "\
description: long text
  continued here
? explicit key
: explicit value
weird: !!tag [unclosed
worktree:
  setup: yarn install
  copy:
    - .env
trailing: |
  block
";
    let config = parse(text).unwrap();
    assert_eq!(config.setup.as_deref(), Some("yarn install"));
    assert_eq!(config.copy, vec![".env"]);
    // Tabs outside the worktree block are not our concern either.
    assert!(parse("other:\n\tx: 1\nworktree:\n  setup: a\n").is_some());
}

#[test]
fn missing_worktree_key_is_none() {
    assert_eq!(parse("version: 1\nchecks:\n  - a\n"), None);
    assert_eq!(parse(""), None);
    assert_eq!(parse("# worktree:\n  setup: a\n"), None);
    // `worktree` nested under another key is not the top-level section.
    assert_eq!(parse("other:\n  worktree:\n    setup: a\n"), None);
    assert_eq!(parse("worktree:\n").map(|c| c.setup), None);
}

#[test]
fn repo_project_yaml_parses_and_has_no_bootstrap() {
    let text = fixture("aifactory_project.yaml");
    let doc = MiniYaml::parse(&text).unwrap();
    assert!(doc.get("checks").and_then(YamlValue::as_list).is_some());
    assert_eq!(
        doc.get("github")
            .and_then(|g| g.get("checks"))
            .and_then(YamlValue::as_str),
        Some("false")
    );
    assert_eq!(
        parse_config(&text, Path::new(r"C:\r\.aifactory\project.yaml")).unwrap(),
        None
    );
}

// --- Config loading ---------------------------------------------------------

#[test]
fn load_config_falls_back_to_aifactory_project_yaml() {
    let fs = FakeFs::new().file(
        r"C:\r\.aifactory\project.yaml",
        &format!(
            "{}worktree:\n  setup: from-aifactory\n",
            fixture("aifactory_project.yaml")
        ),
    );
    let config = load_config(Path::new(ROOT), &fs).unwrap().unwrap();
    assert_eq!(config.setup.as_deref(), Some("from-aifactory"));
    assert_eq!(
        key(&config.source),
        key(Path::new(r"C:\r\.aifactory\project.yaml"))
    );
}

#[test]
fn load_config_prefers_atlasterm_yaml() {
    let fs = FakeFs::new()
        .file(
            r"C:\r\.aifactory\project.yaml",
            "worktree:\n  setup: from-aifactory\n",
        )
        .file(
            r"C:\r\.atlasterm.yaml",
            "worktree:\n  setup: from-atlasterm\n",
        );
    let config = load_config(Path::new(ROOT), &fs).unwrap().unwrap();
    assert_eq!(config.setup.as_deref(), Some("from-atlasterm"));
    assert_eq!(key(&config.source), key(Path::new(r"C:\r\.atlasterm.yaml")));
}

#[test]
fn load_config_missing_file_or_key_is_none() {
    assert_eq!(load_config(Path::new(ROOT), &FakeFs::new()).unwrap(), None);
    let fs = FakeFs::new().file(
        r"C:\r\.aifactory\project.yaml",
        &fixture("aifactory_project.yaml"),
    );
    assert_eq!(load_config(Path::new(ROOT), &fs).unwrap(), None);
}

// --- plan path safety -------------------------------------------------------

const ESCAPES: &[&str] = &[
    r"..\x",
    r"a\..\..\b",
    r"C:\x",
    "C:x",
    r"\\server\share",
    r"\x",
    "/etc/passwd",
    "a:b",
];

fn skips(plan: &BootstrapPlan, reason: SkipReason) -> Vec<String> {
    plan.actions
        .iter()
        .filter_map(|a| match a {
            BootstrapAction::Skip { path, reason: r } if *r == reason => Some(path.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn plan_rejects_every_escape() {
    // Make every escape target "exist" so only path safety can reject it.
    let mut fs = FakeFs::new();
    for p in [
        r"C:\x",
        r"C:\b",
        r"\\server\share",
        r"C:\etc\passwd",
        r"C:\r\a:b",
    ] {
        fs = fs.file(p, "");
    }
    for entries in [ESCAPES.to_vec(), Vec::new()] {
        let config = BootstrapConfig {
            copy: entries.iter().map(|s| s.to_string()).collect(),
            link: if entries.is_empty() {
                ESCAPES.iter().map(|s| s.to_string()).collect()
            } else {
                Vec::new()
            },
            ..BootstrapConfig::default()
        };
        let plan = plan(Path::new(ROOT), Path::new(WT), &config, &fs);
        assert_eq!(plan.actions.len(), ESCAPES.len());
        assert_eq!(skips(&plan, SkipReason::EscapesRepo).len(), ESCAPES.len());
    }
}

#[test]
fn plan_rejects_sources_resolving_outside_repo() {
    let fs = FakeFs::new()
        .link(r"C:\r\shared")
        .resolves(r"C:\r\shared", r"\\?\D:\outside\shared")
        .file(r"C:\r\ok.txt", "")
        .resolves(r"C:\r\ok.txt", r"\\?\C:\R\ok.txt");
    let config = BootstrapConfig {
        copy: vec!["ok.txt".into()],
        link: vec!["shared".into()],
        ..BootstrapConfig::default()
    };
    let plan = plan(Path::new(ROOT), Path::new(WT), &config, &fs);
    assert_eq!(skips(&plan, SkipReason::EscapesRepo), vec!["shared"]);
    assert!(plan.actions.contains(&BootstrapAction::Copy {
        src: PathBuf::from(r"C:\r\ok.txt"),
        dst: PathBuf::from(r"C:\w\ok.txt"),
    }));
}

#[test]
fn plan_skips_missing_and_existing_and_carries_setup() {
    let fs = FakeFs::new()
        .file(r"C:\r\.env", "")
        .file(r"C:\r\config\local.json", "")
        .file(r"C:\r\exists", "")
        .file(r"C:\w\exists", "")
        .dir(r"C:\r\node_modules");
    let config = BootstrapConfig {
        copy: vec![
            ".env".into(),
            "config/local.json".into(),
            "missing".into(),
            "exists".into(),
        ],
        link: vec!["node_modules".into(), "target".into()],
        setup: Some("yarn install".into()),
        ..BootstrapConfig::default()
    };
    let plan = plan(Path::new(ROOT), Path::new(WT), &config, &fs);
    assert_eq!(
        plan.actions,
        vec![
            BootstrapAction::Copy {
                src: PathBuf::from(r"C:\r\.env"),
                dst: PathBuf::from(r"C:\w\.env"),
            },
            BootstrapAction::Copy {
                src: PathBuf::from(r"C:\r\config\local.json"),
                dst: PathBuf::from(r"C:\w\config\local.json"),
            },
            BootstrapAction::Skip {
                path: "missing".into(),
                reason: SkipReason::SourceMissing,
            },
            BootstrapAction::Skip {
                path: "exists".into(),
                reason: SkipReason::DestinationExists,
            },
            BootstrapAction::Link {
                src: PathBuf::from(r"C:\r\node_modules"),
                dst: PathBuf::from(r"C:\w\node_modules"),
            },
            BootstrapAction::Skip {
                path: "target".into(),
                reason: SkipReason::SourceMissing,
            },
            BootstrapAction::Setup("yarn install".into()),
        ]
    );
    assert!(fs.writes().is_empty(), "plan never writes");
}

// --- apply ------------------------------------------------------------------

fn link_plan(entries: &[&str]) -> BootstrapPlan {
    BootstrapPlan {
        repo_root: PathBuf::from(ROOT),
        worktree_root: PathBuf::from(WT),
        actions: entries
            .iter()
            .map(|e| BootstrapAction::Link {
                src: Path::new(ROOT).join(e),
                dst: Path::new(WT).join(e),
            })
            .collect(),
    }
}

#[test]
fn apply_dir_symlink_when_allowed() {
    let fs = FakeFs::new().dir(r"C:\r\node_modules");
    let report = apply(&link_plan(&["node_modules"]), &fs);
    assert_eq!(
        report.linked,
        vec![LinkedEntry {
            path: "node_modules".into(),
            kind: LinkKind::Symlink
        }]
    );
}

#[test]
fn apply_dir_symlink_error_falls_back_to_junction() {
    let fs = FakeFs {
        fail_symlink: true,
        ..FakeFs::new()
    }
    .dir(r"C:\r\node_modules");
    let report = apply(&link_plan(&["node_modules"]), &fs);
    assert_eq!(report.linked[0].kind, LinkKind::Junction);
    assert_eq!(
        fs.writes(),
        vec![("junction".to_string(), key(Path::new(r"C:\w\node_modules")))]
    );
}

#[test]
fn apply_file_symlink_error_falls_back_to_hardlink_then_copy() {
    let fs = FakeFs {
        fail_symlink: true,
        ..FakeFs::new()
    }
    .file(r"C:\r\big.bin", "");
    assert_eq!(
        apply(&link_plan(&["big.bin"]), &fs).linked[0].kind,
        LinkKind::Hardlink
    );

    let fs = FakeFs {
        fail_symlink: true,
        fail_hardlink: true,
        ..FakeFs::new()
    }
    .file(r"C:\r\big.bin", "");
    assert_eq!(
        apply(&link_plan(&["big.bin"]), &fs).linked[0].kind,
        LinkKind::Copy
    );
    assert_eq!(
        fs.writes(),
        vec![("copy_file".to_string(), key(Path::new(r"C:\w\big.bin")))]
    );
}

#[test]
fn apply_never_overwrites_and_counts_match() {
    let fs = FakeFs {
        fail_symlink: true,
        ..FakeFs::new()
    }
    .file(r"C:\r\.env", "")
    .dir(r"C:\r\config")
    .dir(r"C:\r\node_modules")
    .file(r"C:\r\a.txt", "")
    .file(r"C:\r\taken", "")
    .file(r"C:\w\taken", "keep me");
    let plan = BootstrapPlan {
        repo_root: PathBuf::from(ROOT),
        worktree_root: PathBuf::from(WT),
        actions: vec![
            BootstrapAction::Copy {
                src: PathBuf::from(r"C:\r\.env"),
                dst: PathBuf::from(r"C:\w\.env"),
            },
            BootstrapAction::Copy {
                src: PathBuf::from(r"C:\r\config"),
                dst: PathBuf::from(r"C:\w\config"),
            },
            BootstrapAction::Copy {
                src: PathBuf::from(r"C:\r\taken"),
                dst: PathBuf::from(r"C:\w\taken"),
            },
            BootstrapAction::Link {
                src: PathBuf::from(r"C:\r\node_modules"),
                dst: PathBuf::from(r"C:\w\node_modules"),
            },
            BootstrapAction::Link {
                src: PathBuf::from(r"C:\r\a.txt"),
                dst: PathBuf::from(r"C:\w\a.txt"),
            },
            BootstrapAction::Skip {
                path: r"..\x".into(),
                reason: SkipReason::EscapesRepo,
            },
            BootstrapAction::Setup("yarn install".into()),
        ],
    };
    let report = apply(&plan, &fs);
    assert_eq!(report.copied, vec![".env", "config"]);
    assert_eq!(report.linked.len(), 2);
    assert_eq!(report.skipped.len(), 2);
    assert!(report
        .skipped
        .iter()
        .any(|s| s.path == "taken" && s.reason == SkipReason::DestinationExists));
    assert_eq!(report.setup.as_deref(), Some("yarn install"));
    assert!(report.failed.is_empty());
    assert!(!fs.written_paths().contains(&key(Path::new(r"C:\w\taken"))));
    assert_eq!(
        fs.files
            .lock()
            .unwrap()
            .get(&key(Path::new(r"C:\w\taken")))
            .map(String::as_str),
        Some("keep me")
    );

    // Re-applying writes nothing: every destination now exists.
    fs.clear_writes();
    let again = apply(&plan, &fs);
    assert!(fs.writes().is_empty(), "{:?}", fs.writes());
    assert!(again.copied.is_empty() && again.linked.is_empty());
    assert_eq!(again.skipped.len(), 6);
}

// --- unlink_bootstrap_links -------------------------------------------------

#[test]
fn unlink_removes_only_reparse_points() {
    let fs = FakeFs::new()
        .link(r"C:\w\node_modules")
        .link(r"C:\w\.build")
        .dir(r"C:\w\target")
        .file(r"C:\w\plain.txt", "");
    let removed = unlink_bootstrap_links(
        Path::new(WT),
        &[
            "node_modules",
            "target",
            "plain.txt",
            ".build",
            "missing",
            r"..\escape",
        ],
        &fs,
    )
    .unwrap();
    assert_eq!(removed, vec!["node_modules", ".build"]);
    assert_eq!(
        fs.writes(),
        vec![
            (
                "remove_link".to_string(),
                key(Path::new(r"C:\w\node_modules"))
            ),
            ("remove_link".to_string(), key(Path::new(r"C:\w\.build"))),
        ]
    );
    assert!(fs
        .dirs
        .lock()
        .unwrap()
        .contains(&key(Path::new(r"C:\w\target"))));
}

// --- sequence_commands ------------------------------------------------------

#[test]
fn sequence_commands_per_shell() {
    assert_eq!(
        sequence_commands(ShellQuotingStyle::PowerShell, &["yarn install", "claude"]),
        "yarn install; claude"
    );
    assert_eq!(
        sequence_commands(ShellQuotingStyle::Cmd, &["yarn install", "claude"]),
        "yarn install & claude"
    );
    assert_eq!(
        sequence_commands(ShellQuotingStyle::Posix, &["yarn install", "claude"]),
        "yarn install; claude"
    );
    assert_eq!(
        sequence_commands(ShellQuotingStyle::PowerShell, &["", "claude", "  "]),
        "claude"
    );
    assert_eq!(
        sequence_commands(ShellQuotingStyle::Cmd, &["yarn install", ""]),
        "yarn install"
    );
    assert_eq!(sequence_commands(ShellQuotingStyle::Posix, &[]), "");
}
