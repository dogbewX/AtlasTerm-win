//! Acceptance tests for the `HKCU\Environment` `PATH` installer (`atlasterm_win::path_install`).
//!
//! Runs headlessly against a fake `UserEnvironment` and the core `MemoryFileSystem`; nothing here
//! touches the real registry. Tests live in a `path_install` module so
//! `cargo test -p atlasterm-win path_install` selects them.

mod path_install {
    use std::io;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use atlasterm_core::integrations::{FileSystem, MemoryFileSystem};
    use atlasterm_win::path_install::{
        append_path_entry, path_contains, remove_path_entry, AtlasPathInstaller, PathValueKind,
        UserEnvironment,
    };
    use serde_json::Value;

    const BIN: &str = r"C:\Users\me\AppData\Local\AtlasTerm\bin";
    const INSTALLED: &str = r"C:\Users\me\AppData\Local\AtlasTerm\bin\atlas.exe";
    const BUNDLED: &str = r"C:\Program Files\AtlasTerm\atlas.exe";

    // ---------------------------------------------------------------- fakes

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Kind {
        Sz,
        ExpandSz,
    }

    #[derive(Debug, Default)]
    struct EnvState {
        value: Option<(String, Kind)>,
        writes: Vec<String>,
        broadcasts: usize,
    }

    /// Fake registry: the test keeps a clone of the shared state to inspect after the installer
    /// (which owns the boxed fake) has run.
    #[derive(Clone, Default)]
    struct FakeEnv(Arc<Mutex<EnvState>>);

    impl FakeEnv {
        fn with_value(value: Option<(&str, Kind)>) -> Self {
            let env = FakeEnv::default();
            env.0.lock().unwrap().value = value.map(|(v, k)| (v.to_string(), k));
            env
        }
        fn value(&self) -> Option<(String, Kind)> {
            self.0.lock().unwrap().value.clone()
        }
        fn writes(&self) -> Vec<String> {
            self.0.lock().unwrap().writes.clone()
        }
        fn broadcasts(&self) -> usize {
            self.0.lock().unwrap().broadcasts
        }
    }

    impl UserEnvironment for FakeEnv {
        fn read_user_path(&self) -> io::Result<Option<(String, PathValueKind)>> {
            Ok(self.0.lock().unwrap().value.clone().map(|(v, k)| {
                let kind = match k {
                    Kind::Sz => PathValueKind::Sz,
                    Kind::ExpandSz => PathValueKind::ExpandSz,
                };
                (v, kind)
            }))
        }

        fn write_user_path(&self, value: &str) -> io::Result<()> {
            let mut state = self.0.lock().unwrap();
            // The contract: writes are always REG_EXPAND_SZ.
            state.value = Some((value.to_string(), Kind::ExpandSz));
            state.writes.push(value.to_string());
            Ok(())
        }

        fn broadcast_environment_change(&self) {
            self.0.lock().unwrap().broadcasts += 1;
        }
    }

    /// `MemoryFileSystem` wrapper that counts mutating calls, to prove no-op paths copy nothing.
    #[derive(Default)]
    struct CountingFs {
        inner: MemoryFileSystem,
        mutations: AtomicUsize,
    }

    impl CountingFs {
        fn mutations(&self) -> usize {
            self.mutations.load(Ordering::SeqCst)
        }
    }

