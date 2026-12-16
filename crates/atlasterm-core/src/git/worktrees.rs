//! Managed Git worktrees (list, create, remove, status) driven through an
//! injected [`CommandRunner`] so core never spawns `git.exe` itself.

use super::{normalize_path_display, path_leaf_name, paths_equal_ci};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Captured result of one `git` invocation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandOutput {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl CommandOutput {
    /// Successful output (exit code 0) with the given stdout.
    pub fn ok(stdout: impl Into<String>) -> Self {
        Self {
            code: Some(0),
            stdout: stdout.into(),
            stderr: String::new(),
        }
    }

    /// Failed output with the given exit code and stderr.
    pub fn failed(code: i32, stderr: impl Into<String>) -> Self {
        Self {
            code: Some(code),
            stdout: String::new(),
            stderr: stderr.into(),
        }
    }

    pub fn success(&self) -> bool {
        self.code == Some(0)
    }
}

/// Runs `git <args>` in `cwd`. Platform crates provide the real implementation.
pub trait CommandRunner: Send + Sync {
    fn run(&self, cwd: &Path, args: &[&str]) -> std::io::Result<CommandOutput>;
}

impl<T: CommandRunner + ?Sized> CommandRunner for Arc<T> {
    fn run(&self, cwd: &Path, args: &[&str]) -> std::io::Result<CommandOutput> {
        (**self).run(cwd, args)
    }
}

impl<T: CommandRunner + ?Sized> CommandRunner for &T {
    fn run(&self, cwd: &Path, args: &[&str]) -> std::io::Result<CommandOutput> {
        (**self).run(cwd, args)
    }
}

impl<T: CommandRunner + ?Sized> CommandRunner for Box<T> {
    fn run(&self, cwd: &Path, args: &[&str]) -> std::io::Result<CommandOutput> {
        (**self).run(cwd, args)
    }
}

/// Errors from managed worktree operations.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WorktreeError {
    #[error("not a git repository")]
    NotARepository,
    #[error("invalid branch name")]
    InvalidBranch,
    #[error("destination already exists")]
    DestinationExists,
    #[error("worktree has {dirty_count} uncommitted changes; pass force")]
    DirtyWorktree { dirty_count: u32 },
    #[error("refusing to remove the main worktree")]
    MainWorktree,
    #[error("git.exe not found on PATH")]
    GitNotFound,
    #[error("git {} failed: {}", .args.join(" "), .stderr.trim())]
    GitFailed { args: Vec<String>, stderr: String },
}

/// Branch, upstream, ahead/behind and dirty count of a working tree.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitStatus {
    pub branch: String,
    pub upstream: bool,
    pub ahead: u32,
    pub behind: u32,
    pub dirty_count: u32,
}

impl GitStatus {
    /// Parses `git status --porcelain=v2 --branch`; `None` without a `# branch.head` header.
    pub fn parse(porcelain_v2: &str) -> Option<GitStatus> {
        let mut head: Option<String> = None;
        let mut oid: Option<String> = None;
        let mut status = GitStatus::default();
        for raw in porcelain_v2.lines() {
            let line = raw.trim_end_matches('\r');
            if line.is_empty() {
                continue;
            }
            if let Some(rest) = line.strip_prefix("# branch.head ") {
                head = Some(rest.trim().to_string());
            } else if let Some(rest) = line.strip_prefix("# branch.oid ") {
                oid = Some(rest.trim().to_string());
            } else if line.starts_with("# branch.upstream ") {
                status.upstream = true;
            } else if let Some(rest) = line.strip_prefix("# branch.ab ") {
                for part in rest.split_whitespace() {
                    if let Some(n) = part.strip_prefix('+') {
                        status.ahead = n.parse().unwrap_or(0);
                    } else if let Some(n) = part.strip_prefix('-') {
                        status.behind = n.parse().unwrap_or(0);
                    }
                }
            } else if !line.starts_with('#') {
                status.dirty_count += 1;
            }
        }
        let mut head = head?;
        if head == "(detached)" {
            if let Some(oid) = oid {
                head = oid.chars().take(7).collect();
            }
        }
        status.branch = head;
        Some(status)
    }
}

