//! Spec 06 (app-wiring) acceptance criterion 1: `cargo test -p atlasterm-app worktree`.
//!
//! - `merge_worktree_env`: section env applied, request keys (`ATLASTERM_*`) win.
//! - `WorktreeService::create` with a scripted git runner, an in-memory `BootstrapFs`, a
//!   recording auto-command sink and `SessionManager::in_dir` on a temp dir.
//! - `WorktreeService::remove`: dirty without force changes nothing and never runs
//!   `worktree remove`; a clean tree removes the section; links are unlinked before git runs;
//!   the branch is never deleted.
//!
//! No real `git.exe` is spawned and nothing outside the per-test temp dir is touched.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use atlasterm_app_lib::session_manager::SessionManager;
use atlasterm_app_lib::worktree_service::{
    merge_worktree_env, AutoCommandSink, CreateWorktreeRequest, WorktreeService,
};
use atlasterm_core::agents::{build_launch_command, bundled_manifests, ShellQuotingStyle};
use atlasterm_core::api::WorktreeRuntimeError;
use atlasterm_core::git::{
    sequence_commands, BootstrapFs, CommandOutput, CommandRunner, NoopGitProbe, WorktreeError,
};
use atlasterm_core::session::{MutationOutcome, PaneShellSpec, WorktreeBootstrapState};
use atlasterm_core::terminal::{ShellKind, ShellProfile};

const REPO: &str = r"C:\fake\repo";
const WT: &str = r"C:\fake\worktrees\repo\feature-x";

// ---------------------------------------------------------------------------
// Temp dir
// ---------------------------------------------------------------------------

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "atlasterm-worktree-svc-{tag}-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // The session autosave is debounced (~400 ms) on a background thread; let it land
        // first so it cannot recreate the dir after cleanup.
        std::thread::sleep(Duration::from_millis(600));
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// ---------------------------------------------------------------------------
// Shared event log (orders git calls against fs/pane events)
// ---------------------------------------------------------------------------

type Events = Arc<Mutex<Vec<String>>>;

fn events() -> Events {
    Arc::new(Mutex::new(Vec::new()))
}

fn snapshot_events(ev: &Events) -> Vec<String> {
    ev.lock().unwrap().clone()
}

// ---------------------------------------------------------------------------
// Scripted git runner
// ---------------------------------------------------------------------------

/// Matches `git` invocations by space-joined argument prefix; first rule wins.
/// Unmatched commands fail like git outside a repository.
struct ScriptedRunner {
    rules: Mutex<Vec<(String, CommandOutput)>>,
    calls: Mutex<Vec<Vec<String>>>,
    events: Events,
}

impl ScriptedRunner {
    fn new(events: &Events) -> Arc<Self> {
        Arc::new(Self {
            rules: Mutex::new(Vec::new()),
            calls: Mutex::new(Vec::new()),
            events: Arc::clone(events),
        })
    }

    fn on(self: &Arc<Self>, prefix: &str, output: CommandOutput) -> Arc<Self> {
        self.rules
            .lock()
            .unwrap()
            .push((prefix.to_string(), output));
        Arc::clone(self)
    }

    fn calls(&self) -> Vec<Vec<String>> {
        self.calls.lock().unwrap().clone()
    }

    fn ran(&self, prefix: &[&str]) -> bool {
        self.calls()
            .iter()
            .any(|c| c.len() >= prefix.len() && c.iter().zip(prefix).all(|(a, b)| a == b))
    }

    fn count(&self, prefix: &[&str]) -> usize {
        self.calls()
            .iter()
            .filter(|c| c.len() >= prefix.len() && c.iter().zip(prefix).all(|(a, b)| a == b))
            .count()
    }
}

impl CommandRunner for ScriptedRunner {
    fn run(&self, _cwd: &Path, args: &[&str]) -> std::io::Result<CommandOutput> {
        let joined = args.join(" ");
        self.calls
            .lock()
            .unwrap()
            .push(args.iter().map(|s| s.to_string()).collect());
        self.events.lock().unwrap().push(format!("git {joined}"));
        let rules = self.rules.lock().unwrap();
        for (prefix, out) in rules.iter() {
            if joined.starts_with(prefix.as_str()) {
                return Ok(out.clone());
            }
        }
        Ok(CommandOutput::failed(
            128,
            "fatal: not a git repository (or any of the parent directories): .git",
        ))
    }
}

fn worktree_list_porcelain() -> String {
    "worktree C:/fake/repo\nHEAD 1111111111111111111111111111111111111111\nbranch refs/heads/main\n\n\
     worktree C:/fake/worktrees/repo/feature-x\nHEAD 2222222222222222222222222222222222222222\nbranch refs/heads/feature/x\n\n"
        .to_string()
}

const CLEAN_STATUS: &str =
    "# branch.oid 2222222222222222222222222222222222222222\r\n# branch.head feature/x\r\n";

const DIRTY_STATUS: &str = "# branch.oid 2222222222222222222222222222222222222222\n\
# branch.head feature/x\n\
1 .M N... 100644 100644 100644 aaaaaaa aaaaaaa src/main.rs\n\
? scratch.txt\n";

