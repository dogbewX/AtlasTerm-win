//! New Worktree… (`Ctrl+Alt+G`) and Remove Worktree… modals. Execution goes through
//! `GitWorktrees` / `worktree_service.rs`; these models only collect and validate input.

use chrono::NaiveDateTime;

use super::Clock;
use crate::git::bootstrap::{BootstrapAction, BootstrapPlan, SkipReason};
use crate::git::branch_slug;
use crate::ui_kit::{TextInputState, TextKey};

/// `agent/<kind>-<yyyymmdd-hhmm>`; `kind` falls back to `shell` without a launch agent.
pub fn suggested_branch(kind: Option<&str>, now: NaiveDateTime) -> String {
    let kind = kind
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .unwrap_or("shell");
    format!("agent/{kind}-{}", now.format("%Y%m%d-%H%M"))
}

/// One line of the collapsible bootstrap plan preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BootstrapPreviewLine {
    /// `copy`, `link`, `setup` or `skip`.
    pub verb: &'static str,
    pub detail: String,
}

fn rel_display(path: &std::path::Path, root: &std::path::Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('/', "\\")
}

/// Renders a `git::bootstrap::plan` as preview lines.
pub fn bootstrap_preview(plan: &BootstrapPlan) -> Vec<BootstrapPreviewLine> {
    plan.actions
        .iter()
        .map(|action| match action {
            BootstrapAction::Copy { src, .. } => BootstrapPreviewLine {
                verb: "copy",
                detail: rel_display(src, &plan.repo_root),
            },
            BootstrapAction::Link { src, .. } => BootstrapPreviewLine {
                verb: "link",
                detail: rel_display(src, &plan.repo_root),
            },
            BootstrapAction::Setup(command) => BootstrapPreviewLine {
                verb: "setup",
                detail: command.clone(),
            },
            BootstrapAction::Skip { path, reason } => BootstrapPreviewLine {
                verb: "skip",
                detail: format!(
                    "{path} ({})",
                    match reason {
                        SkipReason::EscapesRepo => "outside the repo",
                        SkipReason::SourceMissing => "missing",
                        SkipReason::DestinationExists => "already exists",
                    }
                ),
            },
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewWorktreeButton {
    Create,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewWorktreeRequest {
    pub repo_root: String,
    pub branch: String,
    pub base: Option<String>,
    pub launch_agent: Option<String>,
    pub bootstrap: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewWorktreeOutcome {
    Create(NewWorktreeRequest),
    Cancel,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewWorktreeModal {
    repos: Vec<String>,
    repo: usize,
    branch: TextInputState,
    branch_edited: bool,
    base: TextInputState,
    agent: Option<String>,
    now: NaiveDateTime,
    plan: Option<BootstrapPlan>,
    bootstrap: bool,
    plan_expanded: bool,
}

impl NewWorktreeModal {
    /// `repos` are candidate repo roots (the focused section's first); `base` is the default
    /// base branch (usually the repo's current branch).
    pub fn new(repos: Vec<String>, base: &str, clock: &dyn Clock) -> Self {
        let now = clock.now_local();
        Self {
            repos,
            repo: 0,
            branch: TextInputState::single_line(&suggested_branch(None, now)),
            branch_edited: false,
            base: TextInputState::single_line(base),
            agent: None,
            now,
            plan: None,
            bootstrap: false,
            plan_expanded: false,
        }
    }

    pub fn title(&self) -> &'static str {
        "New Worktree"
    }

    pub fn repos(&self) -> &[String] {
        &self.repos
    }

    pub fn repo_root(&self) -> Option<&str> {
        self.repos.get(self.repo).map(String::as_str)
    }

    /// Switching repos clears the bootstrap plan; the shell recomputes it for the new repo.
    pub fn select_repo(&mut self, index: usize) -> bool {
        if index >= self.repos.len() {
            return false;
        }
        if index != self.repo {
            self.repo = index;
            self.set_bootstrap_plan(None);
        }
        true
    }

    pub fn branch(&self) -> &str {
        self.branch.text()
    }

    pub fn branch_input_mut(&mut self) -> &mut TextInputState {
        self.branch_edited = true;
        &mut self.branch
    }

    /// Typing a branch stops auto-suggestion; clearing it resumes it.
    pub fn set_branch(&mut self, branch: &str) {
        self.branch.set_text(branch);
        self.branch_edited = !branch.trim().is_empty();
    }

    pub fn base(&self) -> &str {
        self.base.text()
    }

    pub fn base_input_mut(&mut self) -> &mut TextInputState {
        &mut self.base
    }

    pub fn set_base(&mut self, base: &str) {
        self.base.set_text(base);
    }

    pub fn launch_agent(&self) -> Option<&str> {
        self.agent.as_deref()
    }

    /// Re-suggests the branch for the new agent unless the user typed one.
    pub fn set_launch_agent(&mut self, agent: Option<&str>) {
        self.agent = agent.map(str::to_string);
        if !self.branch_edited {
            self.branch
                .set_text(&suggested_branch(self.agent.as_deref(), self.now));
        }
    }

    pub fn suggested_branch(&self) -> String {
        suggested_branch(self.agent.as_deref(), self.now)
    }

    /// The `.atlasterm.yaml` plan for the selected repo, or `None` when it has no config.
    /// Enables the bootstrap checkbox (checked by default) when present.
    pub fn set_bootstrap_plan(&mut self, plan: Option<BootstrapPlan>) {
        self.bootstrap = plan.is_some();
        self.plan = plan;
        self.plan_expanded = false;
    }

    pub fn bootstrap_available(&self) -> bool {
        self.plan.is_some()
    }

    pub fn bootstrap(&self) -> bool {
        self.bootstrap
    }

    pub fn set_bootstrap(&mut self, on: bool) {
        self.bootstrap = on && self.plan.is_some();
    }

    pub fn plan_expanded(&self) -> bool {
        self.plan_expanded
    }

    pub fn toggle_plan_expanded(&mut self) {
        self.plan_expanded = !self.plan_expanded;
    }

    /// Preview lines; empty without a plan.
    pub fn plan_preview(&self) -> Vec<BootstrapPreviewLine> {
        self.plan
            .as_ref()
            .map(bootstrap_preview)
            .unwrap_or_default()
    }

    pub fn can_create(&self) -> bool {
        let branch = self.branch.text().trim();
        self.repo_root().is_some() && !branch.is_empty() && !branch_slug(branch).is_empty()
    }

    pub fn submit(&self) -> Option<NewWorktreeOutcome> {
        if !self.can_create() {
            return None;
        }
        let base = self.base.text().trim();
        Some(NewWorktreeOutcome::Create(NewWorktreeRequest {
            repo_root: self.repo_root()?.to_string(),
            branch: self.branch.text().trim().to_string(),
            base: (!base.is_empty()).then(|| base.to_string()),
            launch_agent: self.agent.clone(),
            bootstrap: self.bootstrap,
        }))
    }

    pub fn click(&mut self, button: NewWorktreeButton) -> Option<NewWorktreeOutcome> {
        match button {
            NewWorktreeButton::Create => self.submit(),
            NewWorktreeButton::Cancel => Some(NewWorktreeOutcome::Cancel),
        }
    }

    /// Enter creates (when valid), Esc cancels.
    pub fn key(&mut self, key: TextKey) -> Option<NewWorktreeOutcome> {
        match key {
            TextKey::Enter => self.submit(),
            TextKey::Escape => Some(NewWorktreeOutcome::Cancel),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoveWorktreeButton {
    Remove,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoveWorktreeOutcome {
    Remove { path: String, force: bool },
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveWorktreeModal {
    path: String,
    branch: Option<String>,
    dirty_count: u32,
    is_main: bool,
    force: bool,
}

impl RemoveWorktreeModal {
    /// `dirty_count` comes from `GitWorktrees::status`; `is_main` from the worktree list.
    pub fn new(path: &str, branch: Option<&str>, dirty_count: u32, is_main: bool) -> Self {
        Self {
            path: path.to_string(),
            branch: branch.map(str::to_string),
            dirty_count,
            is_main,
            force: false,
        }
    }

    pub fn title(&self) -> &'static str {
        "Remove Worktree"
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn branch(&self) -> Option<&str> {
        self.branch.as_deref()
    }

    pub fn dirty_count(&self) -> u32 {
        self.dirty_count
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty_count > 0
    }

    /// `3 uncommitted changes will be lost.`; `None` for a clean tree.
    pub fn dirty_warning(&self) -> Option<String> {
        match self.dirty_count {
            0 => None,
            1 => Some("1 uncommitted change will be lost.".to_string()),
            n => Some(format!("{n} uncommitted changes will be lost.")),
        }
    }

    pub fn force(&self) -> bool {
        self.force
    }

    /// *Force (discard uncommitted changes)*.
    pub fn set_force(&mut self, force: bool) {
        self.force = force;
    }

    /// The main worktree is never removable; a dirty tree needs Force.
    pub fn can_remove(&self) -> bool {
        !self.is_main && (!self.is_dirty() || self.force)
    }

    pub fn submit(&self) -> Option<RemoveWorktreeOutcome> {
        self.can_remove().then(|| RemoveWorktreeOutcome::Remove {
            path: self.path.clone(),
            force: self.force,
        })
    }

    pub fn click(&mut self, button: RemoveWorktreeButton) -> Option<RemoveWorktreeOutcome> {
        match button {
            RemoveWorktreeButton::Remove => self.submit(),
            RemoveWorktreeButton::Cancel => Some(RemoveWorktreeOutcome::Cancel),
        }
    }

    /// Enter removes (when allowed), Esc cancels.
    pub fn key(&mut self, key: TextKey) -> Option<RemoveWorktreeOutcome> {
        match key {
            TextKey::Enter => self.submit(),
            TextKey::Escape => Some(RemoveWorktreeOutcome::Cancel),
            _ => None,
        }
    }
}
