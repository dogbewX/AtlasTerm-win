//! Windows process-tree snapshot via Toolhelp32 + PEB command-line inspection.

use atlasterm_core::agents::{ProcessInfoRecord, ProcessTreeProvider};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const SNAPSHOT_TTL: Duration = Duration::from_millis(500);
const MAX_CMDLINE_BYTES: usize = 32 * 1024;
#[cfg(windows)]
const MAX_ENV_BYTES: usize = 64 * 1024;
const AGENT_ENV_KEY: &str = "ATLASTERM_AGENT";

/// Cached per-process PEB data.
#[derive(Clone, Default)]
struct PebInfo {
    command_line: String,
    env_agent_hint: Option<String>,
}

/// Finds `key` in a `KEY=VALUE\0...\0\0` UTF-16 environment block (ASCII case-insensitive).
/// Skips `=C:=C:\...` drive entries; stops at the first empty entry or end of buffer.
fn env_block_value(block: &[u16], key: &str) -> Option<String> {
    let key: Vec<u16> = key.encode_utf16().collect();
    let mut rest = block;
    while !rest.is_empty() {
        let end = rest.iter().position(|&c| c == 0).unwrap_or(rest.len());
        let entry = &rest[..end];
        if entry.is_empty() {
            return None;
        }
        // A leading '=' marks a hidden drive entry; its key part starts after it.
        if entry[0] != u16::from(b'=') {
            if let Some(eq) = entry.iter().position(|&c| c == u16::from(b'=')) {
                let name = &entry[..eq];
                if name.len() == key.len()
                    && name.iter().zip(&key).all(|(&a, &b)| ascii_lower(a) == ascii_lower(b))
                {
                    return Some(String::from_utf16_lossy(&entry[eq + 1..]));
                }
            }
        }
        if end >= rest.len() {
            return None;
        }
        rest = &rest[end + 1..];
    }
    None
}

fn ascii_lower(c: u16) -> u16 {
    if (u16::from(b'A')..=u16::from(b'Z')).contains(&c) {
        c + 32
    } else {
        c
    }
}

#[derive(Default)]
struct ProcessTreeCache {
    snapshot: Vec<ProcessInfoRecord>,
    captured_at: Option<Instant>,
    /// Cached PEB command lines keyed by `(pid, creation_time_100ns)`.
    cmdlines: HashMap<(u32, u64), PebInfo>,
}

/// Live Windows [`ProcessTreeProvider`] using `CreateToolhelp32Snapshot` (500 ms TTL)
/// and `NtQueryInformationProcess` + `ReadProcessMemory` on the process PEB.
pub struct WindowsProcessTree {
    cache: Mutex<ProcessTreeCache>,
}

impl Default for WindowsProcessTree {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowsProcessTree {
    pub fn new() -> Self {
        Self {
            cache: Mutex::new(ProcessTreeCache::default()),
        }
    }

    /// Forces a fresh Toolhelp32 snapshot immediately (used by Stop Process at send time).
    pub fn fresh_snapshot(&self) -> Vec<ProcessInfoRecord> {
        let mut cache = self.cache.lock().expect("process cache mutex poisoned");
        let fresh = capture_windows_snapshot(&mut cache.cmdlines);
        cache.snapshot = fresh.clone();
        cache.captured_at = Some(Instant::now());
        fresh
    }
}

impl ProcessTreeProvider for WindowsProcessTree {
    fn snapshot(&self) -> Vec<ProcessInfoRecord> {
        let mut cache = self.cache.lock().expect("process cache mutex poisoned");
        if let Some(ts) = cache.captured_at {
            if ts.elapsed() < SNAPSHOT_TTL {
                return cache.snapshot.clone();
            }
        }
        let fresh = capture_windows_snapshot(&mut cache.cmdlines);
        cache.snapshot = fresh.clone();
        cache.captured_at = Some(Instant::now());
        fresh
    }

    fn is_alive(&self, pid: u32) -> bool {
        is_pid_alive(pid)
    }
}

#[cfg(windows)]
fn is_pid_alive(pid: u32) -> bool {
    use windows::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    if pid <= 4 {
        return false;
    }
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut code = 0u32;
        let ok = GetExitCodeProcess(handle, &mut code).is_ok();
        let _ = CloseHandle(handle);
        ok && code == STILL_ACTIVE.0 as u32
    }
}

