//! Background AgentMonitor polling live ConPTY panes (headless vt100 + Toolhelp32/PEB)
//! and whole-tree Stop Process execution.

use atlasterm_core::agents::{
    compiled_bundled_manifests, AgentDetector, AgentExplanation, AgentManifest, ProcessStop,
    ProcessTreeProvider, StopResult, StopSignal, StopTargets,
};
use atlasterm_core::session::MutationOutcome;
use atlasterm_win::process_stop::WindowsProcessSignaler;
use atlasterm_win::process_tree::WindowsProcessTree;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::Emitter;

use crate::pane_host::PaneRegistry;
use crate::session_manager::{SessionManager, SessionStatePayload};

const POLL_INTERVAL: Duration = Duration::from_millis(1_000);

fn epoch_ms_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub struct AgentMonitorService {
    detector: Arc<Mutex<AgentDetector>>,
    tree: Arc<WindowsProcessTree>,
    panes: Arc<PaneRegistry>,
    sessions: Arc<SessionManager>,
    stopped: Arc<AtomicBool>,
}

impl AgentMonitorService {
    pub fn new(panes: Arc<PaneRegistry>, sessions: Arc<SessionManager>) -> Self {
        let tree = Arc::new(WindowsProcessTree::new());
        let manifests = compiled_bundled_manifests();
        let detector = AgentDetector::new(
            manifests,
            Arc::clone(&tree) as Arc<dyn ProcessTreeProvider>,
            Arc::new(epoch_ms_now),
        );
        Self {
            detector: Arc::new(Mutex::new(detector)),
            tree,
            panes,
            sessions,
            stopped: Arc::new(AtomicBool::new(false)),
        }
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

    /// Starts the 1-second background monitor emitting `"session-updated"` when agent state changes.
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
                let maybe_payload = tokio::task::spawn_blocking(move || svc.poll_once())
                    .await
                    .ok()
                    .flatten();
                if let Some(payload) = maybe_payload {
                    let _ = app_handle.emit("session-updated", payload);
                }
            }
        });
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
    }

    pub fn poll_once(&self) -> Option<SessionStatePayload> {
        let live = self.panes.live_panes();
        if live.is_empty() {
            return None;
        }

        let mut observations = Vec::with_capacity(live.len());
        {
            let mut detector = self.detector.lock().expect("detector mutex poisoned");
            for (pane_id, shell_pid) in live {
                let obs = detector.observe(&pane_id, shell_pid, self.panes.as_ref());
                observations.push((pane_id, obs));
            }
        }

        let (payload, changed) = self.sessions.mutate_ephemeral(|model| {
            let mut any_changed = false;
            for (pane_id, obs) in &observations {
                if model.set_pane_agent(pane_id, obs.as_ref()) {
                    any_changed = true;
                }
            }
            MutationOutcome {
                changed: any_changed,
                ..MutationOutcome::default()
            }
        });

        if changed {
            Some(payload)
        } else {
            None
        }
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

    pub fn forget_pane(&self, pane_id: &str) {
        self.detector
            .lock()
            .expect("detector mutex poisoned")
            .forget_pane(pane_id);
    }

    /// Computes live foreground process targets for Stop Process using a fresh snapshot.
    pub fn stop_targets(&self, pane_id: &str) -> Option<StopTargets> {
        let host = self.panes.get(pane_id).ok()?;
        let shell_pid = host.pid()?;
        let _ = self.tree.fresh_snapshot();
        ProcessStop::targets(shell_pid, std::process::id(), self.tree.as_ref())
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

        // Re-read fresh snapshot right before signaling (Spec 30).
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
