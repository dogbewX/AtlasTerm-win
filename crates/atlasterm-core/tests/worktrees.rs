//! Acceptance tests for `git::worktrees` (spec Requirements 1–4, criterion 1).
//! Every git call goes through a scripted `CommandRunner` (argv -> canned output).

#[path = "support/git.rs"]
mod support;

use atlasterm_core::git::{
    branch_slug, parse_worktree_list, CommandOutput, CommandRunner, GitStatus, GitWorktrees,
    WorktreeError,
};
use std::path::{Path, PathBuf};
use support::{argv, crlf, fixture, ScriptedRunner};

const LIST: &[&str] = &["worktree", "list", "--porcelain"];
const STATUS: &[&str] = &["status", "--porcelain=v2", "--branch"];
const REPO: &str = r"C:\Users\a b\repo";
const LINKED: &str = r"C:\Users\a b\wt\repo\feat-x";
/// A worktrees base that never exists on disk.
const BASE: &str = r"Z:\atlasterm-test-none\worktrees";

fn status_of(name: &str) -> GitStatus {
    GitStatus::parse(&fixture(name)).expect("status parses")
}

fn no_branch_deletion(runner: &ScriptedRunner) {
    for call in runner.calls() {
        assert!(
            !call.iter().any(|a| a == "branch"),
            "argv must never contain `branch`: {call:?}"
        );
        assert!(
            !call.iter().any(|a| a == "-d" || a == "-D"),
            "argv must never delete a branch: {call:?}"
        );
    }
}

// --- Status parsing ---------------------------------------------------------

#[test]
fn status_with_upstream() {
    let s = status_of("status_upstream.txt");
    assert_eq!(
        s,
        GitStatus {
            branch: "main".into(),
            upstream: true,
            ahead: 3,
            behind: 1,
            dirty_count: 0,
        }
    );
}

#[test]
fn status_without_upstream() {
    let s = status_of("status_no_upstream.txt");
    assert_eq!(s.branch, "agent/claude-20261216-0918");
    assert!(!s.upstream);
    assert_eq!((s.ahead, s.behind, s.dirty_count), (0, 0, 0));
}

#[test]
fn status_detached_uses_short_oid() {
    let s = status_of("status_detached.txt");
    assert_eq!(s.branch, "0123456");
    assert_eq!(s.branch.len(), 7);
    assert!(!s.upstream);
}

#[test]
fn status_dirty_counts_modified_renamed_and_untracked() {
    let s = status_of("status_dirty.txt");
    assert_eq!(s.branch, "main");
    assert!(s.upstream);
    assert_eq!((s.ahead, s.behind), (0, 2));
    assert_eq!(s.dirty_count, 5);
}

#[test]
fn status_dirty_crlf_matches_lf() {
    let lf = status_of("status_dirty.txt");
    let crlf = GitStatus::parse(&crlf(&fixture("status_dirty.txt"))).unwrap();
    assert_eq!(crlf, lf);
    assert_eq!(crlf.branch, "main", "no trailing \\r in the branch");
}

#[test]
fn status_serializes_camel_case() {
    let json = serde_json::to_value(status_of("status_dirty.txt")).unwrap();
    assert_eq!(json["dirtyCount"], 5);
    assert_eq!(json["behind"], 2);
}

#[test]
fn status_goes_through_runner() {
    let runner = ScriptedRunner::new().ok(STATUS, &crlf(&fixture("status_upstream.txt")));
    let s = GitWorktrees::new(&runner).status(REPO).unwrap();
    assert_eq!((s.branch.as_str(), s.ahead, s.behind), ("main", 3, 1));
    assert_eq!(runner.calls(), vec![argv(STATUS)]);
}

// --- List parsing -----------------------------------------------------------

