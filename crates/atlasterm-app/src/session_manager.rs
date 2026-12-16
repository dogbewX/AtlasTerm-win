//! Application-owned session state, shell profile resolution, and debounced persistence.

use atlasterm_core::api::{diff_session_events, ApiEventHub};
use atlasterm_core::git::GitProbe;
use atlasterm_core::session::{
    build_sidebar_entries, MutationOutcome, PaneShellSpec, Session, SessionModel, SessionStore,
    SidebarEntry,
};
use atlasterm_core::terminal::ShellProfile;
use atlasterm_win::git_probe::WindowsGitProbe;
use atlasterm_win::shells::discover_shells;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tracing::warn;

const AUTOSAVE_DEBOUNCE: Duration = Duration::from_millis(400);

/// Snapshot returned to the frontend after every session query or mutation.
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
    save_gen: Arc<AtomicU64>,
    event_hub: Mutex<Option<Arc<ApiEventHub>>>,
}

impl SessionManager {
    pub fn load_default() -> Self {
        Self::in_dir(
            atlasterm_win::data_dir(),
            atlasterm_win::default_cwd().display().to_string(),
            Arc::new(WindowsGitProbe),
            discover_shells(),
        )
    }

    pub fn in_dir(
        data_dir: PathBuf,
        default_folder: String,
        git_probe: Arc<dyn GitProbe>,
        shells: Vec<ShellProfile>,
    ) -> Self {
        let store = SessionStore::in_data_dir(&data_dir);
        let default_spec = default_shell_spec_from(&shells);

        let model = match store.load() {
            Ok(Some(saved)) if !saved.workspaces.is_empty() => {
                SessionModel::from_session(saved, git_probe)
            }
            Ok(_) => SessionModel::fresh(default_folder, default_spec, git_probe),
            Err(err) => {
                warn!(error = %err, "failed to load session.json; starting fresh");
                SessionModel::fresh(default_folder, default_spec, git_probe)
            }
        };

        Self {
            model: Mutex::new(model),
            store,
            shells: Mutex::new(shells),
            save_gen: Arc::new(AtomicU64::new(0)),
            event_hub: Mutex::new(None),
        }
    }

    pub fn set_event_hub(&self, hub: Arc<ApiEventHub>) {
        *self
            .event_hub
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(hub);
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
        self.shells.lock().expect("shells mutex poisoned").clone()
    }

    pub fn refresh_shells(&self) -> Vec<ShellProfile> {
        let discovered = discover_shells();
        *self.shells.lock().expect("shells mutex poisoned") = discovered.clone();
        discovered
    }

    pub fn resolve_shell_spec(
        &self,
        shell_id: Option<&str>,
        custom_title: Option<String>,
    ) -> PaneShellSpec {
        let shells = self.shells.lock().expect("shells mutex poisoned");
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
        let dir = std::env::temp_dir().join(format!(
            "atlasterm-sm-test-{}",
            uuid::Uuid::new_v4()
        ));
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
}