/// One entry of `git worktree list --porcelain`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeInfo {
    pub path: String,
    pub head: Option<String>,
    pub branch: Option<String>,
    pub is_main: bool,
    pub is_bare: bool,
    pub detached: bool,
    pub locked: bool,
    pub prunable: bool,
}

/// Parses `git worktree list --porcelain`. The first entry is the main worktree.
pub fn parse_worktree_list(porcelain: &str) -> Vec<WorktreeInfo> {
    let mut out: Vec<WorktreeInfo> = Vec::new();
    let mut current: Option<WorktreeInfo> = None;
    for raw in porcelain.lines() {
        let line = raw.trim_end_matches('\r');
        if line.trim().is_empty() {
            if let Some(entry) = current.take() {
                out.push(entry);
            }
            continue;
        }
        let (key, value) = match line.split_once(' ') {
            Some((k, v)) => (k, v),
            None => (line, ""),
        };
        if key == "worktree" {
            if let Some(entry) = current.take() {
                out.push(entry);
            }
            current = Some(WorktreeInfo {
                path: normalize_path_display(value),
                ..WorktreeInfo::default()
            });
            continue;
        }
        let Some(entry) = current.as_mut() else {
            continue;
        };
        match key {
            "HEAD" => entry.head = Some(value.trim().to_string()),
            "branch" => {
                let value = value.trim();
                entry.branch = Some(
                    value
                        .strip_prefix("refs/heads/")
                        .unwrap_or(value)
                        .to_string(),
                );
            }
            "bare" => entry.is_bare = true,
            "detached" => entry.detached = true,
            "locked" => entry.locked = true,
            "prunable" => entry.prunable = true,
            _ => {}
        }
    }
    if let Some(entry) = current.take() {
        out.push(entry);
    }
    if let Some(first) = out.first_mut() {
        first.is_main = true;
    }
    out
}