    impl FileSystem for CountingFs {
        fn file_exists(&self, path: &Path) -> bool {
            self.inner.file_exists(path)
        }
        fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
            self.inner.read(path)
        }
        fn write(&self, path: &Path, data: &[u8]) -> io::Result<()> {
            self.mutations.fetch_add(1, Ordering::SeqCst);
            self.inner.write(path, data)
        }
        fn copy(&self, from: &Path, to: &Path) -> io::Result<()> {
            self.mutations.fetch_add(1, Ordering::SeqCst);
            self.inner.copy(from, to)
        }
        fn remove(&self, path: &Path) -> io::Result<()> {
            self.mutations.fetch_add(1, Ordering::SeqCst);
            self.inner.remove(path)
        }
        fn create_dir_all(&self, path: &Path) -> io::Result<()> {
            self.inner.create_dir_all(path)
        }
        fn is_file(&self, path: &Path) -> bool {
            self.inner.is_file(path)
        }
    }

    fn installer(
        env: &FakeEnv,
        fs: &Arc<CountingFs>,
        bin_dir: &str,
        bundled: Option<&str>,
    ) -> AtlasPathInstaller {
        AtlasPathInstaller {
            env: Box::new(env.clone()),
            fs: fs.clone(),
            bin_dir: PathBuf::from(bin_dir),
            bundled_cli: bundled.map(PathBuf::from),
        }
    }

    fn fs_with_bundled() -> Arc<CountingFs> {
        let fs = Arc::new(CountingFs::default());
        fs.inner.insert(BUNDLED, b"MZ-atlas-v2".to_vec());
        fs
    }

    fn status_json(inst: &AtlasPathInstaller) -> Value {
        serde_json::to_value(inst.status()).expect("AtlasPathStatus serializes")
    }

    /// The real `%LOCALAPPDATA%\AtlasTerm\bin`, so either expansion strategy (process env or a
    /// suffix match) recognises the literal `%LOCALAPPDATA%\AtlasTerm\bin` entry.
    fn real_bin_dir() -> String {
        let local = std::env::var("LOCALAPPDATA")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| r"C:\Users\me\AppData\Local".to_string());
        format!(r"{}\AtlasTerm\bin", local.trim_end_matches('\\'))
    }

    // ---------------------------------------------------------- pure helpers

    #[test]
    fn path_contains_ignores_case_quotes_trailing_slash_and_separators() {
        let value = r#"C:\Windows;"c:\users\ME\appdata\local\atlasterm\BIN\";D:\tools"#;
        assert!(path_contains(value, BIN));
        assert!(path_contains(r"C:/Users/me/AppData/Local/AtlasTerm/bin/", BIN));
        assert!(!path_contains(r"C:\Windows;D:\tools", BIN));
        assert!(!path_contains(r"C:\Users\me\AppData\Local\AtlasTerm\bin2", BIN));
        assert!(!path_contains(r"C:\Users\me\AppData\Local\AtlasTerm", BIN));
        assert!(!path_contains("", BIN));
    }

    #[test]
    fn path_contains_treats_literal_localappdata_entry_as_present() {
        let bin = real_bin_dir();
        assert!(path_contains(r"C:\Windows;%LOCALAPPDATA%\AtlasTerm\bin", &bin));
        assert!(path_contains(r"%localappdata%\atlasterm\bin\", &bin));
        assert!(!path_contains(r"%LOCALAPPDATA%\Other\bin", &bin));
    }

    #[test]
    fn append_keeps_entries_unexpanded_and_never_doubles_semicolons() {
        assert_eq!(
            append_path_entry(r"%USERPROFILE%\bin;C:\Windows", BIN),
            format!(r"%USERPROFILE%\bin;C:\Windows;{BIN}")
        );
        assert_eq!(
            append_path_entry(r"%USERPROFILE%\bin;", BIN),
            format!(r"%USERPROFILE%\bin;{BIN}")
        );
        assert_eq!(append_path_entry("", BIN), BIN);
        for value in [
            "C:\\a;",
            "C:\\a;;",
            ";C:\\a",
            "C:\\a;;C:\\b",
            "%SystemRoot%\\system32;",
        ] {
            let out = append_path_entry(value, BIN);
            assert!(!out.ends_with(';'), "{out}");
            assert!(out.ends_with(BIN), "{out}");
            assert!(out.contains("C:\\") || out.contains("%SystemRoot%"), "{out}");
            // Never introduces a new `;;` (pre-existing empty entries may be kept or collapsed).
            let before = value.matches(";;").count();
            assert!(out.matches(";;").count() <= before, "{value} -> {out}");
            assert!(!out[..out.len() - BIN.len()].ends_with(";;"), "{out}");
        }
    }

    #[test]
    fn append_preserves_order_of_existing_entries() {
        let value = r"%SystemRoot%\system32;%USERPROFILE%\bin;D:\z;C:\a";
        let out = append_path_entry(value, BIN);
        let entries: Vec<&str> = out.split(';').filter(|e| !e.is_empty()).collect();
        assert_eq!(
            entries,
            [r"%SystemRoot%\system32", r"%USERPROFILE%\bin", r"D:\z", r"C:\a", BIN]
        );
    }

    #[test]
    fn remove_drops_only_matching_entries() {
        let value = format!(
            r#"%USERPROFILE%\bin;{BIN};C:\Windows;"c:\users\me\appdata\local\atlasterm\bin\";D:\tools"#
        );
        let out = remove_path_entry(&value, BIN);
        let entries: Vec<&str> = out.split(';').filter(|e| !e.is_empty()).collect();
        assert_eq!(entries, [r"%USERPROFILE%\bin", r"C:\Windows", r"D:\tools"]);
        assert!(!out.contains(";;"), "{out}");
        assert!(!out.starts_with(';') && !out.ends_with(';'), "{out}");
        assert_eq!(remove_path_entry(r"C:\Windows;D:\tools", BIN), r"C:\Windows;D:\tools");
    }

    // ------------------------------------------------------------ installer

    #[test]
    fn install_appends_to_reg_sz_value_unexpanded_and_writes_expand_sz() {
        let env = FakeEnv::with_value(Some((r"%USERPROFILE%\bin;C:\Windows", Kind::Sz)));
        let fs = fs_with_bundled();
        let inst = installer(&env, &fs, BIN, Some(BUNDLED));

        assert!(inst.install().is_ok(), "install failed");

        assert_eq!(env.writes(), [format!(r"%USERPROFILE%\bin;C:\Windows;{BIN}")]);
        let (value, kind) = env.value().unwrap();
        assert_eq!(kind, Kind::ExpandSz);
        assert!(value.starts_with(r"%USERPROFILE%\bin;C:\Windows;"), "{value}");
        assert!(!value.contains(";;"), "{value}");
        assert_eq!(env.broadcasts(), 1);
        assert_eq!(fs.inner.get(INSTALLED).as_deref(), Some(&b"MZ-atlas-v2"[..]));

        let status = status_json(&inst);
        assert_eq!(status["onPath"], true);
        assert_eq!(status["binaryInstalled"], true);
        assert_eq!(status["upToDate"], true);
    }

    #[test]
    fn install_with_case_or_trailing_slash_duplicate_does_not_write() {
        for existing in [
            r"C:\Windows;c:\users\me\appdata\local\atlasterm\bin",
            r"C:\Windows;C:\Users\me\AppData\Local\AtlasTerm\bin\",
            r#"C:\Windows;"C:/Users/me/AppData/Local/AtlasTerm/bin/""#,
        ] {
            let env = FakeEnv::with_value(Some((existing, Kind::Sz)));
            let fs = fs_with_bundled();
            let inst = installer(&env, &fs, BIN, Some(BUNDLED));

            assert!(inst.install().is_ok(), "install failed for {existing}");

            assert!(env.writes().is_empty(), "{existing}: {:?}", env.writes());
            assert_eq!(env.broadcasts(), 0, "{existing}");
            // Unwritten value keeps its original text and REG_SZ type.
            assert_eq!(env.value(), Some((existing.to_string(), Kind::Sz)));
            assert_eq!(status_json(&inst)["onPath"], true);
        }
    }

    #[test]
    fn install_treats_literal_localappdata_entry_as_present() {
        let bin = real_bin_dir();
        let existing = r"%SystemRoot%;%LOCALAPPDATA%\AtlasTerm\bin";
        let env = FakeEnv::with_value(Some((existing, Kind::ExpandSz)));
        let fs = fs_with_bundled();
        let inst = installer(&env, &fs, &bin, Some(BUNDLED));

        assert_eq!(status_json(&inst)["onPath"], true);
        assert!(inst.install().is_ok(), "install failed");

        assert!(env.writes().is_empty(), "{:?}", env.writes());
        assert_eq!(env.broadcasts(), 0);
        assert_eq!(env.value(), Some((existing.to_string(), Kind::ExpandSz)));
    }

    #[test]
    fn install_with_missing_value_writes_just_the_bin_dir() {
        let env = FakeEnv::with_value(None);
        let fs = fs_with_bundled();
        let inst = installer(&env, &fs, BIN, Some(BUNDLED));
        assert_eq!(status_json(&inst)["onPath"], false);

        assert!(inst.install().is_ok(), "install failed");

        assert_eq!(env.writes(), [BIN.to_string()]);
        assert_eq!(env.value(), Some((BIN.to_string(), Kind::ExpandSz)));
        assert_eq!(env.broadcasts(), 1);
    }

    #[test]
    fn install_with_empty_value_writes_just_the_bin_dir() {
        let env = FakeEnv::with_value(Some(("", Kind::ExpandSz)));
        let fs = fs_with_bundled();
        let inst = installer(&env, &fs, BIN, Some(BUNDLED));

        assert!(inst.install().is_ok(), "install failed");

        assert_eq!(env.writes(), [BIN.to_string()]);
        assert_eq!(env.broadcasts(), 1);
    }

    #[test]
    fn install_never_produces_double_semicolons() {
        for existing in [r"C:\Windows;", r"%USERPROFILE%\bin;C:\Windows;"] {
            let env = FakeEnv::with_value(Some((existing, Kind::ExpandSz)));
            let fs = fs_with_bundled();
            let inst = installer(&env, &fs, BIN, Some(BUNDLED));

            assert!(inst.install().is_ok(), "install failed");

            let written = env.writes();
            assert_eq!(written.len(), 1);
            assert!(!written[0].contains(";;"), "{}", written[0]);
            assert_eq!(written[0], format!("{existing}{BIN}"));
        }
    }

    #[test]
    fn install_twice_writes_and_broadcasts_once() {
        let env = FakeEnv::with_value(Some((r"C:\Windows", Kind::ExpandSz)));
        let fs = fs_with_bundled();
        let inst = installer(&env, &fs, BIN, Some(BUNDLED));

        assert!(inst.install().is_ok());
        assert!(inst.install().is_ok());

        assert_eq!(env.writes().len(), 1);
        assert_eq!(env.broadcasts(), 1);
        assert_eq!(env.value().unwrap().0, format!(r"C:\Windows;{BIN}"));
    }

    #[test]
    fn uninstall_removes_only_our_entry_and_keeps_binary() {
        let existing = format!(r"%USERPROFILE%\bin;{BIN};C:\Windows;%SystemRoot%\system32");
        let env = FakeEnv::with_value(Some((existing.as_str(), Kind::ExpandSz)));
        let fs = fs_with_bundled();
        fs.inner.insert(INSTALLED, b"MZ-atlas-v2".to_vec());
        let inst = installer(&env, &fs, BIN, Some(BUNDLED));

        assert!(inst.uninstall().is_ok(), "uninstall failed");

        assert_eq!(
            env.writes(),
            [r"%USERPROFILE%\bin;C:\Windows;%SystemRoot%\system32".to_string()]
        );
        assert_eq!(env.value().unwrap().1, Kind::ExpandSz);
        assert_eq!(env.broadcasts(), 1);
        assert!(fs.inner.get(INSTALLED).is_some(), "atlas.exe must stay for hooks");
        let status = status_json(&inst);
        assert_eq!(status["onPath"], false);
        assert_eq!(status["binaryInstalled"], true);
    }

    #[test]
    fn install_then_uninstall_round_trips_original_entries() {
        let original = r"%USERPROFILE%\bin;C:\Windows";
        let env = FakeEnv::with_value(Some((original, Kind::Sz)));
        let fs = fs_with_bundled();
        let inst = installer(&env, &fs, BIN, Some(BUNDLED));

        assert!(inst.install().is_ok());
        assert!(inst.uninstall().is_ok());

        assert_eq!(env.value().unwrap().0, original);
        assert_eq!(env.broadcasts(), env.writes().len());
        assert_eq!(env.writes().len(), 2);
    }

    // ---------------------------------------------------------- ensure_binary

    #[test]
    fn ensure_binary_copies_bundled_cli_into_bin_dir() {
        let env = FakeEnv::default();
        let fs = fs_with_bundled();
        let inst = installer(&env, &fs, BIN, Some(BUNDLED));

        let before = status_json(&inst);
        assert_eq!(before["binaryInstalled"], false);
        assert_eq!(before["upToDate"], false);
        assert!(before["binaryPath"]
            .as_str()
            .unwrap()
            .eq_ignore_ascii_case(INSTALLED));
        assert!(before["bundledCli"]
            .as_str()
            .unwrap()
            .eq_ignore_ascii_case(BUNDLED));

        assert!(inst.ensure_binary().is_ok(), "ensure_binary failed");

        assert_eq!(fs.inner.get(INSTALLED).as_deref(), Some(&b"MZ-atlas-v2"[..]));
        let after = status_json(&inst);
        assert_eq!(after["binaryInstalled"], true);
        assert_eq!(after["upToDate"], true);
        // ensure_binary never touches the registry.
        assert!(env.writes().is_empty());
        assert_eq!(env.broadcasts(), 0);
    }

    #[test]
    fn ensure_binary_replaces_stale_copy() {
        let env = FakeEnv::default();
        let fs = fs_with_bundled();
        fs.inner.insert(INSTALLED, b"MZ-atlas-v1".to_vec());
        let inst = installer(&env, &fs, BIN, Some(BUNDLED));
        assert_eq!(status_json(&inst)["upToDate"], false);

        assert!(inst.ensure_binary().is_ok());

        assert_eq!(fs.inner.get(INSTALLED).as_deref(), Some(&b"MZ-atlas-v2"[..]));
        assert_eq!(status_json(&inst)["upToDate"], true);
    }

    #[test]
    fn ensure_binary_is_noop_on_identical_files() {
        let env = FakeEnv::default();
        let fs = fs_with_bundled();
        fs.inner.insert(INSTALLED, b"MZ-atlas-v2".to_vec());
        let inst = installer(&env, &fs, BIN, Some(BUNDLED));

        assert!(inst.ensure_binary().is_ok());

        assert_eq!(fs.mutations(), 0, "identical binary must not be copied again");
        assert_eq!(status_json(&inst)["upToDate"], true);
    }

    #[test]
    fn ensure_binary_is_noop_when_source_is_destination() {
        let env = FakeEnv::default();
        let fs = Arc::new(CountingFs::default());
        fs.inner.insert(INSTALLED, b"MZ-atlas-v2".to_vec());
        let inst = installer(&env, &fs, BIN, Some(INSTALLED));

        assert!(inst.ensure_binary().is_ok());

        assert_eq!(fs.mutations(), 0);
        assert_eq!(fs.inner.get(INSTALLED).as_deref(), Some(&b"MZ-atlas-v2"[..]));
    }

    #[test]
    fn ensure_binary_errors_when_bundled_cli_missing() {
        let env = FakeEnv::default();
        let fs = Arc::new(CountingFs::default());
        let inst = installer(&env, &fs, BIN, None);

        assert!(inst.ensure_binary().is_err());
        assert!(fs.inner.get(INSTALLED).is_none());
        let status = status_json(&inst);
        assert_eq!(status["binaryInstalled"], false);
        assert!(status["bundledCli"].is_null());
        assert_eq!(status["upToDate"], false);
    }

    #[test]
    fn ensure_binary_errors_when_bundled_path_does_not_exist() {
        let env = FakeEnv::default();
        let fs = Arc::new(CountingFs::default());
        let inst = installer(&env, &fs, BIN, Some(BUNDLED));

        assert!(inst.ensure_binary().is_err());
        assert!(fs.inner.get(INSTALLED).is_none());
    }

    #[test]
    fn install_fails_without_bundled_cli_and_leaves_path_alone() {
        let env = FakeEnv::with_value(Some((r"C:\Windows", Kind::Sz)));
        let fs = Arc::new(CountingFs::default());
        let inst = installer(&env, &fs, BIN, None);

        assert!(inst.install().is_err());

        assert!(env.writes().is_empty());
        assert_eq!(env.broadcasts(), 0);
        assert_eq!(env.value(), Some((r"C:\Windows".to_string(), Kind::Sz)));
    }
}
