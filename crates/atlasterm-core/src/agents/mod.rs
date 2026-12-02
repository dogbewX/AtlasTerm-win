//! Agent state model and bundled JSON manifest definitions.

use serde::{Deserialize, Serialize};

/// Observed lifecycle state of an AI coding agent inside a terminal pane.
///
/// Rollup priority (worst-first): `Blocked` > `Done` > `Working` > `Idle` > `Unknown`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentState {
    Working,
    Blocked,
    Done,
    Idle,
    Unknown,
}

impl AgentState {
    pub fn severity(self) -> u8 {
        match self {
            Self::Blocked => 4,
            Self::Done => 3,
            Self::Working => 2,
            Self::Idle => 1,
            Self::Unknown => 0,
        }
    }

    pub fn worst(a: Self, b: Self) -> Self {
        if a.severity() >= b.severity() {
            a
        } else {
            b
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PatternScope {
    Last,
    Any,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentPattern {
    pub state: AgentState,
    pub regex: String,
    pub scope: PatternScope,
    pub lines: usize,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestSavedCommand {
    pub name: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentManifest {
    pub id: String,
    pub display_name: String,
    #[serde(default)]
    pub version: Option<u32>,
    pub process_names: Vec<String>,
    pub launch_command: Vec<String>,
    #[serde(default)]
    pub resume_command: Option<Vec<String>>,
    #[serde(default)]
    pub session_ref: Option<String>,
    #[serde(default)]
    pub command_line_matches: Vec<String>,
    #[serde(default)]
    pub saved_commands: Vec<ManifestSavedCommand>,
    pub patterns: Vec<AgentPattern>,
}

const BUNDLED_MANIFEST_SOURCES: &[(&str, &str)] = &[
    ("aider", include_str!("../../assets/manifests/aider.json")),
    ("amp", include_str!("../../assets/manifests/amp.json")),
    ("antigravity", include_str!("../../assets/manifests/antigravity.json")),
    ("claude", include_str!("../../assets/manifests/claude.json")),
    ("cline", include_str!("../../assets/manifests/cline.json")),
    ("codex", include_str!("../../assets/manifests/codex.json")),
    ("copilot", include_str!("../../assets/manifests/copilot.json")),
    ("cursor", include_str!("../../assets/manifests/cursor.json")),
    ("devin", include_str!("../../assets/manifests/devin.json")),
    ("droid", include_str!("../../assets/manifests/droid.json")),
    ("gemini", include_str!("../../assets/manifests/gemini.json")),
    ("grok", include_str!("../../assets/manifests/grok.json")),
    ("kilo", include_str!("../../assets/manifests/kilo.json")),
    ("kiro", include_str!("../../assets/manifests/kiro.json")),
    ("opencode", include_str!("../../assets/manifests/opencode.json")),
    ("pi", include_str!("../../assets/manifests/pi.json")),
    ("qwen", include_str!("../../assets/manifests/qwen.json")),
];

/// Parses all bundled agent manifests embedded into `atlasterm-core`.
pub fn bundled_manifests() -> Result<Vec<AgentManifest>, serde_json::Error> {
    BUNDLED_MANIFEST_SOURCES
        .iter()
        .map(|(_, raw)| serde_json::from_str(raw))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_manifests_all_parse() {
        let manifests = bundled_manifests().expect("all 17 bundled manifests should parse");
        assert_eq!(manifests.len(), 17);
        assert!(manifests.iter().any(|m| m.id == "claude"));
        assert!(manifests.iter().any(|m| m.id == "codex"));
        assert!(manifests.iter().any(|m| m.id == "gemini"));
    }

    #[test]
    fn state_rollup_is_worst_first() {
        assert_eq!(AgentState::worst(AgentState::Working, AgentState::Blocked), AgentState::Blocked);
        assert_eq!(AgentState::worst(AgentState::Working, AgentState::Done), AgentState::Done);
        assert_eq!(AgentState::worst(AgentState::Idle, AgentState::Working), AgentState::Working);
    }
}
