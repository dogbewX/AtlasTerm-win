//! Blocking Named Pipe client built on `CreateFileW`; no Tokio at runtime.

use std::time::{Duration, Instant};

use atlasterm_core::api::{
    ApiError, ApiRequest, ApiResponse, LineFramer, WireCodec, WireMessage,
};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, HANDLE,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
    FILE_SHARE_NONE, OPEN_EXISTING, SECURITY_ANONYMOUS, SECURITY_SQOS_PRESENT,
};
use windows::Win32::System::Pipes::{GetNamedPipeServerProcessId, WaitNamedPipeW};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};

use crate::pipe_server::process_user_sid_string;

const BUSY_RETRY_TOTAL: Duration = Duration::from_millis(500);

#[derive(Debug, thiserror::Error)]
pub enum PipeClientError {
    /// The pipe does not exist or could not be connected.
    #[error("AtlasTerm is not running ({0})")]
    NotRunning(String),
    /// The pipe broke after connecting.
    #[error("io error: {0}")]
    Io(String),
}

pub struct PipeClient {
    handle: HANDLE,
    framer: LineFramer,
    pending: std::collections::VecDeque<String>,
}

// The handle is exclusively owned.
unsafe impl Send for PipeClient {}

impl PipeClient {
    pub fn connect(path: &str) -> Result<Self, PipeClientError> {
        let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        let start = Instant::now();
        loop {
            let res = unsafe {
                CreateFileW(
                    PCWSTR(wide.as_ptr()),
                    (FILE_GENERIC_READ | FILE_GENERIC_WRITE).0,
                    FILE_SHARE_NONE,
                    None,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL | SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS,
                    None,
                )
            };
            match res {
                Ok(handle) => {
                    if let Err(reason) = verify_server_same_user(handle) {
                        unsafe {
                            let _ = CloseHandle(handle);
                        }
                        return Err(PipeClientError::NotRunning(reason));
                    }
                    return Ok(Self {
                        handle,
                        framer: LineFramer::new(),
                        pending: Default::default(),
                    });
                }
                Err(e) => {
                    let code = unsafe { GetLastError() };
                    if code == ERROR_PIPE_BUSY {
                        let remaining = BUSY_RETRY_TOTAL.saturating_sub(start.elapsed());
                        if remaining.is_zero() {
                            return Err(PipeClientError::NotRunning("pipe busy".into()));
                        }
                        unsafe {
                            let _ = WaitNamedPipeW(PCWSTR(wide.as_ptr()), remaining.as_millis() as u32);
                        }
                        continue;
                    }
                    let why = if code == ERROR_FILE_NOT_FOUND {
                        "pipe not found".to_string()
                    } else {
                        e.to_string()
                    };
                    return Err(PipeClientError::NotRunning(why));
                }
            }
        }
    }

    fn write_all(&mut self, mut data: &[u8]) -> Result<(), PipeClientError> {
        while !data.is_empty() {
            let mut written = 0u32;
            unsafe { WriteFile(self.handle, Some(data), Some(&mut written), None) }
                .map_err(|e| PipeClientError::Io(e.to_string()))?;
            data = &data[written as usize..];
        }
        Ok(())
    }

    /// Reads the next complete line; `None` when the server closed the pipe.
    fn read_line(&mut self) -> Result<Option<String>, PipeClientError> {
        let mut buf = [0u8; 8192];
        loop {
            if let Some(l) = self.pending.pop_front() {
                return Ok(Some(l));
            }
            let mut n = 0u32;
            if unsafe { ReadFile(self.handle, Some(&mut buf), Some(&mut n), None) }.is_err()
                || n == 0
            {
                return Ok(None);
            }
            for line in self.framer.push(&buf[..n as usize]) {
                match line {
                    Ok(l) => self.pending.push_back(l),
                    Err(e) => return Err(PipeClientError::Io(e.to_string())),
                }
            }
        }
    }

    pub fn send_request(&mut self, req: &ApiRequest) -> Result<ApiResponse, PipeClientError> {
        self.write_all(WireCodec::encode_line(req).as_bytes())?;
        loop {
            let line = self
                .read_line()?
                .ok_or_else(|| PipeClientError::Io("connection closed".into()))?;
            match WireCodec::decode_response_or_event(&line) {
                Ok(WireMessage::Response(r)) => return Ok(r),
                Ok(WireMessage::Event(_)) => continue,
                Err(ApiError { message, .. }) => return Err(PipeClientError::Io(message)),
            }
        }
    }

    /// Sends a subscription request and passes each event line (without the
    /// terminator) to `on_line` until the server closes. Returns the initial
    /// response.
    pub fn stream_events(
        &mut self,
        req: &ApiRequest,
        mut on_line: impl FnMut(&str),
    ) -> Result<ApiResponse, PipeClientError> {
        let resp = self.send_request(req)?;
        if !resp.ok {
            return Ok(resp);
        }
        while let Some(line) = self.read_line()? {
            on_line(&line);
        }
        Ok(resp)
    }
}

impl Drop for PipeClient {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}

/// Ensures the named pipe server belongs to the same user SID as this client,
/// rejecting a squatted pipe created by another local account.
fn verify_server_same_user(pipe: HANDLE) -> Result<(), String> {
    unsafe {
        let mut server_pid = 0u32;
        GetNamedPipeServerProcessId(pipe, &mut server_pid)
            .map_err(|e| format!("unable to verify pipe owner: {e}"))?;
        let proc_handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, server_pid)
            .map_err(|_| "pipe owned by inaccessible process".to_string())?;
        let server_sid = process_user_sid_string(proc_handle);
        let _ = CloseHandle(proc_handle);
        let server_sid = server_sid.map_err(|_| "unable to read pipe owner sid".to_string())?;
        let caller_sid = process_user_sid_string(GetCurrentProcess())
            .map_err(|_| "unable to read caller sid".to_string())?;
        if server_sid != caller_sid {
            return Err("pipe owned by different user".to_string());
        }
        Ok(())
    }
}
