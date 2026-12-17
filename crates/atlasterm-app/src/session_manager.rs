//! Application-owned session state, shell profile resolution, and debounced persistence.

use atlasterm_core::api::{diff_session_events, ApiEventHub};
use atlasterm_core::config::{resolve_default_folder, AppConfig};
use atlasterm_core::git::GitProbe;
use atlasterm_core::session::{
    build_sidebar_entries, MutationOutcome, PaneShellSpec, Session, SessionModel, SessionStore,
    SidebarEntry,
};
use atlasterm_core::terminal::ShellProfile;
use atlasterm_win::git_probe::WindowsGitProbe;
use atlasterm_win::shells::discover_shells;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tracing::warn;

use crate::api_host::UiEventSink;

const AUTOSAVE_DEBOUNCE: Duration = Duration::from_millis(400);
const FOLDER_RECONCILE_DEBOUNCE: Duration = Duration::from_secs(1);

/// Snapshot returned to the shell after every session query or mutation.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionStatePayload {
    pub session: Session,
    pub sidebar: Vec<SidebarEntry>,
    pub created_id: Option<String>,
    pub secondary_id: Option<String>,
    pub closed_pane_ids: Vec<String>,
}

pub struct SessionManager {
    model: Mutex<SessionModel>,
    store: SessionStore,
    shells: Mutex<Vec<ShellProfile>>,
    default_shell_id: Mutex<Option<String>>,
    started_fresh: bool,
    save_gen: Arc<AtomicU64>,
    reconcile_gen: Arc<AtomicU64>,
    event_hub: Mutex<Option<Arc<ApiEventHub>>>,
}

impl SessionManager {
    /// Loads `session.json` from the data dir. `default_folder` is the resolved folder from
    /// `config.json` (see [`resolve_startup_folder`]); it seeds a fresh session and is applied as
    /// the session default folder even when a saved session is restored.
    pub fn load_default(default_folder: String, default_shell_id: Option<String>) -> Self {
        let sm = Self::in_dir_with_default_shell(
            atlasterm_win::data_dir(),
            default_folder.clone(),
            Arc::new(WindowsGitProbe),
            discover_shells(),
            default_shell_id,
        );
        // Applied in memory only: persisting here would make the next launch look non-fresh.
        sm.model
            .lock()
            .expect("model mutex poisoned")
            .set_default_folder(&default_folder);
        sm
    }

    pub fn in_dir(
        data_dir: PathBuf,
        default_folder: String,
        git_probe: Arc<dyn GitProbe>,
        shells: Vec<ShellProfile>,
    ) -> Self {
        Self::in_dir_with_default_shell(data_dir, default_folder, git_probe, shells, None)
    }

    pub fn in_dir_with_default_shell(
        data_dir: PathBuf,
        default_folder: String,
        git_probe: Arc<dyn GitProbe>,
        shells: Vec<ShellProfile>,
        default_shell_id: Option<String>,
    ) -> Self {
        let store = SessionStore::in_data_dir(&data_dir);
        let default_spec = default_shell_spec_from(&apply_default_shell(
            shells.clone(),
            default_shell_id.as_deref(),
        ));

        let (model, started_fresh) = match store.load() {
            Ok(Some(saved)) if !saved.workspaces.is_empty() => {
                (SessionModel::from_session(saved, git_probe), false)
            }
            Ok(_) => (
                SessionModel::fresh(default_folder, default_spec, git_probe),
                true,
            ),
            Err(err) => {
                warn!(error = %err, "failed to load session.json; starting fresh");
                (
                    SessionModel::fresh(default_folder, default_spec, git_probe),
                    true,
                )
            }
        };

        Self {
            model: Mutex::new(model),
            store,
            shells: Mutex::new(shells),
            default_shell_id: Mutex::new(default_shell_id),
            started_fresh,
            save_gen: Arc::new(AtomicU64::new(0)),
            reconcile_gen: Arc::new(AtomicU64::new(0)),
            event_hub: Mutex::new(None),
        }
    }

    /// True when no saved session was restored and `SessionModel::fresh` built the session.
    pub fn started_fresh(&self) -> bool {
        self.started_fresh
    }

    /// Makes the discovered shell with `id` the default. `None` or an unknown id keeps the
    /// discovery order's default. Returns whether `id` names a discovered shell.
    pub fn set_default_shell_id(&self, id: Option<String>) -> bool {
        let matched = id.as_deref().is_some_and(|id| {
            self.shells
                .lock()
                .expect("shells mutex poisoned")
                .iter()
                .any(|s| s.id == id)
        });
        *self
            .default_shell_id
            .lock()
            .expect("default_shell_id mutex poisoned") = id;
        matched
    }

