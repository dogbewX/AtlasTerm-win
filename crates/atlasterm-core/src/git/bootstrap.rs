//! `.atlasterm.yaml` worktree bootstrap: config loading, path-safe planning,
//! copy/link application through an injected [`BootstrapFs`], safe unlinking
//! before removal, and setup/agent command sequencing.

use super::mini_yaml::{self, MiniYamlError, YamlValue};
use super::normalize_path_display;
use crate::agents::ShellQuotingStyle;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

/// Primary bootstrap config file at the repo root.
pub const ATLASTERM_YAML: &str = ".atlasterm.yaml";
/// Fallback config file shared with aiFactory.
pub const AIFACTORY_PROJECT_YAML: &str = ".aifactory\\project.yaml";

/// Filesystem operations needed by bootstrap. Platform crates provide the real one.
pub trait BootstrapFs: Send + Sync {
    fn exists(&self, path: &Path) -> bool;
    fn is_dir(&self, path: &Path) -> bool;
    fn canonicalize(&self, path: &Path) -> std::io::Result<PathBuf>;
    fn read_to_string(&self, path: &Path) -> std::io::Result<String>;
    fn create_dir_all(&self, path: &Path) -> std::io::Result<()>;
    /// Copies one file, preserving attributes.
    fn copy_file(&self, src: &Path, dst: &Path) -> std::io::Result<()>;
    /// Copies a directory tree without following reparse points.
    fn copy_dir_recursive(&self, src: &Path, dst: &Path) -> std::io::Result<()>;
    /// Creates a directory symlink at `link` pointing to `target` (may be relative).
    fn symlink_dir(&self, target: &Path, link: &Path) -> std::io::Result<()>;
    /// Creates a file symlink at `link` pointing to `target` (may be relative).
    fn symlink_file(&self, target: &Path, link: &Path) -> std::io::Result<()>;
    /// Creates an NTFS junction at `link` pointing to the absolute `target`.
    fn junction(&self, target: &Path, link: &Path) -> std::io::Result<()>;
    fn hard_link(&self, src: &Path, dst: &Path) -> std::io::Result<()>;
    /// Removes the link itself (symlink or junction), never its target.
    fn remove_link(&self, path: &Path) -> std::io::Result<()>;

    /// True when `path` is a symlink or junction (reparse point). The default
    /// compares the resolved path with the resolved parent joined with the leaf;
    /// platform implementations should override it with a metadata check.
    fn is_link(&self, path: &Path) -> bool {
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            return false;
        };
        match (self.canonicalize(path), self.canonicalize(parent)) {
            (Ok(resolved), Ok(parent)) => {
                let expected = parent.join(name);
                !normalize_path_display(&strip_verbatim(&resolved))
                    .eq_ignore_ascii_case(&normalize_path_display(&strip_verbatim(&expected)))
            }
            _ => false,
        }
    }
}

impl<T: BootstrapFs + ?Sized> BootstrapFs for &T {
    fn exists(&self, path: &Path) -> bool {
        (**self).exists(path)
    }
    fn is_dir(&self, path: &Path) -> bool {
        (**self).is_dir(path)
    }
    fn canonicalize(&self, path: &Path) -> std::io::Result<PathBuf> {
        (**self).canonicalize(path)
    }
    fn read_to_string(&self, path: &Path) -> std::io::Result<String> {
        (**self).read_to_string(path)
    }
    fn create_dir_all(&self, path: &Path) -> std::io::Result<()> {
        (**self).create_dir_all(path)
    }
    fn copy_file(&self, src: &Path, dst: &Path) -> std::io::Result<()> {
        (**self).copy_file(src, dst)
    }
    fn copy_dir_recursive(&self, src: &Path, dst: &Path) -> std::io::Result<()> {
        (**self).copy_dir_recursive(src, dst)
    }
    fn symlink_dir(&self, target: &Path, link: &Path) -> std::io::Result<()> {
        (**self).symlink_dir(target, link)
    }
    fn symlink_file(&self, target: &Path, link: &Path) -> std::io::Result<()> {
        (**self).symlink_file(target, link)
    }
    fn junction(&self, target: &Path, link: &Path) -> std::io::Result<()> {
        (**self).junction(target, link)
    }
    fn hard_link(&self, src: &Path, dst: &Path) -> std::io::Result<()> {
        (**self).hard_link(src, dst)
    }
    fn remove_link(&self, path: &Path) -> std::io::Result<()> {
        (**self).remove_link(path)
    }
    fn is_link(&self, path: &Path) -> bool {
        (**self).is_link(path)
    }
}

