//! Windows ConPTY session hosting on raw Win32 Pseudo Console (`HPCON`) APIs with
//! Job Object cleanup and serialized resize.

use anyhow::{anyhow, Context, Result};
use atlasterm_core::terminal::{build_shell_env, default_shell_args, PaneSize};
use std::collections::BTreeMap;
use std::ffi::{c_void, OsStr, OsString};
use std::io::{self, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tracing::{debug, warn};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    SetHandleInformation, ERROR_BROKEN_PIPE, ERROR_NO_DATA, HANDLE, HANDLE_FLAGS,
    HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use windows::Win32::System::Console::{
    ClosePseudoConsole, CreatePseudoConsole, ResizePseudoConsole, COORD, HPCON,
};
use windows::Win32::System::Pipes::CreatePipe;
use windows::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, GetExitCodeProcess,
    InitializeProcThreadAttributeList, ResumeThread, TerminateProcess, UpdateProcThreadAttribute,
    WaitForSingleObject, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT,
    EXTENDED_STARTUPINFO_PRESENT, INFINITE, LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION,
    PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, STARTF_USESTDHANDLES, STARTUPINFOEXW,
};

use crate::{default_cwd, resolve_default_shell};

/// Configuration for spawning a live ConPTY shell session.
#[derive(Debug, Clone)]
pub struct ConPtyConfig {
    pub pane_id: String,
    pub shell: Option<PathBuf>,
    pub args: Option<Vec<String>>,
    pub cwd: Option<PathBuf>,
    pub size: PaneSize,
    pub env: BTreeMap<String, String>,
}

impl ConPtyConfig {
    pub fn new(pane_id: impl Into<String>, size: PaneSize) -> Self {
        Self {
            pane_id: pane_id.into(),
            shell: None,
            args: None,
            cwd: None,
            size,
            env: BTreeMap::new(),
        }
    }
}

/// Split ownership returned by [`ConPtySession::spawn`].
///
/// `reader` is intended for a dedicated blocking reader thread, `waiter` for an
/// exit-waiter thread, and `handle` for writing input, resizing, and teardown.
pub struct ConPtySpawned {
    pub handle: ConPtyHandle,
    pub reader: Box<dyn Read + Send>,
    pub waiter: ConPtyWaiter,
}

/// Owns the child process handle for blocking exit-code waiting.
pub struct ConPtyWaiter {
    process: OwnedHandle,
}

impl ConPtyWaiter {
    /// Blocks until the ConPTY child process exits and returns its exit code.
    pub fn wait(self) -> Result<i32> {
        let process = raw(&self.process);
        // SAFETY: `process` is a valid process handle owned by this waiter.
        unsafe {
            let event = WaitForSingleObject(process, INFINITE);
            if event != WAIT_OBJECT_0 {
                return Err(anyhow!(
                    "WaitForSingleObject on ConPTY child failed: {:?} ({})",
                    event,
                    io::Error::last_os_error()
                ));
            }
            let mut code = 0u32;
            GetExitCodeProcess(process, &mut code).context("GetExitCodeProcess failed")?;
            Ok(code as i32)
        }
    }
}

/// Owned `HPCON` closed with `ClosePseudoConsole` on drop.
struct PseudoConsole(HPCON);

impl Drop for PseudoConsole {
    fn drop(&mut self) {
        // SAFETY: the HPCON came from a successful `CreatePseudoConsole` and is closed once.
        unsafe { ClosePseudoConsole(self.0) };
    }
}

/// `Write` over the parent end of the ConPTY input pipe.
struct PipeWriter(OwnedHandle);

impl Write for PipeWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let len = buf.len().min(u32::MAX as usize);
        let mut written = 0u32;
        // SAFETY: valid pipe handle and buffer slice for the duration of the call.
        unsafe { WriteFile(raw(&self.0), Some(&buf[..len]), Some(&mut written), None) }
            .map_err(win_to_io)?;
        Ok(written as usize)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// `Read` over the parent end of the ConPTY output pipe; a closed pipe reads as EOF.
struct PipeReader(OwnedHandle);

