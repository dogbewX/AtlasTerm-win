//! Background AgentMonitor polling live ConPTY panes (headless vt100 + Toolhelp32/PEB),
//! syncing agent lifecycles into `SessionRegistry`, and executing whole-tree Stop Process.

use atlasterm_core::agents::{
    bundled_manifests, load_user_manifests, merge_manifests, split_command_tokens, AgentDetector,
    AgentExplanation, AgentManifest, AgentObservation, CompiledManifest, ManifestLoadError,
    ProcessInfoRecord, ProcessStop, ProcessTreeProvider, StopResult, StopSignal, StopTargets,
};
use atlasterm_core::registry::{
    unix_now_secs, SessionEndReason, SessionRegistry, SessionWorkspaceInfo,
};
use atlasterm_core::session::MutationOutcome;
use atlasterm_win::process_stop::WindowsProcessSignaler;
use atlasterm_win::process_tree::WindowsProcessTree;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::Emitter;
use tracing::warn;

use crate::pane_host::PaneRegistry;
use crate::session_manager::{SessionManager, SessionStatePayload};

const POLL_INTERVAL: Duration = Duration::from_millis(1_000);

fn epoch_ms_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Predicate returning `true` when screen-regex detection may override a pane's agent state.
/// Returns `false` while a directly reported state holds `ReportPrecedence`.
pub type DetectionGate = Arc<dyn Fn(&str) -> bool + Send + Sync>;

/// Result of `agents_reload_manifests`: the active manifest set plus per-file load errors.
#[derive(Debug, Clone, Serialize)]
pub struct ManifestReloadResult {
    pub manifests: Vec<AgentManifest>,
    pub errors: Vec<ManifestLoadError>,
}

/// Bundled manifests with user manifests from `dir` merged over them.
fn merged_manifests(dir: &Path) -> (Vec<AgentManifest>, Vec<ManifestLoadError>) {
    let bundled = bundled_manifests().expect("bundled manifests must be valid JSON");
    let (user, errors) = load_user_manifests(dir);
    (merge_manifests(bundled, user), errors)
}

fn compile_manifests(manifests: Vec<AgentManifest>) -> Vec<CompiledManifest> {
    manifests
        .into_iter()
        .filter_map(|m| {
            let id = m.id.clone();
            match CompiledManifest::compile(m) {
                Ok(c) => Some(c),
                Err(err) => {
                    warn!(manifest = %id, error = %err, "failed compiling agent manifest");
                    None
                }
            }
        })
        .collect()
}

pub struct AgentMonitorService {
    detector: Arc<Mutex<AgentDetector>>,
    tree: Arc<WindowsProcessTree>,
    panes: Arc<PaneRegistry>,
    sessions: Arc<SessionManager>,
    registry: Arc<SessionRegistry>,
    active_kinds: Arc<Mutex<HashMap<String, String>>>,
    seeded_kinds: Arc<Mutex<HashSet<String>>>,
    seeded_path: PathBuf,
    stopped: Arc<AtomicBool>,
    detection_gate: Mutex<Option<DetectionGate>>,
}

impl AgentMonitorService {
    pub fn new(
        panes: Arc<PaneRegistry>,
        sessions: Arc<SessionManager>,
        registry: Arc<SessionRegistry>,
    ) -> Self {
        let tree = Arc::new(WindowsProcessTree::new());
        let (merged, errors) = merged_manifests(&atlasterm_win::data_dir().join("agents"));
        for err in &errors {
            warn!(file = %err.file, error = %err.message, "skipping user agent manifest");
        }
        let manifests = compile_manifests(merged);
        let detector = AgentDetector::new(
            manifests,
            Arc::clone(&tree) as Arc<dyn ProcessTreeProvider>,
            Arc::new(epoch_ms_now),
        );
        let seeded_path = atlasterm_win::data_dir().join("seeded-agents.json");
        let seeded_kinds = load_seeded_kinds(&seeded_path);
        Self {
            detector: Arc::new(Mutex::new(detector)),
            tree,
            panes,
            sessions,
            registry,
            active_kinds: Arc::new(Mutex::new(HashMap::new())),
            seeded_kinds: Arc::new(Mutex::new(seeded_kinds)),
            seeded_path,
            stopped: Arc::new(AtomicBool::new(false)),
            detection_gate: Mutex::new(None),
        }
    }

    /// Registers a `ReportPrecedence` gate consulted by `poll_once` before applying detector state.
    pub fn set_detection_gate(&self, gate: DetectionGate) {
        *self
            .detection_gate
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(gate);
    }

    /// Returns `true` when screen-regex detection is allowed to update `pane_id`.
    pub fn is_detection_allowed(&self, pane_id: &str) -> bool {
        let gate = self
            .detection_gate
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        gate.is_none_or(|g| g(pane_id))
    }

    pub fn bundled_manifests(&self) -> Vec<AgentManifest> {
        self.detector
            .lock()
            .expect("detector mutex poisoned")
            .manifests()
            .iter()
            .map(|c| c.manifest.clone())
            .collect()
    }

