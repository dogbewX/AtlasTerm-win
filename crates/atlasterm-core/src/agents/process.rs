//! Platform-agnostic process tree, Windows-safe agent matching, and whole-tree Stop Process.

use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};

use crate::agents::manifest::CompiledManifest;

/// Snapshot of a single OS process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessInfoRecord {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    pub command_line: String,
    #[serde(default)]
    pub start_time_ms: u64,
    /// Value of `ATLASTERM_AGENT` in the process environment, when readable.
    #[serde(default)]
    pub env_agent_hint: Option<String>,
}

/// Platform-injected process-tree provider (Toolhelp32 + PEB on Windows; fake in tests).
pub trait ProcessTreeProvider: Send + Sync {
    fn snapshot(&self) -> Vec<ProcessInfoRecord>;
    fn is_alive(&self, pid: u32) -> bool;

    /// Direct children of `pid`.
    fn children(&self, pid: u32) -> Vec<ProcessInfoRecord> {
        self.snapshot()
            .into_iter()
            .filter(|p| p.ppid == pid && p.pid != pid)
            .collect()
    }

    /// All descendants of `pid` paired with their depth (1 = direct child), BFS order.
    fn descendants_with_depth(&self, root_pid: u32) -> Vec<(usize, ProcessInfoRecord)> {
        let all = self.snapshot();
        let mut visited = HashSet::new();
        visited.insert(root_pid);

        let mut queue: VecDeque<(u32, usize)> = VecDeque::new();
        queue.push_back((root_pid, 0));

        let mut result = Vec::new();
        while let Some((parent, depth)) = queue.pop_front() {
            for proc in &all {
                if proc.ppid == parent && visited.insert(proc.pid) {
                    let next_depth = depth + 1;
                    result.push((next_depth, proc.clone()));
                    queue.push_back((proc.pid, next_depth));
                }
            }
        }
        result
    }
}

/// Signal severity for Stop Process (Spec 30).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StopSignal {
    Interrupt,
    Terminate,
    Kill,
}

/// Resolved process tree targeted by Stop Process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StopTargets {
    pub leader: ProcessInfoRecord,
    pub all: Vec<ProcessInfoRecord>,
}

/// Outcome of sending a stop signal to a pane's foreground process tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StopResult {
    pub signal: StopSignal,
    pub leader_name: String,
    pub total_targets: usize,
    pub signalled: usize,
    pub failed: Vec<(u32, String)>,
    pub target_pids: Vec<u32>,
    pub running_pids: Vec<u32>,
}

/// Platform-injected process signaling adapter.
pub trait ProcessSignaler: Send + Sync {
    fn send_interrupt(&self, pane_id: &str) -> Result<(), String>;
    fn terminate_pid(&self, pid: u32, force: bool) -> Result<(), String>;
}

const INTERPRETERS: &[&str] = &[
    "node",
    "bun",
    "deno",
    "python",
    "python3",
    "py",
    "ruby",
    "cmd",
    "pwsh",
    "powershell",
    "sh",
    "bash",
    "zsh",
    "wsl",
];

const SHELL_WRAPPERS: &[&str] = &[
    "cmd",
    "conhost",
    "pwsh",
    "powershell",
    "sh",
    "bash",
    "zsh",
    "wsl",
    "wslhost",
];

/// Normalizes a Windows/POSIX executable token into lowercase stem without `.exe`/`.cmd`/`.bat`/`.ps1`.
pub fn normalize_exe_stem(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches(|c| c == '"' || c == '\'');
    let leaf = trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed);
    let lower = leaf.to_ascii_lowercase();
    for ext in [".exe", ".cmd", ".bat", ".ps1", ".mjs", ".cjs", ".js"] {
        if let Some(stem) = lower.strip_suffix(ext) {
            return stem.to_string();
        }
    }
    lower
}

