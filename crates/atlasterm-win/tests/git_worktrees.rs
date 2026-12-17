//! Managed worktrees end to end with real `git.exe` through `WindowsGitRunner`.
#![cfg(windows)]

use atlasterm_core::git::{
    apply, plan, unlink_bootstrap_links, BootstrapConfig, CommandRunner, GitWorktrees, LinkKind,
    WorktreeError,
};
use atlasterm_win::git_runner::WindowsGitRunner;
use atlasterm_win::worktree_fs::WindowsBootstrapFs;
use std::fs;
use std::path::{Path, PathBuf};

/// Temp directory whose path contains a space; removed on drop.
struct TempRoot(PathBuf);

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn git(runner: &WindowsGitRunner, cwd: &Path, args: &[&str]) -> String {
    let out = runner.run(cwd, args).unwrap();
    assert!(out.success(), "git {args:?} failed: {}", out.stderr);
    out.stdout
}

#[test]
fn create_status_remove_keeps_branch_and_main_node_modules() {
    let runner = WindowsGitRunner::new();
    if runner.git_path().is_none() {
        println!("skipped: git not found");
        return;
    }

    let tmp =
        TempRoot(std::env::temp_dir().join(format!("atlasterm git {}", uuid::Uuid::new_v4())));
    let repo = tmp.0.join("main repo");
    fs::create_dir_all(&repo).unwrap();
    // Resolve 8.3 short names so git's paths and ours compare equal.
    let repo = fs::canonicalize(&repo).unwrap();
    let repo = PathBuf::from(repo.to_string_lossy().trim_start_matches(r"\\?\"));

    git(&runner, &repo, &["init", "-q"]);
    fs::write(repo.join("README.md"), "hello\n").unwrap();
    fs::write(repo.join(".gitignore"), "node_modules\n").unwrap();
    git(&runner, &repo, &["add", "README.md", ".gitignore"]);
    git(
        &runner,
        &repo,
        &[
            "-c",
            "user.name=AtlasTerm Test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            "init",
        ],
    );
    let main_modules = repo.join("node_modules");
    fs::create_dir_all(&main_modules).unwrap();
    fs::write(main_modules.join("sentinel.txt"), "keep").unwrap();

    let worktrees = GitWorktrees::new(runner.clone());
    let base = repo.parent().unwrap().join("wt base");
    let branch = "agent/test-branch";

    // create: a new-branch worktree that shows up in list.
    let wt = worktrees.create(&repo, branch, None, None, &base).unwrap();
    assert!(wt.is_dir());
    assert!(wt.to_string_lossy().contains("wt base"));
    let list = worktrees.list(&repo).unwrap();
    let entry = list
        .iter()
        .find(|w| w.path.eq_ignore_ascii_case(&wt.to_string_lossy()))
        .unwrap_or_else(|| panic!("{wt:?} missing from {list:?}"));
    assert_eq!(entry.branch.as_deref(), Some(branch));
    assert!(!entry.is_main);

    // status: one untracked file.
    fs::write(wt.join("scratch.txt"), "dirty").unwrap();
    assert_eq!(worktrees.status(&wt).unwrap().dirty_count, 1);

    // remove without force refuses a dirty tree and leaves it in place.
    assert_eq!(
        worktrees.remove(&wt, false),
        Err(WorktreeError::DirtyWorktree { dirty_count: 1 })
    );
    assert!(wt.is_dir());

    // bootstrap: junction-link node_modules to the main checkout.
    let wfs = WindowsBootstrapFs::junction_only();
    let config = BootstrapConfig {
        link: vec!["node_modules".to_string()],
        ..Default::default()
    };
    let report = apply(&plan(&repo, &wt, &config, &wfs), &wfs);
    assert_eq!(report.linked.len(), 1, "{report:?}");
    assert_eq!(report.linked[0].kind, LinkKind::Junction);
    assert!(wt.join("node_modules").join("sentinel.txt").is_file());

    // unlink + forced remove deletes the worktree but never the main node_modules.
    let removed = unlink_bootstrap_links(&wt, &config.link, &wfs).unwrap();
    assert_eq!(removed, vec!["node_modules".to_string()]);
    worktrees.remove(&wt, true).unwrap();
    assert!(!wt.exists());
    assert!(main_modules.join("sentinel.txt").is_file());

    // The branch is never deleted.
    let branches = git(&runner, &repo, &["branch", "--list", branch]);
    assert!(branches.contains(branch), "branch gone: {branches:?}");
}
