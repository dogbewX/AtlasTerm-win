//! Stateful agent detector with hysteresis, sticky `done`, `mark_seen`, and `explain`.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

use crate::agents::manifest::{AgentState, CompiledManifest};
use crate::agents::process::{
    is_shell_wrapper_name, match_process_to_manifest, ProcessInfoRecord, ProcessTreeProvider,
};
use crate::terminal::ScreenText;

const WORKING_CHANGE_WINDOW_MS: u64 = 3_000;
const HYSTERESIS_MIN_ELAPSED_MS: u64 = 1_000;
const MAX_TRANSITION_LOG: usize = 10;

/// Provides visible screen lines for a pane (implemented over headless `vt100` in `atlasterm-app`).
pub trait ScreenProvider: Send + Sync {
    fn visible_lines(&self, pane_id: &str, last: usize) -> Vec<String>;
}

/// Live agent observation returned by [`AgentDetector::observe`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentObservation {
    pub kind_id: String,
    pub display_name: String,
    pub pid: u32,
    pub command_line: String,
    pub state: AgentState,
    pub reason: String,
    pub since_epoch_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRuleEvaluation {
    pub state: AgentState,
    pub regex: String,
    pub note: Option<String>,
    pub matched: bool,
    pub excerpt: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentTransitionRecord {
    pub timestamp_ms: u64,
    pub from: AgentState,
    pub to: AgentState,
    pub reason: String,
}

/// Structured explanation of why a pane is in its current state (Inspector & `explain`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentExplanation {
    pub kind_id: String,
    pub display_name: String,
    pub pid: u32,
    pub command_line: String,
    pub match_rule: String,
    pub state: AgentState,
    pub reason: String,
    pub rules: Vec<AgentRuleEvaluation>,
    pub fallback_reason: Option<String>,
    pub transitions: Vec<AgentTransitionRecord>,
}

#[derive(Debug, Clone)]
struct PendingCandidate {
    state: AgentState,
    first_seen_ms: u64,
}

#[derive(Debug, Default)]
struct PaneDetectorState {
    agent_pid: Option<u32>,
    match_rule: String,
    reported: Option<AgentObservation>,
    last_screen_lines: Option<Vec<String>>,
    last_change_ms: Option<u64>,
    pending: Option<PendingCandidate>,
    mark_seen_suppressed_screen: Option<Vec<String>>,
    transitions: Vec<AgentTransitionRecord>,
}

pub struct AgentDetector {
    manifests: Vec<CompiledManifest>,
    process_tree: Arc<dyn ProcessTreeProvider>,
    clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    panes: HashMap<String, PaneDetectorState>,
}

impl AgentDetector {
    pub fn new(
        manifests: Vec<CompiledManifest>,
        process_tree: Arc<dyn ProcessTreeProvider>,
        clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    ) -> Self {
        Self {
            manifests,
            process_tree,
            clock,
            panes: HashMap::new(),
        }
    }

    pub fn manifests(&self) -> &[CompiledManifest] {
        &self.manifests
    }

    /// Replaces the manifest set (user manifest reload) and drops cached per-pane state whose
    /// detected kind no longer exists.
    pub fn set_manifests(&mut self, manifests: Vec<CompiledManifest>) {
        self.manifests = manifests;
        let manifests = &self.manifests;
        self.panes.retain(|_, state| match &state.reported {
            Some(obs) => manifests.iter().any(|m| m.manifest.id == obs.kind_id),
            None => true,
        });
    }

    /// Pure stateless screen evaluation against a named manifest (used by fixture harness & `explain`).
    pub fn evaluate_screen(
        manifests: &[CompiledManifest],
        kind_id: &str,
        raw_lines: &[String],
    ) -> Option<(AgentState, String)> {
        let compiled = manifests.iter().find(|m| m.manifest.id == kind_id)?;
        let lines = ScreenText::tail(raw_lines, compiled.max_lines);
        if let Some((pattern, _)) = compiled.first_match(&lines) {
            Some((pattern.state, pattern.reason_label().to_string()))
        } else {
            Some((
                AgentState::Idle,
                "default_known_agent_idle_fallback".to_string(),
            ))
        }
    }