#[cfg(not(windows))]
fn is_pid_alive(_pid: u32) -> bool {
    false
}

#[cfg(windows)]
fn capture_windows_snapshot(cmdline_cache: &mut HashMap<(u32, u64), PebInfo>) -> Vec<ProcessInfoRecord> {
    use std::mem::size_of;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    let mut records = Vec::new();
    let mut live_keys = HashSet::new();

    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return records;
        };

        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };

        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let pid = entry.th32ProcessID;
                let ppid = entry.th32ParentProcessID;
                let name = utf16_cstr_to_string(&entry.szExeFile);

                let (start_time_100ns, peb) = if pid > 4 {
                    read_process_meta(pid, cmdline_cache, &mut live_keys)
                } else {
                    (0, PebInfo::default())
                };

                records.push(ProcessInfoRecord {
                    pid,
                    ppid,
                    name,
                    command_line: peb.command_line,
                    start_time_ms: start_time_100ns / 10_000,
                    env_agent_hint: peb.env_agent_hint,
                });

                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }

        let _ = CloseHandle(snap);
    }

    cmdline_cache.retain(|k, _| live_keys.contains(k));
    records
}

#[cfg(windows)]
fn read_process_meta(
    pid: u32,
    cmdline_cache: &mut HashMap<(u32, u64), PebInfo>,
    live_keys: &mut HashSet<(u32, u64)>,
) -> (u64, PebInfo) {
    use windows::Win32::Foundation::{CloseHandle, FILETIME};
    use windows::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
    };

    unsafe {
        let handle = match OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ,
            false,
            pid,
        ) {
            Ok(h) => h,
            Err(_) => {
                // Retry with query-only for creation time when VM_READ is denied (e.g. elevated processes).
                let Ok(q) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                    return (0, PebInfo::default());
                };
                let start = query_creation_time(q);
                let _ = CloseHandle(q);
                return (start, PebInfo::default());
            }
        };

        let mut create = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        let start_100ns = if GetProcessTimes(handle, &mut create, &mut exit, &mut kernel, &mut user).is_ok() {
            (u64::from(create.dwHighDateTime) << 32) | u64::from(create.dwLowDateTime)
        } else {
            0
        };

        let key = (pid, start_100ns);
        live_keys.insert(key);

        let info = if let Some(cached) = cmdline_cache.get(&key) {
            cached.clone()
        } else {
            let read = PebInfo {
                command_line: read_peb_command_line(handle).unwrap_or_default(),
                env_agent_hint: read_peb_env_hint(handle),
            };
            // A young process may not have its PEB parameters populated yet: retry next snapshot.
            if !read.command_line.is_empty() {
                cmdline_cache.insert(key, read.clone());
            }
            read
        };

        let _ = CloseHandle(handle);
        (start_100ns, info)
    }
}

#[cfg(windows)]
unsafe fn query_creation_time(handle: windows::Win32::Foundation::HANDLE) -> u64 {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::GetProcessTimes;

    let mut create = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    if GetProcessTimes(handle, &mut create, &mut exit, &mut kernel, &mut user).is_ok() {
        (u64::from(create.dwHighDateTime) << 32) | u64::from(create.dwLowDateTime)
    } else {
        0
    }
}