    /// Re-reads user manifests from `dir`, merges them over the bundled set and swaps them into
    /// the detector.
    pub fn reload_manifests(&self, dir: &Path) -> ManifestReloadResult {
        let (merged, errors) = merged_manifests(dir);
        for err in &errors {
            warn!(file = %err.file, error = %err.message, "skipping user agent manifest");
        }
        let compiled = compile_manifests(merged);
        let manifests = compiled.iter().map(|c| c.manifest.clone()).collect();
        self.detector
            .lock()
            .expect("detector mutex poisoned")
            .set_manifests(compiled);
        ManifestReloadResult { manifests, errors }
    }

    /// Starts the 1-second background monitor emitting `"session-updated"` and `"registry-changed"`.
    pub fn start(self: &Arc<Self>, app_handle: tauri::AppHandle) {
        let service = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            let mut interval = tokio::time::interval(POLL_INTERVAL);
            while !service.stopped.load(Ordering::SeqCst) {
                interval.tick().await;
                if service.stopped.load(Ordering::SeqCst) {
                    break;
                }
                let svc = Arc::clone(&service);
                let tick = tokio::task::spawn_blocking(move || {
                    svc.registry.command_log().flush();
                    svc.poll_once()
                })
                .await
                .ok();
                if let Some((maybe_payload, registry_changed)) = tick {
                    if let Some(payload) = maybe_payload {
                        let _ = app_handle.emit("session-updated", payload);
                    }
                    if registry_changed {
                        let _ = app_handle.emit("registry-changed", ());
                    }
                }
            }
        });
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
    }

    pub fn poll_once(&self) -> (Option<SessionStatePayload>, bool) {
        let live = self.panes.live_panes();
        if live.is_empty() {
            return (None, false);
        }

        let mut entries = Vec::with_capacity(live.len());
        {
            let mut detector = self.detector.lock().expect("detector mutex poisoned");
            for (pane_id, shell_pid) in live {
                if self.is_detection_allowed(&pane_id) {
                    let obs = detector.observe(&pane_id, shell_pid, self.panes.as_ref());
                    entries.push((pane_id, true, obs));
                } else {
                    entries.push((pane_id, false, None));
                }
            }
        }

        self.apply_observations_with_flags(entries)
    }

    /// Applies detected observations while respecting `ReportPrecedence` and syncing `SessionRegistry`.
    pub fn apply_observations(
        &self,
        observations: Vec<(String, Option<AgentObservation>)>,
    ) -> (Option<SessionStatePayload>, bool) {
        let entries = observations
            .into_iter()
            .map(|(pane_id, obs)| {
                let allowed = self.is_detection_allowed(&pane_id);
                (pane_id, allowed, obs)
            })
            .collect();
        self.apply_observations_with_flags(entries)
    }

    fn apply_observations_with_flags(
        &self,
        observations: Vec<(String, bool, Option<AgentObservation>)>,
    ) -> (Option<SessionStatePayload>, bool) {
        if observations.is_empty() {
            return (None, false);
        }

        let (payload, changed) = self.sessions.mutate_ephemeral(|model| {
            let mut any_changed = false;
            for (pane_id, allowed, obs) in &observations {
                if !allowed {
                    continue;
                }
                if model.set_pane_agent(pane_id, obs.as_ref()) {
                    any_changed = true;
                }
            }
            MutationOutcome {
                changed: any_changed,
                ..MutationOutcome::default()
            }
        });

        let now = unix_now_secs();
        let manifests = self.bundled_manifests();
        let mut registry_changed = false;
        let mut active = self.active_kinds.lock().expect("active_kinds poisoned");

        for (pane_id, allowed, obs) in &observations {
            let effective: Option<(String, atlasterm_core::agents::AgentState, String)> = if *allowed
            {
                obs.as_ref()
                    .map(|o| (o.kind_id.clone(), o.state, o.command_line.clone()))
            } else {
                // Keep directly reported agent state synced without ending it prematurely.
                payload.session.find_pane(pane_id).and_then(|p| {
                    p.agent
                        .as_ref()
                        .map(|a| (a.kind_id.clone(), a.state, a.command_line.clone()))
                })
            };

            match effective {
                Some((kind_id, state, command_line)) => {
                    let prev_kind = active.get(pane_id).cloned();
                    let ws_opt = payload.session.workspace_for_pane(pane_id);
                    let pane_opt = payload.session.find_pane(pane_id);

                    if prev_kind.as_deref() != Some(kind_id.as_str()) {
                        let ws_info = SessionWorkspaceInfo {
                            name: ws_opt
                                .map(|w| w.name.clone())
                                .unwrap_or_else(|| "Workspace".into()),
                            root: ws_opt
                                .map(|w| w.root.clone())
                                .or_else(|| pane_opt.map(|p| p.cwd.clone()))
                                .unwrap_or_default(),
                            repo_root: ws_opt.and_then(|w| w.repo_root.clone()),
                            branch: ws_opt.and_then(|w| w.branch.clone()),
                        };
                        let cwd = pane_opt
                            .map(|p| p.cwd.clone())
                            .unwrap_or_else(|| ws_info.root.clone());
                        let launch_tokens = split_command_tokens(&command_line);
                        self.registry.agent_started(
                            pane_id,
                            Some(pane_id),
                            &kind_id,
                            &launch_tokens,
                            &ws_info,
                            &cwd,
                            now,
                        );
                        active.insert(pane_id.clone(), kind_id.clone());
                        registry_changed = true;

                        // Seed manifest / built-in saved commands once per agent kind.
                        let mut seeded = self.seeded_kinds.lock().expect("seeded poisoned");
                        let newly = self.registry.saved_commands().seed_if_needed(
                            &kind_id,
                            &manifests,
                            &mut seeded,
                        );
                        if !newly.is_empty() || seeded.contains(&kind_id) {
                            save_seeded_kinds(&self.seeded_path, &seeded);
                        }
                    }

                    let branch = ws_opt.and_then(|w| w.branch.clone());
                    self.registry.state_changed(pane_id, state, branch, now);
                }
                None => {
                    if *allowed && active.remove(pane_id).is_some() {
                        self.registry
                            .agent_ended(pane_id, SessionEndReason::Exited, now);
                        registry_changed = true;
                    }
                }
            }
        }

        (changed.then_some(payload), registry_changed || changed)
    }

    pub fn explain(&self, pane_id: &str) -> Option<AgentExplanation> {
        self.detector
            .lock()
            .expect("detector mutex poisoned")
            .explain_pane(pane_id)
    }

    pub fn mark_seen(&self, pane_id: &str) -> SessionStatePayload {
        let updated = self
            .detector
            .lock()
            .expect("detector mutex poisoned")
            .mark_seen(pane_id);

        let (payload, _) = self.sessions.mutate_ephemeral(|model| {
            let changed = if let Some(ref obs) = updated {
                model.set_pane_agent(pane_id, Some(obs))
            } else {
                false
            };
            MutationOutcome {
                changed,
                ..MutationOutcome::default()
            }
        });
        payload
    }

    pub fn forget_pane(&self, pane_id: &str, section_id: Option<&str>) {
        self.detector
            .lock()
            .expect("detector mutex poisoned")
            .forget_pane(pane_id);
        self.active_kinds
            .lock()
            .expect("active_kinds poisoned")
            .remove(pane_id);
        let now = unix_now_secs();
        self.registry
            .agent_ended(pane_id, SessionEndReason::PaneClosed, now);
        self.registry
            .shell_ended(pane_id, SessionEndReason::PaneClosed, now, section_id);
    }

    /// Computes live foreground process targets for Stop Process using a fresh snapshot.
    pub fn stop_targets(&self, pane_id: &str) -> Option<StopTargets> {
        let host = self.panes.get(pane_id).ok()?;
        let shell_pid = host.pid()?;
        let _ = self.tree.fresh_snapshot();
        ProcessStop::targets(shell_pid, std::process::id(), self.tree.as_ref())
    }

    /// Returns the foreground occupant's `ProcessInfoRecord` if running, otherwise the shell's.
    pub fn process_info(&self, pane_id: &str) -> Option<ProcessInfoRecord> {
        if let Some(targets) = self.stop_targets(pane_id) {
            return Some(targets.leader);
        }
        let shell_pid = self.panes.get(pane_id).ok()?.pid()?;
        self.tree
            .fresh_snapshot()
            .into_iter()
            .find(|p| p.pid == shell_pid)
    }

    /// Re-reads the process tree at send time and executes Interrupt / Terminate / Force Kill.
    pub fn stop_process(
        &self,
        pane_id: &str,
        signal: StopSignal,
    ) -> Result<StopResult, String> {
        let host = self.panes.get(pane_id).map_err(|e| e.to_string())?;
        let shell_pid = host
            .pid()
            .ok_or_else(|| "pane shell PID is unavailable".to_string())?;

        let _ = self.tree.fresh_snapshot();

        let panes_for_interrupt = Arc::clone(&self.panes);
        let signaler = WindowsProcessSignaler::new(Arc::new(move |pid_str| {
            let target_host = panes_for_interrupt
                .get(pid_str)
                .map_err(|e| e.to_string())?;
            target_host.write(b"\x03").map_err(|e| e.to_string())
        }));

        ProcessStop::execute(
            signal,
            pane_id,
            shell_pid,
            std::process::id(),
            self.tree.as_ref(),
            &signaler,
        )
        .ok_or_else(|| "Nothing running — the shell is at its prompt".to_string())
    }

    pub fn check_alive(&self, pids: &[u32]) -> Vec<u32> {
        pids.iter()
            .copied()
            .filter(|&pid| self.tree.is_alive(pid))
            .collect()
    }
}

fn load_seeded_kinds(path: &PathBuf) -> HashSet<String> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn save_seeded_kinds(path: &PathBuf, kinds: &HashSet<String>) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(kinds) {
        let _ = std::fs::write(path, json);
    }
}
