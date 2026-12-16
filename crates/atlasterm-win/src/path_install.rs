//! `atlas.exe` user `PATH` registration: copies the bundled CLI into
//! `%LOCALAPPDATA%\AtlasTerm\bin` and adds that directory to the `HKCU\Environment` `Path` value.
//!
//! Registry access sits behind [`UserEnvironment`] and file access behind
//! [`FileSystem`], so the logic is unit-tested headlessly.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use atlasterm_core::integrations::FileSystem;
use serde::{Deserialize, Serialize};

/// The literal, unexpanded form of the default bin dir that counts as already installed.
const LITERAL_BIN_DIR: &str = r"%localappdata%\atlasterm\bin";
const ATLAS_EXE: &str = "atlas.exe";

/// The registry value type of the user `Path`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathValueKind {
    /// `REG_EXPAND_SZ`
    ExpandSz,
    /// `REG_SZ`
    Sz,
}

/// Access to the per-user `PATH` (`HKCU\Environment\Path`).
pub trait UserEnvironment: Send {
    /// Reads the raw, unexpanded value and its type; `None` when the value does not exist.
    fn read_user_path(&self) -> io::Result<Option<(String, PathValueKind)>>;
    /// Writes the value, always as `REG_EXPAND_SZ`.
    fn write_user_path(&self, value: &str) -> io::Result<()>;
    /// Tells running programs (Explorer, terminals) that the environment changed.
    fn broadcast_environment_change(&self);
}

impl<T: UserEnvironment + Sync + ?Sized> UserEnvironment for Arc<T> {
    fn read_user_path(&self) -> io::Result<Option<(String, PathValueKind)>> {
        (**self).read_user_path()
    }
    fn write_user_path(&self, value: &str) -> io::Result<()> {
        (**self).write_user_path(value)
    }
    fn broadcast_environment_change(&self) {
        (**self).broadcast_environment_change()
    }
}

/// Normalizes a `PATH` entry for comparison: trims whitespace and quotes, uses `\`, drops
/// trailing separators and lowercases.
fn normalize_entry(entry: &str) -> String {
    let trimmed = entry.trim().trim_matches('"').trim();
    let mut normalized = trimmed.replace('/', "\\").to_lowercase();
    while normalized.len() > 1 && normalized.ends_with('\\') && !normalized.ends_with(":\\") {
        normalized.pop();
    }
    normalized
}

fn entry_matches(entry: &str, dir: &str) -> bool {
    let entry = normalize_entry(entry);
    let dir = normalize_entry(dir);
    if entry.is_empty() || dir.is_empty() {
        return false;
    }
    if entry == dir {
        return true;
    }
    // `%LOCALAPPDATA%\AtlasTerm\bin` stays unexpanded in REG_EXPAND_SZ values; it names our bin dir.
    entry == LITERAL_BIN_DIR && dir.ends_with(r"\atlasterm\bin")
}

/// True when any `;`-separated entry of `value` names `dir`.
pub fn path_contains(value: &str, dir: &str) -> bool {
    value.split(';').any(|entry| entry_matches(entry, dir))
}

/// Appends `dir` to `value` without doubling `;`, reordering entries or expanding `%VAR%` text.
pub fn append_path_entry(value: &str, dir: &str) -> String {
    if value.trim().is_empty() {
        dir.to_string()
    } else if value.ends_with(';') {
        format!("{value}{dir}")
    } else {
        format!("{value};{dir}")
    }
}

/// Removes every entry of `value` that names `dir`, keeping all others verbatim and in order.
pub fn remove_path_entry(value: &str, dir: &str) -> String {
    value
        .split(';')
        .filter(|entry| !entry_matches(entry, dir))
        .collect::<Vec<_>>()
        .join(";")
}

/// Where `atlas.exe` stands relative to the user `PATH`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AtlasPathStatus {
    /// `<bin_dir>\atlas.exe`
    pub binary_path: PathBuf,
    pub binary_installed: bool,
    /// The bin dir is in the user `PATH` value.
    pub on_path: bool,
    /// The `atlas.exe` shipped next to the app, when found.
    pub bundled_cli: Option<PathBuf>,
    /// The installed copy has the same bytes as the bundled one.
    pub up_to_date: bool,
}

