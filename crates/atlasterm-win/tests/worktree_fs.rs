//! Real NTFS link behaviour of `WindowsBootstrapFs` as a standard (non-elevated) user.
#![cfg(windows)]

use atlasterm_core::git::BootstrapFs;
use atlasterm_win::worktree_fs::{is_reparse_point, WindowsBootstrapFs};
use std::fs;
use std::path::{Path, PathBuf};

/// Temp directory whose path contains a space; removed on drop.
struct TempRoot(PathBuf);

impl TempRoot {
    fn new(tag: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("atlasterm wfs {tag} {}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        Self(root)
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn make_target(root: &Path) -> PathBuf {
    let target = root.join("main repo").join("node_modules");
    fs::create_dir_all(&target).unwrap();
    fs::write(target.join("sentinel.txt"), "keep").unwrap();
    target
}

fn lists_sentinel(dir: &Path) -> bool {
    fs::read_dir(dir)
        .unwrap()
        .filter_map(Result::ok)
        .any(|e| e.file_name() == "sentinel.txt")
}

#[test]
fn junction_only_links_and_unlinks_without_touching_target() {
    let tmp = TempRoot::new("junction");
    let target = make_target(&tmp.0);
    let link = tmp.0.join("work tree").join("node_modules");
    fs::create_dir_all(link.parent().unwrap()).unwrap();

    let wfs = WindowsBootstrapFs::junction_only();
    assert!(wfs.symlink_dir(&target, &link).is_err());
    wfs.junction(&target, &link).unwrap();

    assert!(
        lists_sentinel(&link),
        "junction should list the target's sentinel"
    );
    assert!(is_reparse_point(&link));
    assert!(wfs.is_link(&link));
    assert!(!wfs.is_link(&target));

    wfs.remove_link(&link).unwrap();
    assert!(!wfs.exists(&link));
    assert!(target.is_dir());
    assert!(target.join("sentinel.txt").is_file());
}

#[test]
fn default_strategy_produces_working_directory_link() {
    let tmp = TempRoot::new("default");
    let target = make_target(&tmp.0);
    let link = tmp.0.join("work tree").join("node_modules");
    fs::create_dir_all(link.parent().unwrap()).unwrap();

    // Same order core's bootstrap uses: symlink, then junction fallback.
    let wfs = WindowsBootstrapFs::new();
    if wfs.symlink_dir(&target, &link).is_err() {
        wfs.junction(&target, &link).unwrap();
    }

    assert!(lists_sentinel(&link));
    assert!(is_reparse_point(&link));
    assert!(wfs.is_link(&link));

    wfs.remove_link(&link).unwrap();
    assert!(!wfs.exists(&link));
    assert!(target.join("sentinel.txt").is_file());
}
