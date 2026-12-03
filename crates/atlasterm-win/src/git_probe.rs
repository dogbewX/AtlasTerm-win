//! Windows filesystem Git repository and worktree probe (zero subprocess overhead).

use atlasterm_core::git::{
    normalize_path_display, parse_git_head, parse_worktree_gitdir, GitProbe, GitWorktreeInfo,
};
use std::fs;
use std::path::{Path, PathBuf};

/// Inspects `.git` directories and worktree `gitdir:` files directly on disk.
#[derive(Debug, Default, Clone, Copy)]
pub struct WindowsGitProbe;

impl GitProbe for WindowsGitProbe {
    fn probe(&self, folder: &str) -> GitWorktreeInfo {
        let start = Path::new(folder);
        if !start.exists() {
            return GitWorktreeInfo::default();
        }

        let mut current = if start.is_dir() {
            Some(start)
        } else {
            start.parent()
        };

        while let Some(dir) = current {
            let dot_git = dir.join(".git");
            if dot_git.is_dir() {
                let branch = fs::read_to_string(dot_git.join("HEAD"))
                    .ok()
                    .and_then(|raw| parse_git_head(&raw));
                return GitWorktreeInfo {
                    repo_root: Some(normalize_path_display(&dir.display().to_string())),
                    is_worktree: false,
                    branch,
                };
            }
            if dot_git.is_file() {
                if let Ok(content) = fs::read_to_string(&dot_git) {
                    let dir_str = dir.display().to_string();
                    let repo_root = parse_worktree_gitdir(&content, &dir_str);
                    let branch = resolve_gitdir_path(&content, dir)
                        .and_then(|gd| fs::read_to_string(gd.join("HEAD")).ok())
                        .and_then(|raw| parse_git_head(&raw));
                    return GitWorktreeInfo {
                        repo_root,
                        is_worktree: true,
                        branch,
                    };
                }
            }
            current = dir.parent();
        }

        GitWorktreeInfo::default()
    }
}

fn resolve_gitdir_path(content: &str, worktree_dir: &Path) -> Option<PathBuf> {
    let target = content
        .lines()
        .find_map(|l| l.trim().strip_prefix("gitdir:"))?
        .trim();
    if target.is_empty() {
        return None;
    }
    let path = PathBuf::from(target);
    if path.is_absolute() {
        Some(path)
    } else {
        Some(worktree_dir.join(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probes_main_repo_and_worktree_without_spawning_git() {
        let root = std::env::temp_dir().join(format!(
            "atlasterm-git-probe-{}",
            std::process::id()
        ));
        let main_repo = root.join("AtlasTerm");
        let wt_gitdir = main_repo.join(".git").join("worktrees").join("fix-auth");
        let worktree = root.join("AtlasTerm-fix-auth");

        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&wt_gitdir).unwrap();
        fs::create_dir_all(&worktree).unwrap();
        fs::write(main_repo.join(".git").join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(wt_gitdir.join("HEAD"), "ref: refs/heads/fix/auth\n").unwrap();
        fs::write(
            worktree.join(".git"),
            format!("gitdir: {}\n", wt_gitdir.display()),
        )
        .unwrap();

        let probe = WindowsGitProbe;
        let main_info = probe.probe(&main_repo.display().to_string());
        assert!(!main_info.is_worktree);
        assert_eq!(main_info.branch.as_deref(), Some("main"));
        assert_eq!(
            main_info.repo_root.as_deref(),
            Some(normalize_path_display(&main_repo.display().to_string()).as_str())
        );

        let wt_info = probe.probe(&worktree.display().to_string());
        assert!(wt_info.is_worktree);
        assert_eq!(wt_info.branch.as_deref(), Some("fix/auth"));
        assert_eq!(
            wt_info.repo_root.as_deref(),
            Some(normalize_path_display(&main_repo.display().to_string()).as_str())
        );

        let _ = fs::remove_dir_all(&root);
    }
}