impl Read for PipeReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let len = buf.len().min(u32::MAX as usize);
        let mut read = 0u32;
        // SAFETY: valid pipe handle and buffer slice for the duration of the call.
        match unsafe { ReadFile(raw(&self.0), Some(&mut buf[..len]), Some(&mut read), None) } {
            Ok(()) => Ok(read as usize),
            Err(err) if is_pipe_closed(&err) => Ok(0),
            Err(err) => Err(win_to_io(err)),
        }
    }
}

fn is_pipe_closed(err: &windows::core::Error) -> bool {
    err.code() == ERROR_BROKEN_PIPE.to_hresult() || err.code() == ERROR_NO_DATA.to_hresult()
}

fn win_to_io(err: windows::core::Error) -> io::Error {
    io::Error::from_raw_os_error(err.code().0 & 0xFFFF)
}

fn raw(handle: &OwnedHandle) -> HANDLE {
    HANDLE(handle.as_raw_handle())
}

/// Takes ownership of a raw Win32 handle so it is closed on drop.
///
/// # Safety
/// `handle` must be a valid, owned, not-yet-closed handle.
unsafe fn own(handle: HANDLE) -> OwnedHandle {
    OwnedHandle::from_raw_handle(handle.0)
}

/// Thread-safe handle to a running ConPTY instance.
pub struct ConPtyHandle {
    pane_id: String,
    pid: Option<u32>,
    shell: PathBuf,
    cwd: PathBuf,
    console: Mutex<Option<PseudoConsole>>,
    writer: Mutex<Option<PipeWriter>>,
    last_size: Mutex<PaneSize>,
    process: OwnedHandle,
    job: Mutex<Option<JobObject>>,
}

impl ConPtyHandle {
    pub fn pane_id(&self) -> &str {
        &self.pane_id
    }

    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    pub fn shell(&self) -> &Path {
        &self.shell
    }

    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    pub fn current_size(&self) -> PaneSize {
        *self.last_size.lock().expect("last_size mutex poisoned")
    }

    /// Writes raw bytes (keystrokes, control sequences, or pasted UTF-8) into ConPTY input.
    pub fn write_all(&self, bytes: &[u8]) -> Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        let mut guard = self.writer.lock().expect("writer mutex poisoned");
        let writer = guard
            .as_mut()
            .ok_or_else(|| anyhow!("ConPTY writer is already closed"))?;
        writer.write_all(bytes).context("failed writing to ConPTY")?;
        writer.flush().context("failed flushing ConPTY writer")?;
        Ok(())
    }

    /// Resizes the ConPTY, deduplicating unchanged dimensions and serializing calls.
    ///
    /// Returns `Ok(true)` when `ResizePseudoConsole` was invoked, or `Ok(false)` when
    /// the size was unchanged or the ConPTY was already closed.
    pub fn resize(&self, size: PaneSize) -> Result<bool> {
        let clamped = PaneSize::clamped(size.cols, size.rows);
        let console_guard = self.console.lock().expect("console mutex poisoned");
        let Some(console) = console_guard.as_ref() else {
            return Ok(false);
        };

        let mut size_guard = self.last_size.lock().expect("last_size mutex poisoned");
        if *size_guard == clamped {
            return Ok(false);
        }

        // SAFETY: the HPCON stays open while the console mutex is held.
        unsafe { ResizePseudoConsole(console.0, coord(clamped)) }
            .context("failed to resize ConPTY")?;
        *size_guard = clamped;
        Ok(true)
    }

    /// Closes the ConPTY input writer and pseudo console without forcing process termination.
    ///
    /// `ClosePseudoConsole` releases `conhost.exe`, which closes its end of the output
    /// pipe so any reader blocked in `ReadFile` returns EOF.
    pub fn close_pty(&self) {
        let _ = self.writer.lock().expect("writer mutex poisoned").take();
        let _ = self.console.lock().expect("console mutex poisoned").take();
    }

    /// Forcefully terminates the ConPTY process tree (via its Job Object) and closes
    /// all PTY handles.
    pub fn kill(&self) {
        match self.job.lock().expect("job mutex poisoned").take() {
            Some(job) => job.terminate(),
            // SAFETY: `process` is a valid process handle owned by this handle.
            None => unsafe {
                let _ = TerminateProcess(raw(&self.process), 1);
            },
        }
        self.close_pty();
    }
}

