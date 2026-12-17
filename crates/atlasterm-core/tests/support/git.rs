//! Shared helpers for the `git::worktrees` / `git::bootstrap` acceptance tests.
//!
//! Included with `#[path = "support/git.rs"] mod support;`. Provides a scripted
//! `CommandRunner` (argv -> canned output, every call recorded) and an
//! in-memory `BootstrapFs` that records every write.
#![allow(dead_code)]

use atlasterm_core::git::{BootstrapFs, CommandOutput, CommandRunner};
use std::collections::{BTreeSet, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Reads `tests/fixtures/git/<name>` with LF line endings.
pub fn fixture(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("git")
        .join(name);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("fixture {}: {e}", path.display()))
        .replace("\r\n", "\n")
}

/// The same text with CRLF line endings.
pub fn crlf(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\n', "\r\n")
}

pub fn argv(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| s.to_string()).collect()
}

/// `CommandRunner` that answers exact argv matches; anything else exits 1.
#[derive(Default)]
pub struct ScriptedRunner {
    responses: Vec<(Vec<String>, CommandOutput)>,
    calls: Mutex<Vec<(PathBuf, Vec<String>)>>,
}

impl ScriptedRunner {
    pub fn new() -> Self {
        Self::default()
    }

    /// Answers `args` with `out`. A later script for the same argv wins.
    pub fn on(mut self, args: &[&str], out: CommandOutput) -> Self {
        self.responses.insert(0, (argv(args), out));
        self
    }

    pub fn ok(self, args: &[&str], stdout: &str) -> Self {
        self.on(args, CommandOutput::ok(stdout))
    }

    pub fn fail(self, args: &[&str], code: i32, stderr: &str) -> Self {
        self.on(args, CommandOutput::failed(code, stderr))
    }

    /// Every argv the runner saw, in order.
    pub fn calls(&self) -> Vec<Vec<String>> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .map(|(_, a)| a.clone())
            .collect()
    }

    /// Every (cwd, argv) the runner saw, in order.
    pub fn calls_with_cwd(&self) -> Vec<(PathBuf, Vec<String>)> {
        self.calls.lock().unwrap().clone()
    }

    pub fn saw(&self, args: &[&str]) -> bool {
        self.calls().contains(&argv(args))
    }
}

impl CommandRunner for ScriptedRunner {
    fn run(&self, cwd: &Path, args: &[&str]) -> io::Result<CommandOutput> {
        let args = argv(args);
        self.calls
            .lock()
            .unwrap()
            .push((cwd.to_path_buf(), args.clone()));
        Ok(self
            .responses
            .iter()
            .find(|(a, _)| *a == args)
            .map(|(_, o)| o.clone())
            .unwrap_or_else(|| CommandOutput::failed(1, "unscripted")))
    }
}

/// Lowercase, backslash-separated key for the fake filesystem.
pub fn key(p: &Path) -> String {
    p.to_string_lossy().replace('/', "\\").to_ascii_lowercase()
}

/// In-memory `BootstrapFs`. `links` are reparse points; `canonical` overrides
/// `canonicalize`; the `fail_*` flags make the matching operation error.
#[derive(Default)]
pub struct FakeFs {
    pub files: Mutex<HashMap<String, String>>,
    pub dirs: Mutex<BTreeSet<String>>,
    pub links: Mutex<BTreeSet<String>>,
    pub canonical: HashMap<String, PathBuf>,
    pub fail_symlink: bool,
    pub fail_hardlink: bool,
    /// Every (operation, path) that changed the filesystem.
    pub writes: Mutex<Vec<(String, String)>>,
}

impl FakeFs {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn file(self, p: &str, body: &str) -> Self {
        self.files
            .lock()
            .unwrap()
            .insert(key(Path::new(p)), body.into());
        self
    }

    pub fn dir(self, p: &str) -> Self {
        self.dirs.lock().unwrap().insert(key(Path::new(p)));
        self
    }

    /// A directory symlink or junction.
    pub fn link(self, p: &str) -> Self {
        self.links.lock().unwrap().insert(key(Path::new(p)));
        self.dir(p)
    }

    pub fn resolves(mut self, p: &str, to: &str) -> Self {
        self.canonical.insert(key(Path::new(p)), PathBuf::from(to));
        self
    }

    pub fn writes(&self) -> Vec<(String, String)> {
        self.writes.lock().unwrap().clone()
    }

    pub fn written_paths(&self) -> Vec<String> {
        self.writes().into_iter().map(|(_, p)| p).collect()
    }

    pub fn clear_writes(&self) {
        self.writes.lock().unwrap().clear();
    }

    fn wrote(&self, op: &str, p: &Path) {
        self.writes.lock().unwrap().push((op.into(), key(p)));
    }

    fn add_file(&self, p: &Path) {
        self.files.lock().unwrap().insert(key(p), String::new());
    }

    fn add_dir(&self, p: &Path) {
        self.dirs.lock().unwrap().insert(key(p));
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
    fn canonicalize(&self, p: &Path) -> io::Result<PathBuf> {
        Ok(self
            .canonical
            .get(&key(p))
            .cloned()
            .unwrap_or_else(|| p.to_path_buf()))
    }
    fn read_to_string(&self, p: &Path) -> io::Result<String> {
        self.files
            .lock()
            .unwrap()
            .get(&key(p))
            .cloned()
            .ok_or_else(|| io::ErrorKind::NotFound.into())
    }
    fn create_dir_all(&self, p: &Path) -> io::Result<()> {
        self.add_dir(p);
        Ok(())
    }
    fn copy_file(&self, _src: &Path, dst: &Path) -> io::Result<()> {
        self.wrote("copy_file", dst);
        self.add_file(dst);
        Ok(())
    }
    fn copy_dir_recursive(&self, _src: &Path, dst: &Path) -> io::Result<()> {
        self.wrote("copy_dir_recursive", dst);
        self.add_dir(dst);
        Ok(())
    }
    fn symlink_dir(&self, _target: &Path, link: &Path) -> io::Result<()> {
        if self.fail_symlink {
            return Err(io::Error::from_raw_os_error(1314));
        }
        self.wrote("symlink_dir", link);
        self.links.lock().unwrap().insert(key(link));
        self.add_dir(link);
        Ok(())
    }
    fn symlink_file(&self, _target: &Path, link: &Path) -> io::Result<()> {
        if self.fail_symlink {
            return Err(io::Error::from_raw_os_error(1314));
        }
        self.wrote("symlink_file", link);
        self.links.lock().unwrap().insert(key(link));
        self.add_file(link);
        Ok(())
    }
    fn junction(&self, _target: &Path, link: &Path) -> io::Result<()> {
        self.wrote("junction", link);
        self.links.lock().unwrap().insert(key(link));
        self.add_dir(link);
        Ok(())
    }
    fn hard_link(&self, _src: &Path, dst: &Path) -> io::Result<()> {
        if self.fail_hardlink {
            return Err(io::ErrorKind::Unsupported.into());
        }
        self.wrote("hard_link", dst);
        self.add_file(dst);
        Ok(())
    }
    fn remove_link(&self, p: &Path) -> io::Result<()> {
        self.wrote("remove_link", p);
        self.links.lock().unwrap().remove(&key(p));
        self.dirs.lock().unwrap().remove(&key(p));
        self.files.lock().unwrap().remove(&key(p));
        Ok(())
    }
    fn is_link(&self, p: &Path) -> bool {
        self.links.lock().unwrap().contains(&key(p))
    }
}
