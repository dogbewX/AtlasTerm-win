//! Checks for the agent-skill doc, the AGENTS.md link and the `atlas` dependency budget.

use std::path::PathBuf;

fn repo_root() -> PathBuf {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR")
        .unwrap_or_else(|_| env!("CARGO_MANIFEST_DIR").to_string());
    PathBuf::from(manifest_dir)
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

fn read(rel: &str) -> String {
    let path = repo_root().join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

#[test]
fn docs_agent_skill_covers_required_topics() {
    let doc = read("docs/agent-skill/ATLASTERM.md");
    let lower = doc.to_lowercase();
    for needle in [
        "ATLASTERM_PANE",
        "$env:ATLASTERM_PANE",
        "%ATLASTERM_PANE%",
        "$ATLASTERM_PANE",
        "atlas agent wait",
        "atlas agent prompt",
        "atlas pane list",
        "atlas pane split",
        "atlas pane run",
        "atlas pane read",
        "atlas commands --last 5",
        "atlas sessions list",
        "atlas notify",
        "atlas events subscribe",
        "--json",
        "w1:p1",
    ] {
        assert!(doc.contains(needle), "ATLASTERM.md must mention `{needle}`");
    }
    assert!(
        lower.contains("exit code"),
        "ATLASTERM.md must document exit codes"
    );
    assert!(
        lower.contains("offline"),
        "ATLASTERM.md must document offline behaviour"
    );
    for shell in ["powershell", "cmd", "git bash"] {
        assert!(
            lower.contains(shell),
            "ATLASTERM.md must cover {shell} quoting"
        );
    }
}

#[test]
fn docs_agents_md_links_the_skill_outside_the_factory_block() {
    let agents = read("AGENTS.md");
    let start = agents
        .find("<!-- aifactory:start -->")
        .expect("aifactory start marker");
    let end = agents
        .find("<!-- aifactory:end -->")
        .expect("aifactory end marker");
    let outside = format!("{}{}", &agents[..start], &agents[end..]);
    assert!(
        outside.contains("docs/agent-skill/ATLASTERM.md"),
        "AGENTS.md must link docs/agent-skill/ATLASTERM.md outside the aifactory block"
    );
}

#[test]
fn deps_atlas_cli_manifest_has_no_gui_or_async_runtime() {
    let manifest = read("crates/atlas-cli/Cargo.toml").to_lowercase();
    for banned in [concat!("ta", "uri"), "wry", "webview2", "tokio"] {
        assert!(
            !manifest.contains(banned),
            "atlas-cli must not depend on {banned} (it starts on every agent hook)"
        );
    }
}

#[test]
fn deps_atlas_cli_main_creates_no_async_runtime() {
    let main = read("crates/atlas-cli/src/main.rs");
    assert!(!main.contains("tokio"), "atlas main.rs must not use tokio");
    assert!(!main.contains("#[tokio::main]"));
}
