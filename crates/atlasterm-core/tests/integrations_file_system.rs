//! Acceptance tests for `integrations::file_system` (spec A.1).

#[path = "support/integrations.rs"]
mod support;

mod integrations {
    mod file_system {
        use crate::support::*;
        use atlasterm_core::integrations::{FileSystem, LocalFileSystem, MemoryFileSystem};
        use std::path::{Path, PathBuf};
        use std::sync::Arc;

        // ---- MemoryFileSystem ---------------------------------------------------

        #[test]
        fn memory_write_read_exists_is_file() {
            let fs = MemoryFileSystem::default();
            let p = Path::new(r"C:\Users\t\.claude\settings.json");
            assert!(!fs.file_exists(p));
            assert!(!fs.is_file(p));
            fs.write(p, b"{}").unwrap();
            assert!(fs.file_exists(p));
            assert!(fs.is_file(p));
            assert_eq!(fs.read(p).unwrap().to_vec(), b"{}".to_vec());
        }

        #[test]
        fn memory_paths_compare_case_insensitively() {
            let fs = MemoryFileSystem::default();
            fs.write(Path::new(r"C:\Users\T\AppData\Roaming\npm\Copilot.CMD"), b"x")
                .unwrap();
            let lower = Path::new(r"c:\users\t\appdata\roaming\npm\copilot.cmd");
            assert!(fs.file_exists(lower));
            assert!(fs.is_file(lower));
            assert_eq!(fs.read(lower).unwrap().to_vec(), b"x".to_vec());

            fs.write(lower, b"y").unwrap();
            assert_eq!(
                fs.read(Path::new(r"C:\USERS\T\APPDATA\ROAMING\NPM\COPILOT.CMD"))
                    .unwrap()
                    .to_vec(),
                b"y".to_vec()
            );
        }

        #[test]
        fn memory_copy_and_remove() {
            let fs = MemoryFileSystem::default();
            let a = Path::new(r"C:\a.json");
            let b = Path::new(r"C:\a.json.atlasterm-bak");
            fs.write(a, b"one").unwrap();
            fs.copy(a, b).unwrap();
            assert_eq!(fs.read(b).unwrap().to_vec(), b"one".to_vec());
            fs.write(a, b"two").unwrap();
            fs.copy(b, a).unwrap();
            assert_eq!(fs.read(a).unwrap().to_vec(), b"one".to_vec());
            fs.remove(b).unwrap();
            assert!(!fs.file_exists(b));
            assert!(fs.read(b).is_err());
        }

        #[test]
        fn memory_read_missing_is_error() {
            let fs = MemoryFileSystem::default();
            assert!(fs.read(Path::new(r"C:\missing.json")).is_err());
        }

        #[test]
        fn memory_fs_is_usable_as_shared_trait_object() {
            let fs = mem();
            let dyn_fs: Arc<dyn FileSystem> = fs.clone();
            dyn_fs.write(Path::new(r"C:\x.txt"), b"hi").unwrap();
            assert_eq!(get(&fs, r"C:\x.txt"), "hi");
            fn assert_send_sync<T: Send + Sync + ?Sized>() {}
            assert_send_sync::<dyn FileSystem>();
            assert_send_sync::<MemoryFileSystem>();
        }

        // ---- LocalFileSystem ----------------------------------------------------

        fn scratch(name: &str) -> PathBuf {
            let dir = std::env::temp_dir().join(format!(
                "atlasterm-integrations-fs-{}-{}",
                name,
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            dir
        }

        #[allow(clippy::default_constructed_unit_structs)]
        fn local_fs() -> LocalFileSystem {
            LocalFileSystem::default()
        }

        #[test]
        fn local_round_trip_in_temp_dir() {
            let root = scratch("round-trip");
            let fs = local_fs();
            let dir = root.join("nested").join("deeper");
            fs.create_dir_all(&dir).unwrap();
            assert!(dir.is_dir());
            assert!(!fs.is_file(&dir), "a directory is not a file");

            let file = dir.join("settings.json");
            assert!(!fs.file_exists(&file));
            fs.write(&file, b"{\"a\":1}\n").unwrap();
            assert!(fs.file_exists(&file));
            assert!(fs.is_file(&file));
            assert_eq!(fs.read(&file).unwrap().to_vec(), b"{\"a\":1}\n".to_vec());

            // Overwrite (atomic temp + rename) leaves no stray files behind.
            fs.write(&file, b"second").unwrap();
            assert_eq!(std::fs::read(&file).unwrap(), b"second");
            let names: Vec<_> = std::fs::read_dir(&dir)
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            assert_eq!(names.len(), 1, "temp file left behind: {names:?}");

            let bak = dir.join("settings.json.atlasterm-bak");
            fs.copy(&file, &bak).unwrap();
            assert_eq!(std::fs::read(&bak).unwrap(), b"second");
            fs.write(&file, b"third").unwrap();
            fs.copy(&bak, &file).unwrap();
            assert_eq!(std::fs::read(&file).unwrap(), b"second");

            fs.remove(&bak).unwrap();
            assert!(!bak.exists());
            assert!(fs.read(&bak).is_err());

            let _ = std::fs::remove_dir_all(&root);
        }
    }
}