    fn current_default_shell_id(&self) -> Option<String> {
        self.default_shell_id
            .lock()
            .expect("default_shell_id mutex poisoned")
            .clone()
    }

    /// Sets the session-wide default folder used by new sections.
    pub fn set_default_folder(&self, folder: String) -> SessionStatePayload {
        self.mutate(|m| MutationOutcome {
            changed: m.set_default_folder(&folder),
            ..MutationOutcome::default()
        })
    }

    /// On a fresh session, points the session default, the first section root and the starter
    /// pane at `folder`. A restored session is left untouched.
    pub fn apply_first_launch_folder(&self, folder: String) -> SessionStatePayload {
        if !self.started_fresh {
            return self.snapshot();
        }
        self.mutate(|m| {
            let mut changed = m.set_default_folder(&folder);
            let first = m.session().workspaces.first().map(|ws| {
                (
                    ws.id.clone(),
                    ws.tabs
                        .first()
                        .and_then(|t| t.layout.first_pane())
                        .map(|p| p.id.clone()),
                )
            });
            if let Some((section_id, pane_id)) = first {
                changed |= m.set_section_default_folder(&section_id, &folder);
                if let Some(pane_id) = pane_id {
                    changed |= m.update_pane(&pane_id, None, Some(&folder), None);
                }
            }
            MutationOutcome {
                changed,
                ..MutationOutcome::default()
            }
        })
    }

    /// Debounces (1 s) a "group sessions by folder" pass and emits `session-updated` only when a
    /// tab moved.
    pub fn schedule_folder_reconcile(self: &Arc<Self>, ui: Arc<dyn UiEventSink>) {
        let gen = self.reconcile_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let sm = Arc::clone(self);
        handle.spawn(async move {
            tokio::time::sleep(FOLDER_RECONCILE_DEBOUNCE).await;
            if sm.reconcile_gen.load(Ordering::SeqCst) != gen {
                return;
            }
            if let Some(payload) = sm.reconcile_folders() {
                ui.emit_session_updated(&payload);
            }
        });
    }

    /// Runs one folder reconciliation pass; returns the payload only when a tab moved.
    pub fn reconcile_folders(&self) -> Option<SessionStatePayload> {
        let (payload, changed) = self.mutate_with_options(
            |m| MutationOutcome {
                changed: !m.reconcile_tabs_by_folder().is_empty(),
                ..MutationOutcome::default()
            },
            true,
            true,
        );
        changed.then_some(payload)
    }

    pub fn set_event_hub(&self, hub: Arc<ApiEventHub>) {
        *self.event_hub.lock().unwrap_or_else(|e| e.into_inner()) = Some(hub);
    }

    pub fn with_event_hub(self, hub: Arc<ApiEventHub>) -> Self {
        self.set_event_hub(hub);
        self
    }