/// Errors loading a bootstrap config.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BootstrapError {
    #[error("{path}: {source}")]
    Yaml { path: String, source: MiniYamlError },
    #[error("{path}: {message}")]
    Io { path: String, message: String },
    #[error("{path}: {message}")]
    InvalidConfig { path: String, message: String },
}

/// The `worktree:` section of `.atlasterm.yaml` / `.aifactory/project.yaml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapConfig {
    pub copy: Vec<String>,
    pub link: Vec<String>,
    pub setup: Option<String>,
    pub env: BTreeMap<String, String>,
    pub source: PathBuf,
    pub warnings: Vec<String>,
}

/// Why a configured entry is not copied or linked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SkipReason {
    EscapesRepo,
    SourceMissing,
    DestinationExists,
}

/// One planned bootstrap step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BootstrapAction {
    Copy { src: PathBuf, dst: PathBuf },
    Link { src: PathBuf, dst: PathBuf },
    Setup(String),
    Skip { path: String, reason: SkipReason },
}

/// Ordered bootstrap steps for one new worktree. Derefs to the action list.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapPlan {
    pub repo_root: PathBuf,
    pub worktree_root: PathBuf,
    pub actions: Vec<BootstrapAction>,
}

impl std::ops::Deref for BootstrapPlan {
    type Target = [BootstrapAction];
    fn deref(&self) -> &Self::Target {
        &self.actions
    }
}

impl BootstrapPlan {
    pub fn setup(&self) -> Option<&str> {
        self.actions.iter().find_map(|a| match a {
            BootstrapAction::Setup(command) => Some(command.as_str()),
            _ => None,
        })
    }
}

