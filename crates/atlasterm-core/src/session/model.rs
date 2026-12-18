//! Deterministic `SessionModel` state machine for sections, tabs, splits, and layout grids.

use std::collections::HashSet;
use std::sync::Arc;
use uuid::Uuid;

use crate::agents::{AgentObservation, AgentState};
use crate::git::{normalize_path_display, path_leaf_name, GitProbe, NoopGitProbe};
use crate::session::split_node::{Axis, Direction, GridCell, GridOrientation, SplitNode};
use crate::session::types::{
    AgentRecord, Pane, PaneShellSpec, Session, Tab, Workspace, WorktreeBootstrapState,
    CURRENT_SESSION_VERSION,
};

/// Result metadata returned by mutating intents when callers need newly created or closed IDs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MutationOutcome {
    pub created_id: Option<String>,
    pub secondary_id: Option<String>,
    pub closed_pane_ids: Vec<String>,
    pub changed: bool,
}

/// One tab relocated by [`SessionModel::reconcile_tabs_by_folder`] (section ids).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TabMove {
    pub tab_id: String,
    pub from: String,
    pub to: String,
}

/// Lowercased, backslash-normalized path used for whole-segment containment checks.
fn folder_key(path: &str) -> String {
    normalize_path_display(path).to_ascii_lowercase()
}

/// True when `path` equals `root` or lies under it on whole path segments.
fn path_is_within(path_key: &str, root_key: &str) -> bool {
    if root_key.is_empty() || path_key.is_empty() {
        return false;
    }
    if path_key == root_key {
        return true;
    }
    if root_key.ends_with('\\') {
        return path_key.starts_with(root_key);
    }
    path_key.len() > root_key.len()
        && path_key.starts_with(root_key)
        && path_key.as_bytes()[root_key.len()] == b'\\'
}

/// Pure, UI-agnostic session state machine shared across the desktop host and IPC router.
pub struct SessionModel {
    session: Session,
    git_probe: Arc<dyn GitProbe>,
}

fn clear_tab_numbers(tab: &mut Tab) {
    tab.number = None;
    tab.layout.for_each_pane_mut(&mut |p| p.number = None);
}

impl SessionModel {
    /// Creates a fresh session with one default section and one starter shell pane.
    pub fn fresh(
        default_folder: impl Into<String>,
        starter_shell: PaneShellSpec,
        git_probe: Arc<dyn GitProbe>,
    ) -> Self {
        let root = normalize_path_display(&default_folder.into());
        let root = if root.is_empty() {
            ".".to_string()
        } else {
            root
        };
        let git_info = git_probe.probe(&root);
        let section_id = Uuid::new_v4().to_string();
        let tab_id = Uuid::new_v4().to_string();
        let pane_id = Uuid::new_v4().to_string();
        let pane = Pane::new(pane_id.clone(), root.clone(), starter_shell);

        let tab = Tab {
            id: tab_id.clone(),
            title: None,
            layout: SplitNode::pane(pane),
            focused_pane_id: Some(pane_id),
            zoomed_pane_id: None,
            is_grid: false,
            grid_shape: None,
            grid_orientation: GridOrientation::Horizontal,
            number: None,
        };

        let workspace = Workspace {
            id: section_id.clone(),
            name: path_leaf_name(&root),
            root: root.clone(),
            repo_root: git_info.repo_root,
            is_worktree: git_info.is_worktree,
            branch: git_info.branch,
            tabs: vec![tab],
            selected_tab_id: Some(tab_id),
            collapsed_in_sidebar: false,
            pinned: true,
            logging_disabled: false,
            number: None,
            next_tab_number: None,
            next_pane_number: None,
            worktree_bootstrap: None,
        };

        let session = Session {
            version: CURRENT_SESSION_VERSION,
            workspaces: vec![workspace],
            focused_workspace_id: Some(section_id),
            sidebar_visible: true,
            inspector_visible: true,
            default_folder: Some(root),
            next_workspace_number: None,
        };

        let mut session = session;
        session.assign_missing_public_ids();
        Self { session, git_probe }
    }

    pub fn from_session(mut session: Session, git_probe: Arc<dyn GitProbe>) -> Self {
        session.version = CURRENT_SESSION_VERSION;
        for ws in &mut session.workspaces {
            ws.pinned = true;
            if ws.selected_tab_id.is_none()
                || !ws
                    .tabs
                    .iter()
                    .any(|t| Some(t.id.as_str()) == ws.selected_tab_id.as_deref())
            {
                ws.selected_tab_id = ws.tabs.first().map(|t| t.id.clone());
            }
        }
        if session.focused_workspace_id.is_none()
            || !session
                .workspaces
                .iter()
                .any(|w| Some(w.id.as_str()) == session.focused_workspace_id.as_deref())
        {
            session.focused_workspace_id = session.workspaces.first().map(|w| w.id.clone());
        }
        session.assign_missing_public_ids();
        Self { session, git_probe }
    }

    pub fn with_noop_probe(default_folder: impl Into<String>) -> Self {
        Self::fresh(
            default_folder,
            PaneShellSpec::default(),
            Arc::new(NoopGitProbe),
        )
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    pub fn snapshot(&self) -> Session {
        self.session.clone()
    }

    // -------------------------------------------------------------------------
    // Queries
    // -------------------------------------------------------------------------

    pub fn focused_section(&self) -> Option<&Workspace> {
        let id = self.session.focused_workspace_id.as_deref()?;
        self.session.workspaces.iter().find(|w| w.id == id)
    }

    pub fn selected_tab(&self) -> Option<&Tab> {
        let ws = self.focused_section()?;
        let tab_id = ws.selected_tab_id.as_deref()?;
        ws.tabs.iter().find(|t| t.id == tab_id)
    }

    pub fn focused_pane(&self) -> Option<&Pane> {
        let tab = self.selected_tab()?;
        tab.focused_pane_id
            .as_deref()
            .and_then(|id| tab.layout.find_pane(id))
            .or_else(|| tab.layout.first_pane())
    }

    pub fn pane(&self, pane_id: &str) -> Option<&Pane> {
        for ws in &self.session.workspaces {
            for tab in &ws.tabs {
                if let Some(p) = tab.layout.find_pane(pane_id) {
                    return Some(p);
                }
            }
        }
        None
    }

    pub fn all_panes(&self) -> Vec<&Pane> {
        let mut out = Vec::new();
        for ws in &self.session.workspaces {
            for tab in &ws.tabs {
                out.extend(tab.layout.panes());
            }
        }
        out
    }

    /// Panes in the same section not already placed inside `tab_id` (for empty slot "Open session").
    pub fn candidate_panes(&self, tab_id: &str) -> Vec<&Pane> {
        let Some(ws) = self
            .session
            .workspaces
            .iter()
            .find(|w| w.tabs.iter().any(|t| t.id == tab_id))
        else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for tab in &ws.tabs {
            if tab.id == tab_id {
                continue;
            }
            out.extend(tab.layout.panes());
        }
        out
    }

    // -------------------------------------------------------------------------
    // Sections (Workspaces)
    // -------------------------------------------------------------------------

    /// Creates a new named section with a default folder. Starts empty (no shell spawned).
    pub fn create_section(
        &mut self,
        name: &str,
        default_folder: Option<&str>,
    ) -> MutationOutcome {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return MutationOutcome::default();
        }
        let unique_name = self.dedupe_section_name(trimmed);
        let root = default_folder
            .map(normalize_path_display)
            .filter(|s| !s.is_empty())
            .or_else(|| self.session.default_folder.clone())
            .unwrap_or_else(|| ".".to_string());

        let git_info = self.git_probe.probe(&root);
        let id = Uuid::new_v4().to_string();
        let section = Workspace {
            id: id.clone(),
            name: unique_name,
            root,
            repo_root: git_info.repo_root,
            is_worktree: git_info.is_worktree,
            branch: git_info.branch,
            tabs: Vec::new(),
            selected_tab_id: None,
            collapsed_in_sidebar: false,
            pinned: true,
            logging_disabled: false,
            number: None,
            next_tab_number: None,
            next_pane_number: None,
            worktree_bootstrap: None,
        };
        self.session.workspaces.push(section);
        self.session.focused_workspace_id = Some(id.clone());
        self.session.assign_missing_public_ids();

        MutationOutcome {
            created_id: Some(id),
            secondary_id: None,
            closed_pane_ids: Vec::new(),
            changed: true,
        }
    }

