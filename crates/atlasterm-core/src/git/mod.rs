//! Windows-safe path helpers and Git worktree probe abstraction.

pub mod bootstrap;
pub mod mini_yaml;
pub mod worktrees;

pub use bootstrap::{
    apply, load_config, parse_config, plan, safe_relative_entry, sequence_commands,
    unlink_bootstrap_links, BootstrapAction, BootstrapConfig, BootstrapError, BootstrapFs,
    BootstrapPlan, BootstrapReport, FailedEntry, LinkKind, LinkedEntry, SkipReason, SkippedEntry,
};
pub use mini_yaml::{MiniYaml, MiniYamlError, YamlValue};
pub use worktrees::{
    branch_slug, parse_worktree_list, CommandOutput, CommandRunner, GitStatus, GitWorktrees,
    WorktreeError, WorktreeInfo,
};

use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

/// Git metadata discovered for a folder or section root.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitWorktreeInfo {
    pub repo_root: Option<String>,
    pub is_worktree: bool,
    pub branch: Option<String>,
}

/// Platform-injected Git probe so `atlasterm-core` stays pure and unit-testable.
pub trait GitProbe: Send + Sync {
    fn probe(&self, folder: &str) -> GitWorktreeInfo;
}

/// Default no-op probe used when Git inspection is disabled or mocked out.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopGitProbe;

impl GitProbe for NoopGitProbe {
    fn probe(&self, _folder: &str) -> GitWorktreeInfo {
        GitWorktreeInfo::default()
    }
}

/// Normalizes Windows/POSIX path separators to `\` on Windows paths and trims
/// trailing separators (preserving drive roots like `C:\`).
pub fn normalize_path_display(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let replaced = trimmed.replace('/', "\\");
    let without_trailing = if replaced.len() == 3
        && replaced.as_bytes()[1] == b':'
        && replaced.as_bytes()[2] == b'\\'
    {
        replaced
    } else {
        let stripped = replaced.trim_end_matches('\\');
        if stripped.len() == 2 && stripped.as_bytes()[1] == b':' {
            format!("{stripped}\\")
        } else {
            stripped.to_string()
        }
    };
    without_trailing
}

/// Case-insensitive Windows path equality after separator normalization.
pub fn paths_equal_ci(a: &str, b: &str) -> bool {
    normalize_path_display(a).eq_ignore_ascii_case(&normalize_path_display(b))
}

/// Returns the final display component of a Windows or POSIX path (e.g. `AtlasTerm-win`).
pub fn path_leaf_name(path: &str) -> String {
    let normalized = normalize_path_display(path);
    if normalized.is_empty() {
        return "Home".to_string();
    }
    let leaf = normalized
        .trim_end_matches('\\')
        .rsplit('\\')
        .next()
        .unwrap_or(&normalized);
    if leaf.is_empty() {
        normalized
    } else {
        leaf.to_string()
    }
}

/// Parses a `.git` file's `gitdir:` pointer to locate the main repository root
/// for a Git worktree (e.g. `gitdir: C:/repo/.git/worktrees/fix-auth` -> `C:\repo`).
pub fn parse_worktree_gitdir(git_file_content: &str, worktree_folder: &str) -> Option<String> {
    let line = git_file_content
        .lines()
        .find_map(|l| l.trim().strip_prefix("gitdir:"))?;
    let raw_target = line.trim();
    if raw_target.is_empty() {
        return None;
    }

    let resolved = resolve_relative_or_abs(worktree_folder, raw_target);
    let normalized = normalize_path_display(&resolved);
    let lower = normalized.to_ascii_lowercase();

    // Standard Git worktree layout: <repo_root>\.git\worktrees\<name>
    if let Some(idx) = lower.find("\\.git\\worktrees\\") {
        return Some(normalized[..idx].to_string());
    }
    if let Some(idx) = lower.rfind("\\.git") {
        if idx > 0 {
            return Some(normalized[..idx].to_string());
        }
    }
    None
}

/// Parses a `.git/HEAD` file into a branch name (or short detached commit hash).
pub fn parse_git_head(head_content: &str) -> Option<String> {
    let trimmed = head_content.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix("ref:") {
        let reference = rest.trim();
        let branch = reference
            .strip_prefix("refs/heads/")
            .unwrap_or(reference);
        if !branch.is_empty() {
            return Some(branch.to_string());
        }
        return None;
    }
    // Detached HEAD commit SHA
    Some(trimmed.chars().take(8).collect())
}

fn resolve_relative_or_abs(base: &str, target: &str) -> String {
    let target_norm = target.replace('/', "\\");
    let is_abs = target_norm.starts_with("\\\\")
        || target_norm.starts_with('\\')
        || (target_norm.len() >= 2 && target_norm.as_bytes()[1] == b':');
    let combined = if is_abs {
        PathBuf::from(target_norm)
    } else {
        Path::new(&normalize_path_display(base)).join(target_norm)
    };
    clean_path_lexically(&combined)
}

fn clean_path_lexically(path: &Path) -> String {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out.display().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_windows_paths_and_leaf_names() {
        assert_eq!(
            normalize_path_display("C:/Workspace/AtlasTerm-win/"),
            r"C:\Workspace\AtlasTerm-win"
        );
        assert_eq!(normalize_path_display("C:/"), r"C:\");
        assert!(paths_equal_ci(
            "c:/workspace/AtlasTerm-win/",
            r"C:\Workspace\atlasterm-win"
        ));
        assert_eq!(
            path_leaf_name(r"C:\Workspace\AtlasTerm-win\"),
            "AtlasTerm-win"
        );
    }

    #[test]
    fn parses_absolute_and_relative_worktree_gitdir() {
        let abs = "gitdir: C:/Workspace/AtlasTerm/.git/worktrees/fix-auth\n";
        assert_eq!(
            parse_worktree_gitdir(abs, r"C:\Workspace\AtlasTerm-fix-auth").as_deref(),
            Some(r"C:\Workspace\AtlasTerm")
        );

        let rel = "gitdir: ..\\AtlasTerm\\.git\\worktrees\\feat-grid\r\n";
        assert_eq!(
            parse_worktree_gitdir(rel, r"C:\Workspace\feat-grid").as_deref(),
            Some(r"C:\Workspace\AtlasTerm")
        );
    }

    #[test]
    fn parses_git_head_branch_and_detached_sha() {
        assert_eq!(
            parse_git_head("ref: refs/heads/main\n").as_deref(),
            Some("main")
        );
        assert_eq!(
            parse_git_head("ref: refs/heads/feat/phase-2\r\n").as_deref(),
            Some("feat/phase-2")
        );
        assert_eq!(
            parse_git_head("e50a210deadbeef123456\n").as_deref(),
            Some("e50a210d")
        );
    }
}