/// Runner scripted for `create` of a brand-new branch from the main checkout.
fn create_runner(ev: &Events) -> Arc<ScriptedRunner> {
    ScriptedRunner::new(ev)
        .on("rev-parse --show-toplevel", CommandOutput::ok("C:/fake/repo\n"))
        .on("rev-parse --abbrev-ref HEAD", CommandOutput::ok("main\n"))
        .on("check-ref-format", CommandOutput::ok("ok\n"))
        .on(
            "worktree list --porcelain",
            CommandOutput::ok(
                "worktree C:/fake/repo\nHEAD 1111111111111111111111111111111111111111\nbranch refs/heads/main\n\n",
            ),
        )
        .on("rev-parse --verify --quiet", CommandOutput::failed(1, ""))
        .on("worktree add", CommandOutput::ok(""))
        .on("status", CommandOutput::ok(CLEAN_STATUS))
}

/// Runner scripted for `remove` of the linked worktree at [`WT`].
fn remove_runner(ev: &Events, status: &str) -> Arc<ScriptedRunner> {
    ScriptedRunner::new(ev)
        .on("status", CommandOutput::ok(status))
        .on("worktree list --porcelain", CommandOutput::ok(worktree_list_porcelain()))
        .on(
            "rev-parse --show-toplevel",
            CommandOutput::ok("C:/fake/worktrees/repo/feature-x\n"),
        )
        .on("worktree remove", CommandOutput::ok(""))
}

// ---------------------------------------------------------------------------
// In-memory BootstrapFs
// ---------------------------------------------------------------------------

fn key(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

struct FakeFs {
    files: Mutex<HashMap<String, String>>,
    dirs: Mutex<BTreeSet<String>>,
    links: Mutex<BTreeSet<String>>,
    events: Events,
}

impl FakeFs {
    fn new(events: &Events) -> Arc<Self> {
        Arc::new(Self {
            files: Mutex::new(HashMap::new()),
            dirs: Mutex::new(BTreeSet::new()),
            links: Mutex::new(BTreeSet::new()),
            events: Arc::clone(events),
        })
    }

    fn file(self: &Arc<Self>, path: &str, content: &str) -> Arc<Self> {
        self.files
            .lock()
            .unwrap()
            .insert(key(Path::new(path)), content.to_string());
        Arc::clone(self)
    }

    fn dir(self: &Arc<Self>, path: &str) -> Arc<Self> {
        self.dirs.lock().unwrap().insert(key(Path::new(path)));
        Arc::clone(self)
    }

    fn link_dir(self: &Arc<Self>, path: &str) -> Arc<Self> {
        let k = key(Path::new(path));
        self.dirs.lock().unwrap().insert(k.clone());
        self.links.lock().unwrap().insert(k);
        Arc::clone(self)
    }

    fn has_link(&self, path: &str) -> bool {
        self.links.lock().unwrap().contains(&key(Path::new(path)))
    }

    fn log(&self, line: String) {
        self.events.lock().unwrap().push(line);
    }
}

impl BootstrapFs for FakeFs {
    fn exists(&self, path: &Path) -> bool {
        let k = key(path);
        self.files.lock().unwrap().contains_key(&k)
            || self.dirs.lock().unwrap().contains(&k)
            || self.links.lock().unwrap().contains(&k)
    }
    fn is_dir(&self, path: &Path) -> bool {
        self.dirs.lock().unwrap().contains(&key(path))
    }
    fn canonicalize(&self, path: &Path) -> std::io::Result<PathBuf> {
        if self.exists(path) {
            Ok(PathBuf::from(path.to_string_lossy().replace('/', "\\")))
        } else {
            Err(std::io::Error::from(std::io::ErrorKind::NotFound))
        }
    }
    fn read_to_string(&self, path: &Path) -> std::io::Result<String> {
        self.files
            .lock()
            .unwrap()
            .get(&key(path))
            .cloned()
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))
    }
    fn create_dir_all(&self, path: &Path) -> std::io::Result<()> {
        self.dirs.lock().unwrap().insert(key(path));
        Ok(())
    }
    fn copy_file(&self, src: &Path, dst: &Path) -> std::io::Result<()> {
        let content = self.read_to_string(src)?;
        self.files.lock().unwrap().insert(key(dst), content);
        self.log(format!("fs copy {}", key(dst)));
        Ok(())
    }
    fn copy_dir_recursive(&self, _src: &Path, dst: &Path) -> std::io::Result<()> {
        self.dirs.lock().unwrap().insert(key(dst));
        self.log(format!("fs copydir {}", key(dst)));
        Ok(())
    }
    fn symlink_dir(&self, _target: &Path, link: &Path) -> std::io::Result<()> {
        let k = key(link);
        self.dirs.lock().unwrap().insert(k.clone());
        self.links.lock().unwrap().insert(k.clone());
        self.log(format!("fs symlink_dir {k}"));
        Ok(())
    }
    fn symlink_file(&self, _target: &Path, link: &Path) -> std::io::Result<()> {
        let k = key(link);
        self.files.lock().unwrap().insert(k.clone(), String::new());
        self.links.lock().unwrap().insert(k.clone());
        self.log(format!("fs symlink_file {k}"));
        Ok(())
    }
    fn junction(&self, _target: &Path, link: &Path) -> std::io::Result<()> {
        let k = key(link);
        self.dirs.lock().unwrap().insert(k.clone());
        self.links.lock().unwrap().insert(k.clone());
        self.log(format!("fs junction {k}"));
        Ok(())
    }
    fn hard_link(&self, src: &Path, dst: &Path) -> std::io::Result<()> {
        self.copy_file(src, dst)
    }
    fn remove_link(&self, path: &Path) -> std::io::Result<()> {
        let k = key(path);
        self.links.lock().unwrap().remove(&k);
        self.dirs.lock().unwrap().remove(&k);
        self.files.lock().unwrap().remove(&k);
        self.log(format!("fs unlink {k}"));
        Ok(())
    }
    fn is_link(&self, path: &Path) -> bool {
        self.links.lock().unwrap().contains(&key(path))
    }
}

