//! New Worktree… and Remove Worktree… modals. Execution goes through `GitWorktrees` in the shell.

use chrono::NaiveDateTime;

use super::{Clock, ModalKey};
use crate::git::bootstrap::{BootstrapAction, BootstrapPlan, SkipReason};

/// Kind used in the suggested branch when no launch agent is chosen.
const NO_AGENT_KIND: &str = "shell";

/// `agent/<kind>-<yyyymmdd-hhmm>`.
pub fn suggested_branch(kind: &str, now: NaiveDateTime) -> String {
    format!("agent/{kind}-{}", now.format("%Y%m%d-%H%M"))
}

fn non_blank(s: &str) -> Option<String> {
    let t = s.trim();
    (!t.is_empty()).then(|| t.to_string())
}

// ------------------------------------------------------------------ New Worktree

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewWorktreeIntent {
    SelectRepo(usize),
    SetBranch(String),
    SetBase(String),
    SetLaunchAgent(Option<String>),
    ToggleBootstrap,
    TogglePreview,
    Submit,
    Cancel,
    Key(ModalKey),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewWorktreeRequest {
    pub repo: String,
    pub branch: String,
    /// `None` branches from the current HEAD.
    pub base: Option<String>,
    pub launch_agent: Option<String>,
    /// Run the `.atlasterm.yaml` bootstrap plan.
    pub bootstrap: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewWorktreeOutcome {
    None,
    Create(NewWorktreeRequest),
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewWorktreeModal {
    repos: Vec<String>,
    repo_index: usize,
    now: NaiveDateTime,
    branch: String,
    branch_edited: bool,
    base: String,
    launch_agent: Option<String>,
    plan: Option<BootstrapPlan>,
    bootstrap: bool,
    preview_expanded: bool,
}

impl NewWorktreeModal {
    pub fn new(repos: Vec<String>, launch_agent: Option<String>, clock: &dyn Clock) -> Self {
        let now = clock.now();
        let branch = suggested_branch(launch_agent.as_deref().unwrap_or(NO_AGENT_KIND), now);
        Self {
            repos,
            repo_index: 0,
            now,
            branch,
            branch_edited: false,
            base: String::new(),
            launch_agent,
            plan: None,
            bootstrap: false,
            preview_expanded: false,
        }
    }

    pub fn repos(&self) -> &[String] {
        &self.repos
    }

    pub fn repo(&self) -> Option<&str> {
        self.repos.get(self.repo_index).map(String::as_str)
    }

    pub fn branch(&self) -> &str {
        &self.branch
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn launch_agent(&self) -> Option<&str> {
        self.launch_agent.as_deref()
    }

    pub fn can_create(&self) -> bool {
        self.repo().is_some() && !self.branch.trim().is_empty()
    }

    /// Plan from `git/bootstrap.rs` for the selected repo (`None` without `.atlasterm.yaml`).
    /// A present plan turns the bootstrap checkbox on.
    pub fn set_bootstrap_plan(&mut self, plan: Option<BootstrapPlan>) {
        self.bootstrap = plan.is_some();
        self.plan = plan;
    }

    pub fn bootstrap_available(&self) -> bool {
        self.plan.is_some()
    }

    pub fn bootstrap_enabled(&self) -> bool {
        self.bootstrap && self.bootstrap_available()
    }

    pub fn preview_expanded(&self) -> bool {
        self.preview_expanded
    }

    /// One line per plan action, in plan order: `copy …`, `link …`, `setup …`, `skip …`.
    pub fn bootstrap_preview(&self) -> Vec<String> {
        let Some(plan) = &self.plan else {
            return Vec::new();
        };
        let rel = |p: &std::path::Path| {
            p.strip_prefix(&plan.repo_root)
                .unwrap_or(p)
                .display()
                .to_string()
        };
        plan.actions
            .iter()
            .map(|action| match action {
                BootstrapAction::Copy { src, .. } => format!("copy {}", rel(src)),
                BootstrapAction::Link { src, .. } => format!("link {}", rel(src)),
                BootstrapAction::Setup(cmd) => format!("setup {cmd}"),
                BootstrapAction::Skip { path, reason } => {
                    let why = match reason {
                        SkipReason::EscapesRepo => "outside the repo",
                        SkipReason::SourceMissing => "source missing",
                        SkipReason::DestinationExists => "destination exists",
                    };
                    format!("skip {path} ({why})")
                }
            })
            .collect()
    }

    fn resuggest(&mut self) {
        if !self.branch_edited {
            let kind = self.launch_agent.as_deref().unwrap_or(NO_AGENT_KIND);
            self.branch = suggested_branch(kind, self.now);
        }
    }

    pub fn handle(&mut self, intent: NewWorktreeIntent) -> NewWorktreeOutcome {
        match intent {
            NewWorktreeIntent::SelectRepo(i) => {
                if i < self.repos.len() && i != self.repo_index {
                    self.repo_index = i;
                    // The shell supplies the new repo's plan.
                    self.set_bootstrap_plan(None);
                }
                NewWorktreeOutcome::None
            }
            NewWorktreeIntent::SetBranch(branch) => {
                self.branch = branch;
                self.branch_edited = true;
                NewWorktreeOutcome::None
            }
            NewWorktreeIntent::SetBase(base) => {
                self.base = base;
                NewWorktreeOutcome::None
            }
            NewWorktreeIntent::SetLaunchAgent(agent) => {
                self.launch_agent = agent;
                self.resuggest();
                NewWorktreeOutcome::None
            }
            NewWorktreeIntent::ToggleBootstrap => {
                self.bootstrap = !self.bootstrap;
                NewWorktreeOutcome::None
            }
            NewWorktreeIntent::TogglePreview => {
                self.preview_expanded = !self.preview_expanded;
                NewWorktreeOutcome::None
            }
            NewWorktreeIntent::Submit | NewWorktreeIntent::Key(ModalKey::Enter) => {
                let Some(repo) = self.repo().filter(|_| self.can_create()) else {
                    return NewWorktreeOutcome::None;
                };
                NewWorktreeOutcome::Create(NewWorktreeRequest {
                    repo: repo.to_string(),
                    branch: self.branch.trim().to_string(),
                    base: non_blank(&self.base),
                    launch_agent: self.launch_agent.clone(),
                    bootstrap: self.bootstrap_enabled(),
                })
            }
            NewWorktreeIntent::Cancel | NewWorktreeIntent::Key(ModalKey::Escape) => {
                NewWorktreeOutcome::Cancel
            }
            NewWorktreeIntent::Key(_) => NewWorktreeOutcome::None,
        }
    }
}

// ------------------------------------------------------------------ Remove Worktree

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoveWorktreeIntent {
    ToggleForce,
    Submit,
    Cancel,
    Key(ModalKey),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoveWorktreeOutcome {
    None,
    Remove { path: String, force: bool },
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveWorktreeModal {
    path: String,
    dirty_count: usize,
    force: bool,
}

impl RemoveWorktreeModal {
    pub fn new(path: impl Into<String>, dirty_count: usize) -> Self {
        Self {
            path: path.into(),
            dirty_count,
            force: false,
        }
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn dirty_count(&self) -> usize {
        self.dirty_count
    }

    pub fn dirty_warning(&self) -> Option<String> {
        match self.dirty_count {
            0 => None,
            1 => Some("1 uncommitted change will be lost".to_string()),
            n => Some(format!("{n} uncommitted changes will be lost")),
        }
    }

    /// *Force (discard uncommitted changes)*.
    pub fn force(&self) -> bool {
        self.force
    }

    pub fn can_remove(&self) -> bool {
        self.dirty_count == 0 || self.force
    }

    pub fn handle(&mut self, intent: RemoveWorktreeIntent) -> RemoveWorktreeOutcome {
        match intent {
            RemoveWorktreeIntent::ToggleForce => {
                self.force = !self.force;
                RemoveWorktreeOutcome::None
            }
            RemoveWorktreeIntent::Submit | RemoveWorktreeIntent::Key(ModalKey::Enter) => {
                if self.can_remove() {
                    RemoveWorktreeOutcome::Remove {
                        path: self.path.clone(),
                        force: self.force,
                    }
                } else {
                    RemoveWorktreeOutcome::None
                }
            }
            RemoveWorktreeIntent::Cancel | RemoveWorktreeIntent::Key(ModalKey::Escape) => {
                RemoveWorktreeOutcome::Cancel
            }
            RemoveWorktreeIntent::Key(_) => RemoveWorktreeOutcome::None,
        }
    }
}
