//! Windows Stop Process signaler (`Interrupt` via ConPTY `\x03`, `Terminate`/`Kill` via Win32).

use atlasterm_core::agents::ProcessSignaler;
use std::sync::Arc;

/// Callback writing `\x03` into a pane's ConPTY input pipe for `StopSignal::Interrupt`.
pub type InterruptCallback = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

/// Windows implementation of [`ProcessSignaler`].
pub struct WindowsProcessSignaler {
    on_interrupt: InterruptCallback,
}

impl WindowsProcessSignaler {
    pub fn new(on_interrupt: InterruptCallback) -> Self {
        Self { on_interrupt }
    }
}

impl ProcessSignaler for WindowsProcessSignaler {
    fn send_interrupt(&self, pane_id: &str) -> Result<(), String> {
        (self.on_interrupt)(pane_id)
    }

    fn terminate_pid(&self, pid: u32, _force: bool) -> Result<(), String> {
        terminate_windows_pid(pid)
    }
}

#[cfg(windows)]
fn terminate_windows_pid(pid: u32) -> Result<(), String> {
    use windows::Win32::Foundation::{CloseHandle, ERROR_INVALID_PARAMETER};
    use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};

    if pid <= 4 || pid == std::process::id() {
        return Err(format!("refusing to terminate protected pid {pid}"));
    }

    unsafe {
        let handle = match OpenProcess(PROCESS_TERMINATE, false, pid) {
            Ok(h) => h,
            Err(err) => {
                // Already exited (ERROR_INVALID_PARAMETER) is not a failure.
                if err.code() == ERROR_INVALID_PARAMETER.to_hresult() {
                    return Ok(());
                }
                return Err(format!("OpenProcess({pid}) failed: {err}"));
            }
        };

        let result = TerminateProcess(handle, 1);
        let _ = CloseHandle(handle);

        match result {
            Ok(()) => Ok(()),
            Err(err) => Err(format!("TerminateProcess({pid}) failed: {err}")),
        }
    }
}

#[cfg(not(windows))]
fn terminate_windows_pid(_pid: u32) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process_tree::WindowsProcessTree;
    use atlasterm_core::agents::{ProcessStop, ProcessTreeProvider, StopSignal};
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    use std::time::{Duration, Instant};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    #[test]
    fn terminates_child_process_without_affecting_parent() {
        let _serial = crate::lock_child_process_tests();
        let mut child = Command::new("powershell.exe")
            .args(["-NoLogo", "-NoProfile", "-Command", "Start-Sleep -Seconds 30"])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .expect("spawn sleeper child");
        let child_pid = child.id();

        let tree = WindowsProcessTree::new();
        let signaler = WindowsProcessSignaler::new(Arc::new(|_| Ok(())));

        // Wait briefly for child to register in Toolhelp32.
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && !tree.is_alive(child_pid) {
            std::thread::sleep(Duration::from_millis(25));
        }

        let res = ProcessStop::execute(
            StopSignal::Terminate,
            "test-pane",
            std::process::id(),
            0,
            &tree,
            &signaler,
        );
        // Clean up child handle regardless.
        let _ = child.wait();

        let res = res.expect("should discover spawned sleeper descendant");
        assert!(res.target_pids.contains(&child_pid));
        assert!(!tree.is_alive(child_pid), "child sleeper should be terminated");
    }
}
