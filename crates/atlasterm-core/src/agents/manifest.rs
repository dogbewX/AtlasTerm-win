//! Agent state model, bundled JSON manifests, and compiled pattern matcher.

use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};

use crate::terminal::ScreenText;

/// Observed lifecycle state of an AI coding agent inside a terminal pane.
///
/// Rollup priority (worst-first): `Blocked` > `Done` > `Working` > `Idle` > `Unknown`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentState {
    Working,
    Blocked,
    Done,
    Idle,
    #[default]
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

    pub fn roll_up(states: &[Self]) -> Self {
        states
            .iter()
            .copied()
            .fold(Self::Idle, |acc, s| {
                if s.severity() > acc.severity() {
                    s
                } else {
                    acc
                }
            })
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

impl AgentPattern {
    pub fn reason_label(&self) -> &str {
        self.note
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.regex)
    }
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

#[derive(Debug, Clone)]
pub struct CompiledPattern {
    pub raw: AgentPattern,
    pub regex: Regex,
}

#[derive(Debug, Clone)]
pub struct CompiledManifest {
    pub manifest: AgentManifest,
    pub patterns: Vec<CompiledPattern>,
    pub command_line_regexes: Vec<Regex>,
    pub max_lines: usize,
}

impl CompiledManifest {
    pub fn compile(manifest: AgentManifest) -> Result<Self, regex::Error> {
        let mut patterns = Vec::with_capacity(manifest.patterns.len());
        let mut max_lines = 1usize;
        for p in &manifest.patterns {
            let compiled = RegexBuilder::new(&p.regex).multi_line(true).build()?;
            max_lines = max_lines.max(p.lines);
            patterns.push(CompiledPattern {
                raw: p.clone(),
                regex: compiled,
            });
        }

        let mut command_line_regexes = Vec::with_capacity(manifest.command_line_matches.len());
        for expr in &manifest.command_line_matches {
            command_line_regexes.push(RegexBuilder::new(expr).case_insensitive(true).build()?);
        }

        Ok(Self {
            manifest,
            patterns,
            command_line_regexes,
            max_lines,
        })
    }

    /// Evaluates manifest patterns in declared order against already-tailed screen lines.
    pub fn first_match<'a>(&'a self, lines: &[String]) -> Option<(&'a AgentPattern, String)> {
        for compiled in &self.patterns {
            let window = ScreenText::tail(lines, compiled.raw.lines);
            if window.is_empty() {
                continue;
            }
            let joined = window.join("\n");
            if let Some(m) = compiled.regex.find(&joined) {
                let excerpt: String = m.as_str().chars().take(120).collect();
                return Some((&compiled.raw, excerpt));
            }
        }
        None
    }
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

/// Parses and compiles regexes for all 17 bundled agent manifests.
pub fn compiled_bundled_manifests() -> Vec<CompiledManifest> {
    bundled_manifests()
        .expect("bundled manifests must be valid JSON")
        .into_iter()
        .map(|m| {
            let id = m.id.clone();
            CompiledManifest::compile(m)
                .unwrap_or_else(|e| panic!("failed compiling manifest '{id}': {e}"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_manifests_all_parse_and_compile() {
        let compiled = compiled_bundled_manifests();
        assert_eq!(compiled.len(), 17);
        assert!(compiled.iter().any(|m| m.manifest.id == "claude"));
        assert!(compiled.iter().any(|m| m.manifest.id == "codex"));
        assert!(compiled.iter().any(|m| m.manifest.id == "gemini"));
        assert!(compiled.iter().any(|m| m.manifest.id == "antigravity"));
    }

    #[test]
    fn state_rollup_is_worst_first() {
        assert_eq!(
            AgentState::worst(AgentState::Working, AgentState::Blocked),
            AgentState::Blocked
        );
        assert_eq!(
            AgentState::worst(AgentState::Working, AgentState::Done),
            AgentState::Done
        );
        assert_eq!(
            AgentState::worst(AgentState::Idle, AgentState::Working),
            AgentState::Working
        );
        assert_eq!(
            AgentState::roll_up(&[AgentState::Idle, AgentState::Done, AgentState::Blocked]),
            AgentState::Blocked
        );
        assert_eq!(AgentState::roll_up(&[]), AgentState::Idle);
    }
}
