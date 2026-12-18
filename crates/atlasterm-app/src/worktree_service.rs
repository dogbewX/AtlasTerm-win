//! Managed git worktree orchestration shared by the native shell actions (`worktree_commands.rs`)
//! and the `worktree.*` RPC adapter (`api_host.rs`).
//!
//! Every git call goes through an injected [`CommandRunner`] and every filesystem change
//! through an injected [`BootstrapFs`], so the whole flow runs headlessly in tests.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use atlasterm_core::agents::{build_launch_command, AgentManifest, ShellQuotingStyle};
use atlasterm_core::api::WorktreeRuntimeError;
use atlasterm_core::git::{
    apply, load_config, normalize_path_display, path_leaf_name, paths_equal_ci, plan,
    sequence_commands, unlink_bootstrap_links, BootstrapConfig, BootstrapFs, BootstrapPlan,
    BootstrapReport, CommandRunner, GitStatus, GitWorktrees, WorktreeError, WorktreeInfo,
};
use atlasterm_core::session::{MutationOutcome, Session, WorktreeBootstrapState};
use atlasterm_core::terminal::ShellKind;
use serde::Serialize;

use crate::session_manager::{SessionManager, SessionStatePayload};

/// Delivers a command line to type into a freshly spawned pane: `(pane_id, command)`.
/// In the app it emits `"resume-pane-command"`.
pub type AutoCommandSink = Arc<dyn Fn(&str, &str) + Send + Sync>;

/// Closes the ConPTYs (and per-pane bookkeeping) of the given pane ids.
pub type PaneCloser = Arc<dyn Fn(&[String]) + Send + Sync>;

const REMOVE_ATTEMPTS: usize = 3;
const REMOVE_RETRY_DELAY: Duration = Duration::from_millis(300);

/// Merges a section's worktree `env` into a pane spawn request's env. Keys already present in
/// the request (such as `ATLASTERM_PANE` / `ATLASTERM_SOCKET`) win.
pub fn merge_worktree_env(
    section_env: &BTreeMap<String, String>,
    request_env: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut merged = section_env.clone();
    for (key, value) in request_env {
        merged.insert(key.clone(), value.clone());
    }
    merged
}

/// The worktree `env` of the section that owns `pane_id` (empty when none).
pub fn section_env_for_pane(session: &Session, pane_id: &str) -> BTreeMap<String, String> {
    session
        .workspace_for_pane(pane_id)
        .and_then(|w| w.worktree_bootstrap.as_ref())
        .map(|b| b.env.clone())
        .unwrap_or_default()
}

/// Stable, code-prefixed error string for the shell layer (`dirty: 3 uncommitted changes`).
pub fn worktree_error_string(err: &WorktreeRuntimeError) -> String {
    match err {
        WorktreeRuntimeError::Git(e) => match e {
            WorktreeError::DirtyWorktree { dirty_count } => {
                format!("dirty: {dirty_count} uncommitted changes")
            }
            WorktreeError::MainWorktree => format!("main_worktree: {e}"),
            WorktreeError::InvalidBranch => format!("invalid_branch: {e}"),
            WorktreeError::GitNotFound => format!("git_not_found: {e}"),
            WorktreeError::NotARepository => format!("not_a_repository: {e}"),
            WorktreeError::DestinationExists => format!("destination_exists: {e}"),
            WorktreeError::GitFailed { .. } => format!("git_failed: {e}"),
        },
        WorktreeRuntimeError::NotFound(m) => format!("not_found: {m}"),
        WorktreeRuntimeError::InvalidParams(m) => format!("invalid_params: {m}"),
        WorktreeRuntimeError::Conflict(m) => format!("conflict: {m}"),
    }
}

/// `worktree_create` input from the UI or RPC.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateWorktreeRequest {
    pub repo: String,
    pub branch: String,
    #[serde(default)]
    pub base: Option<String>,
    #[serde(default)]
    pub location: Option<String>,
    /// `None` bootstraps when a config exists.
    #[serde(default)]
    pub bootstrap: Option<bool>,
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub shell_id: Option<String>,
}

/// A worktree annotated with the id of the section rooted at it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeListEntry {
    #[serde(flatten)]
    pub info: WorktreeInfo,
    pub section_id: Option<String>,
}