#[test]
fn list_parses_paths_and_flags() {
    let list = parse_worktree_list(&fixture("worktree_list.txt"));
    assert_eq!(list.len(), 4);

    assert_eq!(list[0].path, r"C:\Users\a b\repo");
    assert!(list[0].is_main);
    assert_eq!(list[0].branch.as_deref(), Some("main"));
    assert_eq!(
        list[0].head.as_deref(),
        Some("1111111111111111111111111111111111111111")
    );

    assert_eq!(list[1].path, r"C:\Users\a b\wt\repo\feat-x");
    assert_eq!(list[1].branch.as_deref(), Some("feat/x"));
    assert!(list[1].locked && !list[1].is_main && !list[1].detached);

    assert_eq!(list[2].path, r"C:\Users\a b\wt\repo\detached");
    assert!(list[2].detached && list[2].prunable);
    assert_eq!(list[2].branch, None);

    assert_eq!(list[3].path, r"D:\mirrors\bare.git");
    assert!(list[3].is_bare);

    assert_eq!(list.iter().filter(|w| w.is_main).count(), 1);
}

#[test]
fn list_crlf_and_runner() {
    let runner = ScriptedRunner::new().ok(LIST, &crlf(&fixture("worktree_list.txt")));
    let list = GitWorktrees::new(&runner).list(REPO).unwrap();
    assert_eq!(list, parse_worktree_list(&fixture("worktree_list.txt")));
    assert_eq!(list[0].path, r"C:\Users\a b\repo");
}

#[test]
fn repo_root_and_current_branch() {
    let runner = ScriptedRunner::new()
        .ok(&["rev-parse", "--show-toplevel"], "C:/Users/a b/repo\n")
        .ok(&["rev-parse", "--abbrev-ref", "HEAD"], "feat/x\r\n");
    let wt = GitWorktrees::new(&runner);
    assert_eq!(wt.repo_root(REPO), Some(PathBuf::from(REPO)));
    assert_eq!(wt.current_branch(REPO).as_deref(), Some("feat/x"));

    let detached = ScriptedRunner::new().ok(&["rev-parse", "--abbrev-ref", "HEAD"], "HEAD\n");
    assert_eq!(GitWorktrees::new(&detached).current_branch(REPO), None);

    let outside = ScriptedRunner::new().fail(
        &["rev-parse", "--show-toplevel"],
        128,
        "fatal: not a git repository (or any of the parent directories): .git",
    );
    assert_eq!(GitWorktrees::new(&outside).repo_root(r"C:\tmp"), None);
}

#[test]
fn missing_git_maps_to_git_not_found() {
    struct Missing;
    impl CommandRunner for Missing {
        fn run(&self, _: &Path, _: &[&str]) -> std::io::Result<CommandOutput> {
            Err(std::io::ErrorKind::NotFound.into())
        }
    }
    let wt = GitWorktrees::new(Missing);
    assert_eq!(wt.status(REPO), Err(WorktreeError::GitNotFound));
    assert_eq!(wt.list(REPO), Err(WorktreeError::GitNotFound));
}

// --- Slugging ---------------------------------------------------------------