/// Maps a branch name to a single Windows-safe folder name
/// (`agent/claude-20261216-0918` -> `agent-claude-20261216-0918`).
pub fn branch_slug(branch: &str) -> String {
    let mapped: String = branch
        .trim()
        .chars()
        .map(|c| match c {
            '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .collect();
    mapped.trim_matches(|c| c == '-' || c == '.').to_string()
}

/// Managed worktree operations over an injected [`CommandRunner`].
#[derive(Debug, Clone)]
pub struct GitWorktrees<R> {
    runner: R,
}

impl<R: CommandRunner> GitWorktrees<R> {
    pub fn new(runner: R) -> Self {
        Self { runner }
    }

    pub fn runner(&self) -> &R {
        &self.runner
    }

    fn git(&self, cwd: &Path, args: &[&str]) -> Result<CommandOutput, WorktreeError> {
        self.runner.run(cwd, args).map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                WorktreeError::GitNotFound
            } else {
                WorktreeError::GitFailed {
                    args: to_strings(args),
                    stderr: err.to_string(),
                }
            }
        })
    }

    fn git_ok(&self, cwd: &Path, args: &[&str]) -> Result<String, WorktreeError> {
        let output = self.git(cwd, args)?;
        if output.success() {
            Ok(output.stdout)
        } else if is_not_a_repo(&output.stderr) {
            Err(WorktreeError::NotARepository)
        } else {
            Err(WorktreeError::GitFailed {
                args: to_strings(args),
                stderr: output.stderr.trim().to_string(),
            })
        }
    }

    /// Top-level folder of the work tree containing `path`.
    pub fn repo_root(&self, path: impl AsRef<Path>) -> Option<PathBuf> {
        let out = self
            .git_ok(path.as_ref(), &["rev-parse", "--show-toplevel"])
            .ok()?;
        let root = normalize_path_display(out.trim());
        (!root.is_empty()).then(|| PathBuf::from(root))
    }

    /// Current branch name; `None` for a detached head or a non-repository.
    pub fn current_branch(&self, path: impl AsRef<Path>) -> Option<String> {
        let out = self
            .git_ok(path.as_ref(), &["rev-parse", "--abbrev-ref", "HEAD"])
            .ok()?;
        let branch = out.trim();
        (!branch.is_empty() && branch != "HEAD").then(|| branch.to_string())
    }

    /// Branch, ahead/behind and dirty count from `git status --porcelain=v2 --branch`.
    pub fn status(&self, path: impl AsRef<Path>) -> Result<GitStatus, WorktreeError> {
        let out = self.git_ok(path.as_ref(), &["status", "--porcelain=v2", "--branch"])?;
        GitStatus::parse(&out).ok_or(WorktreeError::NotARepository)
    }

    /// All worktrees of the repository containing `repo_root`.
    pub fn list(&self, repo_root: impl AsRef<Path>) -> Result<Vec<WorktreeInfo>, WorktreeError> {
        let out = self.git_ok(repo_root.as_ref(), &["worktree", "list", "--porcelain"])?;
        Ok(parse_worktree_list(&out))
    }

    /// Default destination: `<worktrees_base>\<main-checkout-leaf>\<branch_slug>`.
    pub fn default_destination(
        &self,
        repo_root: impl AsRef<Path>,
        branch: &str,
        worktrees_base: impl AsRef<Path>,
    ) -> PathBuf {
        let repo_root = repo_root.as_ref();
        let main = self
            .list(repo_root)
            .ok()
            .and_then(|list| list.into_iter().find(|w| w.is_main))
            .map(|w| w.path)
            .unwrap_or_else(|| repo_root.to_string_lossy().into_owned());
        let base = normalize_path_display(&worktrees_base.as_ref().to_string_lossy());
        PathBuf::from(base)
            .join(path_leaf_name(&main))
            .join(branch_slug(branch))
    }

    /// Creates a worktree for `branch` (new from `base`, or an existing branch) and
    /// returns its normalized path. Never overwrites an existing destination.
    pub fn create(
        &self,
        repo_root: impl AsRef<Path>,
        branch: &str,
        base: Option<&str>,
        location: Option<&Path>,
        worktrees_base: impl AsRef<Path>,
    ) -> Result<PathBuf, WorktreeError> {
        let repo_root = repo_root.as_ref();
        let branch = branch.trim();
        if branch.is_empty() || branch_slug(branch).is_empty() {
            return Err(WorktreeError::InvalidBranch);
        }
        let check = self.git(repo_root, &["check-ref-format", "--branch", branch])?;
        if !check.success() {
            return Err(WorktreeError::InvalidBranch);
        }

        let dest = match location {
            Some(loc) => PathBuf::from(normalize_path_display(&loc.to_string_lossy())),
            None => self.default_destination(repo_root, branch, worktrees_base),
        };
        let dest_str = dest.to_string_lossy().into_owned();
        let listed = self
            .list(repo_root)
            .map(|list| list.iter().any(|w| paths_equal_ci(&w.path, &dest_str)))
            .unwrap_or(false);
        if listed || dest.exists() {
            return Err(WorktreeError::DestinationExists);
        }

        let branch_ref = format!("refs/heads/{branch}");
        let exists = self
            .git(
                repo_root,
                &["rev-parse", "--verify", "--quiet", &branch_ref],
            )?
            .success();
        let mut args: Vec<&str> = vec!["worktree", "add"];
        if exists {
            args.push(&dest_str);
            args.push(branch);
        } else {
            args.push("-b");
            args.push(branch);
            args.push(&dest_str);
            if let Some(base) = base.map(str::trim).filter(|b| !b.is_empty()) {
                args.push(base);
            }
        }
        self.git_ok(repo_root, &args)?;
        Ok(dest)
    }

    /// Removes a linked worktree. Refuses the main worktree and dirty trees unless
    /// `force`. Never deletes the branch.
    pub fn remove(&self, path: impl AsRef<Path>, force: bool) -> Result<(), WorktreeError> {
        let path_str = normalize_path_display(&path.as_ref().to_string_lossy());
        let path = PathBuf::from(&path_str);
        let mut cwd = path.clone();
        match self.list(&path) {
            Ok(list) => {
                if let Some(main) = list.iter().find(|w| w.is_main) {
                    if paths_equal_ci(&main.path, &path_str) {
                        return Err(WorktreeError::MainWorktree);
                    }
                    // Run from the main checkout so git's own cwd never locks the target.
                    cwd = PathBuf::from(&main.path);
                }
            }
            Err(WorktreeError::GitNotFound) => return Err(WorktreeError::GitNotFound),
            Err(_) => {}
        }
        if !force {
            let status = self.status(&path)?;
            if status.dirty_count > 0 {
                return Err(WorktreeError::DirtyWorktree {
                    dirty_count: status.dirty_count,
                });
            }
        }
        let mut args: Vec<&str> = vec!["worktree", "remove"];
        if force {
            args.push("--force");
        }
        args.push(&path_str);
        self.git_ok(&cwd, &args)?;
        Ok(())
    }
}

