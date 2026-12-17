//! Acceptance tests for the raw Win32 ConPTY host in `atlasterm_win::conpty`.
//!
//! Covers spec 07 / job 049 criteria 2 and 3: I/O round-trip, resize, exit-code propagation,
//! reader EOF after `close_pty`/drop, the UTF-16 environment block (ordering, termination and
//! overrides), `CommandLineToArgvW`-compatible quoting and Job Object grandchild cleanup.
//!
//! Argument quoting and the environment block are verified end to end: the test binary
//! re-launches itself inside the ConPTY with `--exact conpty_child_helper`, and that helper
//! writes what it actually received (argv, environment in block order, cwd) to a JSON file.
//! The helper is a no-op unless `ATLASTERM_IT_MODE` is set, so normal runs skip it.
//!
//! Tests live in a `conpty` module so `cargo test -p atlasterm-win conpty` selects them.

use std::path::PathBuf;

const HELPER_NAME: &str = "conpty_child_helper";
const MODE_VAR: &str = "ATLASTERM_IT_MODE";
const OUT_VAR: &str = "ATLASTERM_IT_OUT";

/// Re-entry point used when the test binary is spawned inside a ConPTY by the tests below.
#[test]
fn conpty_child_helper() {
    let Ok(mode) = std::env::var(MODE_VAR) else {
        return;
    };
    let out = PathBuf::from(std::env::var(OUT_VAR).expect("helper needs ATLASTERM_IT_OUT"));
    match mode.as_str() {
        "report" => {
            let args: Vec<String> = std::env::args_os()
                .skip(1)
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            let vars: Vec<(String, String)> = std::env::vars_os()
                .map(|(k, v)| {
                    (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned())
                })
                .collect();
            let cwd = std::env::current_dir()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            let json = serde_json::json!({ "args": args, "vars": vars, "cwd": cwd });
            write_atomically(&out, &json.to_string());
        }
        "exit" => {
            std::process::exit(37);
        }
        "grandchild" => {
            let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
            let ping = PathBuf::from(system_root).join(r"System32\PING.EXE");
            let child = std::process::Command::new(ping)
                .args(["-n", "600", "127.0.0.1"])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .expect("helper should spawn a grandchild");
            write_atomically(&out, &child.id().to_string());
            std::thread::sleep(std::time::Duration::from_secs(120));
            std::process::exit(0);
        }
        other => panic!("unknown helper mode {other}"),
    }
}

fn write_atomically(path: &std::path::Path, contents: &str) {
    let tmp = path.with_extension("partial");
    std::fs::write(&tmp, contents).expect("helper writes output");
    std::fs::rename(&tmp, path).expect("helper publishes output");
}

mod conpty {
    use std::collections::BTreeMap;
    use std::io::Read;
    use std::path::{Path, PathBuf};
    use std::sync::mpsc::{self, Receiver};
    use std::sync::{Arc, Mutex, MutexGuard};
    use std::time::{Duration, Instant};

    use atlasterm_core::terminal::PaneSize;
    use atlasterm_win::conpty::{ConPtyConfig, ConPtyHandle, ConPtySession, ConPtyWaiter};

    use super::{HELPER_NAME, MODE_VAR, OUT_VAR};

    static SERIAL: Mutex<()> = Mutex::new(());

    fn serial() -> MutexGuard<'static, ()> {
        SERIAL.lock().unwrap_or_else(|e| e.into_inner())
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("atlasterm conpty {tag} {}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn system32(exe: &str) -> PathBuf {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        PathBuf::from(root).join("System32").join(exe)
    }

    /// Collects reader output on a background thread; `done` fires once the reader hits EOF/error.
    struct Output {
        bytes: Arc<Mutex<Vec<u8>>>,
        done: Receiver<()>,
    }

