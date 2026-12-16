//! Windows ConPTY session hosting with Job Object cleanup and serialized resize.

use anyhow::{anyhow, Context, Result};
use atlasterm_core::terminal::{build_shell_env, default_shell_args, PaneSize};
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tracing::{debug, warn};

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

/// Owns the child process handle for blocking exit-code waiting without exposing `portable-pty`.
pub struct ConPtyWaiter {
    child: Box<dyn Child + Send + Sync>,
}

impl ConPtyWaiter {
    /// Blocks until the ConPTY child process exits and returns its exit code.
    pub fn wait(mut self) -> Result<i32> {
        let status = self.child.wait().context("failed awaiting ConPTY child")?;
        Ok(status.exit_code() as i32)
    }
}

/// Thread-safe handle to a running ConPTY instance.
pub struct ConPtyHandle {
    pane_id: String,
    pid: Option<u32>,
    shell: PathBuf,
    cwd: PathBuf,
    master: Mutex<Option<Box<dyn MasterPty + Send>>>,
    writer: Mutex<Option<Box<dyn Write + Send>>>,
    last_size: Mutex<PaneSize>,
    #[cfg(windows)]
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
        let mut master_guard = self.master.lock().expect("master mutex poisoned");
        let Some(master) = master_guard.as_mut() else {
            return Ok(false);
        };

        let mut size_guard = self.last_size.lock().expect("last_size mutex poisoned");
        if *size_guard == clamped {
            return Ok(false);
        }

        master
            .resize(PtySize {
                rows: clamped.rows,
                cols: clamped.cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("failed to resize ConPTY")?;
        *size_guard = clamped;
        Ok(true)
    }

    /// Closes the ConPTY master & writer handles without forcing process termination.
    ///
    /// Call after the child exits so `ClosePseudoConsole` releases `conhost.exe` and
    /// unblocks any reader waiting on EOF.
    pub fn close_pty(&self) {
        let _ = self.writer.lock().expect("writer mutex poisoned").take();
        let _ = self.master.lock().expect("master mutex poisoned").take();
    }

    /// Forcefully terminates the ConPTY process tree (via its Job Object on Windows)
    /// and closes all PTY handles.
    pub fn kill(&self) {
        #[cfg(windows)]
        {
            if let Some(job) = self.job.lock().expect("job mutex poisoned").take() {
                job.terminate();
            }
        }
        self.close_pty();
    }
}

impl Drop for ConPtyHandle {
    fn drop(&mut self) {
        self.close_pty();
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

        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: size.rows,
                cols: size.cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("failed to create ConPTY pair")?;

        let mut cmd = CommandBuilder::new(&shell);
        for arg in &args {
            cmd.arg(arg);
        }
        cmd.cwd(&cwd);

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
        for (key, value) in &env_overrides {
            cmd.env(key, value);
        }

        let child = pair
            .slave
            .spawn_command(cmd)
            .with_context(|| format!("failed to spawn shell {}", shell.display()))?;
        drop(pair.slave);

        let pid = child.process_id();
        debug!(
            pane_id = %config.pane_id,
            shell = %shell.display(),
            cwd = %cwd.display(),
            cols = size.cols,
            rows = size.rows,
            pid = ?pid,
            "spawned ConPTY session"
        );

        #[cfg(windows)]
        let job = pid.and_then(|p| match JobObject::for_process(p) {
            Ok(j) => Some(j),
            Err(err) => {
                warn!(pid = p, error = %err, "could not attach ConPTY shell to Job Object");
                None
            }
        });

        let reader = pair
            .master
            .try_clone_reader()
            .context("failed to clone ConPTY reader")?;
        let writer = pair
            .master
            .take_writer()
            .context("failed to take ConPTY writer")?;

        let handle = ConPtyHandle {
            pane_id: config.pane_id,
            pid,
            shell,
            cwd,
            master: Mutex::new(Some(pair.master)),
            writer: Mutex::new(Some(writer)),
            last_size: Mutex::new(size),
            #[cfg(windows)]
            job: Mutex::new(job),
        };

        Ok(ConPtySpawned {
            handle,
            reader,
            waiter: ConPtyWaiter { child },
        })
    }
}

fn resolve_valid_cwd(requested: Option<PathBuf>) -> PathBuf {
    if let Some(dir) = requested {
        if dir.is_dir() {
            return dir;
        }
    }
    default_cwd()
}

#[cfg(windows)]
struct JobObject {
    handle: windows::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
// SAFETY: Win32 Job Object handles are kernel handles safe to send and close across threads.
unsafe impl Send for JobObject {}
#[cfg(windows)]
unsafe impl Sync for JobObject {}

#[cfg(windows)]
impl JobObject {
    fn for_process(pid: u32) -> Result<Self> {
        use std::ffi::c_void;
        use std::mem::size_of;
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
            SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };
        use windows::Win32::System::Threading::{
            OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
        };

        unsafe {
            let job = CreateJobObjectW(None, None).context("CreateJobObjectW failed")?;

            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;

            if let Err(err) = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast::<c_void>(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            ) {
                let _ = CloseHandle(job);
                return Err(err).context("SetInformationJobObject failed");
            }

            let process = match OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, false, pid) {
                Ok(h) => h,
                Err(err) => {
                    let _ = CloseHandle(job);
                    return Err(err).context("OpenProcess failed for Job Object assignment");
                }
            };

            let assign_res = AssignProcessToJobObject(job, process);
            let _ = CloseHandle(process);

            if let Err(err) = assign_res {
                let _ = CloseHandle(job);
                return Err(err).context("AssignProcessToJobObject failed");
            }

            Ok(Self { handle: job })
        }
    }

    fn terminate(self) {
        use windows::Win32::System::JobObjects::TerminateJobObject;
        unsafe {
            let _ = TerminateJobObject(self.handle, 1);
        }
        // Drop closes the handle.
    }
}

#[cfg(windows)]
impl Drop for JobObject {
    fn drop(&mut self) {
        use windows::Win32::Foundation::CloseHandle;
        unsafe {
            let _ = CloseHandle(self.handle);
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
}
