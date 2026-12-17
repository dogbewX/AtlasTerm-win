//! Real Windows filesystem for worktree bootstrap: copies, relative symlinks,
//! NTFS junctions (no admin rights), hardlinks, and non-following link removal.

use atlasterm_core::git::BootstrapFs;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[cfg(windows)]
use std::os::windows::fs::MetadataExt;

/// `FILE_ATTRIBUTE_REPARSE_POINT`: symlinks and junctions carry this attribute.
#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
/// `FILE_ATTRIBUTE_DIRECTORY`: set on directory symlinks and junctions too.
#[cfg(windows)]
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;

/// [`BootstrapFs`] over `std::fs` plus `FSCTL_SET_REPARSE_POINT` junctions.
#[derive(Debug, Clone)]
pub struct WindowsBootstrapFs {
    try_symlinks: bool,
}

impl Default for WindowsBootstrapFs {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowsBootstrapFs {
    /// Default strategy: symlink first, junction/hardlink/copy fallback.
    pub fn new() -> Self {
        Self { try_symlinks: true }
    }

    /// For tests: symlink attempts always fail, so directory links take the
    /// junction fallback even on Developer Mode machines.
    pub fn junction_only() -> Self {
        Self {
            try_symlinks: false,
        }
    }

    fn symlinks_disabled() -> io::Error {
        io::Error::new(io::ErrorKind::Unsupported, "symlinks disabled (junction_only)")
    }
}

/// True when `path` itself (not its target) is a symlink or junction.
pub fn is_reparse_point(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        #[cfg(windows)]
        Ok(meta) => meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0,
        #[cfg(not(windows))]
        Ok(meta) => meta.file_type().is_symlink(),
        Err(_) => false,
    }
}

impl BootstrapFs for WindowsBootstrapFs {
    fn exists(&self, path: &Path) -> bool {
        // A dangling link still occupies the destination.
        fs::symlink_metadata(path).is_ok()
    }

    fn is_dir(&self, path: &Path) -> bool {
        path.is_dir()
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        fs::canonicalize(path)
    }

    fn read_to_string(&self, path: &Path) -> io::Result<String> {
        fs::read_to_string(path)
    }

    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        fs::create_dir_all(path)
    }

    fn copy_file(&self, src: &Path, dst: &Path) -> io::Result<()> {
        // `std::fs::copy` uses `CopyFileExW`, which preserves attributes.
        fs::copy(src, dst).map(|_| ())
    }

    fn copy_dir_recursive(&self, src: &Path, dst: &Path) -> io::Result<()> {
        copy_tree(src, dst)
    }

    fn symlink_dir(&self, target: &Path, link: &Path) -> io::Result<()> {
        if !self.try_symlinks {
            return Err(Self::symlinks_disabled());
        }
        #[cfg(windows)]
        {
            std::os::windows::fs::symlink_dir(target, link)
        }
        #[cfg(not(windows))]
        {
            std::os::unix::fs::symlink(target, link)
        }
    }

    fn symlink_file(&self, target: &Path, link: &Path) -> io::Result<()> {
        if !self.try_symlinks {
            return Err(Self::symlinks_disabled());
        }
        #[cfg(windows)]
        {
            std::os::windows::fs::symlink_file(target, link)
        }
        #[cfg(not(windows))]
        {
            std::os::unix::fs::symlink(target, link)
        }
    }

    fn junction(&self, target: &Path, link: &Path) -> io::Result<()> {
        create_junction(target, link)
    }

    fn hard_link(&self, src: &Path, dst: &Path) -> io::Result<()> {
        fs::hard_link(src, dst)
    }

    fn remove_link(&self, path: &Path) -> io::Result<()> {
        let meta = fs::symlink_metadata(path)?;
        #[cfg(windows)]
        let is_dir_link = meta.file_attributes() & FILE_ATTRIBUTE_DIRECTORY != 0;
        #[cfg(not(windows))]
        let is_dir_link = meta.is_dir();
        // `remove_dir` on a directory symlink or junction deletes only the link;
        // on a real directory it fails unless the directory is empty.
        if is_dir_link {
            fs::remove_dir(path)
        } else {
            fs::remove_file(path)
        }
    }

    fn is_link(&self, path: &Path) -> bool {
        is_reparse_point(path)
    }
}

/// Copies a directory tree. Reparse points inside `src` are skipped, never followed.
fn copy_tree(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let from = entry.path();
        if is_reparse_point(&from) {
            continue;
        }
        let to = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&from, &to)?;
        } else {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

/// Builds the NT substitute name (`\??\C:\x`, `\??\UNC\server\share`) and the
/// print name (`C:\x`) for a junction target.
fn junction_names(target: &Path) -> io::Result<(String, String)> {
    let absolute = std::path::absolute(target)?;
    let raw = absolute.to_string_lossy().replace('/', "\\");
    let print = if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        raw
    };
    let substitute = match print.strip_prefix(r"\\") {
        Some(unc) => format!(r"\??\UNC\{unc}"),
        None => format!(r"\??\{print}"),
    };
    Ok((substitute, print))
}