impl Drop for ConPtyHandle {
    fn drop(&mut self) {
        self.close_pty();
    }
}

fn coord(size: PaneSize) -> COORD {
    COORD {
        X: size.cols.min(i16::MAX as u16) as i16,
        Y: size.rows.min(i16::MAX as u16) as i16,
    }
}

/// Entry point for spawning ConPTY shell sessions.
pub struct ConPtySession;

impl ConPtySession {
    pub fn spawn(config: ConPtyConfig) -> Result<ConPtySpawned> {
        let size = PaneSize::clamped(config.size.cols, config.size.rows);
        let shell = config.shell.unwrap_or_else(resolve_default_shell);
        let cwd = resolve_valid_cwd(config.cwd);
        let args = config
            .args
            .unwrap_or_else(|| default_shell_args(&shell.to_string_lossy()));

        let mut env_overrides = build_shell_env(&config.pane_id, &config.env);
        // Preserve requested working directory when launching Git Bash with `--login`.
        if shell
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.eq_ignore_ascii_case("bash.exe"))
            .unwrap_or(false)
        {
            env_overrides
                .entry("CHERE_INVOKING".to_string())
                .or_insert_with(|| "1".to_string());
        }
        let env_block = build_environment_block(std::env::vars_os(), &env_overrides);
        let command_line = build_command_line(&shell.to_string_lossy(), &args);

        // Pipes: ConPTY reads input from `in_read` and writes output to `out_write`.
        let (in_read, in_write) = create_pipe().context("CreatePipe (input) failed")?;
        let (out_read, out_write) = create_pipe().context("CreatePipe (output) failed")?;
        for parent_end in [&in_write, &out_read] {
            // SAFETY: valid pipe handle owned by this function.
            unsafe { SetHandleInformation(raw(parent_end), HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0)) }
                .context("SetHandleInformation failed")?;
        }

        // SAFETY: pipe handles are valid; the returned HPCON is owned by `PseudoConsole`.
        let hpcon = unsafe { CreatePseudoConsole(coord(size), raw(&in_read), raw(&out_write), 0) }
            .context("CreatePseudoConsole failed")?;
        let console = PseudoConsole(hpcon);
        // conhost duplicated the child ends; close ours so EOF propagates on teardown.
        drop(in_read);
        drop(out_write);

        let process_info = create_process(&console, &command_line, &env_block, &cwd)
            .with_context(|| format!("failed to spawn shell {}", shell.display()))?;
        // SAFETY: CreateProcessW returned owned process/thread handles.
        let process = unsafe { own(process_info.hProcess) };
        let thread = unsafe { own(process_info.hThread) };
        let pid = Some(process_info.dwProcessId);

        // The child starts suspended so it joins the job before it can spawn anything.
        let job = match JobObject::for_process_handle(raw(&process)) {
            Ok(j) => Some(j),
            Err(err) => {
                warn!(pid = process_info.dwProcessId, error = %err, "could not attach ConPTY shell to Job Object");
                None
            }
        };
        // SAFETY: valid handle to the suspended primary thread.
        unsafe { ResumeThread(raw(&thread)) };
        drop(thread);

        debug!(
            pane_id = %config.pane_id,
            shell = %shell.display(),
            cwd = %cwd.display(),
            cols = size.cols,
            rows = size.rows,
            pid = ?pid,
            "spawned ConPTY session"
        );

        let waiter_process = process
            .try_clone()
            .context("failed to duplicate ConPTY child process handle")?;

        let handle = ConPtyHandle {
            pane_id: config.pane_id,
            pid,
            shell,
            cwd,
            console: Mutex::new(Some(console)),
            writer: Mutex::new(Some(PipeWriter(in_write))),
            last_size: Mutex::new(size),
            process,
            job: Mutex::new(job),
        };

        Ok(ConPtySpawned {
            handle,
            reader: Box::new(PipeReader(out_read)),
            waiter: ConPtyWaiter {
                process: waiter_process,
            },
        })
    }
}

fn create_pipe() -> Result<(OwnedHandle, OwnedHandle)> {
    let mut read = HANDLE::default();
    let mut write = HANDLE::default();
    // SAFETY: out-pointers are valid; on success both handles are owned by us.
    unsafe {
        CreatePipe(&mut read, &mut write, None, 0)?;
        Ok((own(read), own(write)))
    }
}