const ATLASTERM_YAML: &str = "\
# bootstrap for new worktrees
worktree:
  copy:
    - .env
  link:
    - node_modules
  setup: yarn install
  env:
    PORT: \"3100\"
    APP_MODE: dev
";

/// Fake repo with `.atlasterm.yaml`, a `.env` file and a `node_modules` directory.
fn bootstrap_fs(ev: &Events) -> Arc<FakeFs> {
    FakeFs::new(ev)
        .dir(REPO)
        .file(r"C:\fake\repo\.atlasterm.yaml", ATLASTERM_YAML)
        .file(r"C:\fake\repo\.env", "SECRET=placeholder\n")
        .dir(r"C:\fake\repo\node_modules")
}

// ---------------------------------------------------------------------------
// Session + service helpers
// ---------------------------------------------------------------------------

fn shells() -> Vec<ShellProfile> {
    vec![
        ShellProfile {
            id: "pwsh".to_string(),
            name: "PowerShell 7".to_string(),
            kind: ShellKind::PowerShell7,
            executable: "pwsh.exe".to_string(),
            args: vec!["-NoLogo".to_string()],
            is_default: true,
        },
        ShellProfile {
            id: "cmd".to_string(),
            name: "Command Prompt".to_string(),
            kind: ShellKind::Cmd,
            executable: r"C:\Windows\System32\cmd.exe".to_string(),
            args: Vec::new(),
            is_default: false,
        },
        ShellProfile {
            id: "git-bash".to_string(),
            name: "Git Bash".to_string(),
            kind: ShellKind::GitBash,
            executable: r"C:\Program Files\Git\bin\bash.exe".to_string(),
            args: vec!["--login".to_string(), "-i".to_string()],
            is_default: false,
        },
    ]
}

fn manager(dir: &TempDir) -> SessionManager {
    SessionManager::in_dir(
        dir.0.clone(),
        REPO.to_string(),
        Arc::new(NoopGitProbe),
        shells(),
    )
}

type Sent = Arc<Mutex<Vec<(String, String)>>>;

fn recording_sink(ev: &Events) -> (AutoCommandSink, Sent) {
    let sent: Sent = Arc::new(Mutex::new(Vec::new()));
    let sent2 = Arc::clone(&sent);
    let ev2 = Arc::clone(ev);
    let sink: AutoCommandSink = Arc::new(move |pane: &str, cmd: &str| {
        sent2
            .lock()
            .unwrap()
            .push((pane.to_string(), cmd.to_string()));
        ev2.lock().unwrap().push(format!("auto {cmd}"));
    });
    (sink, sent)
}

fn service(
    runner: &Arc<ScriptedRunner>,
    fs: &Arc<FakeFs>,
    base: &Path,
    sink: AutoCommandSink,
) -> WorktreeService {
    let runner: Arc<dyn CommandRunner> = Arc::clone(runner) as Arc<dyn CommandRunner>;
    let fs: Arc<dyn BootstrapFs> = Arc::clone(fs) as Arc<dyn BootstrapFs>;
    WorktreeService::new(runner, fs, base.to_path_buf(), sink)
}

fn eq_path(a: &str, b: &str) -> bool {
    a.replace('/', "\\")
        .trim_end_matches('\\')
        .eq_ignore_ascii_case(b.replace('/', "\\").trim_end_matches('\\'))
}

fn claude_launch(style: ShellQuotingStyle) -> String {
    let manifests = bundled_manifests().expect("bundled manifests");
    let claude = manifests
        .iter()
        .find(|m| m.id == "claude")
        .expect("claude manifest");
    build_launch_command(claude, style)
}

/// Adds a worktree section rooted at [`WT`] with one pane; returns `(section_id, pane_id)`.
fn add_worktree_section(
    sm: &SessionManager,
    bootstrap: Option<WorktreeBootstrapState>,
) -> (String, String) {
    let payload = sm.mutate(move |m| {
        let created = m.create_section("feature/x", Some(WT));
        let id = created.created_id.clone().expect("section created");
        let tab = m.add_tab(Some(&id), None, PaneShellSpec::default());
        m.set_section_worktree_bootstrap(&id, bootstrap);
        MutationOutcome {
            created_id: Some(id),
            secondary_id: tab.secondary_id,
            closed_pane_ids: Vec::new(),
            changed: true,
        }
    });
    (
        payload.created_id.expect("section id"),
        payload.secondary_id.expect("pane id"),
    )
}