    fn current_hub(&self) -> Option<Arc<ApiEventHub>> {
        self.event_hub
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn available_shells(&self) -> Vec<ShellProfile> {
        let shells = self.shells.lock().expect("shells mutex poisoned").clone();
        apply_default_shell(shells, self.current_default_shell_id().as_deref())
    }

    pub fn refresh_shells(&self) -> Vec<ShellProfile> {
        let discovered = discover_shells();
        *self.shells.lock().expect("shells mutex poisoned") = discovered;
        self.available_shells()
    }

    pub fn resolve_shell_spec(
        &self,
        shell_id: Option<&str>,
        custom_title: Option<String>,
    ) -> PaneShellSpec {
        let shells = self.available_shells();
        let chosen = shell_id
            .and_then(|id| shells.iter().find(|s| s.id == id))
            .or_else(|| shells.iter().find(|s| s.is_default))
            .or_else(|| shells.first());

        match chosen {
            Some(profile) => PaneShellSpec {
                shell: Some(profile.executable.clone()),
                args: profile.args.clone(),
                label: Some(profile.name.clone()),
                custom_title,
            },
            None => PaneShellSpec {
                custom_title,
                ..PaneShellSpec::default()
            },
        }
    }

    pub fn snapshot(&self) -> SessionStatePayload {
        let session = self.model.lock().expect("model mutex poisoned").snapshot();
        let sidebar = build_sidebar_entries(&session.workspaces);
        SessionStatePayload {
            session,
            sidebar,
            created_id: None,
            secondary_id: None,
            closed_pane_ids: Vec::new(),
        }
    }

    pub fn mutate<F>(&self, f: F) -> SessionStatePayload
    where
        F: FnOnce(&mut SessionModel) -> MutationOutcome,
    {
        self.mutate_with_options(f, true, true).0
    }

    /// Mutates persisted state without publishing to `ApiEventHub`.
    /// Used by `ApiHost` because `ApiRouter::mutate` publishes `diff_session_events` itself.
    pub fn mutate_without_events<F>(&self, f: F) -> (SessionStatePayload, bool)
    where
        F: FnOnce(&mut SessionModel) -> MutationOutcome,
    {
        self.mutate_with_options(f, true, false)
    }

    /// Mutates live ephemeral state (such as agent detection ticks) without triggering disk autosave.
    pub fn mutate_ephemeral<F>(&self, f: F) -> (SessionStatePayload, bool)
    where
        F: FnOnce(&mut SessionModel) -> MutationOutcome,
    {
        self.mutate_with_options(f, false, true)
    }

    fn mutate_with_options<F>(
        &self,
        f: F,
        persist: bool,
        publish_events: bool,
    ) -> (SessionStatePayload, bool)
    where
        F: FnOnce(&mut SessionModel) -> MutationOutcome,
    {
        let hub = if publish_events {
            self.current_hub()
        } else {
            None
        };
        let (before, outcome, session) = {
            let mut guard = self.model.lock().expect("model mutex poisoned");
            let before = hub.as_ref().map(|_| guard.snapshot());
            let outcome = f(&mut guard);
            let snapshot = guard.snapshot();
            (before, outcome, snapshot)
        };

        let changed = outcome.changed;
        if persist && changed {
            self.schedule_autosave();
        }
        if let (Some(hub), Some(before)) = (hub, before) {
            if changed {
                for ev in diff_session_events(&before, &session) {
                    hub.publish(ev);
                }
            }
        }

        let sidebar = build_sidebar_entries(&session.workspaces);
        (
            SessionStatePayload {
                session,
                sidebar,
                created_id: outcome.created_id,
                secondary_id: outcome.secondary_id,
                closed_pane_ids: outcome.closed_pane_ids,
            },
            changed,
        )
    }

    /// Immediately persists the current session snapshot to disk (used on app exit & tests).
    pub fn flush(&self) {
        let snapshot = self.model.lock().expect("model mutex poisoned").snapshot();
        if let Err(err) = self.store.save(&snapshot) {
            warn!(error = %err, "failed saving session.json");
        }
    }

    fn schedule_autosave(&self) {
        let gen = self.save_gen.fetch_add(1, Ordering::SeqCst) + 1;
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let store = self.store.clone();
            let snapshot = self.model.lock().expect("model mutex poisoned").snapshot();
            let save_gen = Arc::clone(&self.save_gen);
            handle.spawn(async move {
                tokio::time::sleep(AUTOSAVE_DEBOUNCE).await;
                if save_gen.load(Ordering::SeqCst) == gen {
                    let _ = tokio::task::spawn_blocking(move || {
                        if let Err(err) = store.save(&snapshot) {
                            warn!(error = %err, "debounced session save failed");
                        }
                    })
                    .await;
                }
            });
        } else {
            self.flush();
        }
    }
}

/// Resolves the startup default folder from `config.json` against `%USERPROFILE%`.
pub fn resolve_startup_folder(cfg: &AppConfig) -> String {
    resolve_default_folder(cfg, &atlasterm_win::default_cwd(), &|p: &Path| p.is_dir()).path
}

/// Marks the shell with `id` as the only default; `None` or an unknown id leaves `shells` as
/// discovered.
fn apply_default_shell(mut shells: Vec<ShellProfile>, id: Option<&str>) -> Vec<ShellProfile> {
    if let Some(id) = id {
        if shells.iter().any(|s| s.id == id) {
            for s in &mut shells {
                s.is_default = s.id == id;
            }
        }
    }
    shells
}