fn create_process(
    console: &PseudoConsole,
    command_line: &str,
    env_block: &[u16],
    cwd: &Path,
) -> Result<PROCESS_INFORMATION> {
    let mut cmd_w: Vec<u16> = OsStr::new(command_line)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let cwd_w: Vec<u16> = cwd
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    // SAFETY: the attribute list buffer outlives every use of `list`, the HPCON is
    // open for the duration of the call, and all string buffers are NUL-terminated.
    unsafe {
        let mut list_size = 0usize;
        // The first call only reports the required size and is expected to "fail".
        let _ = InitializeProcThreadAttributeList(
            LPPROC_THREAD_ATTRIBUTE_LIST(std::ptr::null_mut()),
            1,
            0,
            &mut list_size,
        );
        let words = list_size.div_ceil(std::mem::size_of::<usize>()).max(1);
        let mut list_buf = vec![0usize; words];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(list_buf.as_mut_ptr().cast::<c_void>());
        InitializeProcThreadAttributeList(list, 1, 0, &mut list_size)
            .context("InitializeProcThreadAttributeList failed")?;

        let result = (|| -> Result<PROCESS_INFORMATION> {
            UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                Some(console.0 .0 as *const c_void),
                std::mem::size_of::<HPCON>(),
                None,
                None,
            )
            .context("UpdateProcThreadAttribute(PSEUDOCONSOLE) failed")?;

            let mut startup = STARTUPINFOEXW::default();
            startup.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
            // Explicitly invalid std handles stop the child from inheriting redirected
            // parent stdio instead of attaching to the pseudo console.
            startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            startup.StartupInfo.hStdInput = INVALID_HANDLE_VALUE;
            startup.StartupInfo.hStdOutput = INVALID_HANDLE_VALUE;
            startup.StartupInfo.hStdError = INVALID_HANDLE_VALUE;
            startup.lpAttributeList = list;

            let mut info = PROCESS_INFORMATION::default();
            CreateProcessW(
                PCWSTR::null(),
                PWSTR(cmd_w.as_mut_ptr()),
                None,
                None,
                false,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | CREATE_SUSPENDED,
                Some(env_block.as_ptr().cast::<c_void>()),
                PCWSTR(cwd_w.as_ptr()),
                &startup.StartupInfo,
                &mut info,
            )
            .context("CreateProcessW failed")?;
            Ok(info)
        })();

        DeleteProcThreadAttributeList(list);
        result
    }
}