fn session_json(sm: &SessionManager) -> serde_json::Value {
    serde_json::to_value(&sm.snapshot().session).expect("serialize session")
}

// ===========================================================================
// merge_worktree_env
// ===========================================================================

#[test]
fn worktree_merge_env_applies_section_env() {
    let section: BTreeMap<String, String> = [
        ("PORT".to_string(), "3100".to_string()),
        ("APP_MODE".to_string(), "dev".to_string()),
    ]
    .into();
    let request: BTreeMap<String, String> =
        [("ATLASTERM_PANE".to_string(), "pane-1".to_string())].into();
    let merged = merge_worktree_env(&section, &request);
    assert_eq!(merged.get("PORT").map(String::as_str), Some("3100"));
    assert_eq!(merged.get("APP_MODE").map(String::as_str), Some("dev"));
    assert_eq!(merged.get("ATLASTERM_PANE").map(String::as_str), Some("pane-1"));
    assert_eq!(merged.len(), 3);
}

#[test]
fn worktree_merge_env_request_keys_win() {
    let section: BTreeMap<String, String> = [
        ("ATLASTERM_PANE".to_string(), "spoofed".to_string()),
        ("ATLASTERM_SOCKET".to_string(), "spoofed".to_string()),
        ("PORT".to_string(), "3100".to_string()),
    ]
    .into();
    let request: BTreeMap<String, String> = [
        ("ATLASTERM_PANE".to_string(), "pane-real".to_string()),
        (
            "ATLASTERM_SOCKET".to_string(),
            r"\\.\pipe\atlasterm".to_string(),
        ),
        ("PORT".to_string(), "4000".to_string()),
    ]
    .into();
    let merged = merge_worktree_env(&section, &request);
    assert_eq!(merged.get("ATLASTERM_PANE").map(String::as_str), Some("pane-real"));
    assert_eq!(
        merged.get("ATLASTERM_SOCKET").map(String::as_str),
        Some(r"\\.\pipe\atlasterm")
    );
    assert_eq!(merged.get("PORT").map(String::as_str), Some("4000"));
}

#[test]
fn worktree_merge_env_empty_inputs() {
    let empty = BTreeMap::new();
    let request: BTreeMap<String, String> = [("A".to_string(), "1".to_string())].into();
    assert_eq!(merge_worktree_env(&empty, &request), request);
    assert_eq!(merge_worktree_env(&request, &empty), request);
    assert!(merge_worktree_env(&empty, &empty).is_empty());
}

// ===========================================================================
// WorktreeService::create
// ===========================================================================