/// How a `link:` entry was materialized.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LinkKind {
    Symlink,
    Junction,
    Hardlink,
    Copy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkedEntry {
    pub path: String,
    pub kind: LinkKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkippedEntry {
    pub path: String,
    pub reason: SkipReason,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FailedEntry {
    pub path: String,
    pub message: String,
}

/// What `apply` did. `setup` is reported, never run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapReport {
    pub copied: Vec<String>,
    pub linked: Vec<LinkedEntry>,
    pub skipped: Vec<SkippedEntry>,
    pub setup: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed: Vec<FailedEntry>,
}

/// Loads `worktree:` from `<repo_root>\.atlasterm.yaml`, else
/// `<repo_root>\.aifactory\project.yaml`. Missing file or key -> `Ok(None)`.
pub fn load_config<F: BootstrapFs + ?Sized>(
    repo_root: &Path,
    fs: &F,
) -> Result<Option<BootstrapConfig>, BootstrapError> {
    let primary = repo_root.join(ATLASTERM_YAML);
    let fallback = repo_root.join(".aifactory").join("project.yaml");
    let source = if fs.exists(&primary) {
        primary
    } else if fs.exists(&fallback) {
        fallback
    } else {
        return Ok(None);
    };
    let text = fs.read_to_string(&source).map_err(|e| BootstrapError::Io {
        path: display(&source),
        message: e.to_string(),
    })?;
    parse_config(&text, &source)
}

/// Parses a config document; `Ok(None)` when it has no `worktree:` section.
/// Only the top-level `worktree:` block is parsed; every other top-level block is
/// opaque, so unrelated YAML outside the MiniYAML subset never fails the load.
pub fn parse_config(text: &str, source: &Path) -> Result<Option<BootstrapConfig>, BootstrapError> {
    let path = display(source);
    let Some(block) = worktree_block(text) else {
        return Ok(None);
    };
    let doc = mini_yaml::parse(&block).map_err(|source| BootstrapError::Yaml {
        path: path.clone(),
        source,
    })?;
    let invalid = |message: String| BootstrapError::InvalidConfig {
        path: path.clone(),
        message,
    };
    let section = match doc.get("worktree") {
        None | Some(YamlValue::Null) => return Ok(None),
        Some(YamlValue::Map(entries)) => entries,
        Some(_) => return Err(invalid("'worktree' must be a map".to_string())),
    };
    let mut config = BootstrapConfig {
        source: source.to_path_buf(),
        ..BootstrapConfig::default()
    };
    for (key, value) in section {
        match key.as_str() {
            "copy" => {
                config.copy = string_list(value)
                    .ok_or_else(|| invalid("'worktree.copy' must be a list of strings".into()))?
            }
            "link" => {
                config.link = string_list(value)
                    .ok_or_else(|| invalid("'worktree.link' must be a list of strings".into()))?
            }
            "setup" => {
                config.setup = match value {
                    YamlValue::Null => None,
                    YamlValue::Scalar(s) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
                    _ => return Err(invalid("'worktree.setup' must be a string".into())),
                }
            }
            "env" => match value {
                YamlValue::Null => {}
                YamlValue::Map(entries) => {
                    for (k, v) in entries {
                        let v = match v {
                            YamlValue::Scalar(s) => s.clone(),
                            YamlValue::Null => String::new(),
                            _ => {
                                return Err(invalid(format!("'worktree.env.{k}' must be a string")))
                            }
                        };
                        config.env.insert(k.clone(), v);
                    }
                }
                _ => return Err(invalid("'worktree.env' must be a map".into())),
            },
            other => config
                .warnings
                .push(format!("unknown key 'worktree.{other}' ignored")),
        }
    }
    Ok(Some(config))
}

/// True for a column-0 line whose key is `worktree` (plain or quoted).
fn is_worktree_key(line: &str) -> bool {
    ["worktree", "\"worktree\"", "'worktree'"].iter().any(|key| {
        line.strip_prefix(key)
            .is_some_and(|rest| rest.trim_start().starts_with(':'))
    })
}

/// Lines of every top-level `worktree:` block (a repeated key stays in so the
/// parser reports it as a duplicate). A block ends at the next column-0 line
/// that is not blank, a comment or a `- ` list item. `None` without the key.
fn worktree_block(text: &str) -> Option<String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut out = String::new();
    let mut inside = false;
    let mut found = false;
    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        let top_level = !line.is_empty()
            && !line.starts_with([' ', '\t', '#'])
            && line != "-"
            && !line.starts_with("- ");
        if top_level {
            inside = is_worktree_key(line);
            found |= inside;
        }
        // Blank out lines of other blocks so parser line numbers stay accurate.
        if inside {
            out.push_str(line);
        }
        out.push('\n');
    }
    found.then_some(out)
}

fn string_list(value: &YamlValue) -> Option<Vec<String>> {
    match value {
        YamlValue::Null => Some(Vec::new()),
        YamlValue::Scalar(s) => Some(vec![s.clone()]),
        YamlValue::List(items) => items
            .iter()
            .map(|i| i.as_str().map(str::to_string))
            .collect(),
        YamlValue::Map(_) => None,
    }
}