#[cfg(windows)]
unsafe fn read_peb_command_line(handle: windows::Win32::Foundation::HANDLE) -> Option<String> {
    use std::ffi::c_void;
    use std::mem::{size_of, MaybeUninit};
    use windows::Wdk::System::Threading::{NtQueryInformationProcess, ProcessBasicInformation};
    use windows::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    use windows::Win32::System::Threading::{
        PEB, PROCESS_BASIC_INFORMATION, RTL_USER_PROCESS_PARAMETERS,
    };

    let mut pbi = MaybeUninit::<PROCESS_BASIC_INFORMATION>::zeroed();
    let mut ret_len = 0u32;
    let status = NtQueryInformationProcess(
        handle,
        ProcessBasicInformation,
        pbi.as_mut_ptr().cast::<c_void>(),
        size_of::<PROCESS_BASIC_INFORMATION>() as u32,
        &mut ret_len,
    );
    if status.is_err() {
        return None;
    }
    let pbi = pbi.assume_init();
    if pbi.PebBaseAddress.is_null() {
        return None;
    }

    let mut peb = MaybeUninit::<PEB>::zeroed();
    ReadProcessMemory(
        handle,
        pbi.PebBaseAddress.cast::<c_void>(),
        peb.as_mut_ptr().cast::<c_void>(),
        size_of::<PEB>(),
        None,
    )
    .ok()?;
    let peb = peb.assume_init();
    if peb.ProcessParameters.is_null() {
        return None;
    }

    let mut params = MaybeUninit::<RTL_USER_PROCESS_PARAMETERS>::zeroed();
    ReadProcessMemory(
        handle,
        peb.ProcessParameters.cast::<c_void>(),
        params.as_mut_ptr().cast::<c_void>(),
        size_of::<RTL_USER_PROCESS_PARAMETERS>(),
        None,
    )
    .ok()?;
    let params = params.assume_init();

    let byte_len = usize::from(params.CommandLine.Length).min(MAX_CMDLINE_BYTES);
    if byte_len == 0 || params.CommandLine.Buffer.is_null() {
        return None;
    }

    let u16_len = byte_len / 2;
    let mut buf = vec![0u16; u16_len];
    ReadProcessMemory(
        handle,
        params.CommandLine.Buffer.as_ptr().cast::<c_void>(),
        buf.as_mut_ptr().cast::<c_void>(),
        u16_len * 2,
        None,
    )
    .ok()?;

    Some(String::from_utf16_lossy(&buf))
}

/// Reads `ATLASTERM_AGENT` from the target's PEB environment block. Any failure gives `None`.
#[cfg(all(windows, target_pointer_width = "64"))]
unsafe fn read_peb_env_hint(handle: windows::Win32::Foundation::HANDLE) -> Option<String> {
    use std::ffi::c_void;
    use std::mem::{size_of, MaybeUninit};
    use windows::Wdk::System::Threading::{NtQueryInformationProcess, ProcessBasicInformation};
    use windows::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    use windows::Win32::System::Threading::{PEB, PROCESS_BASIC_INFORMATION};

    // x64 RTL_USER_PROCESS_PARAMETERS offsets (stable since Vista).
    const ENV_PTR_OFFSET: usize = 0x80;
    const ENV_SIZE_OFFSET: usize = 0x3F0;

    unsafe fn read_usize(
        handle: windows::Win32::Foundation::HANDLE,
        addr: usize,
    ) -> Option<usize> {
        let mut v = 0usize;
        ReadProcessMemory(
            handle,
            addr as *const c_void,
            (&mut v as *mut usize).cast::<c_void>(),
            size_of::<usize>(),
            None,
        )
        .ok()?;
        Some(v)
    }

    let mut pbi = MaybeUninit::<PROCESS_BASIC_INFORMATION>::zeroed();
    let mut ret_len = 0u32;
    let status = NtQueryInformationProcess(
        handle,
        ProcessBasicInformation,
        pbi.as_mut_ptr().cast::<c_void>(),
        size_of::<PROCESS_BASIC_INFORMATION>() as u32,
        &mut ret_len,
    );
    if status.is_err() {
        return None;
    }
    let pbi = pbi.assume_init();
    if pbi.PebBaseAddress.is_null() {
        return None;
    }
    let mut peb = MaybeUninit::<PEB>::zeroed();
    ReadProcessMemory(
        handle,
        pbi.PebBaseAddress.cast::<c_void>(),
        peb.as_mut_ptr().cast::<c_void>(),
        size_of::<PEB>(),
        None,
    )
    .ok()?;
    let peb = peb.assume_init();
    let params = peb.ProcessParameters as usize;
    if params == 0 {
        return None;
    }

    let env_ptr = read_usize(handle, params + ENV_PTR_OFFSET)?;
    let env_size = read_usize(handle, params + ENV_SIZE_OFFSET)?;
    let byte_len = env_size.min(MAX_ENV_BYTES) & !1;
    if env_ptr == 0 || byte_len == 0 {
        return None;
    }
    let mut buf = vec![0u16; byte_len / 2];
    ReadProcessMemory(
        handle,
        env_ptr as *const c_void,
        buf.as_mut_ptr().cast::<c_void>(),
        byte_len,
        None,
    )
    .ok()?;
    env_block_value(&buf, AGENT_ENV_KEY).filter(|v| !v.trim().is_empty())
}