/// `%LOCALAPPDATA%\AtlasTerm\bin`.
pub fn default_bin_dir() -> PathBuf {
    crate::data_dir().join("bin")
}

/// The `atlas.exe` next to the running executable, when it exists.
pub fn default_bundled_cli() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let candidate = exe.parent()?.join(ATLAS_EXE);
    candidate.is_file().then_some(candidate)
}

/// Installs `atlas.exe` into the bin dir and registers that dir on the user `PATH`.
pub struct AtlasPathInstaller {
    pub env: Box<dyn UserEnvironment>,
    pub fs: Arc<dyn FileSystem>,
    pub bin_dir: PathBuf,
    pub bundled_cli: Option<PathBuf>,
}

impl AtlasPathInstaller {
    pub fn new(
        env: Box<dyn UserEnvironment>,
        fs: Arc<dyn FileSystem>,
        bin_dir: impl Into<PathBuf>,
        bundled_cli: Option<PathBuf>,
    ) -> Self {
        Self {
            env,
            fs,
            bin_dir: bin_dir.into(),
            bundled_cli,
        }
    }

    /// The real installer: registry, local files, `%LOCALAPPDATA%\AtlasTerm\bin`, and the
    /// `atlas.exe` sibling of the running executable.
    #[cfg(windows)]
    pub fn system() -> Self {
        Self::new(
            Box::new(RegistryUserEnvironment),
            Arc::new(atlasterm_core::integrations::LocalFileSystem),
            default_bin_dir(),
            default_bundled_cli(),
        )
    }

    /// The path every hook command uses: `<bin_dir>\atlas.exe`.
    pub fn installed_atlas_path(&self) -> PathBuf {
        self.bin_dir.join(ATLAS_EXE)
    }

    fn bin_dir_str(&self) -> String {
        self.bin_dir.to_string_lossy().into_owned()
    }

    fn same_bytes(&self, a: &Path, b: &Path) -> bool {
        match (self.fs.read(a), self.fs.read(b)) {
            (Ok(a), Ok(b)) => a.len() == b.len() && a == b,
            _ => false,
        }
    }

    pub fn status(&self) -> AtlasPathStatus {
        let binary_path = self.installed_atlas_path();
        let binary_installed = self.fs.is_file(&binary_path);
        let on_path = match self.env.read_user_path() {
            Ok(Some((value, _))) => path_contains(&value, &self.bin_dir_str()),
            _ => false,
        };
        let bundled_cli = self
            .bundled_cli
            .clone()
            .filter(|path| self.fs.is_file(path));
        let up_to_date = binary_installed
            && bundled_cli
                .as_deref()
                .is_some_and(|bundled| self.same_bytes(bundled, &binary_path));
        AtlasPathStatus {
            binary_path,
            binary_installed,
            on_path,
            bundled_cli,
            up_to_date,
        }
    }

    /// Copies the bundled CLI to `<bin_dir>\atlas.exe`. No-op when it already is that file or
    /// the bytes are identical. Returns the installed path.
    pub fn ensure_binary(&self) -> io::Result<PathBuf> {
        let dest = self.installed_atlas_path();
        let source = self
            .bundled_cli
            .clone()
            .filter(|path| self.fs.is_file(path))
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "bundled atlas.exe not found")
            })?;
        if normalize_entry(&source.to_string_lossy()) == normalize_entry(&dest.to_string_lossy()) {
            return Ok(dest);
        }
        if self.fs.is_file(&dest) && self.same_bytes(&source, &dest) {
            return Ok(dest);
        }
        self.fs.create_dir_all(&self.bin_dir)?;
        self.fs.copy(&source, &dest)?;
        Ok(dest)
    }

    /// Installs the binary, then appends the bin dir to the user `PATH` when missing.
    pub fn install(&self) -> io::Result<()> {
        self.ensure_binary()?;
        let current = self
            .env
            .read_user_path()?
            .map(|(value, _)| value)
            .unwrap_or_default();
        let dir = self.bin_dir_str();
        if path_contains(&current, &dir) {
            return Ok(());
        }
        self.env
            .write_user_path(&append_path_entry(&current, &dir))?;
        self.env.broadcast_environment_change();
        Ok(())
    }

    /// Removes the bin dir from the user `PATH`. `atlas.exe` stays because hooks point at it.
    pub fn uninstall(&self) -> io::Result<()> {
        let Some((current, _)) = self.env.read_user_path()? else {
            return Ok(());
        };
        let dir = self.bin_dir_str();
        if !path_contains(&current, &dir) {
            return Ok(());
        }
        self.env
            .write_user_path(&remove_path_entry(&current, &dir))?;
        self.env.broadcast_environment_change();
        Ok(())
    }
}