/// Validates a configured entry as a literal path relative to the repo root and
/// returns it with `\` separators. `None` when it could escape the repo:
/// absolute, rooted, drive-prefixed, UNC, containing `..` or any `:`.
pub fn safe_relative_entry(entry: &str) -> Option<String> {
    let normalized = entry.trim().replace('/', "\\");
    if normalized.is_empty() || normalized.starts_with('\\') || normalized.contains(':') {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in normalized.split('\\') {
        match part {
            "" | "." => {}
            ".." => return None,
            p => parts.push(p),
        }
    }
    if parts.is_empty() {
        return None;
    }
    Some(parts.join("\\"))
}

/// Plans copies, links and setup for a new worktree. Never touches the filesystem
/// beyond existence and canonicalization checks.
pub fn plan<F: BootstrapFs + ?Sized>(
    repo_root: &Path,
    worktree_root: &Path,
    config: &BootstrapConfig,
    fs: &F,
) -> BootstrapPlan {
    let repo_canonical = fs.canonicalize(repo_root).ok();
    let mut actions = Vec::new();
    let groups: [(&Vec<String>, bool); 2] = [(&config.copy, false), (&config.link, true)];
    for (entries, is_link) in groups {
        for entry in entries {
            let shown = entry.trim().replace('/', "\\");
            let Some(rel) = safe_relative_entry(entry) else {
                actions.push(skip(shown, SkipReason::EscapesRepo));
                continue;
            };
            let src = repo_root.join(&rel);
            let dst = worktree_root.join(&rel);
            if !fs.exists(&src) {
                actions.push(skip(rel, SkipReason::SourceMissing));
                continue;
            }
            // Fail closed: an unresolvable repo root or source counts as escaping.
            let contained = match (&repo_canonical, fs.canonicalize(&src)) {
                (Some(root), Ok(resolved)) => is_within(&resolved, root),
                _ => false,
            };
            if !contained {
                actions.push(skip(rel, SkipReason::EscapesRepo));
                continue;
            }
            if fs.exists(&dst) {
                actions.push(skip(rel, SkipReason::DestinationExists));
                continue;
            }
            actions.push(if is_link {
                BootstrapAction::Link { src, dst }
            } else {
                BootstrapAction::Copy { src, dst }
            });
        }
    }
    if let Some(command) = config
        .setup
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        actions.push(BootstrapAction::Setup(command.to_string()));
    }
    BootstrapPlan {
        repo_root: repo_root.to_path_buf(),
        worktree_root: worktree_root.to_path_buf(),
        actions,
    }
}

/// Applies a plan: copies, links (symlink -> junction for dirs; symlink ->
/// hardlink -> copy for files). Never overwrites a destination, never runs setup.
pub fn apply<F: BootstrapFs + ?Sized>(plan: &BootstrapPlan, fs: &F) -> BootstrapReport {
    let mut report = BootstrapReport::default();
    for action in &plan.actions {
        match action {
            BootstrapAction::Copy { src, dst } => {
                let path = entry_path(plan, dst);
                if fs.exists(dst) {
                    report.skipped.push(SkippedEntry {
                        path,
                        reason: SkipReason::DestinationExists,
                    });
                    continue;
                }
                let result = ensure_parent(dst, fs).and_then(|_| {
                    if fs.is_dir(src) {
                        fs.copy_dir_recursive(src, dst)
                    } else {
                        fs.copy_file(src, dst)
                    }
                });
                match result {
                    Ok(()) => report.copied.push(path),
                    Err(e) => report.failed.push(FailedEntry {
                        path,
                        message: e.to_string(),
                    }),
                }
            }
            BootstrapAction::Link { src, dst } => {
                let path = entry_path(plan, dst);
                if fs.exists(dst) {
                    report.skipped.push(SkippedEntry {
                        path,
                        reason: SkipReason::DestinationExists,
                    });
                    continue;
                }
                match ensure_parent(dst, fs).and_then(|_| link_entry(src, dst, fs)) {
                    Ok(kind) => report.linked.push(LinkedEntry { path, kind }),
                    Err(e) => report.failed.push(FailedEntry {
                        path,
                        message: e.to_string(),
                    }),
                }
            }
            BootstrapAction::Setup(command) => report.setup = Some(command.clone()),
            BootstrapAction::Skip { path, reason } => report.skipped.push(SkippedEntry {
                path: path.clone(),
                reason: *reason,
            }),
        }
    }
    report
}

fn link_entry<F: BootstrapFs + ?Sized>(
    src: &Path,
    dst: &Path,
    fs: &F,
) -> std::io::Result<LinkKind> {
    let relative = dst
        .parent()
        .and_then(|parent| relative_path(parent, src))
        .unwrap_or_else(|| src.to_path_buf());
    if fs.is_dir(src) {
        if fs.symlink_dir(&relative, dst).is_ok() {
            return Ok(LinkKind::Symlink);
        }
        fs.junction(src, dst)?;
        return Ok(LinkKind::Junction);
    }
    if fs.symlink_file(&relative, dst).is_ok() {
        return Ok(LinkKind::Symlink);
    }
    if fs.hard_link(src, dst).is_ok() {
        return Ok(LinkKind::Hardlink);
    }
    fs.copy_file(src, dst)?;
    Ok(LinkKind::Copy)
}

