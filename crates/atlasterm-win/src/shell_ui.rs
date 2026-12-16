//! Shell UI helpers: open an `https://` URL in the default browser, open a folder in Explorer,
//! and pick a folder with the common `IFileOpenDialog`. Non-Windows builds get stubs.

use std::path::{Path, PathBuf};

/// True when `url` may be handed to the shell: it starts with `https://` (case-insensitive)
/// and contains no whitespace or control characters.
pub fn is_openable_url(url: &str) -> bool {
    url.len() > "https://".len()
        && url.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://"))
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// Opens `url` with the default handler. Refuses anything that is not `https://`.
pub fn open_url(url: &str) -> Result<(), String> {
    if !is_openable_url(url) {
        return Err(format!("refusing to open non-https URL: {url}"));
    }
    imp::shell_open(url)
}

/// Opens `path` in Explorer, creating the directory first when it is missing.
pub fn open_folder(path: &Path) -> Result<(), String> {
    std::fs::create_dir_all(path)
        .map_err(|e| format!("cannot create folder {}: {e}", path.display()))?;
    imp::shell_open(&path.to_string_lossy())
}

/// Shows a folder picker owned by `owner` (an `HWND` as `isize`), starting at `start` when that
/// folder exists. Returns `Ok(None)` when the user cancels.
pub fn pick_folder(owner: Option<isize>, start: Option<&Path>) -> Result<Option<PathBuf>, String> {
    let start = start.filter(|p| p.is_dir()).map(Path::to_path_buf);
    std::thread::Builder::new()
        .name("atlasterm-pick-folder".to_string())
        .spawn(move || imp::pick_folder(owner, start))
        .map_err(|e| format!("cannot start folder picker thread: {e}"))?
        .join()
        .map_err(|_| "folder picker thread panicked".to_string())?
}

#[cfg(windows)]
mod imp {
    use std::path::PathBuf;
    use windows::core::{HRESULT, PCWSTR};
    use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    };
    use windows::Win32::UI::Shell::{
        FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, ShellExecuteW,
        FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub(super) fn shell_open(target: &str) -> Result<(), String> {
        let verb = wide("open");
        let file = wide(target);
        // SAFETY: both strings are NUL-terminated and outlive the call.
        let result = unsafe {
            ShellExecuteW(
                HWND::default(),
                PCWSTR(verb.as_ptr()),
                PCWSTR(file.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        // ShellExecuteW reports success with a value greater than 32.
        let code = result.0 as isize;
        if code > 32 {
            Ok(())
        } else {
            Err(format!("ShellExecuteW failed with code {code}"))
        }
    }

    /// Balances a successful `CoInitializeEx` on this thread.
    struct ComGuard;

    impl Drop for ComGuard {
        fn drop(&mut self) {
            // SAFETY: only constructed after CoInitializeEx succeeded on this thread.
            unsafe { CoUninitialize() };
        }
    }

    pub(super) fn pick_folder(
        owner: Option<isize>,
        start: Option<PathBuf>,
    ) -> Result<Option<PathBuf>, String> {
        // SAFETY: COM is initialised on this dedicated thread and released by `ComGuard`.
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)
                .ok()
                .map_err(|e| format!("CoInitializeEx failed: {e}"))?;
            let _com = ComGuard;

            let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("cannot create folder dialog: {e}"))?;
            let options = dialog
                .GetOptions()
                .map_err(|e| format!("GetOptions failed: {e}"))?;
            dialog
                .SetOptions(options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)
                .map_err(|e| format!("SetOptions failed: {e}"))?;

            if let Some(start) = start {
                let start_w = wide(&start.to_string_lossy());
                if let Ok(item) =
                    SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(start_w.as_ptr()), None)
                {
                    let _ = dialog.SetFolder(&item);
                }
            }

            let hwnd = HWND(owner.unwrap_or(0) as *mut core::ffi::c_void);
            if let Err(e) = dialog.Show(hwnd) {
                if e.code() == HRESULT::from_win32(ERROR_CANCELLED.0) {
                    return Ok(None);
                }
                return Err(format!("folder dialog failed: {e}"));
            }

            let item = dialog
                .GetResult()
                .map_err(|e| format!("GetResult failed: {e}"))?;
            let name = item
                .GetDisplayName(SIGDN_FILESYSPATH)
                .map_err(|e| format!("GetDisplayName failed: {e}"))?;
            let path = name.to_string();
            CoTaskMemFree(Some(name.0 as *const core::ffi::c_void));
            let path = path.map_err(|e| format!("folder path is not valid UTF-16: {e}"))?;
            Ok(Some(PathBuf::from(path)))
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use std::path::PathBuf;

    pub(super) fn shell_open(_target: &str) -> Result<(), String> {
        Err("opening with the shell is only available on Windows".to_string())
    }

    pub(super) fn pick_folder(
        _owner: Option<isize>,
        _start: Option<PathBuf>,
    ) -> Result<Option<PathBuf>, String> {
        Err("the folder picker is only available on Windows".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_urls_are_openable() {
        assert!(is_openable_url("https://github.com/dogbewX/AtlasSuite/releases"));
        assert!(is_openable_url("HTTPS://github.com/"));
        assert!(!is_openable_url("http://github.com/"));
        assert!(!is_openable_url("https://"));
        assert!(!is_openable_url("file:///C:/Windows/System32/calc.exe"));
        assert!(!is_openable_url("C:\\Windows\\System32\\calc.exe"));
        assert!(!is_openable_url("https://github.com/a b"));
        assert!(!is_openable_url("https://github.com/\u{7}"));
    }

    #[test]
    fn open_url_refuses_non_https_without_launching() {
        assert!(open_url("http://example.com/").is_err());
        assert!(open_url("calc.exe").is_err());
    }
}