#[cfg(all(windows, not(target_pointer_width = "64")))]
unsafe fn read_peb_env_hint(_handle: windows::Win32::Foundation::HANDLE) -> Option<String> {
    None
}

#[cfg(windows)]
fn utf16_cstr_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

#[cfg(not(windows))]
fn capture_windows_snapshot(_cmdline_cache: &mut HashMap<(u32, u64), PebInfo>) -> Vec<ProcessInfoRecord> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshots_current_process_and_reads_peb_command_line() {
        let tree = WindowsProcessTree::new();
        let pid = std::process::id();
        assert!(tree.is_alive(pid));

        let snap = tree.fresh_snapshot();
        let me = snap
            .iter()
            .find(|p| p.pid == pid)
            .expect("current test process should be in Toolhelp32 snapshot");
        assert!(!me.name.is_empty());
        assert!(
            !me.command_line.is_empty(),
            "PEB command line should be readable for own process"
        );
    }

    fn block(entries: &[&str], terminate: bool) -> Vec<u16> {
        let mut out = Vec::new();
        for e in entries {
            out.extend(e.encode_utf16());
            out.push(0);
        }
        if terminate {
            out.push(0);
        }
        out
    }

    #[test]
    fn env_block_value_finds_key_case_insensitively() {
        let b = block(&["PATH=C:\\x", "ATLASTERM_AGENT=claude"], true);
        assert_eq!(env_block_value(&b, "ATLASTERM_AGENT").as_deref(), Some("claude"));
        let b = block(&["atlasterm_agent=codex"], true);
        assert_eq!(env_block_value(&b, "ATLASTERM_AGENT").as_deref(), Some("codex"));
    }

    #[test]
    fn env_block_value_missing_and_prefix_only() {
        let b = block(&["PATH=x"], true);
        assert_eq!(env_block_value(&b, "ATLASTERM_AGENT"), None);
        let b = block(&["ATLASTERM_AGENT_X=nope", "ATLASTERM=nope"], true);
        assert_eq!(env_block_value(&b, "ATLASTERM_AGENT"), None);
    }

    #[test]
    fn env_block_value_skips_drive_entries() {
        let b = block(&["=C:=C:\\work", "=ATLASTERM_AGENT=bad", "ATLASTERM_AGENT=gemini"], true);
        assert_eq!(env_block_value(&b, "ATLASTERM_AGENT").as_deref(), Some("gemini"));
    }

    #[test]
    fn env_block_value_handles_unterminated_buffer() {
        let b = block(&["A=1", "ATLASTERM_AGENT=claude"], false);
        let b = &b[..b.len() - 1];
        assert_eq!(env_block_value(b, "ATLASTERM_AGENT").as_deref(), Some("claude"));
        assert_eq!(env_block_value(&b[..b.len() - 3], "ATLASTERM_AGENT").as_deref(), Some("cla"));
        assert_eq!(env_block_value(&[], "ATLASTERM_AGENT"), None);
    }

    #[cfg(windows)]
    struct ChildGuard(std::process::Child);
    #[cfg(windows)]
    impl Drop for ChildGuard {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[cfg(windows)]
    #[test]
    fn reads_atlasterm_agent_from_child_peb_environment() {
        let _serial = crate::lock_child_process_tests();
        use std::os::windows::process::CommandExt;
        // Own console + process group so console control events sent by sibling tests
        // (Interrupt/Terminate) cannot kill this child.
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let child = std::process::Command::new("cmd.exe")
            .creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW)
            .args(["/d", "/c", "ping -n 30 127.0.0.1 >NUL"])
            .env("ATLASTERM_AGENT", "claude")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn child");
        let guard = ChildGuard(child);
        let pid = guard.0.id();
        let tree = WindowsProcessTree::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut hint = None;
        while Instant::now() < deadline {
            hint = tree
                .fresh_snapshot()
                .into_iter()
                .find(|p| p.pid == pid)
                .and_then(|p| p.env_agent_hint);
            if hint.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(hint.as_deref(), Some("claude"));
    }
}