/// Removes bootstrap links (symlinks/junctions only) under `worktree_root` so a
/// forced `git worktree remove` can never recurse into the main checkout.
/// Returns the entries that were unlinked.
pub fn unlink_bootstrap_links<F: BootstrapFs + ?Sized, S: AsRef<str>>(
    worktree_root: &Path,
    link_entries: &[S],
    fs: &F,
) -> std::io::Result<Vec<String>> {
    let mut removed = Vec::new();
    for entry in link_entries {
        let Some(rel) = safe_relative_entry(entry.as_ref()) else {
            continue;
        };
        if removed.contains(&rel) {
            continue;
        }
        let path = worktree_root.join(&rel);
        if fs.is_link(&path) {
            fs.remove_link(&path)?;
            removed.push(rel);
        }
    }
    Ok(removed)
}

/// Joins setup and agent launch commands into one line for the given shell,
/// skipping empty entries: PowerShell/Posix `a; b`, Cmd `a & b`.
pub fn sequence_commands(style: ShellQuotingStyle, cmds: &[&str]) -> String {
    let sep = match style {
        ShellQuotingStyle::Cmd => " & ",
        ShellQuotingStyle::PowerShell | ShellQuotingStyle::Posix => "; ",
    };
    cmds.iter()
        .map(|c| c.trim())
        .filter(|c| !c.is_empty())
        .collect::<Vec<_>>()
        .join(sep)
}

fn skip(path: String, reason: SkipReason) -> BootstrapAction {
    BootstrapAction::Skip { path, reason }
}

fn ensure_parent<F: BootstrapFs + ?Sized>(dst: &Path, fs: &F) -> std::io::Result<()> {
    match dst.parent() {
        Some(parent) if !parent.as_os_str().is_empty() && !fs.exists(parent) => {
            fs.create_dir_all(parent)
        }
        _ => Ok(()),
    }
}

fn entry_path(plan: &BootstrapPlan, dst: &Path) -> String {
    match dst.strip_prefix(&plan.worktree_root) {
        Ok(rel) if !rel.as_os_str().is_empty() => display(rel),
        _ => display(dst),
    }
}

fn display(path: &Path) -> String {
    path.to_string_lossy().replace('/', "\\")
}

fn strip_verbatim(path: &Path) -> String {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        s.into_owned()
    }
}

/// Case-insensitive component-wise containment check on resolved paths.
fn is_within(path: &Path, root: &Path) -> bool {
    let path = normalize_path_display(&strip_verbatim(path)).to_ascii_lowercase();
    let root = normalize_path_display(&strip_verbatim(root)).to_ascii_lowercase();
    let root = root.trim_end_matches('\\');
    path == root || path.starts_with(&format!("{root}\\"))
}

fn lexical_components(path: &Path) -> Vec<String> {
    let text = normalize_path_display(&strip_verbatim(path));
    let mut out: Vec<String> = Vec::new();
    for comp in Path::new(&text).components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str().to_string_lossy().replace('/', "\\")),
        }
    }
    out
}

