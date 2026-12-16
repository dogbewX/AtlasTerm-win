//! File access used by the integrations installer, injected so tests run against memory.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// File access seam for [`super::IntegrationInstaller`] and friends.
pub trait FileSystem: Send + Sync {
    fn file_exists(&self, path: &Path) -> bool;
    fn read(&self, path: &Path) -> io::Result<Vec<u8>>;
    /// Writes atomically: a temp file in the same directory, then a rename.
    fn write(&self, path: &Path, data: &[u8]) -> io::Result<()>;
    /// Copies `from` over `to`, replacing it.
    fn copy(&self, from: &Path, to: &Path) -> io::Result<()>;
    fn remove(&self, path: &Path) -> io::Result<()>;
    /// Creates the directory and any missing parents.
    fn create_dir_all(&self, path: &Path) -> io::Result<()>;
    fn is_file(&self, path: &Path) -> bool;
}

impl<T: FileSystem + ?Sized> FileSystem for Arc<T> {
    fn file_exists(&self, path: &Path) -> bool {
        (**self).file_exists(path)
    }
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        (**self).read(path)
    }
    fn write(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        (**self).write(path, data)
    }
    fn copy(&self, from: &Path, to: &Path) -> io::Result<()> {
        (**self).copy(from, to)
    }
    fn remove(&self, path: &Path) -> io::Result<()> {
        (**self).remove(path)
    }
    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        (**self).create_dir_all(path)
    }
    fn is_file(&self, path: &Path) -> bool {
        (**self).is_file(path)
    }
}

/// The real file system (`std::fs` only).
#[derive(Debug, Clone, Copy, Default)]
pub struct LocalFileSystem;

impl LocalFileSystem {
    pub fn new() -> Self {
        Self
    }
}

impl FileSystem for LocalFileSystem {
    fn file_exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        std::fs::read(path)
    }

    fn write(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        let dir = match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
            _ => PathBuf::from("."),
        };
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "file".to_string());
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let temp = dir.join(format!(".{name}.{}-{nanos}.tmp", std::process::id()));
        if let Err(error) = std::fs::write(&temp, data) {
            let _ = std::fs::remove_file(&temp);
            return Err(error);
        }
        if let Err(error) = std::fs::rename(&temp, path) {
            let _ = std::fs::remove_file(&temp);
            return Err(error);
        }
        Ok(())
    }

    fn copy(&self, from: &Path, to: &Path) -> io::Result<()> {
        std::fs::copy(from, to).map(|_| ())
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        std::fs::remove_file(path)
    }

    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        if path.as_os_str().is_empty() {
            return Ok(());
        }
        std::fs::create_dir_all(path)
    }

    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }
}

/// In-memory file system for tests. Path keys compare case-insensitively and treat `/` like `\`,
/// as Windows does. Directories are implicit.
#[derive(Debug, Default)]
pub struct MemoryFileSystem {
    pub files: Mutex<BTreeMap<PathBuf, Vec<u8>>>,
}

fn normalized(path: &Path) -> String {
    path.to_string_lossy().replace('/', "\\").to_lowercase()
}

fn find_key(files: &BTreeMap<PathBuf, Vec<u8>>, path: &Path) -> Option<PathBuf> {
    let wanted = normalized(path);
    files.keys().find(|key| normalized(key) == wanted).cloned()
}

fn not_found(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("{} not found", path.display()),
    )
}

impl MemoryFileSystem {
    pub fn new() -> Self {
        Self::default()
    }

    /// Builds a file system holding `files`.
    pub fn with_files<P, D, I>(files: I) -> Self
    where
        P: Into<PathBuf>,
        D: Into<Vec<u8>>,
        I: IntoIterator<Item = (P, D)>,
    {
        let fs = Self::new();
        for (path, data) in files {
            fs.insert(path, data);
        }
        fs
    }

    /// Sets a file's bytes directly (not counted as an atomic write).
    pub fn insert(&self, path: impl Into<PathBuf>, data: impl Into<Vec<u8>>) {
        let path = path.into();
        let mut files = self.files.lock().expect("memory fs lock");
        let key = find_key(&files, &path).unwrap_or(path);
        files.insert(key, data.into());
    }

    /// A file's bytes, if present.
    pub fn get(&self, path: impl AsRef<Path>) -> Option<Vec<u8>> {
        let files = self.files.lock().expect("memory fs lock");
        find_key(&files, path.as_ref()).and_then(|key| files.get(&key).cloned())
    }

    /// A file's contents as UTF-8 text, if present.
    pub fn get_string(&self, path: impl AsRef<Path>) -> Option<String> {
        self.get(path)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Every stored path, sorted.
    pub fn paths(&self) -> Vec<PathBuf> {
        self.files
            .lock()
            .expect("memory fs lock")
            .keys()
            .cloned()
            .collect()
    }
}

impl FileSystem for MemoryFileSystem {
    fn file_exists(&self, path: &Path) -> bool {
        let files = self.files.lock().expect("memory fs lock");
        find_key(&files, path).is_some()
    }

    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        self.get(path).ok_or_else(|| not_found(path))
    }

    fn write(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        self.insert(path.to_path_buf(), data.to_vec());
        Ok(())
    }

    fn copy(&self, from: &Path, to: &Path) -> io::Result<()> {
        let data = self.read(from)?;
        self.insert(to.to_path_buf(), data);
        Ok(())
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        let mut files = self.files.lock().expect("memory fs lock");
        match find_key(&files, path) {
            Some(key) => {
                files.remove(&key);
                Ok(())
            }
            None => Err(not_found(path)),
        }
    }

    fn create_dir_all(&self, _path: &Path) -> io::Result<()> {
        Ok(())
    }

    fn is_file(&self, path: &Path) -> bool {
        self.file_exists(path)
    }
}
