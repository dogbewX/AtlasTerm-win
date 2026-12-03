//! Target resolution for resuming a past session into the live workspace (spec 17).

use crate::git::paths_equal_ci;
use crate::registry::types::{ResumeTarget, SessionRecord};
use crate::session::Session;

pub struct ResumeTargetResolver;

impl ResumeTargetResolver {
    /// Resolves where a session record should open:
    /// 1. If open and its pane exists in `session`, focus that pane.
    /// 2. Else if a workspace with matching `workspace_root` (Windows case-insensitive) is open, open a new tab in it.
    /// 3. Else if `workspace_root` (or `cwd`) exists as a directory on disk, open a new workspace for it.
    /// 4. Else return `MissingRoot` so the UI can prompt for a new folder.
    pub fn resolve<F>(
        record: &SessionRecord,
        session: &Session,
        mut is_dir: F,
    ) -> ResumeTarget
    where
        F: FnMut(&str) -> bool,
    {
        if record.is_open() {
            if let Some(pane_id) = record.pane_public_id.as_deref() {
                if session.find_pane(pane_id).is_some() {
                    return ResumeTarget::FocusPane {
                        pane_id: pane_id.to_string(),
                    };
                }
            }
        }

        let target_root = if !record.workspace_root.trim().is_empty() {
            record.workspace_root.as_str()
        } else {
            record.cwd.as_str()
        };

        if !target_root.trim().is_empty() {
            if let Some(ws) = session
                .workspaces
                .iter()
                .find(|ws| paths_equal_ci(&ws.root, target_root))
            {
                return ResumeTarget::NewTab {
                    workspace_id: ws.id.clone(),
                };
            }
        }

        if !target_root.trim().is_empty() && is_dir(target_root) {
            return ResumeTarget::NewWorkspace {
                root: target_root.to_string(),
            };
        }

        ResumeTarget::MissingRoot {
            root: target_root.to_string(),
        }
    }
}