#[test]
fn worktree_service_create_bootstraps_and_opens_section_with_one_pane() {
    let dir = TempDir::new("create");
    let base = dir.0.join("worktrees");
    let ev = events();
    let runner = create_runner(&ev);
    let fs = bootstrap_fs(&ev);
    let (sink, sent) = recording_sink(&ev);
    let svc = service(&runner, &fs, &base, sink);
    let sm = manager(&dir);
    let sections_before = sm.snapshot().session.workspaces.len();

    let resp = svc
        .create(
            &sm,
            CreateWorktreeRequest {
                repo: REPO.to_string(),
                branch: "agent/claude-20261216-0918".to_string(),
                agent: Some("claude".to_string()),
                shell_id: Some("pwsh".to_string()),
                ..Default::default()
            },
        )
        .expect("create succeeds");

    // Destination: <base>\<main leaf>\<branch_slug>.
    let expected_dest = base.join("repo").join("agent-claude-20261216-0918");
    assert!(
        eq_path(&resp.path, &expected_dest.to_string_lossy()),
        "path {} != {}",
        resp.path,
        expected_dest.display()
    );

    // git: new branch -> `worktree add -b <branch> <dest>`; never deletes branches.
    assert!(runner.ran(&["check-ref-format", "--branch", "agent/claude-20261216-0918"]));
    assert!(runner.ran(&["worktree", "add", "-b", "agent/claude-20261216-0918"]));
    assert!(!runner.ran(&["branch"]));

    // A new section rooted at the destination, named after the branch.
    let session = resp.payload.session.clone();
    assert_eq!(session.workspaces.len(), sections_before + 1);
    let section = session
        .workspaces
        .iter()
        .find(|w| w.id == resp.section_id)
        .expect("new section in payload");
    assert!(eq_path(&section.root, &resp.path), "root {}", section.root);
    assert!(
        section.name.contains("agent/claude-20261216-0918")
            || section.name.contains("agent-claude-20261216-0918"),
        "section named after branch: {}",
        section.name
    );

    // One tab with one pane; the response pane id is that pane.
    assert_eq!(section.tabs.len(), 1, "exactly one tab");
    let panes = section.tabs[0].layout.panes();
    assert_eq!(panes.len(), 1, "exactly one pane");
    assert_eq!(panes[0].id, resp.pane_id);

    // worktreeBootstrap stored with env, setup and report counts.
    let state = section
        .worktree_bootstrap
        .as_ref()
        .expect("worktree_bootstrap stored");
    assert_eq!(state.env.get("PORT").map(String::as_str), Some("3100"));
    assert_eq!(state.env.get("APP_MODE").map(String::as_str), Some("dev"));
    assert_eq!(state.setup.as_deref(), Some("yarn install"));
    assert_eq!(state.copied, 1);
    assert_eq!(state.linked, vec!["node_modules".to_string()]);
    assert_eq!(state.skipped, 0);
    assert!(state
        .config_source
        .as_deref()
        .is_some_and(|s| s.to_ascii_lowercase().ends_with(".atlasterm.yaml")));

    // Persisted JSON uses the camelCase key.
    let json = serde_json::to_value(section).unwrap();
    assert_eq!(json["worktreeBootstrap"]["env"]["PORT"], "3100");

    // Bootstrap actually applied through the injected fs.
    let report = resp.report.as_ref().expect("bootstrap report");
    assert_eq!(report.copied, vec![".env".to_string()]);
    assert_eq!(report.linked.len(), 1);
    assert_eq!(report.linked[0].path, "node_modules");
    assert_eq!(report.setup.as_deref(), Some("yarn install"));
    assert!(fs.exists(&expected_dest.join(".env")));
    assert!(fs.has_link(&expected_dest.join("node_modules").to_string_lossy()));

    // Exactly one auto-command: sequence_commands(style, [setup, launch]).
    let expected = sequence_commands(
        ShellQuotingStyle::PowerShell,
        &["yarn install", &claude_launch(ShellQuotingStyle::PowerShell)],
    );
    let sent = sent.lock().unwrap().clone();
    assert_eq!(sent.len(), 1, "exactly one auto-command: {sent:?}");
    assert_eq!(sent[0].0, resp.pane_id);
    assert_eq!(sent[0].1, expected);
    assert!(sent[0].1.starts_with("yarn install; "));

    // Order: git worktree add happens before any bootstrap fs change and the auto-command.
    let log = snapshot_events(&ev);
    let add = log.iter().position(|l| l.starts_with("git worktree add")).unwrap();
    let first_fs = log.iter().position(|l| l.starts_with("fs ")).unwrap();
    let auto = log.iter().position(|l| l.starts_with("auto ")).unwrap();
    assert!(add < first_fs && first_fs < auto, "order: {log:?}");
}

#[test]
fn worktree_service_create_cmd_shell_chains_with_ampersand() {
    let dir = TempDir::new("create-cmd");
    let base = dir.0.join("worktrees");
    let ev = events();
    let runner = create_runner(&ev);
    let fs = bootstrap_fs(&ev);
    let (sink, sent) = recording_sink(&ev);
    let svc = service(&runner, &fs, &base, sink);
    let sm = manager(&dir);

    svc.create(
        &sm,
        CreateWorktreeRequest {
            repo: REPO.to_string(),
            branch: "feature/cmd".to_string(),
            agent: Some("claude".to_string()),
            shell_id: Some("cmd".to_string()),
            ..Default::default()
        },
    )
    .expect("create succeeds");

    let expected = sequence_commands(
        ShellQuotingStyle::Cmd,
        &["yarn install", &claude_launch(ShellQuotingStyle::Cmd)],
    );
    let sent = sent.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].1, expected);
    assert!(sent[0].1.starts_with("yarn install & "));
}

#[test]
fn worktree_service_create_setup_only_sends_setup() {
    let dir = TempDir::new("create-setup");
    let base = dir.0.join("worktrees");
    let ev = events();
    let runner = create_runner(&ev);
    let fs = bootstrap_fs(&ev);
    let (sink, sent) = recording_sink(&ev);
    let svc = service(&runner, &fs, &base, sink);
    let sm = manager(&dir);

    let resp = svc
        .create(
            &sm,
            CreateWorktreeRequest {
                repo: REPO.to_string(),
                branch: "feature/plain".to_string(),
                ..Default::default()
            },
        )
        .expect("create succeeds");

    let sent = sent.lock().unwrap().clone();
    assert_eq!(sent, vec![(resp.pane_id.clone(), "yarn install".to_string())]);
}

#[test]
fn worktree_service_create_without_bootstrap_skips_fs_and_auto_command() {
    let dir = TempDir::new("create-nobs");
    let base = dir.0.join("worktrees");
    let ev = events();
    let runner = create_runner(&ev);
    let fs = bootstrap_fs(&ev);
    let (sink, sent) = recording_sink(&ev);
    let svc = service(&runner, &fs, &base, sink);
    let sm = manager(&dir);

    let resp = svc
        .create(
            &sm,
            CreateWorktreeRequest {
                repo: REPO.to_string(),
                branch: "feature/nobs".to_string(),
                bootstrap: Some(false),
                ..Default::default()
            },
        )
        .expect("create succeeds");

    assert!(resp.report.is_none(), "no bootstrap report");
    let log = snapshot_events(&ev);
    assert!(
        !log.iter().any(|l| l.starts_with("fs ")),
        "no fs changes: {log:?}"
    );
    assert!(sent.lock().unwrap().is_empty(), "no setup, no agent -> no auto-command");
    let section = resp
        .payload
        .session
        .workspaces
        .iter()
        .find(|w| w.id == resp.section_id)
        .unwrap();
    assert_eq!(section.tabs.len(), 1);
    assert!(section
        .worktree_bootstrap
        .as_ref()
        .is_none_or(|b| b.env.is_empty() && b.setup.is_none()));
}