    /// Sets the session-wide default folder used by new sections. Returns `true` if it changed.
    pub fn set_default_folder(&mut self, folder: &str) -> bool {
        let normalized = normalize_path_display(folder);
        if normalized.is_empty() || self.session.default_folder.as_deref() == Some(&normalized) {
            return false;
        }
        self.session.default_folder = Some(normalized);
        true
    }

    /// Moves every single-pane, non-grid tab into the existing section whose root contains the
    /// pane's cwd (longest root wins). Never creates or removes sections; idempotent.
    /// Selection follows a moved tab only if it was the selected tab of the focused section.
    pub fn reconcile_tabs_by_folder(&mut self) -> Vec<TabMove> {
        let mut planned: Vec<TabMove> = Vec::new();
        for ws in &self.session.workspaces {
            for tab in &ws.tabs {
                if tab.is_grid || tab.grid_shape.is_some() {
                    continue;
                }
                let panes = tab.layout.panes();
                if panes.len() != 1 {
                    continue;
                }
                let cwd_key = folder_key(&panes[0].cwd);
                let current_key = folder_key(&ws.root);
                if path_is_within(&cwd_key, &current_key) {
                    continue;
                }
                let best = self
                    .session
                    .workspaces
                    .iter()
                    .filter(|other| other.id != ws.id)
                    .map(|other| (other, folder_key(&other.root)))
                    .filter(|(_, root_key)| path_is_within(&cwd_key, root_key))
                    .max_by_key(|(_, root_key)| root_key.len());
                if let Some((target, _)) = best {
                    planned.push(TabMove {
                        tab_id: tab.id.clone(),
                        from: ws.id.clone(),
                        to: target.id.clone(),
                    });
                }
            }
        }

        let mut moved = Vec::new();
        for mv in planned {
            let prev_focused = self.session.focused_workspace_id.clone();
            let follows = prev_focused.as_deref() == Some(mv.from.as_str())
                && self
                    .session
                    .workspaces
                    .iter()
                    .find(|w| w.id == mv.from)
                    .and_then(|w| w.selected_tab_id.as_deref())
                    == Some(mv.tab_id.as_str());
            let prev_dst_selected = self
                .session
                .workspaces
                .iter()
                .find(|w| w.id == mv.to)
                .and_then(|w| w.selected_tab_id.clone());
            if !self.move_tab(&mv.tab_id, &mv.to) {
                continue;
            }
            if !follows {
                self.session.focused_workspace_id = prev_focused;
                if let Some(prev) = prev_dst_selected {
                    if let Some(dst) = self.session.workspaces.iter_mut().find(|w| w.id == mv.to) {
                        dst.selected_tab_id = Some(prev);
                    }
                }
            }
            moved.push(mv);
        }
        moved
    }

    pub fn set_section_logging_disabled(&mut self, section_id: &str, disabled: bool) -> bool {
        if let Some(ws) = self.session.workspaces.iter_mut().find(|w| w.id == section_id) {
            if ws.logging_disabled != disabled {
                ws.logging_disabled = disabled;
                return true;
            }
        }
        false
    }

    /// Records (or clears) the worktree bootstrap metadata for a section.
    /// Returns `true` only when the stored value changed.
    pub fn set_section_worktree_bootstrap(
        &mut self,
        section_id: &str,
        state: Option<WorktreeBootstrapState>,
    ) -> bool {
        let Some(ws) = self
            .session
            .workspaces
            .iter_mut()
            .find(|w| w.id == section_id)
        else {
            return false;
        };
        if ws.worktree_bootstrap == state {
            return false;
        }
        ws.worktree_bootstrap = state;
        true
    }