/// Splits a Windows or POSIX command line into unquoted tokens.
pub fn split_command_tokens(command_line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;

    for ch in command_line.chars() {
        match quote {
            Some(q) if ch == q => {
                quote = None;
            }
            Some(_) => current.push(ch),
            None if ch == '"' || ch == '\'' => {
                quote = Some(ch);
            }
            None if ch.is_whitespace() => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            None => current.push(ch),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

pub fn is_shell_wrapper_name(name: &str) -> bool {
    let stem = normalize_exe_stem(name);
    SHELL_WRAPPERS.contains(&stem.as_str())
}

/// 5-pass Windows-aware process-to-manifest matcher (Spec 04 + ARCHITECTURE.md 4.2).
///
/// Handles `.exe`/`.cmd`/`.bat`/`.ps1` extensions, `\` and `/` separators, and
/// Windows npm/PowerShell shim chains (`cmd.exe /d /s /c ... claude.cmd` -> `node.exe ...\claude\cli.js`).
///
/// Pass 0 (rule `"env"`): a trimmed, non-empty `env_agent_hint` equal to a manifest `id` wins
/// outright; an unknown hint falls through to the passes below.
pub fn match_process_to_manifest<'a>(
    process: &ProcessInfoRecord,
    manifests: &'a [CompiledManifest],
) -> Option<(&'a CompiledManifest, &'static str)> {
    let proc_stem = normalize_exe_stem(&process.name);
    let tokens = split_command_tokens(&process.command_line);
    let first_stem = tokens.first().map(|t| normalize_exe_stem(t));

    // Pass 0: ATLASTERM_AGENT environment hint.
    if let Some(hint) = process.env_agent_hint.as_deref().map(str::trim) {
        if !hint.is_empty() {
            if let Some(compiled) = manifests.iter().find(|c| c.manifest.id == hint) {
                return Some((compiled, "env"));
            }
        }
    }

    // Pass 1: exact normalized process name.
    for compiled in manifests {
        if compiled
            .manifest
            .process_names
            .iter()
            .any(|pn| normalize_exe_stem(pn) == proc_stem)
        {
            return Some((compiled, "name"));
        }
    }

    // Pass 2: first command-line token basename.
    if let Some(ref first) = first_stem {
        for compiled in manifests {
            if compiled
                .manifest
                .process_names
                .iter()
                .any(|pn| normalize_exe_stem(pn) == *first)
            {
                return Some((compiled, "basename"));
            }
        }
    }

    // Pass 3: interpreter-arg & Windows shim unwrapping (node, python, cmd /c, powershell -File, etc.).
    let is_interp = INTERPRETERS.contains(&proc_stem.as_str())
        || first_stem
            .as_deref()
            .map(|s| INTERPRETERS.contains(&s))
            .unwrap_or(false);
    if is_interp && tokens.len() >= 2 {
        let candidates = extract_interpreter_candidates(&tokens[1..]);
        for compiled in manifests {
            if compiled.manifest.process_names.iter().any(|pn| {
                let target = normalize_exe_stem(pn);
                candidates.iter().any(|cand| cand == &target)
            }) {
                return Some((compiled, "interpreter-arg"));
            }
        }
    }

    // Pass 4: manifest `commandLineMatches` regexes.
    if !process.command_line.is_empty() {
        for compiled in manifests {
            if compiled
                .command_line_regexes
                .iter()
                .any(|re| re.is_match(&process.command_line))
            {
                return Some((compiled, "command-line"));
            }
        }
    }

    None
}

fn extract_interpreter_candidates(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for token in args.iter().take(8) {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            continue;
        }
        // Skip common interpreter flags like `/d`, `/s`, `/c`, `-NoProfile`, `-File`, `--experimental-*`
        if trimmed.starts_with('-')
            || (trimmed.starts_with('/') && trimmed.len() <= 3 && !trimmed.contains('\\'))
        {
            continue;
        }
        let stem = normalize_exe_stem(trimmed);
        if !stem.is_empty() {
            out.push(stem);
        }
        // Also extract parent directory segments (e.g. `...\@anthropic-ai\claude-code\cli.js` -> `claude-code`, `...\claude\cli.js` -> `claude`)
        if trimmed.contains('\\') || trimmed.contains('/') {
            let parts: Vec<&str> = trimmed
                .split(['\\', '/'])
                .filter(|p| !p.is_empty())
                .collect();
            if parts.len() >= 2 {
                let parent = parts[parts.len() - 2].to_ascii_lowercase();
                if !parent.is_empty() {
                    out.push(parent);
                }
            }
        }
    }
    out
}

/// Whole-tree Stop Process targeting & execution (Spec 30 + ARCHITECTURE.md 4.2).
pub struct ProcessStop;

impl ProcessStop {
    /// Computes all stoppable descendants of `shell_pid` (excluding `pid <= 4`, `shell_pid`,
    /// `self_pid`, and `conhost.exe`), ordered deepest-first so parents don't respawn workers.
    pub fn targets(
        shell_pid: u32,
        self_pid: u32,
        tree: &dyn ProcessTreeProvider,
    ) -> Option<StopTargets> {
        let mut descendants: Vec<(usize, ProcessInfoRecord)> = tree
            .descendants_with_depth(shell_pid)
            .into_iter()
            .filter(|(_, p)| {
                p.pid > 4
                    && p.pid != shell_pid
                    && p.pid != self_pid
                    && !normalize_exe_stem(&p.name).eq_ignore_ascii_case("conhost")
            })
            .collect();

        if descendants.is_empty() {
            return None;
        }

        // Choose leader: shallowest non-wrapper process if available, else shallowest child.
        descendants.sort_by_key(|(depth, p)| {
            (
                *depth,
                usize::from(is_shell_wrapper_name(&p.name)),
                p.start_time_ms,
                p.pid,
            )
        });
        let leader = descendants[0].1.clone();

        // Order targets deepest-first for clean teardown.
        descendants.sort_by(|(d1, p1), (d2, p2)| d2.cmp(d1).then_with(|| p1.pid.cmp(&p2.pid)));
        let all: Vec<ProcessInfoRecord> = descendants.into_iter().map(|(_, p)| p).collect();

        Some(StopTargets { leader, all })
    }

    /// Re-reads the live process tree and executes `Interrupt`, `Terminate`, or `Kill`.
    pub fn execute(
        signal: StopSignal,
        pane_id: &str,
        shell_pid: u32,
        self_pid: u32,
        tree: &dyn ProcessTreeProvider,
        signaler: &dyn ProcessSignaler,
    ) -> Option<StopResult> {
        let targets = Self::targets(shell_pid, self_pid, tree)?;
        let leader_name = targets.leader.name.clone();
        let target_pids: Vec<u32> = targets.all.iter().map(|p| p.pid).collect();
        let total_targets = target_pids.len();

        let mut signalled = 0usize;
        let mut failed = Vec::new();

        match signal {
            StopSignal::Interrupt => {
                match signaler.send_interrupt(pane_id) {
                    Ok(()) => signalled = total_targets,
                    Err(err) => failed.push((targets.leader.pid, err)),
                }
            }
            StopSignal::Terminate | StopSignal::Kill => {
                let force = matches!(signal, StopSignal::Kill);
                for proc in &targets.all {
                    match signaler.terminate_pid(proc.pid, force) {
                        Ok(()) => signalled += 1,
                        Err(err) => failed.push((proc.pid, err)),
                    }
                }
            }
        }

        let running_pids: Vec<u32> = target_pids
            .iter()
            .copied()
            .filter(|&pid| tree.is_alive(pid))
            .collect();

        Some(StopResult {
            signal,
            leader_name,
            total_targets,
            signalled,
            failed,
            target_pids,
            running_pids,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::manifest::compiled_bundled_manifests;
    use std::sync::Mutex;

    struct FakeTree {
        procs: Vec<ProcessInfoRecord>,
        alive: HashSet<u32>,
    }

    impl ProcessTreeProvider for FakeTree {
        fn snapshot(&self) -> Vec<ProcessInfoRecord> {
            self.procs.clone()
        }
        fn is_alive(&self, pid: u32) -> bool {
            self.alive.contains(&pid)
        }
    }

    struct FakeSignaler {
        interrupted: Mutex<Vec<String>>,
        terminated: Mutex<Vec<(u32, bool)>>,
    }

    impl ProcessSignaler for FakeSignaler {
        fn send_interrupt(&self, pane_id: &str) -> Result<(), String> {
            self.interrupted.lock().unwrap().push(pane_id.to_string());
            Ok(())
        }
        fn terminate_pid(&self, pid: u32, force: bool) -> Result<(), String> {
            self.terminated.lock().unwrap().push((pid, force));
            Ok(())
        }
    }

    #[test]
    fn matches_windows_exe_and_npm_shim_chains() {
        let manifests = compiled_bundled_manifests();

        let agy = ProcessInfoRecord {
            pid: 100,
            ppid: 10,
            name: "agy.exe".to_string(),
            command_line: r#""C:\Users\Gary\AppData\Local\agy\bin\agy.exe""#.to_string(),
            start_time_ms: 1,
            env_agent_hint: None,
        };
        let (m, rule) = match_process_to_manifest(&agy, &manifests).expect("agy should match");
        assert_eq!(m.manifest.id, "antigravity");
        assert_eq!(rule, "name");

        let claude_node = ProcessInfoRecord {
            pid: 200,
            ppid: 150,
            name: "node.exe".to_string(),
            command_line: r#""C:\Program Files\nodejs\node.exe" "C:\Users\Gary\AppData\Roaming\npm\node_modules\@anthropic-ai\claude-code\claude.js""#.to_string(),
            start_time_ms: 2,
            env_agent_hint: None,
        };
        let (m2, rule2) =
            match_process_to_manifest(&claude_node, &manifests).expect("node claude shim");
        assert_eq!(m2.manifest.id, "claude");
        assert_eq!(rule2, "interpreter-arg");

        let cmd_shim = ProcessInfoRecord {
            pid: 150,
            ppid: 10,
            name: "cmd.exe".to_string(),
            command_line: r#"cmd.exe /d /s /c "C:\Users\Gary\AppData\Roaming\npm\codex.cmd""#
                .to_string(),
            start_time_ms: 1,
            env_agent_hint: None,
        };
        let (m3, _) = match_process_to_manifest(&cmd_shim, &manifests).expect("cmd codex shim");
        assert_eq!(m3.manifest.id, "codex");
    }

    #[test]
    fn process_stop_targets_deepest_first_and_never_touches_shell_or_self() {
        let tree = FakeTree {
            procs: vec![
                ProcessInfoRecord {
                    pid: 10,
                    ppid: 1,
                    name: "pwsh.exe".to_string(),
                    command_line: "pwsh.exe".to_string(),
                    start_time_ms: 1,
                    env_agent_hint: None,
                },
                ProcessInfoRecord {
                    pid: 20,
                    ppid: 10,
                    name: "conhost.exe".to_string(),
                    command_line: "conhost.exe".to_string(),
                    start_time_ms: 2,
                    env_agent_hint: None,
                },
                ProcessInfoRecord {
                    pid: 100,
                    ppid: 10,
                    name: "node.exe".to_string(),
                    command_line: "node.exe aidlc.js".to_string(),
                    start_time_ms: 3,
                    env_agent_hint: None,
                },
                ProcessInfoRecord {
                    pid: 200,
                    ppid: 100,
                    name: "claude.exe".to_string(),
                    command_line: "claude.exe".to_string(),
                    start_time_ms: 4,
                    env_agent_hint: None,
                },
                ProcessInfoRecord {
                    pid: 300,
                    ppid: 200,
                    name: "esbuild.exe".to_string(),
                    command_line: "esbuild.exe".to_string(),
                    start_time_ms: 5,
                    env_agent_hint: None,
                },
            ],
            alive: HashSet::new(),
        };

        let signaler = FakeSignaler {
            interrupted: Mutex::new(Vec::new()),
            terminated: Mutex::new(Vec::new()),
        };

        let res = ProcessStop::execute(StopSignal::Terminate, "p1", 10, 999, &tree, &signaler)
            .expect("should find targets");
        assert_eq!(res.leader_name, "node.exe");
        assert_eq!(res.total_targets, 3);
        // Deepest-first order: 300 -> 200 -> 100 (shell 10 and conhost 20 excluded!)
        assert_eq!(
            *signaler.terminated.lock().unwrap(),
            vec![(300, false), (200, false), (100, false)]
        );
    }

    #[test]
    fn env_hint_matches_before_name_and_command_line() {
        let manifests = compiled_bundled_manifests();
        let mk = |name: &str, cl: &str, hint: &str| ProcessInfoRecord {
            pid: 1,
            ppid: 0,
            name: name.to_string(),
            command_line: cl.to_string(),
            start_time_ms: 1,
            env_agent_hint: Some(hint.to_string()),
        };

        let node = mk("node.exe", "node.exe server.js", "claude");
        let (m, rule) = match_process_to_manifest(&node, &manifests).expect("env match");
        assert_eq!((m.manifest.id.as_str(), rule), ("claude", "env"));

        let agy = mk("agy.exe", "agy.exe", "codex");
        let (m, rule) = match_process_to_manifest(&agy, &manifests).expect("env match");
        assert_eq!((m.manifest.id.as_str(), rule), ("codex", "env"));

        let bogus = mk("agy.exe", "agy.exe", "not-an-agent");
        let (m, rule) = match_process_to_manifest(&bogus, &manifests).expect("name match");
        assert_eq!((m.manifest.id.as_str(), rule), ("antigravity", "name"));
    }
}