#[test]
fn worktree_service_create_existing_branch_checks_it_out() {
    let dir = TempDir::new("create-existing");
    let base = dir.0.join("worktrees");
    let ev = events();
    let runner = ScriptedRunner::new(&ev)
        .on("rev-parse --verify --quiet", CommandOutput::ok("3333333\n"));
    // Copy the rest of the create script after the override.
    for (prefix, out) in create_runner(&events()).rules.lock().unwrap().iter() {
        runner.on(prefix, out.clone());
    }
    let fs = FakeFs::new(&ev).dir(REPO);
    let (sink, _sent) = recording_sink(&ev);
    let svc = service(&runner, &fs, &base, sink);
    let sm = manager(&dir);

    svc.create(
        &sm,
        CreateWorktreeRequest {
            repo: REPO.to_string(),
            branch: "feature/existing".to_string(),
            ..Default::default()
        },
    )
    .expect("create succeeds");

    assert!(runner.ran(&["worktree", "add"]));
    assert!(!runner.ran(&["worktree", "add", "-b"]), "existing branch: no -b");
    let add = runner
        .calls()
        .into_iter()
        .find(|c| c.starts_with(&["worktree".to_string(), "add".to_string()]))
        .unwrap();
    assert_eq!(add.last().map(String::as_str), Some("feature/existing"));
}

#[test]
fn worktree_service_create_invalid_branch_changes_nothing() {
    let dir = TempDir::new("create-invalid");
    let base = dir.0.join("worktrees");
    let ev = events();
    let runner = ScriptedRunner::new(&ev).on(
        "check-ref-format",
        CommandOutput::failed(1, "fatal: 'bad..name' is not a valid branch name"),
    );
    for (prefix, out) in create_runner(&events()).rules.lock().unwrap().iter() {
        runner.on(prefix, out.clone());
    }
    let fs = bootstrap_fs(&ev);
    let (sink, sent) = recording_sink(&ev);
    let svc = service(&runner, &fs, &base, sink);
    let sm = manager(&dir);
    let before = session_json(&sm);

    let err = svc
        .create(
            &sm,
            CreateWorktreeRequest {
                repo: REPO.to_string(),
                branch: "bad..name".to_string(),
                ..Default::default()
            },
        )
        .expect_err("invalid branch rejected");
    assert!(
        matches!(err, WorktreeRuntimeError::Git(WorktreeError::InvalidBranch)),
        "{err:?}"
    );
    assert!(!runner.ran(&["worktree", "add"]));
    assert_eq!(session_json(&sm), before, "session unchanged");
    assert!(sent.lock().unwrap().is_empty());
}

// ===========================================================================
// WorktreeService::remove
// ===========================================================================

#[test]
fn worktree_service_remove_dirty_without_force_changes_nothing() {
    let dir = TempDir::new("remove-dirty");
    let ev = events();
    let runner = remove_runner(&ev, DIRTY_STATUS);
    let fs = FakeFs::new(&ev).dir(WT).link_dir(&format!(r"{WT}\node_modules"));
    let (sink, _sent) = recording_sink(&ev);
    let closed: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let closed2 = Arc::clone(&closed);
    let svc = service(&runner, &fs, &dir.0, sink).with_pane_closer(Arc::new(
        move |ids: &[String]| closed2.lock().unwrap().extend(ids.iter().cloned()),
    ));
    let sm = manager(&dir);
    let (section_id, _pane) = add_worktree_section(
        &sm,
        Some(WorktreeBootstrapState {
            linked: vec!["node_modules".to_string()],
            ..Default::default()
        }),
    );
    let before = session_json(&sm);

    let err = svc
        .remove(&sm, WT, false)
        .expect_err("dirty tree refused without force");
    match err {
        WorktreeRuntimeError::Git(WorktreeError::DirtyWorktree { dirty_count }) => {
            assert_eq!(dirty_count, 2, "modified + untracked lines both count")
        }
        other => panic!("expected DirtyWorktree, got {other:?}"),
    }

    assert!(!runner.ran(&["worktree", "remove"]), "no worktree remove ran");
    assert!(!runner.ran(&["branch"]), "branch never touched");
    assert_eq!(session_json(&sm), before, "session unchanged");
    assert!(sm
        .snapshot()
        .session
        .workspaces
        .iter()
        .any(|w| w.id == section_id));
    assert!(closed.lock().unwrap().is_empty(), "no panes closed");
    assert!(fs.has_link(&format!(r"{WT}\node_modules")), "links untouched");
}

