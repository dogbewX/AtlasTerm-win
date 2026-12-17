//! Sidebar tree grouping sections by shared Git repository root (worktree grouping).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::git::{normalize_path_display, path_leaf_name};
use crate::session::types::Workspace;

/// Top-level entry rendered in the Sections sidebar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum SidebarEntry {
    Section {
        section_id: String,
    },
    RepoGroup {
        repo_root: String,
        name: String,
        section_ids: Vec<String>,
    },
}

/// Groups sections that share a `repo_root` when at least one is a Git worktree.
pub fn build_sidebar_entries(sections: &[Workspace]) -> Vec<SidebarEntry> {
    let mut repo_members: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut repo_has_worktree: BTreeMap<String, bool> = BTreeMap::new();

    for (idx, section) in sections.iter().enumerate() {
        if let Some(root) = section
            .repo_root
            .as_deref()
            .map(normalize_path_display)
            .filter(|s| !s.is_empty())
        {
            let key = root.to_ascii_lowercase();
            repo_members.entry(key.clone()).or_default().push(idx);
            if section.is_worktree {
                repo_has_worktree.insert(key, true);
            }
        }
    }

    let mut emitted_groups = std::collections::HashSet::new();
    let mut out = Vec::new();

    for section in sections {
        if let Some(root) = section
            .repo_root
            .as_deref()
            .map(normalize_path_display)
            .filter(|s| !s.is_empty())
        {
            let key = root.to_ascii_lowercase();
            let member_indices = repo_members.get(&key);
            let should_group = member_indices.map(|m| m.len() >= 2).unwrap_or(false)
                && repo_has_worktree.get(&key).copied().unwrap_or(false);
            if should_group {
                if emitted_groups.insert(key) {
                    let ids = member_indices
                        .unwrap()
                        .iter()
                        .map(|&i| sections[i].id.clone())
                        .collect();
                    out.push(SidebarEntry::RepoGroup {
                        name: path_leaf_name(&root),
                        repo_root: root,
                        section_ids: ids,
                    });
                }
                continue;
            }
        }

        out.push(SidebarEntry::Section {
            section_id: section.id.clone(),
        });
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ws(id: &str, name: &str, repo: Option<&str>, is_worktree: bool) -> Workspace {
        Workspace {
            id: id.to_string(),
            name: name.to_string(),
            root: r"C:\Workspace\app".to_string(),
            repo_root: repo.map(str::to_string),
            is_worktree,
            branch: None,
            tabs: Vec::new(),
            selected_tab_id: None,
            collapsed_in_sidebar: false,
            pinned: true,
            logging_disabled: false,
            number: None,
            next_tab_number: None,
            next_pane_number: None,
            worktree_bootstrap: None,
        }
    }

    #[test]
    fn groups_worktrees_sharing_repo_root_case_insensitively() {
        let sections = vec![
            ws("s1", "main", Some(r"C:\Workspace\AtlasTerm"), false),
            ws("s2", "Scratch", None, false),
            ws("s3", "fix-auth", Some("c:/workspace/atlasterm/"), true),
        ];

        let entries = build_sidebar_entries(&sections);
        assert_eq!(entries.len(), 2);
        assert!(matches!(
            &entries[0],
            SidebarEntry::RepoGroup { name, section_ids, .. }
                if name == "AtlasTerm" && section_ids == &vec!["s1".to_string(), "s3".to_string()]
        ));
        assert!(matches!(
            &entries[1],
            SidebarEntry::Section { section_id } if section_id == "s2"
        ));

        // Verify wire JSON uses camelCase field names expected by the React sidebar.
        let json = serde_json::to_value(&entries).expect("serialize sidebar entries");
        assert_eq!(json[0]["kind"], "repoGroup");
        assert_eq!(json[0]["repoRoot"], r"C:\Workspace\AtlasTerm");
        assert_eq!(json[0]["sectionIds"][0], "s1");
        assert_eq!(json[1]["kind"], "section");
        assert_eq!(json[1]["sectionId"], "s2");
    }
}