    /// Observes a single pane using its shell PID and headless screen provider.
    pub fn observe(
        &mut self,
        pane_id: &str,
        shell_pid: u32,
        screen: &dyn ScreenProvider,
    ) -> Option<AgentObservation> {
        let found = self.find_agent(shell_pid);
        let state = self.panes.entry(pane_id.to_string()).or_default();

        let Some((agent_proc, manifest_idx, match_rule)) = found else {
            *state = PaneDetectorState::default();
            return None;
        };

        let now = (self.clock)();
        let manifest = &self.manifests[manifest_idx];

        if state.agent_pid != Some(agent_proc.pid) {
            state.agent_pid = Some(agent_proc.pid);
            state.reported = None;
            state.last_screen_lines = None;
            state.last_change_ms = None;
            state.pending = None;
            state.mark_seen_suppressed_screen = None;
        }
        state.match_rule = match_rule.to_string();

        let raw_lines = screen.visible_lines(pane_id, manifest.max_lines.max(20));
        let lines = ScreenText::tail(&raw_lines, manifest.max_lines);

        let screen_changed = match &state.last_screen_lines {
            None => {
                state.last_change_ms = Some(now);
                true
            }
            Some(prev) if prev != &lines => {
                state.last_change_ms = Some(now);
                true
            }
            Some(_) => false,
        };
        state.last_screen_lines = Some(lines.clone());
        if screen_changed {
            state.mark_seen_suppressed_screen = None;
        }

        let matched = manifest.first_match(&lines).and_then(|(pattern, _)| {
            if pattern.state == AgentState::Done
                && state.mark_seen_suppressed_screen.as_ref() == Some(&lines)
            {
                None
            } else {
                Some(pattern)
            }
        });

        let (candidate_state, candidate_reason) = if let Some(pattern) = matched {
            (pattern.state, pattern.reason_label().to_string())
        } else if state.mark_seen_suppressed_screen.as_ref() == Some(&lines) {
            (AgentState::Idle, "seen".to_string())
        } else {
            let last_change = state.last_change_ms.unwrap_or(now);
            if now.saturating_sub(last_change) < WORKING_CHANGE_WINDOW_MS {
                (AgentState::Working, "screen changing".to_string())
            } else {
                (
                    AgentState::Idle,
                    "default_known_agent_idle_fallback".to_string(),
                )
            }
        };

        // First observation for this agent PID reports immediately.
        let Some(current) = state.reported.clone() else {
            push_transition(
                &mut state.transitions,
                now,
                AgentState::Unknown,
                candidate_state,
                &candidate_reason,
            );
            let obs = AgentObservation {
                kind_id: manifest.manifest.id.clone(),
                display_name: manifest.manifest.display_name.clone(),
                pid: agent_proc.pid,
                command_line: agent_proc.command_line,
                state: candidate_state,
                reason: candidate_reason,
                since_epoch_ms: now,
            };
            state.reported = Some(obs.clone());
            return Some(obs);
        };

        // Sticky `done`: remains `done` until screen changes or `mark_seen` is called.
        if current.state == AgentState::Done && !screen_changed {
            return Some(current);
        }

        // `blocked` reports immediately (no hysteresis delay).
        if candidate_state == AgentState::Blocked {
            state.pending = None;
            let since = if current.state == AgentState::Blocked {
                current.since_epoch_ms
            } else {
                push_transition(
                    &mut state.transitions,
                    now,
                    current.state,
                    AgentState::Blocked,
                    &candidate_reason,
                );
                now
            };
            let obs = AgentObservation {
                kind_id: manifest.manifest.id.clone(),
                display_name: manifest.manifest.display_name.clone(),
                pid: agent_proc.pid,
                command_line: agent_proc.command_line,
                state: AgentState::Blocked,
                reason: candidate_reason,
                since_epoch_ms: since,
            };
            state.reported = Some(obs.clone());
            return Some(obs);
        }

        // Unchanged state: clear pending and refresh reason.
        if candidate_state == current.state {
            state.pending = None;
            let obs = AgentObservation {
                reason: candidate_reason,
                command_line: agent_proc.command_line,
                ..current
            };
            state.reported = Some(obs.clone());
            return Some(obs);
        }

        // Hysteresis for non-blocked transitions: require 2 consecutive observations >= 1 s apart.
        match &state.pending {
            Some(pending)
                if pending.state == candidate_state
                    && now.saturating_sub(pending.first_seen_ms) >= HYSTERESIS_MIN_ELAPSED_MS =>
            {
                let new_reason = candidate_reason;
                push_transition(
                    &mut state.transitions,
                    now,
                    current.state,
                    candidate_state,
                    &new_reason,
                );
                state.pending = None;
                let obs = AgentObservation {
                    kind_id: manifest.manifest.id.clone(),
                    display_name: manifest.manifest.display_name.clone(),
                    pid: agent_proc.pid,
                    command_line: agent_proc.command_line,
                    state: candidate_state,
                    reason: new_reason,
                    since_epoch_ms: now,
                };
                state.reported = Some(obs.clone());
                Some(obs)
            }
            Some(pending) if pending.state == candidate_state => Some(current),
            _ => {
                state.pending = Some(PendingCandidate {
                    state: candidate_state,
                    first_seen_ms: now,
                });
                Some(current)
            }
        }
    }