#[test]
fn worktree_service_remove_dirty_by_section_id_also_refused() {
    let dir = TempDir::new("remove-dirty-id");
    let ev = events();
    let runner = remove_runner(&ev, DIRTY_STATUS);
    let fs = FakeFs::new(&ev).dir(WT);
    let (sink, _sent) = recording_sink(&ev);
    let svc = service(&runner, &fs, &dir.0, sink);
    let sm = manager(&dir);
    let (section_id, _pane) = add_worktree_section(&sm, None);
    let before = session_json(&sm);

    let err = svc.remove(&sm, &section_id, false).expect_err("dirty");
    assert!(matches!(
        err,
        WorktreeRuntimeError::Git(WorktreeError::DirtyWorktree { .. })
    ));
    assert!(!runner.ran(&["worktree", "remove"]));
    assert_eq!(session_json(&sm), before);
}

#[test]
fn worktree_service_remove_clean_tree_removes_section() {
    let dir = TempDir::new("remove-clean");
    let ev = events();
    let runner = remove_runner(&ev, CLEAN_STATUS);
    let fs = FakeFs::new(&ev).dir(WT);
    let (sink, _sent) = recording_sink(&ev);
    let svc = service(&runner, &fs, &dir.0, sink);
    let sm = manager(&dir);
    let (section_id, pane_id) = add_worktree_section(&sm, None);
    let sections_before = sm.snapshot().session.workspaces.len();

    let resp = svc.remove(&sm, WT, false).expect("clean remove succeeds");

    let removal = runner
        .calls()
        .into_iter()
        .find(|c| c.starts_with(&["worktree".to_string(), "remove".to_string()]))
        .expect("git worktree remove ran");
    assert!(!removal.iter().any(|a| a == "--force"), "no --force: {removal:?}");
    assert!(
        removal.last().is_some_and(|p| eq_path(p, WT)),
        "removes the worktree path: {removal:?}"
    );
    assert!(!runner.ran(&["branch"]), "branch is never deleted");

    let session = sm.snapshot().session;
    assert_eq!(session.workspaces.len(), sections_before - 1);
    assert!(!session.workspaces.iter().any(|w| w.id == section_id));
    assert!(!resp.payload.session.workspaces.iter().any(|w| w.id == section_id));
    assert!(
        resp.payload.closed_pane_ids.contains(&pane_id)
            || !session
                .workspaces
                .iter()
                .flat_map(|w| w.tabs.iter())
                .any(|t| t.layout.panes().iter().any(|p| p.id == pane_id)),
        "pane of removed section is gone"
    );
}

#[test]
fn worktree_service_remove_closes_panes_and_unlinks_before_git_remove() {
    let dir = TempDir::new("remove-order");
    let ev = events();
    let runner = remove_runner(&ev, DIRTY_STATUS);
    let link = format!(r"{WT}\node_modules");
    let fs = FakeFs::new(&ev).dir(WT).link_dir(&link);
    let (sink, _sent) = recording_sink(&ev);
    let ev_close = Arc::clone(&ev);
    let svc = service(&runner, &fs, &dir.0, sink).with_pane_closer(Arc::new(
        move |ids: &[String]| {
            ev_close
                .lock()
                .unwrap()
                .push(format!("close {}", ids.join(",")));
        },
    ));
    let sm = manager(&dir);
    let (section_id, pane_id) = add_worktree_section(
        &sm,
        Some(WorktreeBootstrapState {
            linked: vec!["node_modules".to_string()],
            ..Default::default()
        }),
    );

    // Forced removal of a dirty tree.
    svc.remove(&sm, WT, true).expect("forced remove succeeds");

    let removal = runner
        .calls()
        .into_iter()
        .find(|c| c.starts_with(&["worktree".to_string(), "remove".to_string()]))
        .expect("git worktree remove ran");
    assert!(removal.iter().any(|a| a == "--force"), "{removal:?}");
    assert!(!fs.has_link(&link), "junction/symlink removed");
    assert!(!runner.ran(&["branch"]));

    let log = snapshot_events(&ev);
    let close = log
        .iter()
        .position(|l| l.starts_with("close ") && l.contains(&pane_id))
        .unwrap_or_else(|| panic!("pane closed: {log:?}"));
    let unlink = log
        .iter()
        .position(|l| l.starts_with("fs unlink") && l.ends_with("node_modules"))
        .unwrap_or_else(|| panic!("link unlinked: {log:?}"));
    let git_remove = log
        .iter()
        .position(|l| l.starts_with("git worktree remove"))
        .unwrap();
    assert!(close < git_remove, "ConPTYs closed before git: {log:?}");
    assert!(unlink < git_remove, "links unlinked before git: {log:?}");

    assert!(!sm
        .snapshot()
        .session
        .workspaces
        .iter()
        .any(|w| w.id == section_id));
}