/// Builds a `CREATE_UNICODE_ENVIRONMENT` block from `base` merged with `overrides`.
///
/// Keys compare case-insensitively (later entries and `overrides` win), entries are
/// sorted case-insensitively as `KEY=VALUE\0`, and the block ends with an extra `\0`.
pub fn build_environment_block<I, K, V>(base: I, overrides: &BTreeMap<String, String>) -> Vec<u16>
where
    I: IntoIterator<Item = (K, V)>,
    K: AsRef<OsStr>,
    V: AsRef<OsStr>,
{
    let mut merged: BTreeMap<String, (OsString, OsString)> = BTreeMap::new();
    let base = base
        .into_iter()
        .map(|(k, v)| (k.as_ref().to_os_string(), v.as_ref().to_os_string()));
    let extra = overrides
        .iter()
        .map(|(k, v)| (OsString::from(k), OsString::from(v)));
    for (key, value) in base.chain(extra) {
        if key.is_empty() {
            continue;
        }
        merged.insert(key.to_string_lossy().to_uppercase(), (key, value));
    }

    let mut block = Vec::new();
    for (key, value) in merged.values() {
        block.extend(key.encode_wide());
        block.push(u16::from(b'='));
        block.extend(value.encode_wide());
        block.push(0);
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    block
}

/// Quotes one argument so `CommandLineToArgvW` parses it back verbatim.
pub fn quote_windows_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '\u{0b}', '"']) {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                out.push(ch);
                backslashes = 0;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

/// Builds a `CreateProcessW` command line from a program and its arguments.
pub fn build_command_line(program: &str, args: &[String]) -> String {
    std::iter::once(program)
        .chain(args.iter().map(String::as_str))
        .map(quote_windows_arg)
        .collect::<Vec<_>>()
        .join(" ")
}

fn resolve_valid_cwd(requested: Option<PathBuf>) -> PathBuf {
    if let Some(dir) = requested {
        if dir.is_dir() {
            return dir;
        }
    }
    default_cwd()
}

/// Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`: terminating it or closing its
/// last handle kills every process in the ConPTY tree.
struct JobObject {
    handle: OwnedHandle,
}

impl JobObject {
    fn for_process_handle(process: HANDLE) -> Result<Self> {
        use std::mem::size_of;
        use windows::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
            SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };

        // SAFETY: the job handle is owned immediately; `process` is a valid process handle.
        unsafe {
            let job = own(CreateJobObjectW(None, None).context("CreateJobObjectW failed")?);

            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                raw(&job),
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast::<c_void>(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
            .context("SetInformationJobObject failed")?;

            AssignProcessToJobObject(raw(&job), process)
                .context("AssignProcessToJobObject failed")?;

            Ok(Self { handle: job })
        }
    }

    fn terminate(self) {
        use windows::Win32::System::JobObjects::TerminateJobObject;
        // SAFETY: valid job handle; dropping `self` closes it afterwards.
        unsafe {
            let _ = TerminateJobObject(raw(&self.handle), 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    #[test]
    fn spawn_powershell_executes_command_and_exits_cleanly() {
        let _serial = crate::lock_child_process_tests();
        let spawned = ConPtySession::spawn(ConPtyConfig::new(
            "test-pane-echo",
            PaneSize::clamped(100, 30),
        ))
        .expect("ConPTY spawn should succeed");

        let mut reader = spawned.reader;
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        let reader_thread = std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let _ = tx.send(buf[..n].to_vec());
                    }
                }
            }
        });

        spawned
            .handle
            .write_all(b"Write-Output 'ATLASTERM_CONPTY_OK'; exit 0\r\n")
            .expect("writing command should succeed");

        let child_waiter = spawned.waiter;
        let (exit_tx, exit_rx) = mpsc::channel();
        let waiter = std::thread::spawn(move || {
            let status = child_waiter.wait();
            let _ = exit_tx.send(status);
        });

        let deadline = Instant::now() + Duration::from_secs(15);
        let mut collected = Vec::new();
        let mut exit_code: Option<i32> = None;

        while Instant::now() < deadline {
            while let Ok(chunk) = rx.try_recv() {
                collected.extend_from_slice(&chunk);
            }
            if exit_code.is_none() {
                if let Ok(Ok(code)) = exit_rx.try_recv() {
                    exit_code = Some(code);
                    // Give ConPTY a brief moment to flush remaining output, then close PTY.
                    std::thread::sleep(Duration::from_millis(150));
                    while let Ok(chunk) = rx.try_recv() {
                        collected.extend_from_slice(&chunk);
                    }
                    spawned.handle.close_pty();
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(25));
        }

        spawned.handle.close_pty();
        let _ = waiter.join();
        let _ = reader_thread.join();

        let text = String::from_utf8_lossy(&collected);
        assert_eq!(exit_code, Some(0), "PowerShell should exit 0; output:\n{text}");
        assert!(
            text.contains("ATLASTERM_CONPTY_OK"),
            "Expected marker in ConPTY output, got:\n{text}"
        );
    }

    #[test]
    fn resize_updates_size_and_deduplicates_identical_dimensions() {
        let _serial = crate::lock_child_process_tests();
        let spawned = ConPtySession::spawn(ConPtyConfig::new(
            "test-pane-resize",
            PaneSize::clamped(80, 24),
        ))
        .expect("ConPTY spawn should succeed");

        assert_eq!(
            spawned.handle.current_size(),
            PaneSize { cols: 80, rows: 24 }
        );
        assert!(spawned
            .handle
            .resize(PaneSize::clamped(120, 40))
            .expect("resize should succeed"));
        assert_eq!(
            spawned.handle.current_size(),
            PaneSize { cols: 120, rows: 40 }
        );
        assert!(
            !spawned
                .handle
                .resize(PaneSize::clamped(120, 40))
                .expect("duplicate resize should succeed"),
            "identical resize should be skipped"
        );

        spawned.handle.kill();
        let _ = spawned.waiter.wait();
    }

    #[test]
    fn kill_terminates_running_shell_promptly() {
        let _serial = crate::lock_child_process_tests();
        let spawned = ConPtySession::spawn(ConPtyConfig::new(
            "test-pane-kill",
            PaneSize::clamped(80, 24),
        ))
        .expect("ConPTY spawn should succeed");

        let child_waiter = spawned.waiter;
        let (done_tx, done_rx) = mpsc::channel();
        let waiter = std::thread::spawn(move || {
            let _ = done_tx.send(child_waiter.wait());
        });

        spawned.handle.kill();

        let result = done_rx.recv_timeout(Duration::from_secs(5));
        assert!(result.is_ok(), "killed ConPTY shell should exit within 5s");
        let _ = waiter.join();
    }

    fn spawn_reader(mut reader: Box<dyn Read + Send>) -> mpsc::Receiver<Vec<u8>> {
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if tx.send(buf[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        rx
    }

    fn collect_until(
        rx: &mpsc::Receiver<Vec<u8>>,
        collected: &mut Vec<u8>,
        timeout: Duration,
        done: impl Fn(&str) -> bool,
    ) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if let Ok(chunk) = rx.recv_timeout(Duration::from_millis(50)) {
                collected.extend_from_slice(&chunk);
            }
            if done(&String::from_utf8_lossy(collected)) {
                return true;
            }
        }
        false
    }

    #[test]
    fn environment_block_is_sorted_case_insensitively_and_double_nul_terminated() {
        let base = vec![
            ("zeta", "1"),
            ("Path", r"C:\Windows"),
            ("alpha", "2"),
            ("TERM", "dumb"),
        ];
        let mut overrides = BTreeMap::new();
        overrides.insert("term".to_string(), "xterm-256color".to_string());
        overrides.insert("Beta".to_string(), "3".to_string());

        let block = build_environment_block(base, &overrides);
        assert_eq!(&block[block.len() - 2..], &[0, 0]);
        let text = String::from_utf16(&block[..block.len() - 2]).unwrap();
        let entries: Vec<&str> = text.split('\0').collect();
        assert_eq!(
            entries,
            vec!["alpha=2", "Beta=3", r"Path=C:\Windows", "term=xterm-256color", "zeta=1"]
        );

        let empty = build_environment_block(Vec::<(&str, &str)>::new(), &BTreeMap::new());
        assert_eq!(empty, vec![0, 0]);
    }

    #[test]
    fn command_line_quoting_round_trips_through_command_line_to_argv() {
        use windows::Win32::Foundation::{LocalFree, HLOCAL};
        use windows::Win32::UI::Shell::CommandLineToArgvW;

        let program = r"C:\Program Files\PowerShell\7\pwsh.exe".to_string();
        let args: Vec<String> = [
            "-NoLogo",
            "",
            "with space",
            "quote\"inside",
            r"trailing\",
            r"trailing space\ ",
            r#"back\\"quote"#,
            r"C:\dir with space\",
            "tab\there",
            "plain",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(quote_windows_arg("plain"), "plain");
        assert_eq!(quote_windows_arg(""), "\"\"");
        assert_eq!(quote_windows_arg(r#"a"b"#), r#""a\"b""#);
        assert_eq!(quote_windows_arg(r"a b\"), r#""a b\\""#);

        let line = build_command_line(&program, &args);
        let wide: Vec<u16> = line.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: `wide` is NUL-terminated; argv is freed with LocalFree as documented.
        let parsed: Vec<String> = unsafe {
            let mut count = 0i32;
            let argv = CommandLineToArgvW(PCWSTR(wide.as_ptr()), &mut count);
            assert!(!argv.is_null());
            let out = (0..count as usize)
                .map(|i| (*argv.add(i)).to_string().unwrap())
                .collect();
            let _ = LocalFree(HLOCAL(argv.cast()));
            out
        };
        let mut expected = vec![program];
        expected.extend(args);
        assert_eq!(parsed, expected, "command line was: {line}");
    }

    #[test]
    fn io_round_trip_echoes_written_input() {
        let _serial = crate::lock_child_process_tests();
        let spawned = ConPtySession::spawn(ConPtyConfig::new(
            "test-pane-roundtrip",
            PaneSize::clamped(100, 30),
        ))
        .expect("ConPTY spawn should succeed");
        let rx = spawn_reader(spawned.reader);

        spawned
            .handle
            .write_all(b"Write-Output ('ROUND' + 'TRIP_' + $env:ATLASTERM_PANE)\r\n")
            .unwrap();
        let mut collected = Vec::new();
        let found = collect_until(&rx, &mut collected, Duration::from_secs(15), |t| {
            t.contains("ROUNDTRIP_test-pane-roundtrip")
        });

        spawned.handle.kill();
        let _ = spawned.waiter.wait();
        assert!(
            found,
            "expected echoed marker, got:\n{}",
            String::from_utf8_lossy(&collected)
        );
    }

    #[test]
    fn exit_code_propagates_through_waiter_and_reader_hits_eof() {
        let _serial = crate::lock_child_process_tests();
        let comspec = std::env::var("ComSpec").unwrap_or_else(|_| "cmd.exe".to_string());
        let mut config = ConPtyConfig::new("test-pane-exit", PaneSize::clamped(80, 24));
        config.shell = Some(PathBuf::from(comspec));
        config.args = Some(vec!["/d".into(), "/c".into(), "exit 7".into()]);
        let spawned = ConPtySession::spawn(config).expect("ConPTY spawn should succeed");
        let rx = spawn_reader(spawned.reader);

        let (tx, done) = mpsc::channel();
        let waiter = spawned.waiter;
        std::thread::spawn(move || {
            let _ = tx.send(waiter.wait());
        });
        let code = done
            .recv_timeout(Duration::from_secs(10))
            .expect("cmd should exit")
            .expect("wait should succeed");
        assert_eq!(code, 7);

        spawned.handle.close_pty();
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut eof = false;
        while Instant::now() < deadline {
            if let Err(mpsc::RecvTimeoutError::Disconnected) =
                rx.recv_timeout(Duration::from_millis(100))
            {
                eof = true;
                break;
            }
        }
        assert!(eof, "reader should reach EOF after close_pty");
    }

    #[test]
    fn kill_terminates_grandchild_through_job_object() {
        use crate::process_tree::WindowsProcessTree;
        use windows::Win32::Foundation::WAIT_TIMEOUT;
        use windows::Win32::System::Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
        };

        let _serial = crate::lock_child_process_tests();
        let comspec = std::env::var("ComSpec").unwrap_or_else(|_| "cmd.exe".to_string());
        let mut config = ConPtyConfig::new("test-pane-job", PaneSize::clamped(120, 30));
        config.shell = Some(PathBuf::from(comspec));
        config.args = Some(vec![
            "/d".into(),
            "/c".into(),
            "ping -n 120 127.0.0.1 >nul".into(),
        ]);
        let spawned = ConPtySession::spawn(config).expect("ConPTY spawn should succeed");
        let _rx = spawn_reader(spawned.reader);
        let shell_pid = spawned.handle.pid().expect("shell pid");

        let tree = WindowsProcessTree::new();
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut grandchild_pid = None;
        while Instant::now() < deadline && grandchild_pid.is_none() {
            grandchild_pid = tree
                .fresh_snapshot()
                .into_iter()
                .find(|p| p.ppid == shell_pid && p.name.eq_ignore_ascii_case("PING.EXE"))
                .map(|p| p.pid);
            std::thread::sleep(Duration::from_millis(100));
        }
        let Some(grandchild_pid) = grandchild_pid else {
            spawned.handle.kill();
            panic!("ping grandchild of shell {shell_pid} never appeared");
        };

        // SAFETY: OpenProcess returns an owned handle on success.
        let grandchild = unsafe {
            own(OpenProcess(
                PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                false,
                grandchild_pid,
            )
            .expect("grandchild should be running"))
        };
        assert_eq!(
            unsafe { WaitForSingleObject(raw(&grandchild), 0) },
            WAIT_TIMEOUT,
            "grandchild should still be alive before kill"
        );

        spawned.handle.kill();
        let _ = spawned.waiter.wait();
        assert_eq!(
            unsafe { WaitForSingleObject(raw(&grandchild), 5_000) },
            WAIT_OBJECT_0,
            "grandchild should be terminated with the Job Object"
        );
    }
}
