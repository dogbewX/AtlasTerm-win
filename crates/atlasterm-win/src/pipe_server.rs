//! Tokio Named Pipe IPC server (NDJSON, one request/response per line).
//!
//! The pipe is restricted by DACL to the current user and SYSTEM.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use atlasterm_core::api::{
    ApiError, ApiEventHub, ApiOutcome, ApiRequest, ApiResponse, ConnId, LineFramer, WireCodec,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use tokio::sync::watch;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
    TOKEN_USER,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// Handler invoked (on a blocking thread) for each decoded request.
pub type RequestHandler = Arc<dyn Fn(ApiRequest, ConnId) -> ApiOutcome + Send + Sync>;

const EVENT_POLL: Duration = Duration::from_millis(10);

static NEXT_CONN: AtomicU64 = AtomicU64::new(1);

pub struct PipeServer;

pub struct PipeServerHandle {
    shutdown_tx: watch::Sender<bool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl PipeServer {
    /// Binds `pipe_path` and serves clients on a dedicated runtime thread.
    /// Fails if another server already owns the pipe name.
    pub fn start(
        pipe_path: &str,
        handler: RequestHandler,
        hub: Arc<ApiEventHub>,
    ) -> anyhow::Result<PipeServerHandle> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let sddl = SecurityDescriptor::current_user_only()?;
        let first = {
            let _guard = rt.enter();
            create_instance(pipe_path, &sddl, true)?
        };
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let path = pipe_path.to_string();
        let thread = std::thread::Builder::new()
            .name("atlasterm-pipe".into())
            .spawn(move || {
                rt.block_on(accept_loop(path, sddl, first, handler, hub, shutdown_rx));
                rt.shutdown_timeout(Duration::from_millis(300));
            })?;
        Ok(PipeServerHandle {
            shutdown_tx,
            thread: Some(thread),
        })
    }
}

impl PipeServerHandle {
    /// Stops accepting, closes open connections and returns within ~1 s.
    pub fn shutdown(mut self) {
        self.stop();
    }

    fn stop(&mut self) {
        let _ = self.shutdown_tx.send(true);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for PipeServerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

struct SecurityDescriptor {
    psd: PSECURITY_DESCRIPTOR,
}

// The descriptor is immutable heap memory owned by this struct.
unsafe impl Send for SecurityDescriptor {}
unsafe impl Sync for SecurityDescriptor {}

impl SecurityDescriptor {
    fn current_user_only() -> anyhow::Result<Self> {
        let sid = current_user_sid_string()?;
        let sddl: Vec<u16> = format!("D:P(A;;GA;;;{sid})(A;;GA;;;SY)\0").encode_utf16().collect();
        let mut psd = PSECURITY_DESCRIPTOR::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(sddl.as_ptr()),
                SDDL_REVISION_1,
                &mut psd,
                None,
            )?;
        }
        Ok(Self { psd })
    }
}

impl Drop for SecurityDescriptor {
    fn drop(&mut self) {
        unsafe {
            let _ = LocalFree(HLOCAL(self.psd.0));
        }
    }
}

fn current_user_sid_string() -> anyhow::Result<String> {
    unsafe { process_user_sid_string(GetCurrentProcess()) }
}

/// Returns the string SID (e.g. `S-1-5-21-...`) of the user owning `process`.
pub(crate) unsafe fn process_user_sid_string(process: HANDLE) -> anyhow::Result<String> {
    let mut token = HANDLE::default();
    OpenProcessToken(process, TOKEN_QUERY, &mut token)?;
    let result = (|| -> anyhow::Result<String> {
        let mut len = 0u32;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut len);
        let words = (len as usize).div_ceil(std::mem::size_of::<u64>()).max(1);
        let mut buf = vec![0u64; words];
        GetTokenInformation(
            token,
            TokenUser,
            Some(buf.as_mut_ptr().cast::<c_void>()),
            (buf.len() * std::mem::size_of::<u64>()) as u32,
            &mut len,
        )?;
        let user = &*(buf.as_ptr().cast::<TOKEN_USER>());
        let mut s = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut s)?;
        let out = s.to_string();
        let _ = LocalFree(HLOCAL(s.0 as *mut c_void));
        Ok(out?)
    })();
    let _ = CloseHandle(token);
    result
}