#[cfg(windows)]
fn create_junction(target: &Path, link: &Path) -> io::Result<()> {
    let (substitute, print) = junction_names(target)?;
    fs::create_dir(link)?;
    let result = set_mount_point(link, &substitute, &print);
    if result.is_err() {
        let _ = fs::remove_dir(link);
    }
    result
}

#[cfg(not(windows))]
fn create_junction(_target: &Path, _link: &Path) -> io::Result<()> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "junctions require Windows"))
}

/// Writes an `IO_REPARSE_TAG_MOUNT_POINT` reparse buffer onto the empty directory `link`.
#[cfg(windows)]
fn set_mount_point(link: &Path, substitute: &str, print: &str) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, GENERIC_WRITE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_NONE,
        OPEN_EXISTING,
    };
    use windows::Win32::System::IO::DeviceIoControl;

    const FSCTL_SET_REPARSE_POINT: u32 = 0x0009_00A4;
    const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;

    let sub: Vec<u16> = substitute.encode_utf16().collect();
    let prn: Vec<u16> = print.encode_utf16().collect();
    let sub_bytes = sub.len() * 2;
    let prn_bytes = prn.len() * 2;
    // PathBuffer holds both names, each NUL-terminated.
    let path_buffer_bytes = sub_bytes + 2 + prn_bytes + 2;
    let data_len = 8 + path_buffer_bytes;
    let too_long = || io::Error::new(io::ErrorKind::InvalidInput, "junction target too long");
    let data_len_u16 = u16::try_from(data_len).map_err(|_| too_long())?;
    let sub_bytes_u16 = u16::try_from(sub_bytes).map_err(|_| too_long())?;
    let prn_bytes_u16 = u16::try_from(prn_bytes).map_err(|_| too_long())?;

    let mut buf: Vec<u8> = Vec::with_capacity(8 + data_len);
    buf.extend_from_slice(&IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes());
    buf.extend_from_slice(&data_len_u16.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes()); // Reserved
    buf.extend_from_slice(&0u16.to_le_bytes()); // SubstituteNameOffset
    buf.extend_from_slice(&sub_bytes_u16.to_le_bytes());
    buf.extend_from_slice(&(sub_bytes_u16 + 2).to_le_bytes()); // PrintNameOffset
    buf.extend_from_slice(&prn_bytes_u16.to_le_bytes());
    for unit in sub.iter().chain(std::iter::once(&0)).chain(prn.iter()).chain(std::iter::once(&0)) {
        buf.extend_from_slice(&unit.to_le_bytes());
    }

    let wide: Vec<u16> = link.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let handle = unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            GENERIC_WRITE.0,
            FILE_SHARE_NONE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )
    }
    .map_err(|e| io::Error::from_raw_os_error(e.code().0 & 0xFFFF))?;
    let mut returned = 0u32;
    let result = unsafe {
        DeviceIoControl(
            handle,
            FSCTL_SET_REPARSE_POINT,
            Some(buf.as_ptr().cast()),
            buf.len() as u32,
            None,
            0,
            Some(&mut returned),
            None,
        )
    };
    unsafe {
        let _ = CloseHandle(handle);
    }
    result.map_err(|e| io::Error::from_raw_os_error(e.code().0 & 0xFFFF))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn junction_names_use_nt_prefix() {
        let (sub, print) = junction_names(Path::new(r"C:\Users\a b\repo\node_modules")).unwrap();
        assert_eq!(sub, r"\??\C:\Users\a b\repo\node_modules");
        assert_eq!(print, r"C:\Users\a b\repo\node_modules");

        let (sub, print) = junction_names(Path::new(r"\\?\C:\x\y")).unwrap();
        assert_eq!(sub, r"\??\C:\x\y");
        assert_eq!(print, r"C:\x\y");

        let (sub, print) = junction_names(Path::new(r"\\?\UNC\server\share\dir")).unwrap();
        assert_eq!(sub, r"\??\UNC\server\share\dir");
        assert_eq!(print, r"\\server\share\dir");
    }

    #[cfg(windows)]
    #[test]
    fn junction_links_and_unlinks_without_touching_target() {
        let root = std::env::temp_dir().join(format!("atlasterm wfs {}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let target = root.join("main repo").join("node_modules");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("sentinel.txt"), "x").unwrap();
        let link = root.join("wt").join("node_modules");
        fs::create_dir_all(link.parent().unwrap()).unwrap();

        let wfs = WindowsBootstrapFs::junction_only();
        assert!(wfs.symlink_dir(&target, &link).is_err());
        wfs.junction(&target, &link).unwrap();
        assert!(link.join("sentinel.txt").is_file());
        assert!(wfs.is_link(&link));
        assert!(!wfs.is_link(&target));

        wfs.remove_link(&link).unwrap();
        assert!(!wfs.exists(&link));
        assert!(target.join("sentinel.txt").is_file());
        fs::remove_dir_all(&root).unwrap();
    }
}