/// Relative path from directory `from` to `to`; `None` when they share no root.
fn relative_path(from: &Path, to: &Path) -> Option<PathBuf> {
    let from = lexical_components(from);
    let to = lexical_components(to);
    let common = from
        .iter()
        .zip(to.iter())
        .take_while(|(a, b)| a.eq_ignore_ascii_case(b))
        .count();
    if common == 0 {
        return None;
    }
    let mut rel = PathBuf::new();
    for _ in common..from.len() {
        rel.push("..");
    }
    for part in &to[common..] {
        rel.push(part);
    }
    Some(rel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeSet, HashMap};
    use std::sync::Mutex;

    /// In-memory filesystem; paths are compared as lowercase strings.
    #[derive(Default)]
    struct FakeFs {
        files: Mutex<HashMap<String, String>>,
        dirs: Mutex<BTreeSet<String>>,
        links: Mutex<BTreeSet<String>>,
        canonical: HashMap<String, PathBuf>,
        fail_symlink: bool,
        fail_hardlink: bool,
        writes: Mutex<Vec<String>>,
    }

    fn key(p: &Path) -> String {
        p.to_string_lossy().replace('/', "\\").to_ascii_lowercase()
    }

    impl FakeFs {
        fn file(self, p: &str, body: &str) -> Self {
            self.files
                .lock()
                .unwrap()
                .insert(key(Path::new(p)), body.into());
            self
        }
        fn dir(self, p: &str) -> Self {
            self.dirs.lock().unwrap().insert(key(Path::new(p)));
            self
        }
        fn link(self, p: &str) -> Self {
            self.links.lock().unwrap().insert(key(Path::new(p)));
            self.dir(p)
        }
        fn wrote(&self, p: &Path) {
            self.writes.lock().unwrap().push(key(p));
        }
    }

    impl BootstrapFs for FakeFs {
        fn exists(&self, p: &Path) -> bool {
            self.files.lock().unwrap().contains_key(&key(p))
                || self.dirs.lock().unwrap().contains(&key(p))
        }
        fn is_dir(&self, p: &Path) -> bool {
            self.dirs.lock().unwrap().contains(&key(p))
        }
        fn canonicalize(&self, p: &Path) -> std::io::Result<PathBuf> {
            Ok(self
                .canonical
                .get(&key(p))
                .cloned()
                .unwrap_or_else(|| p.to_path_buf()))
        }
        fn read_to_string(&self, p: &Path) -> std::io::Result<String> {
            self.files
                .lock()
                .unwrap()
                .get(&key(p))
                .cloned()
                .ok_or_else(|| std::io::ErrorKind::NotFound.into())
        }
        fn create_dir_all(&self, p: &Path) -> std::io::Result<()> {
            self.dirs.lock().unwrap().insert(key(p));
            Ok(())
        }
        fn copy_file(&self, _s: &Path, d: &Path) -> std::io::Result<()> {
            self.wrote(d);
            self.files.lock().unwrap().insert(key(d), String::new());
            Ok(())
        }
        fn copy_dir_recursive(&self, _s: &Path, d: &Path) -> std::io::Result<()> {
            self.wrote(d);
            self.dirs.lock().unwrap().insert(key(d));
            Ok(())
        }
        fn symlink_dir(&self, _t: &Path, l: &Path) -> std::io::Result<()> {
            if self.fail_symlink {
                return Err(std::io::Error::from_raw_os_error(1314));
            }
            self.wrote(l);
            Ok(())
        }
        fn symlink_file(&self, t: &Path, l: &Path) -> std::io::Result<()> {
            self.symlink_dir(t, l)
        }
        fn junction(&self, _t: &Path, l: &Path) -> std::io::Result<()> {
            self.wrote(l);
            Ok(())
        }
        fn hard_link(&self, _s: &Path, d: &Path) -> std::io::Result<()> {
            if self.fail_hardlink {
                return Err(std::io::ErrorKind::Unsupported.into());
            }
            self.wrote(d);
            Ok(())
        }
        fn remove_link(&self, p: &Path) -> std::io::Result<()> {
            self.wrote(p);
            Ok(())
        }
        fn is_link(&self, p: &Path) -> bool {
            self.links.lock().unwrap().contains(&key(p))
        }
    }

    const EXAMPLE: &str = r#"# bootstrap
worktree:
  copy:  [".env", ".env.local", "config/local.json"]   # files
  link:
    - node_modules
    - 'target'
  setup: "yarn install"
  env:   { ATLASTERM_WORKTREE: "1", MODE: 'dev' }
  globs: ["*.x"]
"#;

    const PROJECT_YAML: &str = r#"# aiFactory
version: 1
base_branch: main
checks:
  - pwsh -NoProfile -File scripts/check.ps1
quick_check: pwsh -NoProfile -File scripts/check.ps1 -Quick
max_jobs: 3
fixme_default: true
github:
  repo: dogbewX/AtlasTerm-win
  checks: false
notes: |
  multi: line
    text # not comment
matrix:
  - name: a
    os: [win, "linux"]
  - - nested
"#;

    #[test]
    fn mini_yaml_parses_example_and_rejects_bad_input() {
        let config = parse_config(EXAMPLE, Path::new(".atlasterm.yaml"))
            .unwrap()
            .unwrap();
        assert_eq!(config.copy, vec![".env", ".env.local", "config/local.json"]);
        assert_eq!(config.link, vec!["node_modules", "target"]);
        assert_eq!(config.setup.as_deref(), Some("yarn install"));
        assert_eq!(
            config.env.get("ATLASTERM_WORKTREE").map(String::as_str),
            Some("1")
        );
        assert_eq!(config.env.get("MODE").map(String::as_str), Some("dev"));
        assert_eq!(config.warnings.len(), 1);
        assert!(matches!(
            mini_yaml::parse("a:\n\tb: 1\n"),
            Err(MiniYamlError::TabIndentation { line: 2 })
        ));
        assert!(matches!(
            mini_yaml::parse("a: 1\na: 2\n"),
            Err(MiniYamlError::DuplicateKey { .. })
        ));
    }

    #[test]
    fn repo_project_yaml_has_no_bootstrap() {
        assert_eq!(
            parse_config(PROJECT_YAML, Path::new("p.yaml")).unwrap(),
            None
        );
        let doc = mini_yaml::parse(PROJECT_YAML).unwrap();
        assert_eq!(
            doc.get("github")
                .and_then(|g| g.get("repo"))
                .and_then(YamlValue::as_str),
            Some("dogbewX/AtlasTerm-win")
        );
        assert_eq!(
            doc.get("notes").and_then(YamlValue::as_str),
            Some("multi: line\ntext # not comment")
        );
        assert_eq!(
            doc.get("matrix")
                .and_then(YamlValue::as_list)
                .map(|l| l.len()),
            Some(2)
        );
    }

    #[test]
    fn load_config_prefers_atlasterm_yaml_then_falls_back() {
        let fs = FakeFs::default().file(r"C:\r\.aifactory\project.yaml", "worktree:\n  setup: a\n");
        let root = Path::new(r"C:\r");
        assert_eq!(
            load_config(root, &fs).unwrap().unwrap().setup.as_deref(),
            Some("a")
        );
        let fs = fs.file(r"C:\r\.atlasterm.yaml", "worktree:\n  setup: b\n");
        assert_eq!(
            load_config(root, &fs).unwrap().unwrap().setup.as_deref(),
            Some("b")
        );
        assert_eq!(
            load_config(Path::new(r"C:\none"), &FakeFs::default()).unwrap(),
            None
        );
    }

    #[test]
    fn plan_rejects_escapes_and_skips() {
        let mut fs = FakeFs::default()
            .file(r"C:\r\.env", "")
            .file(r"C:\r\exists", "")
            .file(r"C:\w\exists", "")
            .dir(r"C:\r\evil");
        fs.canonical.insert(
            key(Path::new(r"C:\r\evil")),
            PathBuf::from(r"\\?\D:\outside"),
        );
        let entries = [
            "..\\x",
            "a\\..\\..\\b",
            "C:\\x",
            "C:x",
            "\\\\server\\share",
            "\\x",
            "/etc/passwd",
            "a:b",
        ];
        let config = BootstrapConfig {
            copy: entries
                .iter()
                .map(|s| s.to_string())
                .chain([".env".into(), "missing".into(), "exists".into()])
                .collect(),
            link: vec!["evil".into()],
            setup: Some("yarn install".into()),
            ..BootstrapConfig::default()
        };
        let plan = plan(Path::new(r"C:\r"), Path::new(r"C:\w"), &config, &fs);
        let escapes = plan
            .iter()
            .filter(|a| {
                matches!(
                    a,
                    BootstrapAction::Skip {
                        reason: SkipReason::EscapesRepo,
                        ..
                    }
                )
            })
            .count();
        assert_eq!(escapes, entries.len() + 1);
        assert!(plan.contains(&BootstrapAction::Copy {
            src: PathBuf::from(r"C:\r\.env"),
            dst: PathBuf::from(r"C:\w\.env")
        }));
        assert!(plan.contains(&BootstrapAction::Skip {
            path: "missing".into(),
            reason: SkipReason::SourceMissing
        }));
        assert!(plan.contains(&BootstrapAction::Skip {
            path: "exists".into(),
            reason: SkipReason::DestinationExists
        }));
        assert_eq!(plan.setup(), Some("yarn install"));
    }

    #[test]
    fn apply_falls_back_and_never_overwrites() {
        let fs = FakeFs {
            fail_symlink: true,
            fail_hardlink: true,
            ..FakeFs::default()
        }
        .dir(r"C:\r\node_modules")
        .file(r"C:\r\big.bin", "")
        .file(r"C:\r\.env", "");
        let plan = BootstrapPlan {
            repo_root: PathBuf::from(r"C:\r"),
            worktree_root: PathBuf::from(r"C:\w"),
            actions: vec![
                BootstrapAction::Copy {
                    src: PathBuf::from(r"C:\r\.env"),
                    dst: PathBuf::from(r"C:\w\.env"),
                },
                BootstrapAction::Link {
                    src: PathBuf::from(r"C:\r\node_modules"),
                    dst: PathBuf::from(r"C:\w\node_modules"),
                },
                BootstrapAction::Link {
                    src: PathBuf::from(r"C:\r\big.bin"),
                    dst: PathBuf::from(r"C:\w\big.bin"),
                },
                BootstrapAction::Skip {
                    path: "x".into(),
                    reason: SkipReason::SourceMissing,
                },
                BootstrapAction::Setup("yarn install".into()),
            ],
        };
        let report = apply(&plan, &fs);
        assert_eq!(report.copied, vec![".env"]);
        assert_eq!(
            report.linked,
            vec![
                LinkedEntry {
                    path: "node_modules".into(),
                    kind: LinkKind::Junction
                },
                LinkedEntry {
                    path: "big.bin".into(),
                    kind: LinkKind::Copy
                },
            ]
        );
        assert_eq!(report.skipped.len(), 1);
        assert_eq!(report.setup.as_deref(), Some("yarn install"));

        // Re-applying never writes an existing destination.
        fs.writes.lock().unwrap().clear();
        let again = apply(&plan, &fs);
        assert!(fs
            .writes
            .lock()
            .unwrap()
            .iter()
            .all(|w| !w.ends_with(".env")));
        assert!(again
            .skipped
            .iter()
            .any(|s| s.path == ".env" && s.reason == SkipReason::DestinationExists));
    }

    #[test]
    fn file_link_prefers_hardlink_when_symlink_fails() {
        let fs = FakeFs {
            fail_symlink: true,
            ..FakeFs::default()
        }
        .file(r"C:\r\a.txt", "");
        let plan = BootstrapPlan {
            repo_root: PathBuf::from(r"C:\r"),
            worktree_root: PathBuf::from(r"C:\w"),
            actions: vec![BootstrapAction::Link {
                src: PathBuf::from(r"C:\r\a.txt"),
                dst: PathBuf::from(r"C:\w\a.txt"),
            }],
        };
        assert_eq!(apply(&plan, &fs).linked[0].kind, LinkKind::Hardlink);
    }

    #[test]
    fn unlink_only_removes_links() {
        let fs = FakeFs::default()
            .link(r"C:\w\node_modules")
            .dir(r"C:\w\target");
        let removed = unlink_bootstrap_links(
            Path::new(r"C:\w"),
            &["node_modules", "target", "..\\x"],
            &fs,
        )
        .unwrap();
        assert_eq!(removed, vec!["node_modules"]);
        assert_eq!(
            *fs.writes.lock().unwrap(),
            vec![key(Path::new(r"C:\w\node_modules"))]
        );
    }

    #[test]
    fn sequences_commands_per_shell() {
        assert_eq!(
            sequence_commands(ShellQuotingStyle::PowerShell, &["yarn install", "claude"]),
            "yarn install; claude"
        );
        assert_eq!(
            sequence_commands(ShellQuotingStyle::Cmd, &["yarn install", "", "claude"]),
            "yarn install & claude"
        );
        assert_eq!(
            sequence_commands(ShellQuotingStyle::Posix, &["", "claude"]),
            "claude"
        );
    }

    #[test]
    fn relative_link_targets() {
        assert_eq!(
            relative_path(Path::new(r"C:\w\a"), Path::new(r"C:\r\a\b")),
            Some(PathBuf::from(r"..\..\r\a\b"))
        );
        assert_eq!(relative_path(Path::new(r"C:\w"), Path::new(r"D:\r")), None);
    }
}
