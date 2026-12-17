//! Acceptance tests for `atlasterm_win::shell_ui`.
//!
//! Only the refusal paths are exercised: they must return an error *before* anything is handed to
//! `ShellExecuteW`, so no browser, Explorer window or folder dialog is ever opened by these tests.
//! `open_folder` and `pick_folder` are compile-checked only, because their success paths show UI.
//! Tests live in a `shell_ui` module so `cargo test -p atlasterm-win shell_ui` selects them.

mod shell_ui {
    use std::path::{Path, PathBuf};

    use atlasterm_win::shell_ui::{open_folder, open_url, pick_folder};

    #[test]
    fn open_url_refuses_plain_http() {
        assert!(open_url("http://github.com/dogbewX/AtlasSuite/releases").is_err());
    }

    #[test]
    fn open_url_refuses_non_web_schemes() {
        for url in [
            "",
            "github.com/dogbewX/AtlasSuite",
            "file:///C:/Windows/System32/calc.exe",
            r"C:\Windows\System32\calc.exe",
            r"\\server\share\x.exe",
            "javascript:alert(1)",
            "ms-settings:display",
            "ftp://github.com/dogbewX/AtlasSuite",
            "calc.exe",
            "cmd /c whoami",
        ] {
            assert!(open_url(url).is_err(), "{url:?} must be refused");
        }
    }

    #[test]
    fn open_url_refuses_https_lookalikes() {
        for url in ["https:/github.com/x", "https:github.com/x", "xhttps://github.com/x", "http://https://github.com"] {
            assert!(open_url(url).is_err(), "{url:?} must be refused");
        }
    }

    #[test]
    fn signatures_match_the_spec() {
        // Compile-time contract only; never invoked (each would show UI on success).
        fn _open_folder(p: &Path) -> bool {
            open_folder(p).is_ok()
        }
        fn _pick(owner: Option<isize>, start: Option<&Path>) -> Result<Option<PathBuf>, String> {
            pick_folder(owner, start)
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn non_windows_stubs_return_err() {
        assert!(open_url("https://github.com/dogbewX/AtlasSuite").is_err());
        assert!(open_folder(Path::new("/tmp")).is_err());
        assert!(pick_folder(None, None).is_err());
    }
}