    /// Marks a focused pane as seen, clearing sticky `done` -> `idle` ("seen").
    pub fn mark_seen(&mut self, pane_id: &str) -> Option<AgentObservation> {
        let now = (self.clock)();
        let state = self.panes.get_mut(pane_id)?;
        let current = state.reported.clone()?;
        if current.state != AgentState::Done {
            return Some(current);
        }
        state.mark_seen_suppressed_screen = state.last_screen_lines.clone();
        state.pending = None;
        push_transition(
            &mut state.transitions,
            now,
            AgentState::Done,
            AgentState::Idle,
            "seen",
        );
        let updated = AgentObservation {
            state: AgentState::Idle,
            reason: "seen".to_string(),
            since_epoch_ms: now,
            ..current
        };
        state.reported = Some(updated.clone());
        Some(updated)
    }

    /// Removes cached state when a pane closes.
    pub fn forget_pane(&mut self, pane_id: &str) {
        self.panes.remove(pane_id);
    }

    /// Explains the most recent observation for `pane_id`.
    pub fn explain_pane(&self, pane_id: &str) -> Option<AgentExplanation> {
        let state = self.panes.get(pane_id)?;
        let obs = state.reported.as_ref()?;
        let compiled = self
            .manifests
            .iter()
            .find(|m| m.manifest.id == obs.kind_id)?;
        let lines = state.last_screen_lines.as_deref().unwrap_or(&[]);

        let mut rules = Vec::with_capacity(compiled.patterns.len());
        let mut any_matched = false;
        for pattern in &compiled.patterns {
            let window = ScreenText::tail(lines, pattern.raw.lines);
            let joined = window.join("\n");
            let excerpt = pattern
                .regex
                .find(&joined)
                .map(|m| m.as_str().chars().take(120).collect::<String>());
            let matched = excerpt.is_some();
            if matched {
                any_matched = true;
            }
            rules.push(AgentRuleEvaluation {
                state: pattern.raw.state,
                regex: pattern.raw.regex.clone(),
                note: pattern.raw.note.clone(),
                matched,
                excerpt,
            });
        }

        Some(AgentExplanation {
            kind_id: obs.kind_id.clone(),
            display_name: obs.display_name.clone(),
            pid: obs.pid,
            command_line: obs.command_line.clone(),
            match_rule: state.match_rule.clone(),
            state: obs.state,
            reason: obs.reason.clone(),
            rules,
            fallback_reason: if any_matched {
                None
            } else {
                Some(obs.reason.clone())
            },
            transitions: state.transitions.clone(),
        })
    }