    pub fn rename_section(&mut self, section_id: &str, new_name: &str) -> bool {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return false;
        }
        let Some(ws) = self
            .session
            .workspaces
            .iter_mut()
            .find(|w| w.id == section_id)
        else {
            return false;
        };
        if ws.name == trimmed {
            return false;
        }
        ws.name = trimmed.to_string();
        true
    }

    pub fn set_section_default_folder(&mut self, section_id: &str, folder: &str) -> bool {
        let normalized = normalize_path_display(folder);
        if normalized.is_empty() {
            return false;
        }
        let git_info = self.git_probe.probe(&normalized);
        let Some(ws) = self
            .session
            .workspaces
            .iter_mut()
            .find(|w| w.id == section_id)
        else {
            return false;
        };
        ws.root = normalized;
        ws.repo_root = git_info.repo_root;
        ws.is_worktree = git_info.is_worktree;
        ws.branch = git_info.branch;
        true
    }

    /// Removes a section (refusing to delete the last remaining section).
    /// If `move_tabs_to` is provided and valid, moves all tabs there; otherwise closes its panes.
    pub fn remove_section(
        &mut self,
        section_id: &str,
        move_tabs_to: Option<&str>,
    ) -> MutationOutcome {
        if self.session.workspaces.len() <= 1 {
            return MutationOutcome::default();
        }
        let Some(idx) = self
            .session
            .workspaces
            .iter()
            .position(|w| w.id == section_id)
        else {
            return MutationOutcome::default();
        };

        let target_id = move_tabs_to.filter(|dst| {
            *dst != section_id && self.session.workspaces.iter().any(|w| w.id == *dst)
        });

        let removed = self.session.workspaces.remove(idx);
        let mut closed_pane_ids = Vec::new();

        if let Some(dst_id) = target_id {
            if let Some(dst) = self
                .session
                .workspaces
                .iter_mut()
                .find(|w| w.id == dst_id)
            {
                let first_moved = removed.tabs.first().map(|t| t.id.clone());
                let mut moved = removed.tabs;
                moved.iter_mut().for_each(clear_tab_numbers);
                dst.tabs.extend(moved);
                if dst.selected_tab_id.is_none() {
                    dst.selected_tab_id = first_moved;
                }
            }
        } else {
            for tab in &removed.tabs {
                closed_pane_ids.extend(tab.layout.panes().into_iter().map(|p| p.id.clone()));
            }
        }

        self.session.assign_missing_public_ids();

        if self.session.focused_workspace_id.as_deref() == Some(section_id) {
            let fallback_idx = idx.min(self.session.workspaces.len().saturating_sub(1));
            self.session.focused_workspace_id = self
                .session
                .workspaces
                .get(fallback_idx)
                .map(|w| w.id.clone());
        }

        MutationOutcome {
            created_id: None,
            secondary_id: None,
            closed_pane_ids,
            changed: true,
        }
    }

    pub fn focus_section(&mut self, section_id: &str) -> bool {
        if !self.session.workspaces.iter().any(|w| w.id == section_id) {
            return false;
        }
        self.session.focused_workspace_id = Some(section_id.to_string());
        true
    }

    pub fn focus_section_offset(&mut self, delta: isize) -> Option<String> {
        let len = self.session.workspaces.len();
        if len == 0 {
            return None;
        }
        let current = self
            .session
            .focused_workspace_id
            .as_deref()
            .and_then(|id| self.session.workspaces.iter().position(|w| w.id == id))
            .unwrap_or(0);
        let next = ((current as isize + delta).rem_euclid(len as isize)) as usize;
        let next_id = self.session.workspaces[next].id.clone();
        self.session.focused_workspace_id = Some(next_id.clone());
        Some(next_id)
    }

    pub fn set_section_collapsed(&mut self, section_id: &str, collapsed: bool) -> bool {
        let Some(ws) = self
            .session
            .workspaces
            .iter_mut()
            .find(|w| w.id == section_id)
        else {
            return false;
        };
        ws.collapsed_in_sidebar = collapsed;
        true
    }

    // -------------------------------------------------------------------------
    // Tabs
    // -------------------------------------------------------------------------

    pub fn add_tab(
        &mut self,
        section_id: Option<&str>,
        cwd: Option<&str>,
        shell_spec: PaneShellSpec,
    ) -> MutationOutcome {
        let target_section_id = section_id
            .map(str::to_string)
            .or_else(|| self.session.focused_workspace_id.clone())
            .or_else(|| self.session.workspaces.first().map(|w| w.id.clone()));

        let Some(ws_id) = target_section_id else {
            return MutationOutcome::default();
        };
        let Some(ws) = self.session.workspaces.iter_mut().find(|w| w.id == ws_id) else {
            return MutationOutcome::default();
        };

        let resolved_cwd = cwd
            .map(normalize_path_display)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| ws.root.clone());

        let tab_id = Uuid::new_v4().to_string();
        let pane_id = Uuid::new_v4().to_string();
        let pane = Pane::new(pane_id.clone(), resolved_cwd, shell_spec);

        let tab = Tab {
            id: tab_id.clone(),
            title: None,
            layout: SplitNode::pane(pane),
            focused_pane_id: Some(pane_id.clone()),
            zoomed_pane_id: None,
            is_grid: false,
            grid_shape: None,
            grid_orientation: GridOrientation::Horizontal,
            number: None,
        };

        ws.tabs.push(tab);
        ws.selected_tab_id = Some(tab_id.clone());
        self.session.focused_workspace_id = Some(ws_id);
        self.session.assign_missing_public_ids();

        MutationOutcome {
            created_id: Some(tab_id),
            secondary_id: Some(pane_id),
            closed_pane_ids: Vec::new(),
            changed: true,
        }
    }

    pub fn close_tab(&mut self, tab_id: &str) -> MutationOutcome {
        for ws in &mut self.session.workspaces {
            if let Some(idx) = ws.tabs.iter().position(|t| t.id == tab_id) {
                let removed = ws.tabs.remove(idx);
                let closed_pane_ids = removed
                    .layout
                    .panes()
                    .into_iter()
                    .map(|p| p.id.clone())
                    .collect();

                if ws.selected_tab_id.as_deref() == Some(tab_id) {
                    if ws.tabs.is_empty() {
                        ws.selected_tab_id = None;
                    } else {
                        let next_idx = idx.min(ws.tabs.len() - 1);
                        ws.selected_tab_id = Some(ws.tabs[next_idx].id.clone());
                    }
                }
                return MutationOutcome {
                    created_id: None,
                    secondary_id: None,
                    closed_pane_ids,
                    changed: true,
                };
            }
        }
        MutationOutcome::default()
    }

    pub fn select_tab(&mut self, tab_id: &str) -> bool {
        for ws in &mut self.session.workspaces {
            if ws.tabs.iter().any(|t| t.id == tab_id) {
                ws.selected_tab_id = Some(tab_id.to_string());
                self.session.focused_workspace_id = Some(ws.id.clone());
                return true;
            }
        }
        false
    }

    pub fn select_tab_offset(&mut self, delta: isize) -> Option<String> {
        let ws_id = self.session.focused_workspace_id.clone()?;
        let ws = self.session.workspaces.iter_mut().find(|w| w.id == ws_id)?;
        let len = ws.tabs.len();
        if len == 0 {
            return None;
        }
        let current = ws
            .selected_tab_id
            .as_deref()
            .and_then(|id| ws.tabs.iter().position(|t| t.id == id))
            .unwrap_or(0);
        let next = ((current as isize + delta).rem_euclid(len as isize)) as usize;
        let next_id = ws.tabs[next].id.clone();
        ws.selected_tab_id = Some(next_id.clone());
        Some(next_id)
    }

    pub fn select_tab_index(&mut self, index: usize) -> Option<String> {
        let ws_id = self.session.focused_workspace_id.clone()?;
        let ws = self.session.workspaces.iter_mut().find(|w| w.id == ws_id)?;
        let tab = ws.tabs.get(index)?;
        let tab_id = tab.id.clone();
        ws.selected_tab_id = Some(tab_id.clone());
        Some(tab_id)
    }

    pub fn rename_tab(&mut self, tab_id: &str, title: Option<&str>) -> bool {
        for ws in &mut self.session.workspaces {
            if let Some(tab) = ws.tabs.iter_mut().find(|t| t.id == tab_id) {
                tab.title = title
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                return true;
            }
        }
        false
    }

    /// Moves a tab (plain session or entire layout) to another section while keeping pane IDs intact.
    pub fn move_tab(&mut self, tab_id: &str, target_section_id: &str) -> bool {
        let Some(src_ws_idx) = self
            .session
            .workspaces
            .iter()
            .position(|w| w.tabs.iter().any(|t| t.id == tab_id))
        else {
            return false;
        };
        let Some(dst_ws_idx) = self
            .session
            .workspaces
            .iter()
            .position(|w| w.id == target_section_id)
        else {
            return false;
        };
        if src_ws_idx == dst_ws_idx {
            return false;
        }

        let tab_idx = self.session.workspaces[src_ws_idx]
            .tabs
            .iter()
            .position(|t| t.id == tab_id)
            .expect("tab must exist");
        let was_selected =
            self.session.workspaces[src_ws_idx].selected_tab_id.as_deref() == Some(tab_id);
        let tab = self.session.workspaces[src_ws_idx].tabs.remove(tab_idx);

        if was_selected {
            let src_ws = &mut self.session.workspaces[src_ws_idx];
            src_ws.selected_tab_id = if src_ws.tabs.is_empty() {
                None
            } else {
                Some(src_ws.tabs[tab_idx.min(src_ws.tabs.len() - 1)].id.clone())
            };
        }

        let mut tab = tab;
        clear_tab_numbers(&mut tab);
        let moved_id = tab.id.clone();
        let dst_ws = &mut self.session.workspaces[dst_ws_idx];
        dst_ws.tabs.push(tab);
        dst_ws.selected_tab_id = Some(moved_id);
        self.session.focused_workspace_id = Some(dst_ws.id.clone());
        self.session.assign_missing_public_ids();
        true
    }

    // -------------------------------------------------------------------------
    // Splits & Panes
    // -------------------------------------------------------------------------

    pub fn split_pane(
        &mut self,
        pane_id: &str,
        axis: Axis,
        shell_spec: PaneShellSpec,
    ) -> MutationOutcome {
        let Some((ws_idx, tab_idx)) = self.locate_pane(pane_id) else {
            return MutationOutcome::default();
        };

        let ws = &mut self.session.workspaces[ws_idx];
        let tab = &mut ws.tabs[tab_idx];
        let Some(source_pane) = tab.layout.find_pane(pane_id).cloned() else {
            return MutationOutcome::default();
        };

        let new_pane_id = Uuid::new_v4().to_string();
        let new_pane = Pane::new(new_pane_id.clone(), source_pane.cwd.clone(), shell_spec);

        if tab.grid_shape.is_some() {
            let mut cells = tab.layout.cells();
            let Some(empty_idx) = cells
                .iter()
                .position(|c| matches!(c, GridCell::Empty { .. }))
            else {
                return MutationOutcome::default();
            };
            cells[empty_idx] = GridCell::Pane(new_pane);
            tab.layout = SplitNode::grid(cells, tab.grid_orientation);
            tab.focused_pane_id = Some(new_pane_id.clone());
            tab.zoomed_pane_id = None;
        } else if tab.is_grid {
            let mut panes: Vec<Pane> = tab.layout.panes().into_iter().cloned().collect();
            if panes.len() >= 4 {
                return MutationOutcome::default();
            }
            panes.push(new_pane);
            let cells = panes.into_iter().map(GridCell::Pane).collect();
            tab.layout = SplitNode::grid(cells, tab.grid_orientation);
            tab.focused_pane_id = Some(new_pane_id.clone());
            tab.zoomed_pane_id = None;
        } else {
            let split = SplitNode::split(
                Uuid::new_v4().to_string(),
                axis,
                0.5,
                SplitNode::pane(source_pane),
                SplitNode::pane(new_pane),
            );
            tab.layout = tab.layout.replacing(pane_id, split);
            tab.focused_pane_id = Some(new_pane_id.clone());
            tab.zoomed_pane_id = None;
        }

        ws.selected_tab_id = Some(tab.id.clone());
        self.session.focused_workspace_id = Some(ws.id.clone());
        self.session.assign_missing_public_ids();

        MutationOutcome {
            created_id: Some(new_pane_id),
            secondary_id: None,
            closed_pane_ids: Vec::new(),
            changed: true,
        }
    }

    pub fn close_pane(&mut self, pane_id: &str) -> MutationOutcome {
        let Some((ws_idx, tab_idx)) = self.locate_pane(pane_id) else {
            return MutationOutcome::default();
        };

        let tab_id = self.session.workspaces[ws_idx].tabs[tab_idx].id.clone();
        let is_shaped = self.session.workspaces[ws_idx].tabs[tab_idx]
            .grid_shape
            .is_some();

        if is_shaped {
            // Spec 22: closing a pane in a shaped grid leaves an empty slot (no reflow).
            let tab = &mut self.session.workspaces[ws_idx].tabs[tab_idx];
            tab.layout = tab
                .layout
                .replacing_pane_with_empty(pane_id, Uuid::new_v4().to_string());
            if tab.zoomed_pane_id.as_deref() == Some(pane_id) {
                tab.zoomed_pane_id = None;
            }
            if tab.focused_pane_id.as_deref() == Some(pane_id) {
                tab.focused_pane_id = tab.layout.first_pane().map(|p| p.id.clone());
            }
            return MutationOutcome {
                created_id: None,
                secondary_id: None,
                closed_pane_ids: vec![pane_id.to_string()],
                changed: true,
            };
        }

        let is_unshaped_grid = self.session.workspaces[ws_idx].tabs[tab_idx].is_grid;
        let remaining = self.session.workspaces[ws_idx].tabs[tab_idx]
            .layout
            .removing_collapsing(pane_id);

        match remaining {
            None => self.close_tab(&tab_id),
            Some(new_layout) => {
                let tab = &mut self.session.workspaces[ws_idx].tabs[tab_idx];
                if is_unshaped_grid {
                    let panes: Vec<Pane> = new_layout.panes().into_iter().cloned().collect();
                    if panes.len() <= 1 {
                        tab.is_grid = false;
                        tab.layout = new_layout;
                    } else {
                        let cells = panes.into_iter().map(GridCell::Pane).collect();
                        tab.layout = SplitNode::grid(cells, tab.grid_orientation);
                    }
                } else {
                    tab.layout = new_layout;
                }
                if tab.zoomed_pane_id.as_deref() == Some(pane_id) {
                    tab.zoomed_pane_id = None;
                }
                if tab.focused_pane_id.as_deref() == Some(pane_id) {
                    tab.focused_pane_id = tab.layout.first_pane().map(|p| p.id.clone());
                }
                MutationOutcome {
                    created_id: None,
                    secondary_id: None,
                    closed_pane_ids: vec![pane_id.to_string()],
                    changed: true,
                }
            }
        }
    }

    pub fn focus_pane(&mut self, pane_id: &str) -> bool {
        let Some((ws_idx, tab_idx)) = self.locate_pane(pane_id) else {
            return false;
        };
        let ws = &mut self.session.workspaces[ws_idx];
        let tab = &mut ws.tabs[tab_idx];
        tab.focused_pane_id = Some(pane_id.to_string());
        ws.selected_tab_id = Some(tab.id.clone());
        self.session.focused_workspace_id = Some(ws.id.clone());
        true
    }

    pub fn focus_pane_direction(&mut self, direction: Direction) -> Option<String> {
        let ws_id = self.session.focused_workspace_id.clone()?;
        let ws = self.session.workspaces.iter_mut().find(|w| w.id == ws_id)?;
        let tab_id = ws.selected_tab_id.clone()?;
        let tab = ws.tabs.iter_mut().find(|t| t.id == tab_id)?;
        let current_pane_id = tab
            .focused_pane_id
            .clone()
            .or_else(|| tab.layout.first_pane().map(|p| p.id.clone()))?;
        let neighbor = tab.layout.neighbor(&current_pane_id, direction)?;
        tab.focused_pane_id = Some(neighbor.clone());
        tab.zoomed_pane_id = None;
        Some(neighbor)
    }

    pub fn toggle_zoom(&mut self, pane_id: &str) -> bool {
        let Some((ws_idx, tab_idx)) = self.locate_pane(pane_id) else {
            return false;
        };
        let tab = &mut self.session.workspaces[ws_idx].tabs[tab_idx];
        if tab.zoomed_pane_id.as_deref() == Some(pane_id) {
            tab.zoomed_pane_id = None;
        } else {
            tab.zoomed_pane_id = Some(pane_id.to_string());
            tab.focused_pane_id = Some(pane_id.to_string());
        }
        true
    }

    pub fn set_ratio(&mut self, split_id: &str, ratio: f64) -> bool {
        for ws in &mut self.session.workspaces {
            for tab in &mut ws.tabs {
                // Spec 21/22: dividers inside grid tabs are fixed.
                if tab.is_grid || tab.grid_shape.is_some() {
                    continue;
                }
                if tab.layout.set_ratio(split_id, ratio) {
                    return true;
                }
            }
        }
        false
    }

    pub fn update_pane(
        &mut self,
        pane_id: &str,
        title: Option<&str>,
        cwd: Option<&str>,
        custom_title: Option<Option<&str>>,
    ) -> bool {
        let Some((ws_idx, tab_idx)) = self.locate_pane(pane_id) else {
            return false;
        };
        let Some(pane) = self.session.workspaces[ws_idx].tabs[tab_idx]
            .layout
            .find_pane_mut(pane_id)
        else {
            return false;
        };
        if let Some(t) = title {
            let trimmed = t.trim();
            if !trimmed.is_empty() {
                pane.title = trimmed.to_string();
            }
        }
        if let Some(dir) = cwd {
            let normalized = normalize_path_display(dir);
            if !normalized.is_empty() {
                pane.cwd = normalized;
            }
        }
        if let Some(custom) = custom_title {
            pane.custom_title = custom
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
        }
        true
    }

    // -------------------------------------------------------------------------
    // Layout-First Grids (Spec 21 & 22)
    // -------------------------------------------------------------------------

    /// Creates a new shaped layout tab with `shape` (2..=4) empty slots, or reshapes
    /// the selected tab in place if it is already shaped. Never starts new shells.
    pub fn set_layout(
        &mut self,
        shape: u8,
        orientation: GridOrientation,
        section_id: Option<&str>,
    ) -> MutationOutcome {
        if !(2..=4).contains(&shape) {
            return MutationOutcome::default();
        }
        let target_ws_id = section_id
            .map(str::to_string)
            .or_else(|| self.session.focused_workspace_id.clone())
            .or_else(|| self.session.workspaces.first().map(|w| w.id.clone()));
        let Some(ws_id) = target_ws_id else {
            return MutationOutcome::default();
        };
        let Some(ws) = self.session.workspaces.iter_mut().find(|w| w.id == ws_id) else {
            return MutationOutcome::default();
        };

        let selected_idx = ws
            .selected_tab_id
            .as_deref()
            .and_then(|id| ws.tabs.iter().position(|t| t.id == id));

        if let Some(idx) = selected_idx {
            if ws.tabs[idx].grid_shape.is_some() {
                // Reshape existing layout tab in place.
                let mut cells = ws.tabs[idx].layout.cells();
                let target_len = usize::from(shape);
                let mut dropped_panes = Vec::new();

                if cells.len() < target_len {
                    while cells.len() < target_len {
                        cells.push(GridCell::Empty {
                            id: Uuid::new_v4().to_string(),
                        });
                    }
                } else if cells.len() > target_len {
                    for dropped in cells.drain(target_len..) {
                        if let GridCell::Pane(p) = dropped {
                            dropped_panes.push(p);
                        }
                    }
                }

                let new_layout = SplitNode::grid(cells, orientation);
                let tab_id = ws.tabs[idx].id.clone();
                {
                    let tab = &mut ws.tabs[idx];
                    tab.grid_shape = Some(shape);
                    tab.is_grid = true;
                    tab.grid_orientation = orientation;
                    tab.layout = new_layout;
                    tab.zoomed_pane_id = None;
                    if let Some(focused) = tab.focused_pane_id.as_deref() {
                        if !tab.layout.contains(focused) {
                            tab.focused_pane_id = tab.layout.first_pane().map(|p| p.id.clone());
                        }
                    }
                }

                // Move dropped panes to their own tabs right after this layout tab.
                for (offset, pane) in dropped_panes.into_iter().enumerate() {
                    let pane_id = pane.id.clone();
                    let new_tab = Tab {
                        id: Uuid::new_v4().to_string(),
                        title: None,
                        layout: SplitNode::pane(pane),
                        focused_pane_id: Some(pane_id),
                        zoomed_pane_id: None,
                        is_grid: false,
                        grid_shape: None,
                        grid_orientation: GridOrientation::Horizontal,
                        number: None,
                    };
                    ws.tabs.insert(idx + 1 + offset, new_tab);
                }

                self.session.focused_workspace_id = Some(ws_id);
                self.session.assign_missing_public_ids();
                return MutationOutcome {
                    created_id: Some(tab_id),
                    secondary_id: None,
                    closed_pane_ids: Vec::new(),
                    changed: true,
                };
            }
        }

        // Create a brand new empty shaped layout tab after the selected tab.
        let cells: Vec<GridCell> = (0..shape)
            .map(|_| GridCell::Empty {
                id: Uuid::new_v4().to_string(),
            })
            .collect();
        let tab_id = Uuid::new_v4().to_string();
        let new_tab = Tab {
            id: tab_id.clone(),
            title: None,
            layout: SplitNode::grid(cells, orientation),
            focused_pane_id: None,
            zoomed_pane_id: None,
            is_grid: true,
            grid_shape: Some(shape),
            grid_orientation: orientation,
            number: None,
        };

        let insert_at = selected_idx.map(|i| i + 1).unwrap_or(ws.tabs.len());
        ws.tabs.insert(insert_at, new_tab);
        ws.selected_tab_id = Some(tab_id.clone());
        self.session.focused_workspace_id = Some(ws_id);
        self.session.assign_missing_public_ids();

        MutationOutcome {
            created_id: Some(tab_id),
            secondary_id: None,
            closed_pane_ids: Vec::new(),
            changed: true,
        }
    }

    /// Moves an existing pane in the same section into an empty slot of a shaped grid tab.
    pub fn fill_slot(&mut self, tab_id: &str, slot: usize, pane_id: &str) -> bool {
        let Some((dst_ws_idx, dst_tab_idx)) = self.locate_tab(tab_id) else {
            return false;
        };
        let Some((src_ws_idx, src_tab_idx)) = self.locate_pane(pane_id) else {
            return false;
        };
        if dst_ws_idx != src_ws_idx {
            return false;
        }

        {
            let dst_tab = &self.session.workspaces[dst_ws_idx].tabs[dst_tab_idx];
            if dst_tab.grid_shape.is_none() {
                return false;
            }
            let cells = dst_tab.layout.cells();
            if slot >= cells.len() || !matches!(cells[slot], GridCell::Empty { .. }) {
                return false;
            }
        }

        let pane = match self.session.workspaces[src_ws_idx].tabs[src_tab_idx]
            .layout
            .find_pane(pane_id)
            .cloned()
        {
            Some(p) => p,
            None => return false,
        };

        // Remove pane from source tab (without closing its ConPTY!).
        let src_tab_id = self.session.workspaces[src_ws_idx].tabs[src_tab_idx].id.clone();
        let src_is_shaped = self.session.workspaces[src_ws_idx].tabs[src_tab_idx]
            .grid_shape
            .is_some();

        let mut remove_src_tab = false;
        if src_is_shaped {
            let src_tab = &mut self.session.workspaces[src_ws_idx].tabs[src_tab_idx];
            src_tab.layout = src_tab
                .layout
                .replacing_pane_with_empty(pane_id, Uuid::new_v4().to_string());
            if src_tab.focused_pane_id.as_deref() == Some(pane_id) {
                src_tab.focused_pane_id = src_tab.layout.first_pane().map(|p| p.id.clone());
            }
        } else {
            let src_tab = &mut self.session.workspaces[src_ws_idx].tabs[src_tab_idx];
            match src_tab.layout.removing_collapsing(pane_id) {
                None => {
                    remove_src_tab = true;
                }
                Some(new_layout) => {
                    src_tab.layout = new_layout;
                    if src_tab.focused_pane_id.as_deref() == Some(pane_id) {
                        src_tab.focused_pane_id = src_tab.layout.first_pane().map(|p| p.id.clone());
                    }
                }
            }
        }

        // Re-locate destination tab after potential source removal.
        if remove_src_tab && src_tab_id != tab_id {
            self.session.workspaces[src_ws_idx]
                .tabs
                .retain(|t| t.id != src_tab_id);
        }

        let Some(dst_tab) = self.session.workspaces[dst_ws_idx]
            .tabs
            .iter_mut()
            .find(|t| t.id == tab_id)
        else {
            return false;
        };

        let mut cells = dst_tab.layout.cells();
        if slot >= cells.len() {
            return false;
        }
        cells[slot] = GridCell::Pane(pane);
        dst_tab.layout = SplitNode::grid(cells, dst_tab.grid_orientation);
        dst_tab.focused_pane_id = Some(pane_id.to_string());
        self.session.workspaces[dst_ws_idx].selected_tab_id = Some(tab_id.to_string());
        self.session.focused_workspace_id = Some(self.session.workspaces[dst_ws_idx].id.clone());
        true
    }

    /// Creates a brand new pane directly inside an empty slot of a shaped grid tab.
    pub fn create_pane_in_slot(
        &mut self,
        tab_id: &str,
        slot: usize,
        cwd: Option<&str>,
        shell_spec: PaneShellSpec,
    ) -> MutationOutcome {
        let Some((ws_idx, tab_idx)) = self.locate_tab(tab_id) else {
            return MutationOutcome::default();
        };
        let ws = &mut self.session.workspaces[ws_idx];
        let tab = &mut ws.tabs[tab_idx];
        if tab.grid_shape.is_none() {
            return MutationOutcome::default();
        }
        let mut cells = tab.layout.cells();
        if slot >= cells.len() || !matches!(cells[slot], GridCell::Empty { .. }) {
            return MutationOutcome::default();
        }

        let resolved_cwd = cwd
            .map(normalize_path_display)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| ws.root.clone());
        let pane_id = Uuid::new_v4().to_string();
        let pane = Pane::new(pane_id.clone(), resolved_cwd, shell_spec);

        cells[slot] = GridCell::Pane(pane);
        tab.layout = SplitNode::grid(cells, tab.grid_orientation);
        tab.focused_pane_id = Some(pane_id.clone());
        ws.selected_tab_id = Some(tab.id.clone());
        self.session.focused_workspace_id = Some(ws.id.clone());
        self.session.assign_missing_public_ids();

        MutationOutcome {
            created_id: Some(pane_id),
            secondary_id: None,
            closed_pane_ids: Vec::new(),
            changed: true,
        }
    }

    /// Moves the pane in `slot` out of a shaped grid tab into its own new tab right after it.
    pub fn clear_slot(&mut self, tab_id: &str, slot: usize) -> Option<String> {
        let (ws_idx, tab_idx) = self.locate_tab(tab_id)?;
        let ws = &mut self.session.workspaces[ws_idx];
        let tab = &mut ws.tabs[tab_idx];
        tab.grid_shape?;
        let mut cells = tab.layout.cells();
        if slot >= cells.len() {
            return None;
        }
        let pane = match std::mem::replace(
            &mut cells[slot],
            GridCell::Empty {
                id: Uuid::new_v4().to_string(),
            },
        ) {
            GridCell::Pane(p) => p,
            GridCell::Empty { .. } => return None,
        };

        let pane_id = pane.id.clone();
        tab.layout = SplitNode::grid(cells, tab.grid_orientation);
        if tab.focused_pane_id.as_deref() == Some(pane_id.as_str()) {
            tab.focused_pane_id = tab.layout.first_pane().map(|p| p.id.clone());
        }
        if tab.zoomed_pane_id.as_deref() == Some(pane_id.as_str()) {
            tab.zoomed_pane_id = None;
        }

        let new_tab_id = Uuid::new_v4().to_string();
        let new_tab = Tab {
            id: new_tab_id.clone(),
            title: None,
            layout: SplitNode::pane(pane),
            focused_pane_id: Some(pane_id),
            zoomed_pane_id: None,
            is_grid: false,
            grid_shape: None,
            grid_orientation: GridOrientation::Horizontal,
            number: None,
        };
        ws.tabs.insert(tab_idx + 1, new_tab);
        self.session.assign_missing_public_ids();
        Some(new_tab_id)
    }

    /// Expands the focused pane of a layout/split tab to fill the tab and moves all other
    /// panes into their own tabs immediately after it; empty slots vanish.
    pub fn expand_session(&mut self, tab_id: Option<&str>) -> Vec<String> {
        let (ws_idx, tab_idx) = match tab_id {
            Some(id) => match self.locate_tab(id) {
                Some(loc) => loc,
                None => return Vec::new(),
            },
            None => {
                let Some(ws_id) = self.session.focused_workspace_id.as_deref() else {
                    return Vec::new();
                };
                let Some(wi) = self.session.workspaces.iter().position(|w| w.id == ws_id) else {
                    return Vec::new();
                };
                let Some(tid) = self.session.workspaces[wi].selected_tab_id.as_deref() else {
                    return Vec::new();
                };
                let Some(ti) = self.session.workspaces[wi]
                    .tabs
                    .iter()
                    .position(|t| t.id == tid)
                else {
                    return Vec::new();
                };
                (wi, ti)
            }
        };

        let ws = &mut self.session.workspaces[ws_idx];
        let panes: Vec<Pane> = ws.tabs[tab_idx]
            .layout
            .panes()
            .into_iter()
            .cloned()
            .collect();
        if panes.is_empty() {
            return Vec::new();
        }
        if panes.len() == 1 && ws.tabs[tab_idx].grid_shape.is_none() && !ws.tabs[tab_idx].is_grid {
            return Vec::new();
        }

        let keep_id = ws.tabs[tab_idx]
            .focused_pane_id
            .clone()
            .filter(|id| panes.iter().any(|p| &p.id == id))
            .unwrap_or_else(|| panes[0].id.clone());

        let keep_pane = panes
            .iter()
            .find(|p| p.id == keep_id)
            .cloned()
            .expect("keep pane exists");
        let others: Vec<Pane> = panes.into_iter().filter(|p| p.id != keep_id).collect();

        {
            let tab = &mut ws.tabs[tab_idx];
            tab.layout = SplitNode::pane(keep_pane);
            tab.focused_pane_id = Some(keep_id);
            tab.zoomed_pane_id = None;
            tab.is_grid = false;
            tab.grid_shape = None;
            tab.grid_orientation = GridOrientation::Horizontal;
        }

        let mut created_tab_ids = Vec::with_capacity(others.len());
        for (offset, pane) in others.into_iter().enumerate() {
            let new_tab_id = Uuid::new_v4().to_string();
            let pane_id = pane.id.clone();
            ws.tabs.insert(
                tab_idx + 1 + offset,
                Tab {
                    id: new_tab_id.clone(),
                    title: None,
                    layout: SplitNode::pane(pane),
                    focused_pane_id: Some(pane_id),
                    zoomed_pane_id: None,
                    is_grid: false,
                    grid_shape: None,
                    grid_orientation: GridOrientation::Horizontal,
                    number: None,
                },
            );
            created_tab_ids.push(new_tab_id);
        }

        self.session.assign_missing_public_ids();
        created_tab_ids
    }

    /// Arranges 2..=4 distinct panes in the same section into a single shaped grid tab.
    pub fn arrange_grid(&mut self, pane_ids: &[String]) -> Option<String> {
        if !(2..=4).contains(&pane_ids.len()) {
            return None;
        }
        let unique: HashSet<&str> = pane_ids.iter().map(String::as_str).collect();
        if unique.len() != pane_ids.len() {
            return None;
        }

        let (ws_idx, first_tab_idx) = self.locate_pane(&pane_ids[0])?;
        for pid in &pane_ids[1..] {
            let (other_ws_idx, _) = self.locate_pane(pid)?;
            if other_ws_idx != ws_idx {
                return None;
            }
        }

        let mut collected = Vec::with_capacity(pane_ids.len());
        for pid in pane_ids {
            let pane = self.pane(pid)?.clone();
            collected.push(pane);
        }

        let grid_tab_id = self.session.workspaces[ws_idx].tabs[first_tab_idx].id.clone();
        let ws = &mut self.session.workspaces[ws_idx];

        // Remove pulled panes from other tabs; drop any emptied non-grid tabs.
        let pulled_set: HashSet<&str> = pane_ids.iter().map(String::as_str).collect();
        let mut retained_tabs = Vec::with_capacity(ws.tabs.len());
        for mut tab in ws.tabs.drain(..) {
            if tab.id == grid_tab_id {
                let shape = collected.len() as u8;
                let cells = collected.iter().cloned().map(GridCell::Pane).collect();
                tab.layout = SplitNode::grid(cells, GridOrientation::Horizontal);
                tab.is_grid = true;
                tab.grid_shape = Some(shape);
                tab.grid_orientation = GridOrientation::Horizontal;
                tab.focused_pane_id = Some(pane_ids[0].clone());
                tab.zoomed_pane_id = None;
                retained_tabs.push(tab);
                continue;
            }

            let mut updated_layout = Some(tab.layout.clone());
            for pid in &pulled_set {
                if let Some(current) = updated_layout {
                    if current.contains(pid) {
                        updated_layout = if tab.grid_shape.is_some() {
                            Some(current.replacing_pane_with_empty(pid, Uuid::new_v4().to_string()))
                        } else {
                            current.removing_collapsing(pid)
                        };
                    } else {
                        updated_layout = Some(current);
                    }
                }
            }
            if let Some(layout) = updated_layout {
                tab.layout = layout;
                if let Some(focused) = tab.focused_pane_id.as_deref() {
                    if !tab.layout.contains(focused) {
                        tab.focused_pane_id = tab.layout.first_pane().map(|p| p.id.clone());
                    }
                }
                retained_tabs.push(tab);
            }
        }

        ws.tabs = retained_tabs;
        ws.selected_tab_id = Some(grid_tab_id.clone());
        self.session.focused_workspace_id = Some(ws.id.clone());
        self.session.assign_missing_public_ids();
        Some(grid_tab_id)
    }

    // -------------------------------------------------------------------------
    // Chrome visibility
    // -------------------------------------------------------------------------

    pub fn toggle_sidebar(&mut self) -> bool {
        self.session.sidebar_visible = !self.session.sidebar_visible;
        self.session.sidebar_visible
    }

    pub fn toggle_inspector(&mut self) -> bool {
        self.session.inspector_visible = !self.session.inspector_visible;
        self.session.inspector_visible
    }

    // -------------------------------------------------------------------------
    // Agent observations & Jump-to-Next-Blocked (Phase 3)
    // -------------------------------------------------------------------------

    /// Updates a pane's live agent record from an [`AgentObservation`]. Returns `true` if changed.
    pub fn set_pane_agent(
        &mut self,
        pane_id: &str,
        observation: Option<&AgentObservation>,
    ) -> bool {
        let Some((ws_idx, tab_idx)) = self.locate_pane(pane_id) else {
            return false;
        };
        let Some(pane) = self.session.workspaces[ws_idx].tabs[tab_idx]
            .layout
            .find_pane_mut(pane_id)
        else {
            return false;
        };
        let next = observation.map(|obs| {
            Box::new(AgentRecord {
                kind_id: obs.kind_id.clone(),
                display_name: obs.display_name.clone(),
                state: obs.state,
                since_epoch_ms: obs.since_epoch_ms,
                reason: obs.reason.clone(),
                pid: Some(obs.pid),
                command_line: obs.command_line.clone(),
                command: Vec::new(),
            })
        });
        if pane.agent == next {
            return false;
        }
        pane.agent = next;
        true
    }

    /// Focuses the oldest `Blocked` agent pane (or oldest `Done` if none are blocked),
    /// cycling past the currently focused pane when multiple panes need attention.
    pub fn focus_next_blocked(&mut self) -> Option<String> {
        let current_focused = self.focused_pane().map(|p| p.id.clone());
        let mut candidates: Vec<(u8, u64, String)> = Vec::new();
        for pane in self.all_panes() {
            if let Some(agent) = &pane.agent {
                if matches!(agent.state, AgentState::Blocked | AgentState::Done) {
                    let priority = if agent.state == AgentState::Blocked { 0 } else { 1 };
                    candidates.push((priority, agent.since_epoch_ms, pane.id.clone()));
                }
            }
        }
        if candidates.is_empty() {
            return None;
        }
        candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)).then_with(|| a.2.cmp(&b.2)));

        let chosen = if let Some(ref cur) = current_focused {
            if let Some(pos) = candidates.iter().position(|(_, _, id)| id == cur) {
                candidates[(pos + 1) % candidates.len()].2.clone()
            } else {
                candidates[0].2.clone()
            }
        } else {
            candidates[0].2.clone()
        };

        if self.focus_pane(&chosen) {
            Some(chosen)
        } else {
            None
        }
    }

    // -------------------------------------------------------------------------
    // Internal helpers
    // -------------------------------------------------------------------------

    fn dedupe_section_name(&self, base: &str) -> String {
        if !self
            .session
            .workspaces
            .iter()
            .any(|w| w.name.eq_ignore_ascii_case(base))
        {
            return base.to_string();
        }
        let mut suffix = 2u32;
        loop {
            let candidate = format!("{base} {suffix}");
            if !self
                .session
                .workspaces
                .iter()
                .any(|w| w.name.eq_ignore_ascii_case(&candidate))
            {
                return candidate;
            }
            suffix += 1;
        }
    }

    fn locate_tab(&self, tab_id: &str) -> Option<(usize, usize)> {
        for (wi, ws) in self.session.workspaces.iter().enumerate() {
            if let Some(ti) = ws.tabs.iter().position(|t| t.id == tab_id) {
                return Some((wi, ti));
            }
        }
        None
    }

    fn locate_pane(&self, pane_id: &str) -> Option<(usize, usize)> {
        for (wi, ws) in self.session.workspaces.iter().enumerate() {
            for (ti, tab) in ws.tabs.iter().enumerate() {
                if tab.layout.contains(pane_id) {
                    return Some((wi, ti));
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::GitWorktreeInfo;

    struct FakeGitProbe;
    impl GitProbe for FakeGitProbe {
        fn probe(&self, folder: &str) -> GitWorktreeInfo {
            if folder.to_ascii_lowercase().contains("worktree") {
                GitWorktreeInfo {
                    repo_root: Some(r"C:\Workspace\AtlasTerm".to_string()),
                    is_worktree: true,
                    branch: Some("feat/grid".to_string()),
                }
            } else {
                GitWorktreeInfo {
                    repo_root: Some(normalize_path_display(folder)),
                    is_worktree: false,
                    branch: Some("main".to_string()),
                }
            }
        }
    }

    fn strip_numbers(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::Object(m) => {
                for k in ["number", "nextWorkspaceNumber", "nextTabNumber", "nextPaneNumber"] {
                    m.remove(k);
                }
                m.values_mut().for_each(strip_numbers);
            }
            serde_json::Value::Array(a) => a.iter_mut().for_each(strip_numbers),
            _ => {}
        }
    }

    fn single_pane_tab_in(model: &mut SessionModel, section_id: &str, cwd: &str) -> String {
        model
            .add_tab(Some(section_id), Some(cwd), PaneShellSpec::default())
            .created_id
            .expect("tab created")
    }

    fn section_of_tab(model: &SessionModel, tab_id: &str) -> String {
        model
            .session()
            .workspaces
            .iter()
            .find(|w| w.tabs.iter().any(|t| t.id == tab_id))
            .map(|w| w.id.clone())
            .expect("tab exists")
    }

    #[test]
    fn set_default_folder_is_used_by_new_sections() {
        let mut model = SessionModel::with_noop_probe(r"C:\Users\me");
        assert!(model.set_default_folder("D:/projects/"));
        assert!(!model.set_default_folder(r"D:\projects"));
        assert!(!model.set_default_folder("  "));
        let id = model.create_section("New", None).created_id.unwrap();
        let ws = model.session().workspaces.iter().find(|w| w.id == id).unwrap();
        assert_eq!(ws.root, r"D:\projects");
    }

    #[test]
    fn reconcile_moves_single_pane_tabs_to_longest_containing_root() {
        let mut model = SessionModel::with_noop_probe(r"C:\Users\me");
        let home = model.session().workspaces[0].id.clone();
        let work = model.create_section("Work", Some(r"C:\work")).created_id.unwrap();
        let proj = model.create_section("Proj", Some(r"C:\work\proj")).created_id.unwrap();
        model.focus_section(&home);
        let count_before = model.session().workspaces.len();

        let deep = single_pane_tab_in(&mut model, &home, "c:/Work/proj/src");
        let work2 = single_pane_tab_in(&mut model, &home, r"C:\work2");
        let shallow = single_pane_tab_in(&mut model, &home, r"C:\WORK\other");
        let grid = single_pane_tab_in(&mut model, &home, r"C:\work\proj");
        model.select_tab(&grid);
        model.set_layout(2, GridOrientation::Horizontal, None);
        let grid_tabs: Vec<(String, String)> = model
            .session()
            .workspaces
            .iter()
            .flat_map(|w| {
                w.tabs
                    .iter()
                    .filter(|t| t.is_grid || t.grid_shape.is_some())
                    .map(move |t| (t.id.clone(), w.id.clone()))
            })
            .collect();
        assert!(!grid_tabs.is_empty());
        model.select_tab(&work2);
        let focused_before = model.session().focused_workspace_id.clone();

        let moves = model.reconcile_tabs_by_folder();
        assert_eq!(model.session().workspaces.len(), count_before);
        assert_eq!(section_of_tab(&model, &deep), proj);
        assert_eq!(section_of_tab(&model, &shallow), work);
        assert_eq!(section_of_tab(&model, &work2), home);
        for (tab_id, section_id) in &grid_tabs {
            assert_eq!(&section_of_tab(&model, tab_id), section_id);
            assert!(moves.iter().all(|m| &m.tab_id != tab_id));
        }
        assert!(moves.contains(&TabMove {
            tab_id: deep.clone(),
            from: home.clone(),
            to: proj.clone()
        }));
        // The selected tab did not move, so focus stays put.
        assert_eq!(model.session().focused_workspace_id, focused_before);

        assert!(model.reconcile_tabs_by_folder().is_empty());
    }

    #[test]
    fn reconcile_selection_follows_selected_tab_of_focused_section() {
        let mut model = SessionModel::with_noop_probe(r"C:\Users\me");
        let home = model.session().workspaces[0].id.clone();
        let work = model.create_section("Work", Some(r"C:\work")).created_id.unwrap();
        model.focus_section(&home);
        let tab = single_pane_tab_in(&mut model, &home, r"C:\work\a");
        model.select_tab(&tab);
        let moves = model.reconcile_tabs_by_folder();
        assert_eq!(moves.len(), 1);
        assert_eq!(model.session().focused_workspace_id.as_deref(), Some(work.as_str()));
        assert_eq!(model.selected_tab().map(|t| t.id.clone()), Some(tab));
    }

    #[test]
    fn public_id_numberless_session_gets_numbered_on_load() {
        let mut model = SessionModel::fresh(
            r"C:\Workspace\AtlasTerm",
            PaneShellSpec::default(),
            Arc::new(FakeGitProbe),
        );
        model.create_section("Two", None);
        model.add_tab(None, None, PaneShellSpec::default());
        let mut v = serde_json::to_value(model.session()).unwrap();
        strip_numbers(&mut v);
        let session: Session = serde_json::from_value(v).unwrap();
        assert!(session.workspaces.iter().all(|w| w.number.is_none()));

        let loaded = SessionModel::from_session(session, Arc::new(FakeGitProbe));
        let s = loaded.session();
        assert_eq!(s.next_workspace_number, Some(s.workspaces.len() as u32 + 1));
        for (i, ws) in s.workspaces.iter().enumerate() {
            assert_eq!(ws.number, Some(i as u32 + 1));
            assert_eq!(ws.next_tab_number, Some(ws.tabs.len() as u32 + 1));
            let mut panes = 0;
            for (j, tab) in ws.tabs.iter().enumerate() {
                assert_eq!(tab.number, Some(j as u32 + 1));
                for p in tab.layout.panes() {
                    assert!(p.number.is_some());
                    panes += 1;
                }
            }
            assert_eq!(ws.next_pane_number, Some(panes + 1));
        }
        let tab = &s.workspaces[0].tabs[0];
        assert_eq!(s.public_id_of_tab(&tab.id).as_deref(), Some("w1:t1"));
        assert_eq!(s.tab_by_public_id("w1:t1").map(|t| t.id.clone()), Some(tab.id.clone()));
    }

    #[test]
    fn public_id_not_reused_after_close_and_renumbered_on_move() {
        let mut model = SessionModel::fresh(
            r"C:\Workspace\AtlasTerm",
            PaneShellSpec::default(),
            Arc::new(FakeGitProbe),
        );
        let w1 = model.session().workspaces[0].id.clone();
        let t2 = model
            .add_tab(Some(&w1), None, PaneShellSpec::default())
            .created_id
            .unwrap();
        assert_eq!(model.session().public_id_of_tab(&t2).as_deref(), Some("w1:t2"));
        model.close_tab(&t2);
        let t3 = model
            .add_tab(Some(&w1), None, PaneShellSpec::default())
            .created_id
            .unwrap();
        assert_eq!(model.session().public_id_of_tab(&t3).as_deref(), Some("w1:t3"));

        let w2 = model.create_section("Two", None).created_id.unwrap();
        assert!(model.move_tab(&t3, &w2));
        assert_eq!(model.session().public_id_of_tab(&t3).as_deref(), Some("w2:t1"));
    }

    #[test]
    fn sections_create_dedupe_move_tab_and_refuse_last_remove() {
        let mut model = SessionModel::fresh(
            r"C:\Workspace\AtlasTerm",
            PaneShellSpec::default(),
            Arc::new(FakeGitProbe),
        );
        let first_section = model.session().workspaces[0].id.clone();
        let first_tab = model.session().workspaces[0].tabs[0].id.clone();
        let first_pane = model.focused_pane().expect("starter pane").id.clone();

        // Cannot remove the only section.
        assert!(!model.remove_section(&first_section, None).changed);

        // Creating a section starts empty (no shell spawned) and dedupes names.
        let s2 = model
            .create_section("Factory", Some(r"C:\Workspace\AtlasTerm-worktree"))
            .created_id
            .expect("created section");
        let s3 = model
            .create_section("Factory", None)
            .created_id
            .expect("deduped section");
        assert_eq!(model.session().workspaces[1].name, "Factory");
        assert!(model.session().workspaces[1].tabs.is_empty());
        assert!(model.session().workspaces[1].is_worktree);
        assert_eq!(model.session().workspaces[2].name, "Factory 2");

        // Move tab into Factory keeps pane ID intact.
        assert!(model.move_tab(&first_tab, &s2));
        assert!(model.session().workspaces[0].tabs.is_empty());
        assert_eq!(model.session().workspaces[1].tabs.len(), 1);
        assert_eq!(model.focused_pane().expect("moved pane").id, first_pane);

        // Removing Factory while moving its tabs to Factory 2 keeps pane alive (0 closed).
        let removed = model.remove_section(&s2, Some(&s3));
        assert!(removed.changed);
        assert!(removed.closed_pane_ids.is_empty());
        assert!(model.pane(&first_pane).is_some());
    }

    #[test]
    fn layout_first_grid_create_fill_reshape_close_and_expand() {
        let mut model = SessionModel::with_noop_probe(r"C:\Workspace");
        let orig_tab_id = model.selected_tab().expect("orig tab").id.clone();
        let orig_pane_id = model.focused_pane().expect("orig pane").id.clone();

        // Choosing Layout 4 creates a new tab with 4 empty slots and leaves orig tab untouched.
        let layout_tab_id = model
            .set_layout(4, GridOrientation::Horizontal, None)
            .created_id
            .expect("layout tab");
        assert_ne!(layout_tab_id, orig_tab_id);
        assert_eq!(model.selected_tab().unwrap().layout.empty_slots(), vec![0, 1, 2, 3]);
        assert_eq!(model.selected_tab().unwrap().display_title(), "Layout 4");
        assert_eq!(model.candidate_panes(&layout_tab_id).len(), 1);

        // Fill slot 0 with orig pane (moves it, closes emptied orig tab).
        assert!(model.fill_slot(&layout_tab_id, 0, &orig_pane_id));
        assert_eq!(model.session().workspaces[0].tabs.len(), 1);

        // Create a fresh pane in slot 2 with Git Bash spec.
        let p2 = model
            .create_pane_in_slot(
                &layout_tab_id,
                2,
                None,
                PaneShellSpec {
                    shell: Some(r"C:\Program Files\Git\bin\bash.exe".to_string()),
                    args: vec!["--login".to_string(), "-i".to_string()],
                    label: Some("Git Bash".to_string()),
                    custom_title: None,
                },
            )
            .created_id
            .expect("created pane in slot 2");

        // Shrinking 4 -> 2 moves slot 2 pane into its own tab right after the grid tab.
        let reshaped = model.set_layout(2, GridOrientation::Vertical, None);
        assert_eq!(reshaped.created_id.as_deref(), Some(layout_tab_id.as_str()));
        assert_eq!(model.session().workspaces[0].tabs.len(), 2);
        assert_eq!(model.session().workspaces[0].tabs[1].layout.first_pane().unwrap().id, p2);

        // Fill slot 1 back with p2 so both slots are filled -> title becomes "Grid · 2".
        assert!(model.fill_slot(&layout_tab_id, 1, &p2));
        assert_eq!(model.selected_tab().unwrap().display_title(), "Grid · 2");

        // Closing p2 in a shaped grid leaves an empty slot (no reflow!).
        let closed = model.close_pane(&p2);
        assert_eq!(closed.closed_pane_ids, vec![p2.clone()]);
        assert_eq!(model.selected_tab().unwrap().grid_shape, Some(2));
        assert_eq!(model.selected_tab().unwrap().layout.empty_slots(), vec![1]);

        // Put another pane in slot 1, then expand -> keeps focused pane, moves other to new tab.
        let p3 = model
            .create_pane_in_slot(&layout_tab_id, 1, None, PaneShellSpec::default())
            .created_id
            .expect("slot 1 pane");
        assert!(model.focus_pane(&orig_pane_id));
        let created_tabs = model.expand_session(Some(&layout_tab_id));
        assert_eq!(created_tabs.len(), 1);
        assert_eq!(model.selected_tab().unwrap().grid_shape, None);
        assert!(!model.selected_tab().unwrap().is_grid);
        assert_eq!(model.focused_pane().unwrap().id, orig_pane_id);
        assert!(model.pane(&p3).is_some());
    }

    #[test]
    fn arrange_grid_groups_panes_and_rejects_invalid_inputs() {
        let mut model = SessionModel::with_noop_probe(r"C:\Workspace");
        let p1 = model.focused_pane().unwrap().id.clone();
        let p2 = model
            .add_tab(None, None, PaneShellSpec::default())
            .secondary_id
            .unwrap();
        let p3 = model
            .add_tab(None, None, PaneShellSpec::default())
            .secondary_id
            .unwrap();

        assert!(model.arrange_grid(std::slice::from_ref(&p1)).is_none());
        assert!(model.arrange_grid(&[p1.clone(), p1.clone()]).is_none());

        let grid_tab = model
            .arrange_grid(&[p1.clone(), p2.clone(), p3.clone()])
            .expect("3-pane grid");
        assert_eq!(model.session().workspaces[0].tabs.len(), 1);
        assert_eq!(model.session().workspaces[0].tabs[0].id, grid_tab);
        assert_eq!(model.session().workspaces[0].tabs[0].grid_shape, Some(3));
    }

    fn sample_bootstrap_state() -> WorktreeBootstrapState {
        let mut env = std::collections::BTreeMap::new();
        env.insert("PORT".to_string(), "8170".to_string());
        WorktreeBootstrapState {
            env,
            setup: Some("yarn install".to_string()),
            copied: 2,
            linked: vec!["node_modules".to_string()],
            skipped: 0,
            config_source: Some(r"C:\Workspace\AtlasTerm\.atlasterm.yaml".to_string()),
        }
    }

    #[test]
    fn worktree_bootstrap_state_missing_key_loads_as_none() {
        let json = r#"{
            "v": 2,
            "workspaces": [{
                "id": "ws-1",
                "name": "app",
                "root": "C:\\Workspace\\app",
                "tabs": []
            }],
            "focusedWorkspaceId": "ws-1",
            "sidebarVisible": true,
            "inspectorVisible": true
        }"#;
        let session: Session = serde_json::from_str(json).expect("legacy session parses");
        assert_eq!(session.version, CURRENT_SESSION_VERSION);
        assert_eq!(session.workspaces[0].worktree_bootstrap, None);
    }

    #[test]
    fn worktree_bootstrap_state_round_trips_and_omits_none() {
        let mut model = SessionModel::fresh(
            r"C:\Workspace\app",
            PaneShellSpec::default(),
            Arc::new(FakeGitProbe),
        );
        let section_id = model.session().workspaces[0].id.clone();

        let json = serde_json::to_value(model.session()).expect("serialize");
        assert!(json["workspaces"][0].get("worktreeBootstrap").is_none());

        assert!(model.set_section_worktree_bootstrap(&section_id, Some(sample_bootstrap_state())));
        let json = serde_json::to_value(model.session()).expect("serialize");
        let state = &json["workspaces"][0]["worktreeBootstrap"];
        assert_eq!(state["env"]["PORT"], "8170");
        assert_eq!(state["setup"], "yarn install");
        assert_eq!(state["copied"], 2);
        assert_eq!(state["linked"][0], "node_modules");
        assert_eq!(state["skipped"], 0);
        assert_eq!(
            state["configSource"],
            r"C:\Workspace\AtlasTerm\.atlasterm.yaml"
        );

        let back: Session = serde_json::from_value(json).expect("deserialize");
        assert_eq!(&back, model.session());
        assert_eq!(
            back.workspaces[0].worktree_bootstrap,
            Some(sample_bootstrap_state())
        );
    }

    #[test]
    fn worktree_bootstrap_state_setter_reports_change_only() {
        let mut model = SessionModel::fresh(
            r"C:\Workspace\app",
            PaneShellSpec::default(),
            Arc::new(FakeGitProbe),
        );
        let section_id = model.session().workspaces[0].id.clone();

        assert!(!model.set_section_worktree_bootstrap(&section_id, None));
        assert!(model.set_section_worktree_bootstrap(&section_id, Some(sample_bootstrap_state())));
        assert!(!model.set_section_worktree_bootstrap(&section_id, Some(sample_bootstrap_state())));
        assert!(!model.set_section_worktree_bootstrap("missing", Some(sample_bootstrap_state())));
        assert!(model.set_section_worktree_bootstrap(&section_id, None));
        assert_eq!(model.session().workspaces[0].worktree_bootstrap, None);
    }
}