    impl Output {
        fn start(mut reader: Box<dyn Read + Send>) -> Self {
            let bytes = Arc::new(Mutex::new(Vec::new()));
            let sink = Arc::clone(&bytes);
            let (tx, done) = mpsc::channel();
            std::thread::spawn(move || {
                let mut buf = [0u8; 8192];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => sink.lock().unwrap().extend_from_slice(&buf[..n]),
                    }
                }
                let _ = tx.send(());
            });
            Self { bytes, done }
        }

        fn text(&self) -> String {
            String::from_utf8_lossy(&self.bytes.lock().unwrap()).into_owned()
        }

        /// Visible text with VT escape sequences and all whitespace removed.
        fn plain(&self) -> String {
            strip_vt(&self.text()).chars().filter(|c| !c.is_whitespace()).collect()
        }

        fn wait_for(&self, needle: &str, timeout: Duration) -> bool {
            let deadline = Instant::now() + timeout;
            while Instant::now() < deadline {
                if self.plain().contains(needle) {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            false
        }
    }

    fn strip_vt(input: &str) -> String {
        let mut out = String::with_capacity(input.len());
        let mut chars = input.chars().peekable();
        while let Some(c) = chars.next() {
            if c != '\u{1b}' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('[') => {
                    for c in chars.by_ref() {
                        if ('\u{40}'..='\u{7e}').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == '\u{7}' {
                            break;
                        }
                        if c == '\u{1b}' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }

    fn wait_exit(waiter: ConPtyWaiter, timeout: Duration) -> Option<i32> {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(waiter.wait());
        });
        match rx.recv_timeout(timeout) {
            Ok(Ok(code)) => Some(code),
            Ok(Err(err)) => panic!("ConPtyWaiter::wait failed: {err:#}"),
            Err(_) => None,
        }
    }

    fn helper_config(pane: &str, mode: &str, out: &Path, extra_args: &[&str]) -> ConPtyConfig {
        let mut config = ConPtyConfig::new(pane, PaneSize::clamped(200, 50));
        config.shell = Some(std::env::current_exe().expect("current test exe"));
        let mut args = vec!["--exact".to_string(), HELPER_NAME.to_string(), "--nocapture".to_string()];
        args.extend(extra_args.iter().map(|a| a.to_string()));
        config.args = Some(args);
        config.env.insert(MODE_VAR.to_string(), mode.to_string());
        config.env.insert(OUT_VAR.to_string(), out.to_string_lossy().into_owned());
        config
    }

    fn wait_for_file(path: &Path, timeout: Duration) -> Option<String> {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if let Ok(text) = std::fs::read_to_string(path) {
                return Some(text);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        None
    }

    fn teardown(handle: &ConPtyHandle) {
        handle.kill();
        handle.close_pty();
    }

    // ---------------------------------------------------------------- I/O, exit, resize, EOF

    #[test]
    fn io_round_trip_through_cmd_and_exit_code_propagates() {
        let _serial = serial();
        let mut config = ConPtyConfig::new("it-roundtrip", PaneSize::clamped(100, 30));
        config.shell = Some(system32("cmd.exe"));
        config.args = Some(vec!["/Q".to_string()]);
        let spawned = ConPtySession::spawn(config).expect("spawn cmd.exe in ConPTY");
        assert!(spawned.handle.pid().is_some(), "raw ConPTY spawn reports the child pid");
        let out = Output::start(spawned.reader);

        // The typed text never contains the computed result, so seeing it proves a full round-trip.
        spawned.handle.write_all(b"set /a 123400+56\r\n").expect("write to ConPTY");
        let seen = out.wait_for("123456", Duration::from_secs(15));
        spawned.handle.write_all(b"exit 7\r\n").expect("write exit");
        let code = wait_exit(spawned.waiter, Duration::from_secs(15));
        teardown(&spawned.handle);

        assert!(seen, "computed result missing from ConPTY output:\n{}", out.text());
        assert_eq!(code, Some(7), "cmd exit code must propagate through ConPtyWaiter::wait");
    }

    #[test]
    fn exit_code_of_direct_child_propagates() {
        let _serial = serial();
        let tmp = TempDir::new("exit");
        let out_file = tmp.0.join("unused.json");
        let spawned = ConPtySession::spawn(helper_config("it-exit", "exit", &out_file, &[]))
            .expect("spawn helper in ConPTY");
        let _out = Output::start(spawned.reader);
        let code = wait_exit(spawned.waiter, Duration::from_secs(30));
        teardown(&spawned.handle);
        assert_eq!(code, Some(37));
    }

    #[test]
    fn exit_code_zero_is_reported_for_clean_exit() {
        let _serial = serial();
        let mut config = ConPtyConfig::new("it-exit0", PaneSize::clamped(80, 24));
        config.shell = Some(system32("cmd.exe"));
        config.args = Some(vec!["/c".to_string(), "exit 0".to_string()]);
        let spawned = ConPtySession::spawn(config).expect("spawn cmd /c");
        let _out = Output::start(spawned.reader);
        let code = wait_exit(spawned.waiter, Duration::from_secs(15));
        teardown(&spawned.handle);
        assert_eq!(code, Some(0));
    }

    #[test]
    fn resize_reaches_the_pseudo_console_and_dedups() {
        let _serial = serial();
        let mut config = ConPtyConfig::new("it-resize", PaneSize::clamped(80, 24));
        config.shell = Some(system32("cmd.exe"));
        config.args = Some(vec!["/Q".to_string()]);
        let spawned = ConPtySession::spawn(config).expect("spawn cmd.exe");
        let out = Output::start(spawned.reader);
        let handle = &spawned.handle;

        assert_eq!(handle.current_size(), PaneSize { cols: 80, rows: 24 });
        assert!(
            !handle.resize(PaneSize::clamped(80, 24)).expect("same-size resize"),
            "resizing to the spawn size is a no-op"
        );
        assert!(handle.resize(PaneSize::clamped(123, 41)).expect("resize"));
        assert!(!handle.resize(PaneSize::clamped(123, 41)).expect("duplicate resize"));
        assert_eq!(handle.current_size(), PaneSize { cols: 123, rows: 41 });

        handle.write_all(b"mode con\r\n").expect("write mode con");
        let cols_seen = out.wait_for("Columns:123", Duration::from_secs(15));
        let rows_seen = out.wait_for("Lines:41", Duration::from_secs(5));
        teardown(handle);
        let _ = wait_exit(spawned.waiter, Duration::from_secs(10));

        assert!(cols_seen && rows_seen, "child console did not see 123x41:\n{}", out.text());
    }

    #[test]
    fn resize_is_clamped_and_noop_after_close() {
        let _serial = serial();
        let mut config = ConPtyConfig::new("it-resize-clamp", PaneSize::clamped(80, 24));
        config.shell = Some(system32("cmd.exe"));
        let spawned = ConPtySession::spawn(config).expect("spawn cmd.exe");
        let _out = Output::start(spawned.reader);
        let handle = &spawned.handle;

        assert!(handle.resize(PaneSize { cols: 0, rows: 0 }).expect("clamped resize"));
        assert_eq!(handle.current_size(), PaneSize::clamped(0, 0));

        teardown(handle);
        let _ = wait_exit(spawned.waiter, Duration::from_secs(10));
        assert!(
            !handle.resize(PaneSize::clamped(90, 30)).expect("resize after close is Ok"),
            "resize after close_pty must report false"
        );
        assert!(handle.write_all(b"echo late\r\n").is_err(), "write after close must fail");
        assert!(handle.write_all(b"").is_ok(), "empty write is always a no-op");
    }

    #[test]
    fn close_pty_after_exit_delivers_reader_eof() {
        let _serial = serial();
        let mut config = ConPtyConfig::new("it-eof", PaneSize::clamped(80, 24));
        config.shell = Some(system32("cmd.exe"));
        config.args = Some(vec!["/c".to_string(), "echo bye".to_string()]);
        let spawned = ConPtySession::spawn(config).expect("spawn cmd /c");
        let out = Output::start(spawned.reader);
        assert_eq!(wait_exit(spawned.waiter, Duration::from_secs(15)), Some(0));
        spawned.handle.close_pty();
        assert!(
            out.done.recv_timeout(Duration::from_secs(10)).is_ok(),
            "ClosePseudoConsole must unblock the reader with EOF"
        );
    }

    #[test]
    fn dropping_handle_delivers_reader_eof() {
        let _serial = serial();
        let mut config = ConPtyConfig::new("it-drop", PaneSize::clamped(80, 24));
        config.shell = Some(system32("cmd.exe"));
        let spawned = ConPtySession::spawn(config).expect("spawn cmd.exe");
        let out = Output::start(spawned.reader);
        let waiter = spawned.waiter;
        drop(spawned.handle);
        assert!(
            out.done.recv_timeout(Duration::from_secs(10)).is_ok(),
            "dropping ConPtyHandle must close the pseudo console and EOF the reader"
        );
        assert!(
            wait_exit(waiter, Duration::from_secs(10)).is_some(),
            "shell must not outlive its dropped handle"
        );
    }

    #[test]
    fn kill_while_reading_ends_both_waiter_and_reader() {
        let _serial = serial();
        let mut config = ConPtyConfig::new("it-kill", PaneSize::clamped(80, 24));
        config.shell = Some(system32("cmd.exe"));
        let spawned = ConPtySession::spawn(config).expect("spawn cmd.exe");
        let out = Output::start(spawned.reader);
        spawned.handle.kill();
        assert!(wait_exit(spawned.waiter, Duration::from_secs(5)).is_some());
        assert!(out.done.recv_timeout(Duration::from_secs(10)).is_ok());
    }

    // ---------------------------------------------------------------- command line quoting

    fn run_report(pane: &str, extra_args: &[&str], tweak: impl FnOnce(&mut ConPtyConfig)) -> serde_json::Value {
        let tmp = TempDir::new("report");
        let out_file = tmp.0.join("report.json");
        let mut config = helper_config(pane, "report", &out_file, extra_args);
        tweak(&mut config);
        let spawned = ConPtySession::spawn(config).expect("spawn helper in ConPTY");
        let out = Output::start(spawned.reader);
        let code = wait_exit(spawned.waiter, Duration::from_secs(30));
        teardown(&spawned.handle);
        let text = wait_for_file(&out_file, Duration::from_secs(2)).unwrap_or_else(|| {
            panic!("helper wrote no report (exit {code:?}); output:\n{}", out.text())
        });
        assert_eq!(code, Some(0), "helper should exit cleanly; output:\n{}", out.text());
        serde_json::from_str(&text).expect("report is JSON")
    }

    #[test]
    fn command_line_quoting_round_trips_through_command_line_to_argv() {
        let _serial = serial();
        let tricky: &[&str] = &[
            "plain",
            "with space",
            "",
            "quote\"inside",
            "\"fully quoted\"",
            r"trailing backslash\",
            r"C:\Program Files\App\",
            r"back\\slash\\",
            r#"slashes\"then quote"#,
            r"\\server\share\path",
            "tab\there",
            "h\u{e9}llo \u{1f600} \u{4e2d}\u{6587}",
            "%PATH%",
            "a&b|c<d>e^f",
        ];
        let report = run_report("it-quote", tricky, |_| {});
        let args: Vec<String> = serde_json::from_value(report["args"].clone()).unwrap();
        let mut expected = vec!["--exact".to_string(), super::HELPER_NAME.to_string(), "--nocapture".to_string()];
        expected.extend(tricky.iter().map(|s| s.to_string()));
        assert_eq!(args, expected, "argv seen by the child must match ConPtyConfig.args exactly");
    }

    #[test]
    fn shell_path_with_spaces_is_quoted() {
        let _serial = serial();
        let tmp = TempDir::new("spaced exe");
        let exe = tmp.0.join("atlas helper copy.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &exe).expect("copy test exe");
        let report = run_report("it-spaced", &["x"], |c| c.shell = Some(exe.clone()));
        let args: Vec<String> = serde_json::from_value(report["args"].clone()).unwrap();
        assert_eq!(args.last().map(String::as_str), Some("x"));
    }

    // ---------------------------------------------------------------- environment block

    fn upper_key(k: &str) -> String {
        k.chars().flat_map(char::to_uppercase).collect()
    }

    fn lower_key(k: &str) -> String {
        k.chars().flat_map(char::to_lowercase).collect()
    }

    #[test]
    fn environment_block_is_merged_sorted_and_terminated() {
        let _serial = serial();
        std::env::set_var("ATLASTERM_IT_INHERITED", "from-parent");
        std::env::set_var("ATLASTERM_IT_OVERRIDDEN", "from-parent");
        let report = run_report("it-env-pane", &[], |c| {
            c.env.insert("ATLASTERM_IT_OVERRIDDEN".into(), "from-config".into());
            c.env.insert("zz_atlasterm_lower".into(), "last \u{1f600}".into());
            c.env.insert("AAA_ATLASTERM_FIRST".into(), "x=y;z".into());
            c.env.insert("ATLASTERM_IT_EMPTYISH".into(), " spaced value ".into());
        });
        std::env::remove_var("ATLASTERM_IT_INHERITED");
        std::env::remove_var("ATLASTERM_IT_OVERRIDDEN");

        let vars: Vec<(String, String)> = serde_json::from_value(report["vars"].clone()).unwrap();
        let map: BTreeMap<String, String> = vars.iter().cloned().collect();

        // Inherited env survives, config wins over inherited, build_shell_env applies.
        assert_eq!(map.get("ATLASTERM_IT_INHERITED").map(String::as_str), Some("from-parent"));
        assert_eq!(map.get("ATLASTERM_IT_OVERRIDDEN").map(String::as_str), Some("from-config"));
        assert_eq!(map.get("TERM").map(String::as_str), Some("xterm-256color"));
        assert_eq!(map.get("COLORTERM").map(String::as_str), Some("truecolor"));
        assert_eq!(map.get("ATLASTERM").map(String::as_str), Some("1"));
        assert_eq!(map.get("ATLASTERM_PANE").map(String::as_str), Some("it-env-pane"));
        assert_eq!(map.get("AAA_ATLASTERM_FIRST").map(String::as_str), Some("x=y;z"));
        assert_eq!(map.get("ATLASTERM_IT_EMPTYISH").map(String::as_str), Some(" spaced value "));
        // The last entry in the block is intact, which proves the double-NUL terminator.
        assert_eq!(map.get("zz_atlasterm_lower").map(String::as_str), Some("last \u{1f600}"));
        assert!(map.contains_key("SystemRoot") || map.contains_key("SYSTEMROOT"));

        // No key appears twice (Win32 env names are case-insensitive).
        let mut seen = std::collections::HashSet::new();
        for (k, _) in &vars {
            assert!(seen.insert(upper_key(k)), "duplicate env key {k} in block");
        }

        // Block order is case-insensitive sorted (accept upper- or lower-folded ordinal).
        let keys: Vec<&str> = vars.iter().map(|(k, _)| k.as_str()).collect();
        let sorted_upper = keys.windows(2).all(|w| upper_key(w[0]) <= upper_key(w[1]));
        let sorted_lower = keys.windows(2).all(|w| lower_key(w[0]) <= lower_key(w[1]));
        assert!(sorted_upper || sorted_lower, "env block is not sorted case-insensitively: {keys:?}");
    }

    #[test]
    fn requested_cwd_is_used_and_invalid_cwd_falls_back() {
        let _serial = serial();
        let dir = TempDir::new("cwd dir");
        let report = run_report("it-cwd", &[], |c| c.cwd = Some(dir.0.clone()));
        let cwd = PathBuf::from(report["cwd"].as_str().unwrap());
        assert_eq!(
            std::fs::canonicalize(&cwd).unwrap(),
            std::fs::canonicalize(&dir.0).unwrap()
        );

        let report = run_report("it-cwd-bad", &[], |c| {
            c.cwd = Some(PathBuf::from(r"C:\definitely\missing\atlasterm\dir"))
        });
        let cwd = PathBuf::from(report["cwd"].as_str().unwrap());
        assert!(cwd.is_dir(), "invalid cwd must fall back to an existing directory");
    }

    // ---------------------------------------------------------------- Job Object cleanup

    struct Watched(windows::Win32::Foundation::HANDLE);

    impl Watched {
        fn open(pid: u32) -> Self {
            use windows::Win32::System::Threading::{
                OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
                PROCESS_TERMINATE,
            };
            let handle = unsafe {
                OpenProcess(
                    PROCESS_SYNCHRONIZE | PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
                    false,
                    pid,
                )
            }
            .expect("open grandchild process");
            Self(handle)
        }

        fn exited_within(&self, timeout: Duration) -> bool {
            use windows::Win32::Foundation::WAIT_OBJECT_0;
            use windows::Win32::System::Threading::WaitForSingleObject;
            unsafe { WaitForSingleObject(self.0, timeout.as_millis() as u32) == WAIT_OBJECT_0 }
        }
    }

    impl Drop for Watched {
        fn drop(&mut self) {
            use windows::Win32::Foundation::CloseHandle;
            use windows::Win32::System::Threading::TerminateProcess;
            unsafe {
                // Never leave a stray grandchild behind if the assertion failed.
                let _ = TerminateProcess(self.0, 1);
                let _ = CloseHandle(self.0);
            }
        }
    }

    fn spawn_with_grandchild(pane: &str, tmp: &TempDir) -> (atlasterm_win::conpty::ConPtySpawned, Watched) {
        let pid_file = tmp.0.join("grandchild.pid");
        let spawned = ConPtySession::spawn(helper_config(pane, "grandchild", &pid_file, &[]))
            .expect("spawn helper in ConPTY");
        let pid: u32 = wait_for_file(&pid_file, Duration::from_secs(30))
            .expect("helper should report the grandchild pid")
            .trim()
            .parse()
            .expect("pid file holds a number");
        let watched = Watched::open(pid);
        assert!(!watched.exited_within(Duration::from_millis(0)), "grandchild should be alive");
        (spawned, watched)
    }

    #[test]
    fn kill_terminates_grandchild_via_job_object() {
        let _serial = serial();
        let tmp = TempDir::new("job kill");
        let (spawned, grandchild) = spawn_with_grandchild("it-job-kill", &tmp);
        let out = Output::start(spawned.reader);

        spawned.handle.kill();

        assert!(
            grandchild.exited_within(Duration::from_secs(10)),
            "killing the pane must take down the whole process tree"
        );
        assert!(wait_exit(spawned.waiter, Duration::from_secs(10)).is_some());
        spawned.handle.close_pty();
        let _ = out.done.recv_timeout(Duration::from_secs(5));
    }

    #[test]
    fn dropping_handle_terminates_grandchild_via_kill_on_job_close() {
        let _serial = serial();
        let tmp = TempDir::new("job drop");
        let (spawned, grandchild) = spawn_with_grandchild("it-job-drop", &tmp);
        let _out = Output::start(spawned.reader);
        let waiter = spawned.waiter;

        drop(spawned.handle);

        assert!(
            grandchild.exited_within(Duration::from_secs(10)),
            "closing the Job Object (handle drop / app exit) must not orphan the tree"
        );
        assert!(wait_exit(waiter, Duration::from_secs(10)).is_some());
    }
}