/// Modal preview: where the worktree goes and what bootstrap would do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapPreview {
    pub destination: String,
    pub config: Option<BootstrapConfig>,
    pub plan: BootstrapPlan,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateWorktreeResponse {
    pub payload: SessionStatePayload,
    pub path: String,
    pub section_id: String,
    pub pane_id: String,
    pub report: Option<BootstrapReport>,
    /// The single auto-command sent to the new pane, if any.
    #[serde(skip)]
    pub auto_command: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenWorktreeResponse {
    pub payload: SessionStatePayload,
    pub path: String,
    pub section_id: String,
    pub pane_id: Option<String>,
    /// True when an existing section was focused instead of creating one.
    pub focused_existing: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoveWorktreeResponse {
    pub payload: SessionStatePayload,
    pub path: String,
    pub section_id: Option<String>,
    pub unlinked: Vec<String>,
}

/// Worktree list / create / open / remove over a `SessionManager`.
pub struct WorktreeService {
    runner: Arc<dyn CommandRunner>,
    fs: Arc<dyn BootstrapFs>,
    worktrees_base: PathBuf,
    auto_command: AutoCommandSink,
    pane_closer: PaneCloser,
    manifests: Vec<AgentManifest>,
    retry_delay: Duration,
    publish_hub_events: bool,
}

impl WorktreeService {
    pub fn new(
        runner: Arc<dyn CommandRunner>,
        fs: Arc<dyn BootstrapFs>,
        worktrees_base: impl Into<PathBuf>,
        auto_command: AutoCommandSink,
    ) -> Self {
        Self {
            runner,
            fs,
            worktrees_base: worktrees_base.into(),
            auto_command,
            pane_closer: Arc::new(|_: &[String]| {}),
            manifests: atlasterm_core::agents::bundled_manifests().unwrap_or_default(),
            retry_delay: REMOVE_RETRY_DELAY,
            publish_hub_events: true,
        }
    }

    /// Production wiring: `git.exe` from `PATH`, real NTFS fs, `%USERPROFILE%\.atlasterm\worktrees`.
    pub fn windows(auto_command: AutoCommandSink) -> Self {
        Self::new(
            Arc::new(atlasterm_win::git_runner::WindowsGitRunner::new()),
            Arc::new(atlasterm_win::worktree_fs::WindowsBootstrapFs::new()),
            atlasterm_win::default_worktrees_dir(),
            auto_command,
        )
    }

    pub fn with_pane_closer(mut self, closer: PaneCloser) -> Self {
        self.pane_closer = closer;
        self
    }

    pub fn with_manifests(mut self, manifests: Vec<AgentManifest>) -> Self {
        self.manifests = manifests;
        self
    }

    pub fn with_retry_delay(mut self, delay: Duration) -> Self {
        self.retry_delay = delay;
        self
    }

    /// Skips `ApiEventHub` publishing (the RPC router publishes session diffs itself).
    pub fn without_hub_events(mut self) -> Self {
        self.publish_hub_events = false;
        self
    }

    pub fn worktrees_base(&self) -> &Path {
        &self.worktrees_base
    }

    fn git(&self) -> GitWorktrees<Arc<dyn CommandRunner>> {
        GitWorktrees::new(Arc::clone(&self.runner))
    }

    fn mutate<F>(&self, sessions: &SessionManager, f: F) -> SessionStatePayload
    where
        F: FnOnce(&mut atlasterm_core::session::SessionModel) -> MutationOutcome,
    {
        if self.publish_hub_events {
            sessions.mutate(f)
        } else {
            sessions.mutate_without_events(f).0
        }
    }

    /// Git status of `path`; `None` when it is not a repository (or git is unavailable).
    pub fn status(&self, path: &str) -> Option<GitStatus> {
        self.git().status(normalize_path_display(path)).ok()
    }

    /// Worktrees of `repo`, each annotated with the section rooted at it.
    pub fn list(
        &self,
        sessions: &SessionManager,
        repo: &str,
    ) -> Result<Vec<WorktreeListEntry>, WorktreeRuntimeError> {
        let repo = normalize_path_display(repo);
        let infos = self.git().list(&repo)?;
        let session = sessions.snapshot().session;
        Ok(infos
            .into_iter()
            .map(|info| {
                let section_id = session
                    .workspaces
                    .iter()
                    .find(|w| paths_equal_ci(&w.root, &info.path))
                    .map(|w| w.id.clone());
                WorktreeListEntry { info, section_id }
            })
            .collect())
    }

    fn config_root(&self, repo: &str) -> PathBuf {
        self.git()
            .repo_root(repo)
            .unwrap_or_else(|| PathBuf::from(repo))
    }

    fn destination(&self, repo: &str, branch: &str, location: Option<&str>) -> PathBuf {
        match location.map(str::trim).filter(|l| !l.is_empty()) {
            Some(loc) => PathBuf::from(normalize_path_display(loc)),
            None => self
                .git()
                .default_destination(repo, branch, &self.worktrees_base),
        }
    }

    /// Destination, config and plan for the New Worktree modal preview.
    pub fn bootstrap_preview(
        &self,
        repo_root: &str,
        branch: &str,
        location: Option<&str>,
    ) -> Result<BootstrapPreview, WorktreeRuntimeError> {
        let repo = normalize_path_display(repo_root);
        let root = self.config_root(&repo);
        let destination = self.destination(&repo, branch, location);
        let config = load_config(&root, self.fs.as_ref())
            .map_err(|e| WorktreeRuntimeError::Conflict(e.to_string()))?;
        let plan = match &config {
            Some(cfg) => plan(&root, &destination, cfg, self.fs.as_ref()),
            None => BootstrapPlan {
                repo_root: root.clone(),
                worktree_root: destination.clone(),
                actions: Vec::new(),
            },
        };
        Ok(BootstrapPreview {
            destination: destination.to_string_lossy().into_owned(),
            config,
            plan,
        })
    }

    fn shell_style(&self, sessions: &SessionManager, shell_id: Option<&str>) -> ShellQuotingStyle {
        let shells = sessions.available_shells();
        let kind = shell_id
            .and_then(|id| shells.iter().find(|s| s.id == id))
            .or_else(|| shells.iter().find(|s| s.is_default))
            .or_else(|| shells.first())
            .map(|s| s.kind)
            .unwrap_or(ShellKind::WindowsPowerShell);
        ShellQuotingStyle::from(kind)
    }

    fn find_manifest(&self, agent: &str) -> Option<&AgentManifest> {
        let agent = agent.trim();
        self.manifests.iter().find(|m| {
            m.id.eq_ignore_ascii_case(agent) || m.display_name.eq_ignore_ascii_case(agent)
        })
    }

    /// Creates the worktree, bootstraps it, opens a section with one pane and queues the
    /// setup/agent auto-command.
    pub fn create(
        &self,
        sessions: &SessionManager,
        request: CreateWorktreeRequest,
    ) -> Result<CreateWorktreeResponse, WorktreeRuntimeError> {
        let repo = normalize_path_display(request.repo.trim());
        if repo.is_empty() {
            return Err(WorktreeRuntimeError::InvalidParams(
                "Missing required 'repo' parameter".into(),
            ));
        }
        let branch = request.branch.trim().to_string();
        if branch.is_empty() {
            return Err(WorktreeRuntimeError::Git(WorktreeError::InvalidBranch));
        }
        let agent = request
            .agent
            .as_deref()
            .map(str::trim)
            .filter(|a| !a.is_empty() && !a.eq_ignore_ascii_case("none"));
        let manifest = match agent {
            Some(a) => Some(self.find_manifest(a).cloned().ok_or_else(|| {
                WorktreeRuntimeError::InvalidParams(format!("unknown agent '{a}'"))
            })?),
            None => None,
        };

        // Load the config before touching git so a broken file never leaves a half-made tree.
        let config_root = self.config_root(&repo);
        let config = if request.bootstrap == Some(false) {
            None
        } else {
            load_config(&config_root, self.fs.as_ref())
                .map_err(|e| WorktreeRuntimeError::Conflict(e.to_string()))?
        };

        let location = request
            .location
            .as_deref()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(PathBuf::from);
        let dest = self.git().create(
            &repo,
            &branch,
            request.base.as_deref(),
            location.as_deref(),
            &self.worktrees_base,
        )?;
        let path = dest.to_string_lossy().into_owned();

        let report = config.as_ref().map(|cfg| {
            let planned = plan(&config_root, &dest, cfg, self.fs.as_ref());
            apply(&planned, self.fs.as_ref())
        });
        let bootstrap_state = match (&config, &report) {
            (Some(cfg), Some(rep)) => Some(WorktreeBootstrapState {
                env: cfg.env.clone(),
                setup: rep.setup.clone(),
                copied: rep.copied.len() as u32,
                linked: rep.linked.iter().map(|l| l.path.clone()).collect(),
                skipped: rep.skipped.len() as u32,
                config_source: Some(normalize_path_display(&cfg.source.to_string_lossy())),
            }),
            _ => None,
        };

        let spec = sessions.resolve_shell_spec(request.shell_id.as_deref(), None);
        let section_name = branch.clone();
        let path_for_section = path.clone();
        let payload = self.mutate(sessions, move |m| {
            let created = m.create_section(&section_name, Some(&path_for_section));
            let Some(section_id) = created.created_id else {
                return created;
            };
            let tab = m.add_tab(Some(&section_id), None, spec);
            m.set_section_worktree_bootstrap(&section_id, bootstrap_state);
            MutationOutcome {
                created_id: Some(section_id),
                secondary_id: tab.secondary_id,
                closed_pane_ids: Vec::new(),
                changed: true,
            }
        });
        let section_id = payload.created_id.clone().ok_or_else(|| {
            WorktreeRuntimeError::Conflict("failed to create the worktree section".into())
        })?;
        let pane_id = payload.secondary_id.clone().ok_or_else(|| {
            WorktreeRuntimeError::Conflict("failed to open a pane in the worktree section".into())
        })?;

        let style = self.shell_style(sessions, request.shell_id.as_deref());
        let setup = report
            .as_ref()
            .and_then(|r| r.setup.clone())
            .unwrap_or_default();
        let launch = manifest
            .as_ref()
            .map(|m| build_launch_command(m, style))
            .unwrap_or_default();
        let command = sequence_commands(style, &[&setup, &launch]);
        let auto_command = (!command.is_empty()).then(|| {
            (self.auto_command)(&pane_id, &command);
            command
        });

        Ok(CreateWorktreeResponse {
            payload,
            path,
            section_id,
            pane_id,
            report,
            auto_command,
        })
    }

    /// Focuses the section rooted at `path`, or opens a new one with a single pane. `path` must
    /// be a git work tree. Records the repo config's `env`/`setup` without running bootstrap.
    pub fn open(
        &self,
        sessions: &SessionManager,
        path: &str,
        label: Option<&str>,
    ) -> Result<OpenWorktreeResponse, WorktreeRuntimeError> {
        let path = normalize_path_display(path.trim());
        if path.is_empty() {
            return Err(WorktreeRuntimeError::InvalidParams(
                "Missing required 'path' parameter".into(),
            ));
        }
        let Some(root) = self.git().repo_root(&path) else {
            return Err(WorktreeRuntimeError::NotFound(format!(
                "not a git work tree: {path}"
            )));
        };

        let session = sessions.snapshot().session;
        if let Some(existing) = session
            .workspaces
            .iter()
            .find(|w| paths_equal_ci(&w.root, &path))
        {
            let section_id = existing.id.clone();
            let pane_id = existing
                .selected_tab_id
                .as_deref()
                .and_then(|tid| existing.tabs.iter().find(|t| t.id == tid))
                .or_else(|| existing.tabs.first())
                .and_then(|t| {
                    t.focused_pane_id
                        .clone()
                        .or_else(|| t.layout.panes().first().map(|p| p.id.clone()))
                });
            let id = section_id.clone();
            let payload = self.mutate(sessions, move |m| MutationOutcome {
                changed: m.focus_section(&id),
                ..MutationOutcome::default()
            });
            return Ok(OpenWorktreeResponse {
                payload,
                path,
                section_id,
                pane_id,
                focused_existing: true,
            });
        }

        let bootstrap_state = load_config(&root, self.fs.as_ref())
            .ok()
            .flatten()
            .map(|cfg| WorktreeBootstrapState {
                env: cfg.env.clone(),
                setup: cfg
                    .setup
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
                config_source: Some(normalize_path_display(&cfg.source.to_string_lossy())),
                ..WorktreeBootstrapState::default()
            });
        let name = label
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .or_else(|| self.git().current_branch(&path))
            .unwrap_or_else(|| path_leaf_name(&path));
        let spec = sessions.resolve_shell_spec(None, None);
        let path_for_section = path.clone();
        let payload = self.mutate(sessions, move |m| {
            let created = m.create_section(&name, Some(&path_for_section));
            let Some(section_id) = created.created_id else {
                return created;
            };
            let tab = m.add_tab(Some(&section_id), None, spec);
            m.set_section_worktree_bootstrap(&section_id, bootstrap_state);
            MutationOutcome {
                created_id: Some(section_id),
                secondary_id: tab.secondary_id,
                closed_pane_ids: Vec::new(),
                changed: true,
            }
        });
        let section_id = payload.created_id.clone().ok_or_else(|| {
            WorktreeRuntimeError::Conflict("failed to create the worktree section".into())
        })?;
        let pane_id = payload.secondary_id.clone();
        Ok(OpenWorktreeResponse {
            payload,
            path,
            section_id,
            pane_id,
            focused_existing: false,
        })
    }

    /// Removes the worktree at `path_or_section` (a path, or the id of a section rooted at it).
    ///
    /// Order: dirty/main/last-section pre-checks, close ConPTYs, unlink bootstrap links,
    /// `git worktree remove [--force]` (retried), then drop the section. The branch is kept.
    pub fn remove(
        &self,
        sessions: &SessionManager,
        path_or_section: &str,
        force: bool,
    ) -> Result<RemoveWorktreeResponse, WorktreeRuntimeError> {
        let target = path_or_section.trim();
        if target.is_empty() {
            return Err(WorktreeRuntimeError::InvalidParams(
                "Missing required 'path' parameter".into(),
            ));
        }
        let session = sessions.snapshot().session;
        let path = session
            .workspaces
            .iter()
            .find(|w| w.id == target)
            .map(|w| w.root.clone())
            .unwrap_or_else(|| normalize_path_display(target));

        let matching: Vec<_> = session
            .workspaces
            .iter()
            .filter(|w| paths_equal_ci(&w.root, &path))
            .collect();
        let git = self.git();

        // 1. Pre-checks: nothing changes when any of these fail.
        match git.status(&path) {
            Ok(status) if status.dirty_count > 0 && !force => {
                return Err(WorktreeRuntimeError::Git(WorktreeError::DirtyWorktree {
                    dirty_count: status.dirty_count,
                }));
            }
            Ok(_) => {}
            Err(WorktreeError::GitNotFound) => {
                return Err(WorktreeRuntimeError::Git(WorktreeError::GitNotFound));
            }
            Err(WorktreeError::NotARepository) if !force && matching.is_empty() => {
                return Err(WorktreeRuntimeError::NotFound(format!(
                    "no worktree at {path}"
                )));
            }
            Err(e) if !force => return Err(WorktreeRuntimeError::Git(e)),
            Err(_) => {}
        }
        if let Ok(list) = git.list(&path) {
            if list
                .iter()
                .any(|w| w.is_main && paths_equal_ci(&w.path, &path))
            {
                return Err(WorktreeRuntimeError::Git(WorktreeError::MainWorktree));
            }
        }
        if !matching.is_empty() && matching.len() >= session.workspaces.len() {
            return Err(WorktreeRuntimeError::Conflict(
                "cannot remove the last section; open another section first".into(),
            ));
        }

        let section_ids: Vec<String> = matching.iter().map(|w| w.id.clone()).collect();
        let pane_ids: Vec<String> = matching
            .iter()
            .flat_map(|w| w.tabs.iter())
            .flat_map(|t| t.layout.panes().into_iter().map(|p| p.id.clone()))
            .collect();
        let mut link_entries: Vec<String> = matching
            .iter()
            .filter_map(|w| w.worktree_bootstrap.as_ref())
            .flat_map(|b| b.linked.iter().cloned())
            .collect();

        // 2. Windows locks a directory that is a process cwd: close the panes first.
        if !pane_ids.is_empty() {
            (self.pane_closer)(&pane_ids);
        }

        // 3. Unlink symlinks/junctions so `--force` never recurses into the main checkout.
        let path_buf = PathBuf::from(&path);
        if let Ok(Some(cfg)) = load_config(&path_buf, self.fs.as_ref()) {
            for entry in cfg.link {
                if !link_entries.contains(&entry) {
                    link_entries.push(entry);
                }
            }
        }
        let unlinked =
            unlink_bootstrap_links(&path_buf, &link_entries, self.fs.as_ref()).map_err(|e| {
                WorktreeRuntimeError::Conflict(format!("failed to unlink bootstrap links: {e}"))
            })?;

        // 4. `git worktree remove`, retried while Windows releases handles.
        let mut attempt = 0;
        loop {
            attempt += 1;
            match git.remove(&path, force) {
                Ok(()) => break,
                Err(WorktreeError::GitFailed { .. }) if attempt < REMOVE_ATTEMPTS => {
                    std::thread::sleep(self.retry_delay);
                }
                Err(e) => return Err(WorktreeRuntimeError::Git(e)),
            }
        }

        // 5. Drop the section(s).
        let ids = section_ids.clone();
        let payload = self.mutate(sessions, move |m| {
            let mut outcome = MutationOutcome::default();
            for id in &ids {
                let removed = m.remove_section(id, None);
                outcome.changed |= removed.changed;
                outcome.closed_pane_ids.extend(removed.closed_pane_ids);
            }
            outcome
        });
        if !payload.closed_pane_ids.is_empty() {
            (self.pane_closer)(&payload.closed_pane_ids);
        }
        Ok(RemoveWorktreeResponse {
            payload,
            path,
            section_id: section_ids.into_iter().next(),
            unlinked,
        })
    }

    /// Opens File Explorer at `path` after checking it is an existing directory.
    pub fn reveal(&self, path: &str) -> Result<(), WorktreeRuntimeError> {
        let path = normalize_path_display(path.trim());
        if path.is_empty() || !Path::new(&path).is_dir() {
            return Err(WorktreeRuntimeError::NotFound(format!(
                "folder not found: {path}"
            )));
        }
        std::process::Command::new("explorer.exe")
            .arg(&path)
            .spawn()
            .map(|_| ())
            .map_err(|e| WorktreeRuntimeError::Conflict(format!("failed to open Explorer: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlasterm_core::git::{CommandOutput, NoopGitProbe};
    use std::collections::BTreeSet;
    use std::sync::Mutex;

    const REPO: &str = r"C:\fake\repo";

    fn key(p: &Path) -> String {
        normalize_path_display(&p.to_string_lossy()).to_ascii_lowercase()
    }

    /// Answers git calls by subcommand and records every invocation.
    struct ScriptedGit {
        status: Mutex<String>,
        worktree_path: String,
        added: Mutex<bool>,
        calls: Mutex<Vec<Vec<String>>>,
    }

    impl ScriptedGit {
        fn new(worktree_path: &str) -> Self {
            Self {
                status: Mutex::new("# branch.head feature\n".into()),
                worktree_path: worktree_path.to_string(),
                added: Mutex::new(false),
                calls: Mutex::new(Vec::new()),
            }
        }

        fn ran(&self, prefix: &[&str]) -> bool {
            self.calls
                .lock()
                .unwrap()
                .iter()
                .any(|c| c.len() >= prefix.len() && c.iter().zip(prefix).all(|(a, b)| a == b))
        }
    }

    impl CommandRunner for ScriptedGit {
        fn run(&self, _cwd: &Path, args: &[&str]) -> std::io::Result<CommandOutput> {
            self.calls
                .lock()
                .unwrap()
                .push(args.iter().map(|s| s.to_string()).collect());
            Ok(match args {
                ["rev-parse", "--show-toplevel"] => CommandOutput::ok("C:/fake/repo\n"),
                ["rev-parse", "--verify", ..] => CommandOutput::failed(1, ""),
                ["check-ref-format", ..] => CommandOutput::ok("ok\n"),
                ["worktree", "list", "--porcelain"] => {
                    let mut out = String::from(
                        "worktree C:/fake/repo\nHEAD 1111111\nbranch refs/heads/main\n\n",
                    );
                    if *self.added.lock().unwrap() {
                        out.push_str(&format!(
                            "worktree {}\nHEAD 2222222\nbranch refs/heads/feature\n\n",
                            self.worktree_path.replace('\\', "/")
                        ));
                    }
                    CommandOutput::ok(out)
                }
                ["worktree", "add", ..] => {
                    *self.added.lock().unwrap() = true;
                    CommandOutput::ok("")
                }
                ["worktree", "remove", ..] => CommandOutput::ok(""),
                ["status", ..] => CommandOutput::ok(self.status.lock().unwrap().clone()),
                _ => CommandOutput::failed(128, "unscripted"),
            })
        }
    }

    /// In-memory filesystem holding the repo's config and `.env`.
    #[derive(Default)]
    struct FakeFs {
        files: Mutex<BTreeMap<String, String>>,
        dirs: Mutex<BTreeSet<String>>,
        copies: Mutex<Vec<(String, String)>>,
    }

    impl FakeFs {
        fn with_file(self, path: &str, content: &str) -> Self {
            self.files
                .lock()
                .unwrap()
                .insert(key(Path::new(path)), content.into());
            self
        }
    }

    impl BootstrapFs for FakeFs {
        fn exists(&self, path: &Path) -> bool {
            let k = key(path);
            k == key(Path::new(REPO))
                || self.files.lock().unwrap().contains_key(&k)
                || self.dirs.lock().unwrap().contains(&k)
        }
        fn is_dir(&self, path: &Path) -> bool {
            self.dirs.lock().unwrap().contains(&key(path))
        }
        fn canonicalize(&self, path: &Path) -> std::io::Result<PathBuf> {
            Ok(path.to_path_buf())
        }
        fn read_to_string(&self, path: &Path) -> std::io::Result<String> {
            self.files
                .lock()
                .unwrap()
                .get(&key(path))
                .cloned()
                .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))
        }
        fn create_dir_all(&self, path: &Path) -> std::io::Result<()> {
            self.dirs.lock().unwrap().insert(key(path));
            Ok(())
        }
        fn copy_file(&self, src: &Path, dst: &Path) -> std::io::Result<()> {
            self.copies.lock().unwrap().push((key(src), key(dst)));
            Ok(())
        }
        fn copy_dir_recursive(&self, src: &Path, dst: &Path) -> std::io::Result<()> {
            self.copy_file(src, dst)
        }
        fn symlink_dir(&self, _: &Path, _: &Path) -> std::io::Result<()> {
            Err(std::io::Error::other("unsupported"))
        }
        fn symlink_file(&self, _: &Path, _: &Path) -> std::io::Result<()> {
            Err(std::io::Error::other("unsupported"))
        }
        fn junction(&self, _: &Path, _: &Path) -> std::io::Result<()> {
            Ok(())
        }
        fn hard_link(&self, _: &Path, _: &Path) -> std::io::Result<()> {
            Ok(())
        }
        fn remove_link(&self, _: &Path) -> std::io::Result<()> {
            Ok(())
        }
        fn is_link(&self, _: &Path) -> bool {
            false
        }
    }

    type Sent = Arc<Mutex<Vec<(String, String)>>>;

    struct Harness {
        dir: PathBuf,
        base: PathBuf,
        sessions: SessionManager,
        git: Arc<ScriptedGit>,
        fs: Arc<FakeFs>,
        commands: Sent,
        closed: Arc<Mutex<Vec<String>>>,
        service: WorktreeService,
    }

    impl Harness {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "atlasterm-worktree-service-{}",
                uuid::Uuid::new_v4()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            let base = dir.join("worktrees");
            let dest = base.join("repo").join("agent-claude-1");
            let git = Arc::new(ScriptedGit::new(&dest.to_string_lossy()));
            let fs = Arc::new(
                FakeFs::default()
                    .with_file(
                        r"C:\fake\repo\.atlasterm.yaml",
                        "worktree:\n  copy: [\".env\"]\n  setup: \"yarn install\"\n  env:\n    FOO: \"bar\"\n",
                    )
                    .with_file(r"C:\fake\repo\.env", "SECRET=1\n"),
            );
            let commands: Sent = Arc::default();
            let sink = Arc::clone(&commands);
            let closed: Arc<Mutex<Vec<String>>> = Arc::default();
            let closed_sink = Arc::clone(&closed);
            let service = WorktreeService::new(
                Arc::clone(&git) as Arc<dyn CommandRunner>,
                Arc::clone(&fs) as Arc<dyn BootstrapFs>,
                base.clone(),
                Arc::new(move |pane: &str, cmd: &str| {
                    sink.lock()
                        .unwrap()
                        .push((pane.to_string(), cmd.to_string()));
                }),
            )
            .with_pane_closer(Arc::new(move |ids: &[String]| {
                closed_sink.lock().unwrap().extend(ids.iter().cloned());
            }))
            .with_retry_delay(Duration::from_millis(1));
            let sessions = SessionManager::in_dir(
                dir.clone(),
                dir.display().to_string(),
                Arc::new(NoopGitProbe),
                Vec::new(),
            );
            Self {
                dir,
                base,
                sessions,
                git,
                fs,
                commands,
                closed,
                service,
            }
        }

        fn create(&self) -> CreateWorktreeResponse {
            self.service
                .create(
                    &self.sessions,
                    CreateWorktreeRequest {
                        repo: REPO.into(),
                        branch: "agent/claude-1".into(),
                        agent: Some("claude".into()),
                        ..CreateWorktreeRequest::default()
                    },
                )
                .expect("create worktree")
        }
    }

    impl Drop for Harness {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn merge_worktree_env_applies_section_env_and_request_keys_win() {
        let section = BTreeMap::from([
            ("FOO".to_string(), "bar".to_string()),
            ("ATLASTERM_PANE".to_string(), "spoofed".to_string()),
        ]);
        let request = BTreeMap::from([("ATLASTERM_PANE".to_string(), "w1:p1".to_string())]);
        let merged = merge_worktree_env(&section, &request);
        assert_eq!(merged.get("FOO").map(String::as_str), Some("bar"));
        assert_eq!(
            merged.get("ATLASTERM_PANE").map(String::as_str),
            Some("w1:p1")
        );
    }

    #[test]
    fn worktree_section_env_for_pane_reads_owning_section() {
        let h = Harness::new();
        let res = h.create();
        let session = h.sessions.snapshot().session;
        let env = section_env_for_pane(&session, &res.pane_id);
        assert_eq!(env.get("FOO").map(String::as_str), Some("bar"));
        assert!(section_env_for_pane(&session, "missing").is_empty());
    }

    #[test]
    fn worktree_service_create_opens_section_stores_env_and_sends_one_auto_command() {
        let h = Harness::new();
        let before = h.sessions.snapshot().session.workspaces.len();
        let res = h.create();

        let expected_dest = h.base.join("repo").join("agent-claude-1");
        assert!(paths_equal_ci(&res.path, &expected_dest.to_string_lossy()));
        assert!(h.git.ran(&["worktree", "add", "-b", "agent/claude-1"]));
        assert_eq!(h.fs.copies.lock().unwrap().len(), 1);

        let session = h.sessions.snapshot().session;
        assert_eq!(session.workspaces.len(), before + 1);
        let ws = session
            .workspaces
            .iter()
            .find(|w| w.id == res.section_id)
            .expect("new section");
        assert!(paths_equal_ci(&ws.root, &res.path));
        assert_eq!(ws.name, "agent/claude-1");
        assert_eq!(ws.tabs.len(), 1);
        let panes = ws.tabs[0].layout.panes();
        assert_eq!(panes.len(), 1);
        assert_eq!(panes[0].id, res.pane_id);
        let state = ws.worktree_bootstrap.as_ref().expect("bootstrap state");
        assert_eq!(state.env.get("FOO").map(String::as_str), Some("bar"));
        assert_eq!(state.setup.as_deref(), Some("yarn install"));
        assert_eq!(state.copied, 1);

        let manifests = atlasterm_core::agents::bundled_manifests().unwrap();
        let claude = manifests.iter().find(|m| m.id == "claude").unwrap();
        let style = ShellQuotingStyle::PowerShell;
        let launch = build_launch_command(claude, style);
        let expected = sequence_commands(style, &["yarn install", &launch]);
        let sent = h.commands.lock().unwrap().clone();
        assert_eq!(sent, vec![(res.pane_id.clone(), expected)]);
    }

    #[test]
    fn worktree_service_remove_dirty_without_force_changes_nothing() {
        let h = Harness::new();
        let res = h.create();
        *h.git.status.lock().unwrap() = "# branch.head feature\n? new.txt\n1 .M N... a\n".into();
        let before = h.sessions.snapshot().session;

        let err = h
            .service
            .remove(&h.sessions, &res.path, false)
            .expect_err("dirty tree must be refused");
        assert_eq!(
            err,
            WorktreeRuntimeError::Git(WorktreeError::DirtyWorktree { dirty_count: 2 })
        );
        assert!(worktree_error_string(&err).starts_with("dirty: 2"));
        assert!(!h.git.ran(&["worktree", "remove"]));
        assert!(h.closed.lock().unwrap().is_empty());
        assert_eq!(h.sessions.snapshot().session, before);
    }

    #[test]
    fn worktree_service_remove_clean_tree_removes_section_and_keeps_branch() {
        let h = Harness::new();
        let res = h.create();

        let out = h
            .service
            .remove(&h.sessions, &res.section_id, false)
            .expect("clean remove");
        assert_eq!(out.section_id.as_deref(), Some(res.section_id.as_str()));
        assert!(h.git.ran(&["worktree", "remove"]));
        assert!(!h.git.ran(&["branch"]));
        let session = h.sessions.snapshot().session;
        assert!(session.workspaces.iter().all(|w| w.id != res.section_id));
        assert!(h.closed.lock().unwrap().contains(&res.pane_id));
    }

    #[test]
    fn worktree_service_remove_refuses_main_worktree() {
        let h = Harness::new();
        let err = h
            .service
            .remove(&h.sessions, REPO, false)
            .expect_err("main worktree");
        assert_eq!(err, WorktreeRuntimeError::Git(WorktreeError::MainWorktree));
        assert!(!h.git.ran(&["worktree", "remove"]));
    }
}