/// `HKCU\Environment\Path` through the registry API, never expanding `%VAR%` entries.
#[cfg(windows)]
#[derive(Debug, Clone, Copy, Default)]
pub struct RegistryUserEnvironment;

#[cfg(windows)]
mod registry {
    use std::io;

    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS, LPARAM, WIN32_ERROR, WPARAM,
    };
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegGetValueW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_SET_VALUE, REG_EXPAND_SZ, REG_OPTION_NON_VOLATILE, REG_VALUE_TYPE, RRF_NOEXPAND,
        RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
    };

    use super::{PathValueKind, RegistryUserEnvironment, UserEnvironment};

    const SUBKEY: PCWSTR = w!("Environment");
    const VALUE: PCWSTR = w!("Path");

    fn os_error(code: WIN32_ERROR) -> io::Error {
        io::Error::from_raw_os_error(code.0 as i32)
    }

    impl UserEnvironment for RegistryUserEnvironment {
        fn read_user_path(&self) -> io::Result<Option<(String, PathValueKind)>> {
            let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
            let mut size: u32 = 0;
            for _ in 0..4 {
                let mut kind = REG_VALUE_TYPE(0);
                let code = unsafe {
                    RegGetValueW(
                        HKEY_CURRENT_USER,
                        SUBKEY,
                        VALUE,
                        flags,
                        Some(&mut kind),
                        None,
                        Some(&mut size),
                    )
                };
                if code == ERROR_FILE_NOT_FOUND {
                    return Ok(None);
                }
                if code != ERROR_SUCCESS {
                    return Err(os_error(code));
                }
                let mut buffer = vec![0u16; (size as usize).div_ceil(2) + 1];
                let mut read_size = (buffer.len() * 2) as u32;
                let code = unsafe {
                    RegGetValueW(
                        HKEY_CURRENT_USER,
                        SUBKEY,
                        VALUE,
                        flags,
                        Some(&mut kind),
                        Some(buffer.as_mut_ptr().cast()),
                        Some(&mut read_size),
                    )
                };
                if code == ERROR_MORE_DATA {
                    size = read_size;
                    continue;
                }
                if code == ERROR_FILE_NOT_FOUND {
                    return Ok(None);
                }
                if code != ERROR_SUCCESS {
                    return Err(os_error(code));
                }
                let chars = (read_size as usize / 2).min(buffer.len());
                let text = &buffer[..chars];
                let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
                let value = String::from_utf16_lossy(&text[..end]);
                let value_kind = if kind == REG_EXPAND_SZ {
                    PathValueKind::ExpandSz
                } else {
                    PathValueKind::Sz
                };
                return Ok(Some((value, value_kind)));
            }
            Err(io::Error::other("user Path kept changing size"))
        }

        fn write_user_path(&self, value: &str) -> io::Result<()> {
            let mut key = HKEY::default();
            let code = unsafe {
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    SUBKEY,
                    0,
                    PCWSTR::null(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_SET_VALUE,
                    None,
                    &mut key,
                    None,
                )
            };
            if code != ERROR_SUCCESS {
                return Err(os_error(code));
            }
            let bytes: Vec<u8> = value
                .encode_utf16()
                .chain(std::iter::once(0))
                .flat_map(|unit| unit.to_le_bytes())
                .collect();
            let code = unsafe { RegSetValueExW(key, VALUE, 0, REG_EXPAND_SZ, Some(&bytes)) };
            unsafe {
                let _ = RegCloseKey(key);
            }
            if code != ERROR_SUCCESS {
                return Err(os_error(code));
            }
            Ok(())
        }

        fn broadcast_environment_change(&self) {
            let mut result: usize = 0;
            unsafe {
                SendMessageTimeoutW(
                    HWND_BROADCAST,
                    WM_SETTINGCHANGE,
                    WPARAM(0),
                    LPARAM(w!("Environment").as_ptr() as isize),
                    SMTO_ABORTIFHUNG,
                    5000,
                    Some(&mut result),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use atlasterm_core::integrations::MemoryFileSystem;

    use super::*;

    const BIN: &str = r"C:\Users\me\AppData\Local\AtlasTerm\bin";
    const BUNDLED: &str = r"C:\Program Files\AtlasTerm\atlas.exe";

    #[derive(Default)]
    struct FakeState {
        value: Option<(String, PathValueKind)>,
        writes: Vec<(String, PathValueKind)>,
        broadcasts: usize,
    }

    #[derive(Default, Clone)]
    struct FakeEnv(Arc<Mutex<FakeState>>);

    impl FakeEnv {
        fn with(value: &str, kind: PathValueKind) -> Self {
            let env = Self::default();
            env.0.lock().unwrap().value = Some((value.to_string(), kind));
            env
        }
        fn state(&self) -> std::sync::MutexGuard<'_, FakeState> {
            self.0.lock().unwrap()
        }
    }

    impl UserEnvironment for FakeEnv {
        fn read_user_path(&self) -> io::Result<Option<(String, PathValueKind)>> {
            Ok(self.state().value.clone())
        }
        fn write_user_path(&self, value: &str) -> io::Result<()> {
            let mut state = self.state();
            state.value = Some((value.to_string(), PathValueKind::ExpandSz));
            state
                .writes
                .push((value.to_string(), PathValueKind::ExpandSz));
            Ok(())
        }
        fn broadcast_environment_change(&self) {
            self.state().broadcasts += 1;
        }
    }

    fn installer(env: &FakeEnv, fs: &Arc<MemoryFileSystem>) -> AtlasPathInstaller {
        AtlasPathInstaller::new(
            Box::new(env.clone()),
            fs.clone(),
            BIN,
            Some(PathBuf::from(BUNDLED)),
        )
    }

    fn fs_with_bundle() -> Arc<MemoryFileSystem> {
        Arc::new(MemoryFileSystem::with_files([(
            BUNDLED,
            b"atlas-v1".to_vec(),
        )]))
    }

    #[test]
    fn path_install_appends_to_reg_sz_without_expanding() {
        let env = FakeEnv::with(r"%USERPROFILE%\bin;C:\Tools", PathValueKind::Sz);
        let fs = fs_with_bundle();
        installer(&env, &fs).install().unwrap();
        let state = env.state();
        assert_eq!(
            state.writes,
            vec![(
                format!(r"%USERPROFILE%\bin;C:\Tools;{BIN}"),
                PathValueKind::ExpandSz
            )]
        );
        assert_eq!(state.broadcasts, 1);
        assert_eq!(fs.get(format!(r"{BIN}\atlas.exe")).unwrap(), b"atlas-v1");
    }

    #[test]
    fn path_install_skips_case_and_slash_duplicates() {
        for existing in [
            r"C:\x;c:/users/ME/appdata/local/atlasterm/BIN/",
            r#"C:\x;"C:\Users\me\AppData\Local\AtlasTerm\bin\""#,
            r"%LOCALAPPDATA%\AtlasTerm\bin;C:\x",
        ] {
            let env = FakeEnv::with(existing, PathValueKind::Sz);
            let fs = fs_with_bundle();
            let inst = installer(&env, &fs);
            assert!(inst.status().on_path, "{existing}");
            inst.install().unwrap();
            let state = env.state();
            assert!(state.writes.is_empty(), "{existing}");
            assert_eq!(state.broadcasts, 0);
            assert_eq!(state.value.as_ref().unwrap().1, PathValueKind::Sz);
        }
    }

    #[test]
    fn path_install_handles_empty_and_missing_values() {
        let missing = FakeEnv::default();
        let fs = fs_with_bundle();
        installer(&missing, &fs).install().unwrap();
        assert_eq!(missing.state().writes[0].0, BIN);

        let empty = FakeEnv::with("", PathValueKind::ExpandSz);
        installer(&empty, &fs).install().unwrap();
        assert_eq!(empty.state().writes[0].0, BIN);
        assert_eq!(empty.state().broadcasts, 1);
    }

    #[test]
    fn path_install_never_doubles_separators() {
        assert_eq!(append_path_entry(r"C:\a;", r"C:\b"), r"C:\a;C:\b");
        assert_eq!(append_path_entry(r"C:\a", r"C:\b"), r"C:\a;C:\b");
        assert_eq!(append_path_entry("", r"C:\b"), r"C:\b");
        assert_eq!(
            append_path_entry(r"C:\a;;C:\c", r"C:\b"),
            r"C:\a;;C:\c;C:\b"
        );
        let env = FakeEnv::with(r"C:\a;", PathValueKind::ExpandSz);
        installer(&env, &fs_with_bundle()).install().unwrap();
        assert!(!env.state().writes[0].0.contains(";;"));
    }

    #[test]
    fn path_install_uninstall_removes_only_our_entry() {
        let value = format!(r"%USERPROFILE%\bin;{BIN};C:\Tools;{BIN}\");
        let env = FakeEnv::with(&value, PathValueKind::ExpandSz);
        let fs = fs_with_bundle();
        let inst = installer(&env, &fs);
        inst.ensure_binary().unwrap();
        inst.uninstall().unwrap();
        {
            let state = env.state();
            assert_eq!(
                state.writes,
                vec![(
                    r"%USERPROFILE%\bin;C:\Tools".to_string(),
                    PathValueKind::ExpandSz
                )]
            );
            assert_eq!(state.broadcasts, 1);
        }
        assert!(fs.file_exists(&inst.installed_atlas_path()));
        inst.uninstall().unwrap();
        assert_eq!(env.state().broadcasts, 1);
        assert_eq!(
            remove_path_entry(r"A;%LOCALAPPDATA%\AtlasTerm\bin;B", BIN),
            "A;B"
        );
    }

    #[test]
    fn path_install_ensure_binary_copies_then_noops() {
        let env = FakeEnv::default();
        let fs = fs_with_bundle();
        let inst = installer(&env, &fs);
        let status = inst.status();
        assert!(!status.binary_installed && !status.up_to_date && !status.on_path);
        assert_eq!(
            inst.ensure_binary().unwrap(),
            PathBuf::from(BIN).join("atlas.exe")
        );
        assert!(inst.status().up_to_date);

        // Identical files: a no-op, observed by the destination keeping its own key casing.
        let dest_upper = format!(r"{}\ATLAS.EXE", BIN.to_uppercase());
        fs.files.lock().unwrap().clear();
        fs.insert(BUNDLED, b"atlas-v1".to_vec());
        fs.insert(dest_upper.clone(), b"atlas-v1".to_vec());
        inst.ensure_binary().unwrap();
        assert!(fs.paths().iter().any(|p| p.to_string_lossy() == dest_upper));

        fs.insert(BUNDLED, b"atlas-v2".to_vec());
        assert!(!inst.status().up_to_date);
        inst.ensure_binary().unwrap();
        assert_eq!(fs.get(inst.installed_atlas_path()).unwrap(), b"atlas-v2");

        let same = AtlasPathInstaller::new(
            Box::new(env.clone()),
            fs.clone(),
            BIN,
            Some(inst.installed_atlas_path()),
        );
        same.ensure_binary().unwrap();
    }

    #[test]
    fn path_install_errors_without_bundled_cli() {
        let env = FakeEnv::default();
        let fs = Arc::new(MemoryFileSystem::new());
        let none = AtlasPathInstaller::new(Box::new(env.clone()), fs.clone(), BIN, None);
        assert!(none.ensure_binary().is_err());
        assert!(none.install().is_err());
        let missing = installer(&env, &fs);
        assert_eq!(
            missing.ensure_binary().unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        assert!(env.state().writes.is_empty());
        assert!(missing.status().bundled_cli.is_none());
    }

    #[test]
    fn path_install_contains_rules() {
        assert!(path_contains(
            r"C:\a;C:\USERS\ME\APPDATA\LOCAL\ATLASTERM\BIN\",
            BIN
        ));
        assert!(path_contains(r"%LOCALAPPDATA%\AtlasTerm\bin", BIN));
        assert!(!path_contains(r"C:\a;C:\b", BIN));
        assert!(!path_contains("", BIN));
    }

    #[cfg(windows)]
    #[test]
    fn path_install_registry_read_is_unexpanded() {
        // Read-only: never writes or broadcasts.
        if let Some((value, _)) = RegistryUserEnvironment.read_user_path().unwrap() {
            assert!(!value.contains('\0'));
        }
    }
}