#[test]
fn worktree_service_remove_main_worktree_refused() {
    let dir = TempDir::new("remove-main");
    let ev = events();
    let runner = ScriptedRunner::new(&ev)
        .on("status", CommandOutput::ok(CLEAN_STATUS))
        .on("worktree list --porcelain", CommandOutput::ok(worktree_list_porcelain()))
        .on("rev-parse --show-toplevel", CommandOutput::ok("C:/fake/repo\n"))
        .on("worktree remove", CommandOutput::ok(""));
    let fs = FakeFs::new(&ev).dir(REPO);
    let (sink, _sent) = recording_sink(&ev);
    let svc = service(&runner, &fs, &dir.0, sink);
    let sm = manager(&dir);
    add_worktree_section(&sm, None);
    let before = session_json(&sm);

    let err = svc.remove(&sm, REPO, true).expect_err("main worktree refused");
    assert!(
        matches!(err, WorktreeRuntimeError::Git(WorktreeError::MainWorktree)),
        "{err:?}"
    );
    assert!(!runner.ran(&["worktree", "remove"]));
    assert_eq!(session_json(&sm), before);
}

#[test]
fn worktree_service_remove_last_section_refused() {
    let dir = TempDir::new("remove-last");
    let ev = events();
    let runner = remove_runner(&ev, CLEAN_STATUS);
    let fs = FakeFs::new(&ev).dir(WT);
    let (sink, _sent) = recording_sink(&ev);
    let svc = service(&runner, &fs, &dir.0, sink);
    let sm = manager(&dir);
    let (section_id, _pane) = add_worktree_section(&sm, None);
    // Drop every other section so the worktree section is the only one left.
    let others: Vec<String> = sm
        .snapshot()
        .session
        .workspaces
        .iter()
        .filter(|w| w.id != section_id)
        .map(|w| w.id.clone())
        .collect();
    sm.mutate(move |m| {
        let mut outcome = MutationOutcome::default();
        for id in &others {
            outcome.changed |= m.remove_section(id, None).changed;
        }
        outcome
    });
    assert_eq!(sm.snapshot().session.workspaces.len(), 1);
    let before = session_json(&sm);

    assert!(svc.remove(&sm, WT, false).is_err(), "last section refused");
    assert!(!runner.ran(&["worktree", "remove"]));
    assert_eq!(session_json(&sm), before);
}

#[test]
fn worktree_service_remove_git_failure_keeps_section_after_retries() {
    let dir = TempDir::new("remove-fail");
    let ev = events();
    let runner = ScriptedRunner::new(&ev)
        .on("status", CommandOutput::ok(CLEAN_STATUS))
        .on("worktree list --porcelain", CommandOutput::ok(worktree_list_porcelain()))
        .on(
            "rev-parse --show-toplevel",
            CommandOutput::ok("C:/fake/worktrees/repo/feature-x\n"),
        )
        .on(
            "worktree remove",
            CommandOutput::failed(
                128,
                "error: failed to delete 'C:/fake/worktrees/repo/feature-x': Permission denied",
            ),
        );
    let fs = FakeFs::new(&ev).dir(WT);
    let (sink, _sent) = recording_sink(&ev);
    let svc = service(&runner, &fs, &dir.0, sink).with_retry_delay(Duration::from_millis(1));
    let sm = manager(&dir);
    let (section_id, _pane) = add_worktree_section(&sm, None);

    let err = svc.remove(&sm, WT, false).expect_err("git failure surfaces");
    assert!(
        matches!(err, WorktreeRuntimeError::Git(WorktreeError::GitFailed { .. })),
        "{err:?}"
    );
    assert_eq!(
        runner.count(&["worktree", "remove"]),
        3,
        "retried up to 3 times"
    );
    assert!(
        sm.snapshot()
            .session
            .workspaces
            .iter()
            .any(|w| w.id == section_id),
        "section kept on failure"
    );
}

// ===========================================================================
// WorktreeService::status / list
// ===========================================================================

#[test]
fn worktree_service_status_none_outside_repo() {
    let dir = TempDir::new("status");
    let ev = events();
    let runner = ScriptedRunner::new(&ev);
    let fs = FakeFs::new(&ev);
    let (sink, _sent) = recording_sink(&ev);
    let svc = service(&runner, &fs, &dir.0, sink);
    assert!(svc.status(r"C:\not\a\repo").is_none());

    let runner = remove_runner(&ev, DIRTY_STATUS);
    let (sink, _sent) = recording_sink(&ev);
    let svc = service(&runner, &fs, &dir.0, sink);
    let status = svc.status(WT).expect("status in a repo");
    assert_eq!(status.branch, "feature/x");
    assert_eq!(status.dirty_count, 2);
}

#[test]
fn worktree_service_list_annotates_section_ids() {
    let dir = TempDir::new("list");
    let ev = events();
    let runner = remove_runner(&ev, CLEAN_STATUS);
    let fs = FakeFs::new(&ev);
    let (sink, _sent) = recording_sink(&ev);
    let svc = service(&runner, &fs, &dir.0, sink);
    let sm = manager(&dir);
    let (section_id, _pane) = add_worktree_section(&sm, None);

    let list = svc.list(&sm, REPO).expect("list");
    assert_eq!(list.len(), 2);
    let json = serde_json::to_value(&list).unwrap();
    let wt = json
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["path"].as_str().is_some_and(|p| eq_path(p, WT)))
        .expect("linked worktree listed");
    assert_eq!(wt["sectionId"], section_id.as_str());
    assert_eq!(wt["branch"], "feature/x");
}