    /// Picks the best matching agent descendant of `shell_pid`. `"env"` matches outrank all
    /// others (non-wrapper, then shallowest, then lowest pid, since children inherit the hint).
    /// Otherwise prefers non-wrapper processes over `cmd.exe`/`pwsh.exe` shims, then deepest.
    fn find_agent(&self, shell_pid: u32) -> Option<(ProcessInfoRecord, usize, &'static str)> {
        let descendants = self.process_tree.descendants_with_depth(shell_pid);
        let mut best: Option<(ProcessInfoRecord, usize, &'static str, bool, usize)> = None;
        // Higher tuple wins; env matches always beat non-env matches.
        let rank = |rule: &str, non_wrapper: bool, depth: usize, pid: u32| {
            if rule == "env" {
                (1u8, non_wrapper, std::cmp::Reverse(depth), std::cmp::Reverse(pid))
            } else {
                (0u8, non_wrapper, std::cmp::Reverse(usize::MAX - depth), std::cmp::Reverse(0))
            }
        };

        for (depth, proc) in descendants {
            if let Some((compiled, rule)) = match_process_to_manifest(&proc, &self.manifests) {
                let manifest_idx = self
                    .manifests
                    .iter()
                    .position(|m| m.manifest.id == compiled.manifest.id)
                    .unwrap_or(0);
                let is_non_wrapper = !is_shell_wrapper_name(&proc.name);

                let replace = match &best {
                    None => true,
                    Some((best_proc, _, best_rule, best_non_wrapper, best_depth)) => {
                        rank(rule, is_non_wrapper, depth, proc.pid)
                            > rank(best_rule, *best_non_wrapper, *best_depth, best_proc.pid)
                    }
                };
                if replace {
                    best = Some((proc, manifest_idx, rule, is_non_wrapper, depth));
                }
            }
        }

        best.map(|(proc, idx, rule, _, _)| (proc, idx, rule))
    }
}

fn push_transition(
    log: &mut Vec<AgentTransitionRecord>,
    timestamp_ms: u64,
    from: AgentState,
    to: AgentState,
    reason: &str,
) {
    if log.len() >= MAX_TRANSITION_LOG {
        log.remove(0);
    }
    log.push(AgentTransitionRecord {
        timestamp_ms,
        from,
        to,
        reason: reason.to_string(),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::manifest::compiled_bundled_manifests;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Mutex;

    struct StaticTree(Vec<ProcessInfoRecord>);
    impl ProcessTreeProvider for StaticTree {
        fn snapshot(&self) -> Vec<ProcessInfoRecord> {
            self.0.clone()
        }
        fn is_alive(&self, pid: u32) -> bool {
            self.0.iter().any(|p| p.pid == pid)
        }
    }

    struct DynamicScreen(Mutex<Vec<String>>);
    impl ScreenProvider for DynamicScreen {
        fn visible_lines(&self, _pane_id: &str, _last: usize) -> Vec<String> {
            self.0.lock().unwrap().clone()
        }
    }

    #[test]
    fn detector_hysteresis_immediate_blocked_and_sticky_done_mark_seen() {
        let now = Arc::new(AtomicU64::new(10_000));
        let clock_ref = Arc::clone(&now);
        let tree = Arc::new(StaticTree(vec![
            ProcessInfoRecord {
                pid: 1,
                ppid: 0,
                name: "pwsh.exe".to_string(),
                command_line: "pwsh.exe".to_string(),
                start_time_ms: 1,
                env_agent_hint: None,
            },
            ProcessInfoRecord {
                pid: 42,
                ppid: 1,
                name: "claude.exe".to_string(),
                command_line: "claude.exe".to_string(),
                start_time_ms: 2,
                env_agent_hint: None,
            },
        ]));
        let screen = DynamicScreen(Mutex::new(vec!["Thinking through plan...".to_string()]));

        let mut detector = AgentDetector::new(
            compiled_bundled_manifests(),
            tree,
            Arc::new(move || clock_ref.load(Ordering::SeqCst)),
        );

        // Initial observation -> Working immediately.
        let obs1 = detector.observe("p1", 1, &screen).expect("claude detected");
        assert_eq!(obs1.kind_id, "claude");
        assert_eq!(obs1.state, AgentState::Working);

        // Permission prompt -> Blocked immediately (zero hysteresis delay).
        *screen.0.lock().unwrap() = vec!["Allow edit to main.rs? (y/n)".to_string()];
        now.store(10_200, Ordering::SeqCst);
        let obs2 = detector.observe("p1", 1, &screen).unwrap();
        assert_eq!(obs2.state, AgentState::Blocked);

        // Completion -> transitions after hysteresis (>= 1s held).
        *screen.0.lock().unwrap() = vec!["Task complete".to_string()];
        now.store(10_500, Ordering::SeqCst);
        let obs3 = detector.observe("p1", 1, &screen).unwrap();
        assert_eq!(obs3.state, AgentState::Blocked, "first tick held by hysteresis");

        now.store(11_600, Ordering::SeqCst);
        let obs4 = detector.observe("p1", 1, &screen).unwrap();
        assert_eq!(obs4.state, AgentState::Done);

        // Sticky done stays Done until mark_seen.
        now.store(20_000, Ordering::SeqCst);
        let obs5 = detector.observe("p1", 1, &screen).unwrap();
        assert_eq!(obs5.state, AgentState::Done);

        let seen = detector.mark_seen("p1").unwrap();
        assert_eq!(seen.state, AgentState::Idle);
        assert_eq!(seen.reason, "seen");

        // Subsequent unchanged observation stays Idle ("seen").
        now.store(21_000, Ordering::SeqCst);
        let obs6 = detector.observe("p1", 1, &screen).unwrap();
        assert_eq!(obs6.state, AgentState::Idle);
        assert_eq!(obs6.reason, "seen");

        let explanation = detector.explain_pane("p1").expect("explanation available");
        assert_eq!(explanation.kind_id, "claude");
        assert!(!explanation.transitions.is_empty());
    }

    #[test]
    fn find_agent_env_hint_prefers_shallowest_non_wrapper() {
        let rec = |pid: u32, ppid: u32, name: &str| ProcessInfoRecord {
            pid,
            ppid,
            name: name.to_string(),
            command_line: name.to_string(),
            start_time_ms: pid as u64,
            env_agent_hint: Some("claude".to_string()),
        };
        let tree = Arc::new(StaticTree(vec![
            rec(10, 1, "cmd.exe"),
            rec(20, 10, "node.exe"),
            rec(30, 20, "esbuild.exe"),
        ]));
        let detector = AgentDetector::new(
            compiled_bundled_manifests(),
            tree,
            Arc::new(|| 0u64),
        );
        let (proc, _, rule) = detector.find_agent(1).expect("env agent");
        assert_eq!(rule, "env");
        assert_eq!(proc.pid, 20);
    }
}