fn default_shell_spec_from(shells: &[ShellProfile]) -> PaneShellSpec {
    shells
        .iter()
        .find(|s| s.is_default)
        .or_else(|| shells.first())
        .map(|profile| PaneShellSpec {
            shell: Some(profile.executable.clone()),
            args: profile.args.clone(),
            label: Some(profile.name.clone()),
            custom_title: None,
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlasterm_core::git::NoopGitProbe;
    use atlasterm_core::terminal::ShellKind;

    #[test]
    fn session_manager_resolves_shell_profiles_and_persists_across_reloads() {
        let dir = std::env::temp_dir().join(format!("atlasterm-sm-test-{}", uuid::Uuid::new_v4()));
        let shells = vec![
            ShellProfile {
                id: "pwsh".to_string(),
                name: "PowerShell 7".to_string(),
                kind: ShellKind::PowerShell7,
                executable: "pwsh.exe".to_string(),
                args: vec!["-NoLogo".to_string()],
                is_default: true,
            },
            ShellProfile {
                id: "git-bash".to_string(),
                name: "Git Bash".to_string(),
                kind: ShellKind::GitBash,
                executable: r"C:\Program Files\Git\bin\bash.exe".to_string(),
                args: vec!["--login".to_string(), "-i".to_string()],
                is_default: false,
            },
        ];

        let sm = SessionManager::in_dir(
            dir.clone(),
            r"C:\Workspace".to_string(),
            Arc::new(NoopGitProbe),
            shells.clone(),
        );
        let bash_spec = sm.resolve_shell_spec(Some("git-bash"), Some("My Bash".to_string()));
        let added = sm.mutate(|m| m.add_tab(None, None, bash_spec));
        assert!(added.secondary_id.is_some());
        sm.flush();

        let reloaded = SessionManager::in_dir(
            dir.clone(),
            r"C:\Workspace".to_string(),
            Arc::new(NoopGitProbe),
            shells,
        );
        let snap = reloaded.snapshot();
        assert_eq!(snap.session.workspaces[0].tabs.len(), 2);
        let bash_pane = snap.session.workspaces[0].tabs[1]
            .layout
            .first_pane()
            .expect("bash pane");
        assert_eq!(bash_pane.shell_label.as_deref(), Some("Git Bash"));
        assert_eq!(bash_pane.custom_title.as_deref(), Some("My Bash"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn temp_dir() -> PathBuf {
        std::env::temp_dir().join(format!("atlasterm-sm-test-{}", uuid::Uuid::new_v4()))
    }

    fn two_shells() -> Vec<ShellProfile> {
        vec![
            ShellProfile {
                id: "pwsh".to_string(),
                name: "PowerShell 7".to_string(),
                kind: ShellKind::PowerShell7,
                executable: "pwsh.exe".to_string(),
                args: vec![],
                is_default: true,
            },
            ShellProfile {
                id: "git-bash".to_string(),
                name: "Git Bash".to_string(),
                kind: ShellKind::GitBash,
                executable: r"C:\Program Files\Git\bin\bash.exe".to_string(),
                args: vec!["--login".to_string(), "-i".to_string()],
                is_default: false,
            },
        ]
    }

    #[test]
    fn started_fresh_is_true_without_session_json_and_false_after_reload() {
        let dir = temp_dir();
        let sm = SessionManager::in_dir(
            dir.clone(),
            r"C:\Workspace".to_string(),
            Arc::new(NoopGitProbe),
            two_shells(),
        );
        assert!(sm.started_fresh());
        sm.flush();
        let reloaded = SessionManager::in_dir(
            dir.clone(),
            r"C:\Workspace".to_string(),
            Arc::new(NoopGitProbe),
            two_shells(),
        );
        assert!(!reloaded.started_fresh());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_first_launch_folder_updates_section_pane_and_session_default() {
        let dir = temp_dir();
        let sm = SessionManager::in_dir(
            dir.clone(),
            r"C:\Workspace".to_string(),
            Arc::new(NoopGitProbe),
            two_shells(),
        );
        let payload = sm.apply_first_launch_folder("C:\\Chosen".to_string());
        let ws = &payload.session.workspaces[0];
        assert_eq!(ws.root, "C:\\Chosen");
        let pane = ws.tabs[0].layout.first_pane().expect("starter pane");
        assert_eq!(pane.cwd, "C:\\Chosen");
        assert_eq!(
            payload.session.default_folder.as_deref(),
            Some("C:\\Chosen")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_default_shell_id_changes_resolved_shell_and_single_default() {
        let dir = temp_dir();
        let sm = SessionManager::in_dir(
            dir.clone(),
            r"C:\Workspace".to_string(),
            Arc::new(NoopGitProbe),
            two_shells(),
        );
        assert!(sm.set_default_shell_id(Some("git-bash".to_string())));
        let spec = sm.resolve_shell_spec(None, None);
        assert_eq!(spec.label.as_deref(), Some("Git Bash"));
        let shells = sm.available_shells();
        assert_eq!(shells.iter().filter(|s| s.is_default).count(), 1);
        assert!(shells.iter().any(|s| s.id == "git-bash" && s.is_default));

        assert!(!sm.set_default_shell_id(Some("unknown".to_string())));
        assert_eq!(
            sm.resolve_shell_spec(None, None).label.as_deref(),
            Some("PowerShell 7")
        );
        assert!(!sm.set_default_shell_id(None));
        assert_eq!(
            sm.resolve_shell_spec(None, None).label.as_deref(),
            Some("PowerShell 7")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
