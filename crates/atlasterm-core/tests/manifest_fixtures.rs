//! Manifest quality harness: runs all 53 macOS AtlasTerm screen fixtures against
//! all 17 bundled agent JSON manifests in `atlasterm-core`.

use atlasterm_core::agents::{compiled_bundled_manifests, AgentDetector, AgentState};
use std::fs;
use std::path::PathBuf;

fn fixtures_dir() -> PathBuf {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR")
        .unwrap_or_else(|_| env!("CARGO_MANIFEST_DIR").to_string());
    PathBuf::from(manifest_dir)
        .join("tests")
        .join("fixtures")
        .join("screens")
}

#[test]
fn all_53_screen_fixtures_match_expected_agent_states() {
    let manifests = compiled_bundled_manifests();
    let dir = fixtures_dir();
    let mut entries: Vec<PathBuf> = fs::read_dir(&dir)
        .expect("screen fixtures directory should exist")
        .filter_map(|e| e.ok().map(|entry| entry.path()))
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("txt"))
        .collect();
    entries.sort();

    assert!(
        entries.len() >= 50,
        "expected full screen fixture suite, found {}",
        entries.len()
    );

    let mut checked = 0usize;
    let mut failures = Vec::new();

    for path in entries {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .expect("utf-8 fixture filename");
        let Some((kind_id, expected_str)) = stem.split_once('-') else {
            continue;
        };

        let expected_state = match expected_str {
            "blocked" => AgentState::Blocked,
            "working" => AgentState::Working,
            "done" => AgentState::Done,
            "idle" => AgentState::Idle,
            // Non-state fixtures like `codex-session.txt` (used for session-ref extraction)
            _ => continue,
        };

        let raw = fs::read_to_string(&path).expect("read fixture");
        let lines: Vec<String> = raw.lines().map(str::to_string).collect();
        let (actual_state, reason) =
            AgentDetector::evaluate_screen(&manifests, kind_id, &lines)
                .unwrap_or_else(|| panic!("unknown manifest kind '{kind_id}' for {stem}"));

        checked += 1;
        if actual_state != expected_state {
            failures.push(format!(
                "{stem}: expected {expected_state:?}, got {actual_state:?} (reason: {reason})"
            ));
        }
    }

    assert!(checked >= 50, "checked only {checked} state fixtures");
    assert!(
        failures.is_empty(),
        "Manifest fixture failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn negative_screen_fixtures_never_match_blocked_or_done() {
    let manifests = compiled_bundled_manifests();
    let dir = fixtures_dir().join("negative");
    let mut entries: Vec<PathBuf> = fs::read_dir(&dir)
        .expect("negative fixtures directory should exist")
        .filter_map(|e| e.ok().map(|entry| entry.path()))
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("txt"))
        .collect();
    entries.sort();

    let mut checked = 0usize;
    for path in entries {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .expect("utf-8 fixture filename");
        let kind_id = stem.split('-').next().unwrap();
        let raw = fs::read_to_string(&path).expect("read fixture");
        let lines: Vec<String> = raw.lines().map(str::to_string).collect();
        let (state, reason) = AgentDetector::evaluate_screen(&manifests, kind_id, &lines)
            .unwrap_or_else(|| panic!("unknown manifest kind '{kind_id}' for {stem}"));
        assert!(
            !matches!(state, AgentState::Blocked | AgentState::Done),
            "{stem}: negative fixture matched {state:?} (reason: {reason})"
        );
        checked += 1;
    }
    assert!(checked >= 1, "no negative fixtures checked");
}