#[test]
fn branch_slug_cases() {
    assert_eq!(
        branch_slug("agent/claude-20261216-0918"),
        "agent-claude-20261216-0918"
    );
    assert_eq!(branch_slug(r"feat/a\b:c"), "feat-a-b-c");
    assert_eq!(branch_slug(r#"a<b>c"d|e?f*g"#), "a-b-c-d-e-f-g");
    assert_eq!(branch_slug("/lead/trail/"), "lead-trail");
    assert_eq!(branch_slug(".hidden."), "hidden");
    assert_eq!(branch_slug("main"), "main");
}

// --- Create -----------------------------------------------------------------

fn default_dest() -> PathBuf {
    PathBuf::from(BASE).join("repo").join("feat-x")
}

fn create_runner() -> ScriptedRunner {
    ScriptedRunner::new()
        .ok(&["check-ref-format", "--branch", "feat/x"], "feat/x\n")
        .ok(LIST, &fixture("worktree_list.txt"))
        .fail(
            &["rev-parse", "--verify", "--quiet", "refs/heads/feat/x"],
            1,
            "",
        )
}

#[test]
fn default_destination_is_base_repo_leaf_slug() {
    let runner = create_runner();
    let wt = GitWorktrees::new(&runner);
    // Even from a linked worktree, the leaf comes from the main checkout.
    assert_eq!(
        wt.default_destination(LINKED, "feat/x", BASE),
        default_dest()
    );
    assert_eq!(
        wt.default_destination(REPO, "agent/claude-20261216-0918", BASE),
        PathBuf::from(r"Z:\atlasterm-test-none\worktrees\repo\agent-claude-20261216-0918")
    );
}

#[test]
fn create_new_branch_from_base() {
    let dest = default_dest();
    let dest_s = dest.to_string_lossy().into_owned();
    let add = ["worktree", "add", "-b", "feat/x", dest_s.as_str(), "main"];
    let runner = create_runner().ok(&add, "");
    let got = GitWorktrees::new(&runner)
        .create(REPO, "feat/x", Some("main"), None, BASE)
        .unwrap();
    assert_eq!(got, dest);
    assert_eq!(runner.calls().last(), Some(&argv(&add)));
    assert!(runner.saw(&["check-ref-format", "--branch", "feat/x"]));
    no_branch_deletion(&runner);
}

#[test]
fn create_new_branch_without_base_omits_it() {
    let dest = default_dest();
    let dest_s = dest.to_string_lossy().into_owned();
    let add = ["worktree", "add", "-b", "feat/x", dest_s.as_str()];
    let runner = create_runner().ok(&add, "");
    GitWorktrees::new(&runner)
        .create(REPO, "feat/x", None, None, BASE)
        .unwrap();
    assert_eq!(runner.calls().last(), Some(&argv(&add)));
}

#[test]
fn create_existing_branch_checks_it_out() {
    let dest = default_dest();
    let dest_s = dest.to_string_lossy().into_owned();
    let add = ["worktree", "add", dest_s.as_str(), "feat/x"];
    let runner = create_runner()
        .ok(
            &["rev-parse", "--verify", "--quiet", "refs/heads/feat/x"],
            "2222222222222222222222222222222222222222\n",
        )
        .ok(&add, "");
    let got = GitWorktrees::new(&runner)
        .create(REPO, "feat/x", Some("main"), None, BASE)
        .unwrap();
    assert_eq!(got, dest);
    assert_eq!(runner.calls().last(), Some(&argv(&add)));
    assert!(!runner.calls().iter().any(|c| c.contains(&"-b".to_string())));
}

#[test]
fn create_custom_location_is_normalized() {
    let add = [
        "worktree",
        "add",
        "-b",
        "feat/x",
        r"Z:\elsewhere\my wt",
        "main",
    ];
    let runner = create_runner().ok(&add, "");
    let got = GitWorktrees::new(&runner)
        .create(
            REPO,
            "feat/x",
            Some("main"),
            Some(Path::new("Z:/elsewhere/my wt")),
            BASE,
        )
        .unwrap();
    assert_eq!(got, PathBuf::from(r"Z:\elsewhere\my wt"));
    assert_eq!(runner.calls().last(), Some(&argv(&add)));
}

#[test]
fn create_refuses_existing_destination() {
    // A folder that exists on disk.
    let on_disk = Path::new(env!("CARGO_MANIFEST_DIR"));
    let runner = create_runner();
    assert_eq!(
        GitWorktrees::new(&runner).create(REPO, "feat/x", None, Some(on_disk), BASE),
        Err(WorktreeError::DestinationExists)
    );
    // A path git already tracks as a worktree.
    assert_eq!(
        GitWorktrees::new(&runner).create(
            REPO,
            "feat/x",
            None,
            Some(Path::new("C:/Users/a b/wt/repo/feat-x")),
            BASE
        ),
        Err(WorktreeError::DestinationExists)
    );
    assert!(
        !runner
            .calls()
            .iter()
            .any(|c| c.starts_with(&argv(&["worktree", "add"]))),
        "never runs worktree add over an existing destination"
    );
}

#[test]
fn create_rejects_invalid_branch() {
    let runner = ScriptedRunner::new()
        .fail(
            &["check-ref-format", "--branch", "bad..name"],
            1,
            "fatal: 'bad..name' is not a valid branch name",
        )
        .ok(LIST, &fixture("worktree_list.txt"));
    assert_eq!(
        GitWorktrees::new(&runner).create(REPO, "bad..name", None, None, BASE),
        Err(WorktreeError::InvalidBranch)
    );
    assert!(!runner
        .calls()
        .iter()
        .any(|c| c.starts_with(&argv(&["worktree", "add"]))));

    let empty = ScriptedRunner::new();
    assert_eq!(
        GitWorktrees::new(&empty).create(REPO, "  ", None, None, BASE),
        Err(WorktreeError::InvalidBranch)
    );
}

// --- Remove -----------------------------------------------------------------

fn remove_runner(status_fixture: &str) -> ScriptedRunner {
    ScriptedRunner::new()
        .ok(LIST, &fixture("worktree_list.txt"))
        .ok(STATUS, &fixture(status_fixture))
        .ok(&["worktree", "remove", LINKED], "")
        .ok(&["worktree", "remove", "--force", LINKED], "")
}

fn saw_worktree_remove(runner: &ScriptedRunner) -> bool {
    runner
        .calls()
        .iter()
        .any(|c| c.starts_with(&argv(&["worktree", "remove"])))
}

#[test]
fn remove_dirty_without_force_is_refused() {
    let runner = remove_runner("status_dirty.txt");
    assert_eq!(
        GitWorktrees::new(&runner).remove(LINKED, false),
        Err(WorktreeError::DirtyWorktree { dirty_count: 5 })
    );
    assert!(!saw_worktree_remove(&runner));
    no_branch_deletion(&runner);
}

#[test]
fn remove_dirty_with_force_runs_force_remove() {
    let runner = remove_runner("status_dirty.txt");
    GitWorktrees::new(&runner).remove(LINKED, true).unwrap();
    let (cwd, last) = runner.calls_with_cwd().pop().unwrap();
    assert_eq!(last, argv(&["worktree", "remove", "--force", LINKED]));
    assert_eq!(cwd, PathBuf::from(REPO), "runs from the main checkout");
    no_branch_deletion(&runner);
}

#[test]
fn remove_clean_without_force() {
    let runner = remove_runner("status_upstream.txt");
    GitWorktrees::new(&runner)
        .remove("C:/Users/a b/wt/repo/feat-x", false)
        .unwrap();
    assert_eq!(
        runner.calls().last(),
        Some(&argv(&["worktree", "remove", LINKED]))
    );
    no_branch_deletion(&runner);
}

#[test]
fn remove_refuses_main_worktree() {
    let runner = remove_runner("status_upstream.txt");
    let wt = GitWorktrees::new(&runner);
    assert_eq!(wt.remove(REPO, true), Err(WorktreeError::MainWorktree));
    assert_eq!(
        wt.remove("c:/users/a b/repo/", false),
        Err(WorktreeError::MainWorktree)
    );
    assert!(!saw_worktree_remove(&runner));
    no_branch_deletion(&runner);
}

#[test]
fn remove_surfaces_git_failure() {
    let runner = ScriptedRunner::new()
        .ok(LIST, &fixture("worktree_list.txt"))
        .fail(
            &["worktree", "remove", "--force", LINKED],
            128,
            "fatal: cannot remove a locked working tree",
        );
    let err = GitWorktrees::new(&runner).remove(LINKED, true).unwrap_err();
    assert!(matches!(err, WorktreeError::GitFailed { .. }), "{err:?}");
    no_branch_deletion(&runner);
}