fn create_instance(
    path: &str,
    sd: &SecurityDescriptor,
    first: bool,
) -> std::io::Result<NamedPipeServer> {
    let mut attrs = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.psd.0,
        bInheritHandle: false.into(),
    };
    let mut opts = ServerOptions::new();
    opts.first_pipe_instance(first).reject_remote_clients(true);
    // SAFETY: `attrs` points at a valid descriptor that outlives the call.
    unsafe { opts.create_with_security_attributes_raw(path, &mut attrs as *mut _ as *mut c_void) }
}

async fn accept_loop(
    path: String,
    sd: SecurityDescriptor,
    mut next: NamedPipeServer,
    handler: RequestHandler,
    hub: Arc<ApiEventHub>,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut conns = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            _ = shutdown.changed() => break,
            res = next.connect() => {
                if let Err(e) = res {
                    tracing::warn!("pipe connect failed: {e}");
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                let conn = match create_instance(&path, &sd, false) {
                    Ok(n) => std::mem::replace(&mut next, n),
                    Err(e) => {
                        tracing::error!("pipe instance creation failed: {e}");
                        break;
                    }
                };
                let id = NEXT_CONN.fetch_add(1, Ordering::Relaxed);
                conns.spawn(serve_connection(
                    conn,
                    id,
                    handler.clone(),
                    hub.clone(),
                    shutdown.clone(),
                ));
            }
        }
    }
    conns.abort_all();
    while conns.join_next().await.is_some() {}
}

async fn write_line<T: serde::Serialize>(
    pipe: &mut NamedPipeServer,
    value: &T,
) -> std::io::Result<()> {
    pipe.write_all(WireCodec::encode_line(value).as_bytes()).await
}

async fn serve_connection(
    mut pipe: NamedPipeServer,
    conn: ConnId,
    handler: RequestHandler,
    hub: Arc<ApiEventHub>,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut framer = LineFramer::new();
    let mut buf = vec![0u8; 8192];
    'outer: loop {
        let n = tokio::select! {
            _ = shutdown.changed() => break,
            r = pipe.read(&mut buf) => match r {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            },
        };
        for line in framer.push(&buf[..n]) {
            let outcome = match line {
                Err(e) => ApiOutcome::Response(ApiResponse::failure(None, e)),
                Ok(line) => match WireCodec::decode_request(&line) {
                    Err(resp) => ApiOutcome::Response(resp),
                    Ok(req) => {
                        let h = handler.clone();
                        let id = req.id.clone();
                        tokio::task::spawn_blocking(move || h(req, conn))
                            .await
                            .unwrap_or_else(|_| {
                                ApiOutcome::Response(ApiResponse::failure(
                                    Some(id),
                                    ApiError::invalid_params("internal handler error"),
                                ))
                            })
                    }
                },
            };
            match outcome {
                ApiOutcome::Response(r) => {
                    if write_line(&mut pipe, &r).await.is_err() {
                        break 'outer;
                    }
                }
                ApiOutcome::Subscribed(r) => {
                    if write_line(&mut pipe, &r).await.is_ok() {
                        stream_events(&mut pipe, conn, &hub, &mut shutdown).await;
                    }
                    break 'outer;
                }
            }
        }
    }
    hub.unsubscribe(conn);
    let _ = pipe.shutdown().await;
}

async fn stream_events(
    pipe: &mut NamedPipeServer,
    conn: ConnId,
    hub: &ApiEventHub,
    shutdown: &mut watch::Receiver<bool>,
) {
    let mut buf = [0u8; 256];
    loop {
        for ev in hub.drain(conn) {
            if write_line(pipe, &ev).await.is_err() {
                return;
            }
        }
        if hub.is_closed(conn) {
            // Flush anything enqueued with the closing `events_lost`.
            for ev in hub.drain(conn) {
                let _ = write_line(pipe, &ev).await;
            }
            return;
        }
        tokio::select! {
            _ = shutdown.changed() => return,
            r = pipe.read(&mut buf) => match r {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            },
            _ = tokio::time::sleep(EVENT_POLL) => {}
        }
    }
}