fn to_strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| s.to_string()).collect()
}

fn is_not_a_repo(stderr: &str) -> bool {
    stderr.to_ascii_lowercase().contains("not a git repository")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Scripted {
        responses: Vec<(Vec<String>, CommandOutput)>,
        calls: Mutex<Vec<Vec<String>>>,
    }

    impl Scripted {
        fn on(mut self, args: &[&str], out: CommandOutput) -> Self {
            self.responses.push((to_strings(args), out));
            self
        }
        fn calls(&self) -> Vec<Vec<String>> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl CommandRunner for Scripted {
        fn run(&self, _cwd: &Path, args: &[&str]) -> std::io::Result<CommandOutput> {
            let args = to_strings(args);
            self.calls.lock().unwrap().push(args.clone());
            Ok(self
                .responses
                .iter()
                .find(|(a, _)| *a == args)
                .map(|(_, o)| o.clone())
                .unwrap_or_else(|| CommandOutput::failed(1, "unscripted")))
        }
    }

    const LIST: &str = "worktree C:/Users/a b/repo\r\nHEAD 1111111111111111\r\nbranch refs/heads/main\r\n\r\nworktree C:/Users/a b/wt/feat\r\nHEAD 2222\r\ndetached\r\nlocked reason\r\nprunable gone\r\n\r\nworktree D:/bare\r\nbare\r\n";

    #[test]
    fn parses_status_variants() {
        let s = GitStatus::parse("# branch.oid abc\n# branch.head main\n# branch.upstream origin/main\n# branch.ab +2 -1\n").unwrap();
        assert_eq!(
            (
                s.branch.as_str(),
                s.upstream,
                s.ahead,
                s.behind,
                s.dirty_count
            ),
            ("main", true, 2, 1, 0)
        );
        let d = GitStatus::parse("# branch.oid 0123456789abcdef\r\n# branch.head (detached)\r\n1 .M N... 1 2 3 a b f.rs\r\n? new.txt\r\n").unwrap();
        assert_eq!(d.branch, "0123456");
        assert!(!d.upstream);
        assert_eq!(d.dirty_count, 2);
        assert!(GitStatus::parse("").is_none());
    }

    #[test]
    fn parses_worktree_list() {
        let list = parse_worktree_list(LIST);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].path, r"C:\Users\a b\repo");
        assert!(list[0].is_main);
        assert_eq!(list[0].branch.as_deref(), Some("main"));
        assert!(list[1].detached && list[1].locked && list[1].prunable && !list[1].is_main);
        assert!(list[2].is_bare);
    }

    #[test]
    fn slugs_branches() {
        assert_eq!(
            branch_slug("agent/claude-20261216-0918"),
            "agent-claude-20261216-0918"
        );
        assert_eq!(branch_slug(r"feat/a\b:c"), "feat-a-b-c");
        assert_eq!(branch_slug("/.x?*/"), "x");
    }

    #[test]
    fn creates_new_and_existing_branches() {
        let base = std::env::temp_dir().join("atlasterm-core-wt-unit-none");
        let expected = base.join("repo").join("feat-x");
        let expected_str = expected.to_string_lossy().into_owned();
        let runner = Scripted::default()
            .on(
                &["check-ref-format", "--branch", "feat/x"],
                CommandOutput::ok("feat/x"),
            )
            .on(
                &["worktree", "list", "--porcelain"],
                CommandOutput::ok(LIST),
            )
            .on(
                &["worktree", "add", "-b", "feat/x", &expected_str, "main"],
                CommandOutput::ok(""),
            )
            .on(
                &["worktree", "add", &expected_str, "feat/x"],
                CommandOutput::ok(""),
            );
        let wt = GitWorktrees::new(&runner);
        let dest = wt
            .create(r"C:\Users\a b\repo", "feat/x", Some("main"), None, &base)
            .unwrap();
        assert_eq!(dest, base.join("repo").join("feat-x"));
        let last = runner.calls().pop().unwrap();
        assert_eq!(
            last,
            to_strings(&[
                "worktree",
                "add",
                "-b",
                "feat/x",
                &dest.to_string_lossy(),
                "main"
            ])
        );

        let mut runner = runner.on(
            &["rev-parse", "--verify", "--quiet", "refs/heads/feat/x"],
            CommandOutput::ok("abc"),
        );
        runner.responses.rotate_right(1);
        let wt = GitWorktrees::new(&runner);
        let dest = wt
            .create(r"C:\Users\a b\repo", "feat/x", Some("main"), None, &base)
            .unwrap();
        let last = runner.calls().pop().unwrap();
        assert_eq!(
            last,
            to_strings(&["worktree", "add", &dest.to_string_lossy(), "feat/x"])
        );

        let bad = Scripted::default();
        assert_eq!(
            GitWorktrees::new(&bad).create("C:\\r", "a..b", None, None, &base),
            Err(WorktreeError::InvalidBranch)
        );
        let existing = std::env::temp_dir();
        let r = Scripted::default().on(
            &["check-ref-format", "--branch", "x"],
            CommandOutput::ok("x"),
        );
        assert_eq!(
            GitWorktrees::new(&r).create("C:\\r", "x", None, Some(&existing), &base),
            Err(WorktreeError::DestinationExists)
        );
    }

    #[test]
    fn remove_refuses_dirty_and_main_and_never_deletes_branches() {
        let dirty = Scripted::default()
            .on(
                &["worktree", "list", "--porcelain"],
                CommandOutput::ok(LIST),
            )
            .on(
                &["status", "--porcelain=v2", "--branch"],
                CommandOutput::ok("# branch.head x\n? a\n? b\n"),
            );
        let wt = GitWorktrees::new(&dirty);
        assert_eq!(
            wt.remove(r"C:\Users\a b\wt\feat", false),
            Err(WorktreeError::DirtyWorktree { dirty_count: 2 })
        );
        assert!(!dirty
            .calls()
            .iter()
            .any(|c| c.contains(&"remove".to_string())));
        assert_eq!(
            wt.remove("c:/users/a b/repo/", true),
            Err(WorktreeError::MainWorktree)
        );

        let forced = dirty.on(
            &["worktree", "remove", "--force", r"C:\Users\a b\wt\feat"],
            CommandOutput::ok(""),
        );
        GitWorktrees::new(&forced)
            .remove(r"C:\Users\a b\wt\feat", true)
            .unwrap();
        assert!(forced
            .calls()
            .iter()
            .all(|c| !c.contains(&"branch".to_string())));
    }

    #[test]
    fn maps_missing_git() {
        struct Missing;
        impl CommandRunner for Missing {
            fn run(&self, _: &Path, _: &[&str]) -> std::io::Result<CommandOutput> {
                Err(std::io::Error::from(std::io::ErrorKind::NotFound))
            }
        }
        assert_eq!(
            GitWorktrees::new(Missing).status("C:\\x"),
            Err(WorktreeError::GitNotFound)
        );
        assert_eq!(GitWorktrees::new(Missing).repo_root("C:\\x"), None);
    }
}
