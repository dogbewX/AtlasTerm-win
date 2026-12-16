//! Live ConPTY pane registry, batched output pipeline, debounced resize, and headless VT shadow.

use anyhow::{anyhow, Context, Result};
use atlasterm_core::agents::ScreenProvider;
use atlasterm_core::command_log::{CommandLogEvent, CommandLogParser};
use atlasterm_core::terminal::{PaneSize, ScreenText};
use atlasterm_win::conpty::{ConPtyConfig, ConPtyHandle, ConPtySession, ConPtyWaiter};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot, watch};
use tracing::{debug, warn};
use uuid::Uuid;

use crate::pty_protocol::{
    encode_exited, encode_output, encode_title, InFlightCredit, BATCH_FLUSH_INTERVAL,
    BATCH_MAX_BYTES, MAX_IN_FLIGHT_BYTES, RESIZE_DEBOUNCE_INTERVAL,
};

const VT_SCROLLBACK_LINES: usize = 1000;
const RAW_CHANNEL_CAPACITY: usize = 32;
const READ_BUFFER_BYTES: usize = 16 * 1024;

/// Callback delivering encoded binary frames to the frontend (Tauri `Channel` in production).
pub type FrameSink = Arc<dyn Fn(Vec<u8>) -> bool + Send + Sync>;

/// Callback receiving parsed OSC 133/9133/7 command-log events from a pane's raw PTY stream.
pub type CommandLogSink = Arc<dyn Fn(&str, CommandLogEvent) + Send + Sync>;

/// Callback notified when a pane's shell exits naturally.
pub type PaneExitSink = Arc<dyn Fn(&str, i32) + Send + Sync>;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaneSpawnRequest {
    pub pane_id: Option<String>,
    pub shell: Option<String>,
    #[serde(default)]
    pub args: Option<Vec<String>>,
    pub cwd: Option<String>,
    pub cols: u16,
    pub rows: u16,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Per-command output kept by the command-log parser, in KB (`None` = parser default).
    #[serde(default)]
    pub output_limit_kb: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PaneSpawnResponse {
    pub pane_id: String,
    pub pid: Option<u32>,
    pub shell: String,
    pub cwd: String,
    pub cols: u16,
    pub rows: u16,
}

/// Live server-side state for a single ConPTY terminal pane.
pub struct PaneHost {
    handle: Arc<ConPtyHandle>,
    screen: Arc<Mutex<vt100::Parser>>,
    credit: Arc<InFlightCredit>,
    resize_tx: watch::Sender<PaneSize>,
    shutdown: Arc<AtomicBool>,
    output_signal: Arc<(Mutex<u64>, Condvar)>,
}

impl PaneHost {
    pub fn write(&self, bytes: &[u8]) -> Result<()> {
        self.handle.write_all(bytes)
    }

    pub fn request_resize(&self, size: PaneSize) {
        let clamped = PaneSize::clamped(size.cols, size.rows);
        let _ = self.resize_tx.send(clamped);
    }

    pub fn ack_output(&self, bytes: usize) {
        self.credit.ack(bytes);
    }

    pub fn read_screen(&self, last_lines: usize) -> Vec<String> {
        let parser = self.screen.lock().expect("vt100 mutex poisoned");
        let screen = parser.screen();
        let (_rows, cols) = screen.size();
        let lines: Vec<String> = screen.rows(0, cols).collect();
        ScreenText::tail(&lines, last_lines)
    }

    /// Reads the most recent `last_lines` across scrollback and the visible viewport.
    pub fn read_recent(&self, last_lines: usize) -> Vec<String> {
        let mut parser = self.screen.lock().expect("vt100 mutex poisoned");
        read_recent_from_parser(&mut parser, last_lines)
    }

    /// Blocks until new ConPTY output is processed into the VT shadow or `timeout` elapses.
    pub fn wait_for_output_change(&self, timeout: Duration) -> bool {
        wait_for_output_signal(&self.output_signal, &self.shutdown, timeout)
    }

    pub fn pid(&self) -> Option<u32> {
        self.handle.pid()
    }

    pub fn current_size(&self) -> PaneSize {
        self.handle.current_size()
    }

    pub fn close(&self) {
        if !self.shutdown.swap(true, Ordering::SeqCst) {
            self.credit.close();
            self.handle.kill();
            let (lock, cvar) = &*self.output_signal;
            let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            cvar.notify_all();
        }
    }
}

impl Drop for PaneHost {
    fn drop(&mut self) {
        self.close();
    }
}

/// Thread-safe registry owning all live [`PaneHost`] instances for the application.
#[derive(Default)]
pub struct PaneRegistry {
    panes: Mutex<HashMap<String, Arc<PaneHost>>>,
}

impl PaneRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn spawn(
        &self,
        request: PaneSpawnRequest,
        sink: FrameSink,
        runtime: &tokio::runtime::Handle,
    ) -> Result<PaneSpawnResponse> {
        self.spawn_with_hooks(request, sink, runtime, None, None)
    }

    pub fn spawn_with_hooks(
        &self,
        request: PaneSpawnRequest,
        sink: FrameSink,
        runtime: &tokio::runtime::Handle,
        command_sink: Option<CommandLogSink>,
        exit_sink: Option<PaneExitSink>,
    ) -> Result<PaneSpawnResponse> {
        let pane_id = request
            .pane_id
            .filter(|id| !id.trim().is_empty())
            .unwrap_or_else(|| Uuid::new_v4().to_string());

        {
            let guard = self.panes.lock().expect("panes mutex poisoned");
            if guard.contains_key(&pane_id) {
                return Err(anyhow!("pane '{pane_id}' already exists"));
            }
        }

        let size = PaneSize::clamped(request.cols, request.rows);
        let mut config = ConPtyConfig::new(pane_id.clone(), size);
        config.shell = request.shell.filter(|s| !s.trim().is_empty()).map(PathBuf::from);
        config.args = request.args;
        config.cwd = request.cwd.filter(|s| !s.trim().is_empty()).map(PathBuf::from);
        config.env = request.env;
        let output_limit_kb = request.output_limit_kb;

        let spawned = ConPtySession::spawn(config).context("failed to start ConPTY session")?;
        let handle = Arc::new(spawned.handle);
        let screen = Arc::new(Mutex::new(vt100::Parser::new(
            size.rows,
            size.cols,
            VT_SCROLLBACK_LINES,
        )));
        let credit = Arc::new(InFlightCredit::new(MAX_IN_FLIGHT_BYTES));
        let shutdown = Arc::new(AtomicBool::new(false));
        let output_signal = Arc::new((Mutex::new(0u64), Condvar::new()));
        let (resize_tx, resize_rx) = watch::channel(size);

        let (raw_tx, raw_rx) = mpsc::channel::<Vec<u8>>(RAW_CHANNEL_CAPACITY);
        let (exit_tx, exit_rx) = oneshot::channel::<i32>();

        // 1. Dedicated OS thread reading raw bytes from ConPTY output pipe.
        spawn_reader_thread(pane_id.clone(), spawned.reader, raw_tx);

        // 2. Dedicated OS thread awaiting child exit and releasing ConPTY cleanly.
        spawn_exit_waiter_thread(
            pane_id.clone(),
            spawned.waiter,
            Arc::clone(&handle),
            exit_tx,
        );

        // 3. Async output batcher + headless VT shadow + command-log tap + credit/ACK flow control.
        runtime.spawn(run_output_pipeline(
            pane_id.clone(),
            raw_rx,
            exit_rx,
            Arc::clone(&screen),
            Arc::clone(&credit),
            Arc::clone(&shutdown),
            Arc::clone(&output_signal),
            sink,
            command_sink,
            exit_sink,
            output_limit_kb,
        ));

        // 4. Async debounced resize coordinator (50 ms) keeping ConPTY & vt100 in sync.
        runtime.spawn(run_resize_pipeline(
            pane_id.clone(),
            resize_rx,
            Arc::clone(&handle),
            Arc::clone(&screen),
            Arc::clone(&shutdown),
        ));

        let response = PaneSpawnResponse {
            pane_id: pane_id.clone(),
            pid: handle.pid(),
            shell: handle.shell().display().to_string(),
            cwd: handle.cwd().display().to_string(),
            cols: size.cols,
            rows: size.rows,
        };

        let host = Arc::new(PaneHost {
            handle,
            screen,
            credit,
            resize_tx,
            shutdown,
            output_signal,
        });

        self.panes
            .lock()
            .expect("panes mutex poisoned")
            .insert(pane_id, host);

        Ok(response)
    }

    pub fn get(&self, pane_id: &str) -> Result<Arc<PaneHost>> {
        self.panes
            .lock()
            .expect("panes mutex poisoned")
            .get(pane_id)
            .cloned()
            .ok_or_else(|| anyhow!("unknown pane '{pane_id}'"))
    }

    pub fn close(&self, pane_id: &str) -> bool {
        let removed = self
            .panes
            .lock()
            .expect("panes mutex poisoned")
            .remove(pane_id);
        if let Some(host) = removed {
            host.close();
            true
        } else {
            false
        }
    }

    pub fn close_all(&self) {
        let drained: Vec<Arc<PaneHost>> = self
            .panes
            .lock()
            .expect("panes mutex poisoned")
            .drain()
            .map(|(_, host)| host)
            .collect();
        for host in drained {
            host.close();
        }
    }

    /// Returns `(pane_id, shell_pid)` for all currently running ConPTY panes.
    pub fn live_panes(&self) -> Vec<(String, u32)> {
        self.panes
            .lock()
            .expect("panes mutex poisoned")
            .iter()
            .filter_map(|(id, host)| host.pid().map(|pid| (id.clone(), pid)))
            .collect()
    }
}

impl ScreenProvider for PaneRegistry {
    fn visible_lines(&self, pane_id: &str, last: usize) -> Vec<String> {
        match self.get(pane_id) {
            Ok(host) => host.read_screen(last),
            Err(_) => Vec::new(),
        }
    }
}

impl Drop for PaneRegistry {
    fn drop(&mut self) {
        self.close_all();
    }
}

fn spawn_reader_thread(
    pane_id: String,
    mut reader: Box<dyn Read + Send>,
    raw_tx: mpsc::Sender<Vec<u8>>,
) {
    let builder = std::thread::Builder::new().name(format!("conpty-read-{}", short_id(&pane_id)));
    let _ = builder.spawn(move || {
        let mut buf = vec![0u8; READ_BUFFER_BYTES];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if raw_tx.blocking_send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
                Err(err) => {
                    debug!(pane_id = %pane_id, error = %err, "ConPTY reader closed");
                    break;
                }
            }
        }
    });
}

fn spawn_exit_waiter_thread(
    pane_id: String,
    waiter: ConPtyWaiter,
    handle: Arc<ConPtyHandle>,
    exit_tx: oneshot::Sender<i32>,
) {
    let builder = std::thread::Builder::new().name(format!("conpty-wait-{}", short_id(&pane_id)));
    let _ = builder.spawn(move || {
        let exit_code = match waiter.wait() {
            Ok(code) => code,
            Err(err) => {
                warn!(pane_id = %pane_id, error = %err, "failed awaiting ConPTY child");
                -1
            }
        };
        let _ = exit_tx.send(exit_code);
        // Allow buffered output to flush through ConPTY before closing HPCON.
        std::thread::sleep(Duration::from_millis(80));
        handle.close_pty();
    });
}

#[allow(clippy::too_many_arguments)]
async fn run_output_pipeline(
    pane_id: String,
    mut raw_rx: mpsc::Receiver<Vec<u8>>,
    exit_rx: oneshot::Receiver<i32>,
    screen: Arc<Mutex<vt100::Parser>>,
    credit: Arc<InFlightCredit>,
    shutdown: Arc<AtomicBool>,
    output_signal: Arc<(Mutex<u64>, Condvar)>,
    sink: FrameSink,
    command_sink: Option<CommandLogSink>,
    exit_sink: Option<PaneExitSink>,
    output_limit_kb: Option<usize>,
) {
    let mut seq: u32 = 0;
    let mut batch: Vec<u8> = Vec::with_capacity(BATCH_MAX_BYTES);
    let mut last_title = String::new();
    let mut channel_open = true;
    let mut cmd_parser = match output_limit_kb {
        Some(kb) => CommandLogParser::with_output_limit(kb.saturating_mul(1024)),
        None => CommandLogParser::default(),
    };

    let flush_sleep = tokio::time::sleep(BATCH_FLUSH_INTERVAL);
    tokio::pin!(flush_sleep);
    let mut flush_armed = false;

    loop {
        tokio::select! {
            maybe_chunk = raw_rx.recv() => {
                match maybe_chunk {
                    Some(chunk) => {
                        if let Some(ref on_cmd) = command_sink {
                            for event in cmd_parser.feed(&chunk) {
                                on_cmd(&pane_id, event);
                            }
                        }

                        let new_title = {
                            let mut parser = screen.lock().expect("vt100 mutex poisoned");
                            parser.process(&chunk);
                            let current = parser.screen().title().to_string();
                            if current != last_title {
                                last_title = current.clone();
                                Some(current)
                            } else {
                                None
                            }
                        };
                        notify_output_signal(&output_signal);

                        if let Some(title) = new_title {
                            if channel_open && !sink(encode_title(&title)) {
                                channel_open = false;
                            }
                        }

                        batch.extend_from_slice(&chunk);
                        if batch.len() >= BATCH_MAX_BYTES {
                            if !flush_batch(&mut batch, &mut seq, &credit, &sink, &mut channel_open).await {
                                break;
                            }
                            flush_armed = false;
                        } else if !flush_armed {
                            flush_sleep.as_mut().reset(tokio::time::Instant::now() + BATCH_FLUSH_INTERVAL);
                            flush_armed = true;
                        }
                    }
                    None => {
                        // Reader hit EOF; flush remaining output before emitting exit frame.
                        if !batch.is_empty() {
                            let _ = flush_batch(&mut batch, &mut seq, &credit, &sink, &mut channel_open).await;
                        }
                        break;
                    }
                }
            }
            () = &mut flush_sleep, if flush_armed => {
                flush_armed = false;
                if !batch.is_empty()
                    && !flush_batch(&mut batch, &mut seq, &credit, &sink, &mut channel_open).await
                {
                    break;
                }
            }
        }
    }

    if !shutdown.load(Ordering::SeqCst) {
        let exit_code = match tokio::time::timeout(Duration::from_secs(2), exit_rx).await {
            Ok(Ok(code)) => code,
            _ => 0,
        };
        if let Some(ref on_exit) = exit_sink {
            on_exit(&pane_id, exit_code);
        }
        if channel_open {
            let _ = sink(encode_exited(exit_code));
        }
        debug!(pane_id = %pane_id, exit_code, "pane output pipeline exited");
    }
}

async fn flush_batch(
    batch: &mut Vec<u8>,
    seq: &mut u32,
    credit: &InFlightCredit,
    sink: &FrameSink,
    channel_open: &mut bool,
) -> bool {
    if batch.is_empty() {
        return true;
    }
    if !*channel_open {
        batch.clear();
        return true;
    }

    let len = batch.len();
    if !credit.acquire(len).await {
        batch.clear();
        return false;
    }

    *seq = seq.wrapping_add(1);
    let frame = encode_output(*seq, batch);
    batch.clear();

    if !sink(frame) {
        *channel_open = false;
        credit.ack(len);
    }
    true
}

async fn run_resize_pipeline(
    pane_id: String,
    mut resize_rx: watch::Receiver<PaneSize>,
    handle: Arc<ConPtyHandle>,
    screen: Arc<Mutex<vt100::Parser>>,
    shutdown: Arc<AtomicBool>,
) {
    while resize_rx.changed().await.is_ok() {
        if shutdown.load(Ordering::SeqCst) {
            break;
        }

        // Debounce rapid resize events (50 ms quiet window) before touching ConPTY.
        let mut latest = *resize_rx.borrow_and_update();
        let sleep = tokio::time::sleep(RESIZE_DEBOUNCE_INTERVAL);
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                changed = resize_rx.changed() => {
                    match changed {
                        Ok(()) => {
                            latest = *resize_rx.borrow_and_update();
                            sleep.as_mut().reset(tokio::time::Instant::now() + RESIZE_DEBOUNCE_INTERVAL);
                        }
                        Err(_) => return,
                    }
                }
                () = &mut sleep => break,
            }
        }

        if shutdown.load(Ordering::SeqCst) {
            break;
        }

        let handle_for_resize = Arc::clone(&handle);
        let resize_res =
            tokio::task::spawn_blocking(move || handle_for_resize.resize(latest)).await;
        match resize_res {
            Ok(Ok(true)) => {
                screen
                    .lock()
                    .expect("vt100 mutex poisoned")
                    .set_size(latest.rows, latest.cols);
                debug!(pane_id = %pane_id, cols = latest.cols, rows = latest.rows, "resized pane");
            }
            Ok(Ok(false)) => {}
            Ok(Err(err)) => {
                warn!(pane_id = %pane_id, error = %err, "failed to resize ConPTY");
            }
            Err(err) => {
                warn!(pane_id = %pane_id, error = %err, "resize blocking task panicked");
            }
        }
    }
}

fn short_id(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

/// Reads the most recent `last_lines` across scrollback and the visible viewport from a
/// `vt100::Parser`.
///
/// Works around a `vt100 0.15.2` bug where `Grid::visible_rows` computes
/// `rows_len - scrollback_offset` without saturating, which underflows in debug builds whenever
/// `scrollback_offset > rows_len`. When more scrollback rows are needed than the current viewport
/// height, the parser's row count is temporarily expanded to `needed_scroll` (keeping `cols`
/// unchanged) so `scrollback_offset <= rows_len` always holds, and then restored to `(rows, cols)`
/// with scrollback reset to `0`.
fn read_recent_from_parser(parser: &mut vt100::Parser, last_lines: usize) -> Vec<String> {
    if last_lines == 0 {
        return Vec::new();
    }
    let (rows, cols) = parser.screen().size();
    if rows == 0 || cols == 0 {
        return Vec::new();
    }

    parser.set_scrollback(0);
    let viewport: Vec<String> = parser.screen().rows(0, cols).collect();
    let viewport_trimmed_len = viewport
        .iter()
        .rposition(|line| !line.trim().is_empty())
        .map(|idx| idx + 1)
        .unwrap_or(0);
    if viewport_trimmed_len >= last_lines {
        return viewport[viewport_trimmed_len - last_lines..viewport_trimmed_len].to_vec();
    }

    parser.set_scrollback(usize::MAX);
    let max_scroll = parser.screen().scrollback();
    parser.set_scrollback(0);

    let needed_scroll = if viewport_trimmed_len == 0 {
        max_scroll.min(usize::from(u16::MAX))
    } else {
        max_scroll
            .min(last_lines - viewport_trimmed_len)
            .min(usize::from(u16::MAX))
    };
    if needed_scroll == 0 {
        return ScreenText::tail(&viewport, last_lines);
    }

    let temp_rows = u16::try_from(needed_scroll).unwrap_or(u16::MAX);
    let expanded = temp_rows > rows;
    if expanded {
        parser.set_size(temp_rows, cols);
    }
    parser.set_scrollback(needed_scroll);
    let mut lines: Vec<String> = parser.screen().rows(0, cols).take(needed_scroll).collect();
    parser.set_scrollback(0);
    if expanded {
        parser.set_size(rows, cols);
    }

    lines.extend(viewport);
    ScreenText::tail(&lines, last_lines)
}

fn notify_output_signal(output_signal: &(Mutex<u64>, Condvar)) {
    let (lock, cvar) = output_signal;
    let mut gen = lock.lock().unwrap_or_else(|e| e.into_inner());
    *gen = gen.wrapping_add(1);
    cvar.notify_all();
}

fn wait_for_output_signal(
    output_signal: &(Mutex<u64>, Condvar),
    shutdown: &AtomicBool,
    timeout: Duration,
) -> bool {
    let (lock, cvar) = output_signal;
    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let start_gen = *guard;
    let deadline = Instant::now() + timeout;
    while *guard == start_gen {
        if shutdown.load(Ordering::SeqCst) {
            return false;
        }
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return false;
        };
        let (next, res) = cvar
            .wait_timeout(guard, remaining)
            .unwrap_or_else(|e| e.into_inner());
        guard = next;
        if res.timed_out() {
            return *guard != start_gen;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pty_protocol::{FRAME_EXITED, FRAME_OUTPUT};
    use tokio::time::timeout;

    #[tokio::test]
    async fn pane_registry_streams_batched_output_updates_vt_shadow_and_emits_exit() {
        let registry = PaneRegistry::new();
        let (frame_tx, mut frame_rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let sink: FrameSink = Arc::new(move |frame| frame_tx.send(frame).is_ok());

        let resp = registry
            .spawn(
                PaneSpawnRequest {
                    pane_id: Some("e2e-pane".to_string()),
                    shell: None,
                    args: None,
                    cwd: None,
                    cols: 100,
                    rows: 30,
                    env: BTreeMap::new(),
                    output_limit_kb: None,
                },
                sink,
                &tokio::runtime::Handle::current(),
            )
            .expect("spawn should succeed");

        assert_eq!(resp.pane_id, "e2e-pane");
        let host = registry.get("e2e-pane").expect("pane should be registered");
        host.write(b"Write-Output 'PANE_HOST_E2E_OK'; exit 0\r\n")
            .expect("write should succeed");

        let mut received_bytes = Vec::new();
        let mut exit_code: Option<i32> = None;

        let collect = async {
            while let Some(frame) = frame_rx.recv().await {
                match frame.first().copied() {
                    Some(FRAME_OUTPUT) if frame.len() >= 5 => {
                        let payload = &frame[5..];
                        received_bytes.extend_from_slice(payload);
                        host.ack_output(payload.len());
                    }
                    Some(FRAME_EXITED) if frame.len() == 5 => {
                        exit_code =
                            Some(i32::from_be_bytes([frame[1], frame[2], frame[3], frame[4]]));
                        break;
                    }
                    _ => {}
                }
            }
        };

        timeout(Duration::from_secs(15), collect)
            .await
            .expect("pane should output and exit within 15s");

        let raw_text = String::from_utf8_lossy(&received_bytes);
        assert_eq!(
            exit_code,
            Some(0),
            "expected clean exit 0; raw:\n{raw_text}"
        );
        assert!(
            raw_text.contains("PANE_HOST_E2E_OK"),
            "expected marker in streamed frames:\n{raw_text}"
        );

        let screen_lines = host.read_screen(30);
        let screen_joined = screen_lines.join("\n");
        assert!(
            screen_joined.contains("PANE_HOST_E2E_OK"),
            "headless vt100 shadow should contain marker:\n{screen_joined}"
        );

        assert!(registry.close("e2e-pane"));
    }

    #[tokio::test]
    async fn pane_registry_debounces_rapid_resizes() {
        let registry = PaneRegistry::new();
        let sink: FrameSink = Arc::new(|_| true);

        registry
            .spawn(
                PaneSpawnRequest {
                    pane_id: Some("resize-pane".to_string()),
                    shell: None,
                    args: None,
                    cwd: None,
                    cols: 80,
                    rows: 24,
                    env: BTreeMap::new(),
                    output_limit_kb: None,
                },
                sink,
                &tokio::runtime::Handle::current(),
            )
            .expect("spawn should succeed");

        let host = registry.get("resize-pane").expect("pane exists");
        host.request_resize(PaneSize::clamped(90, 28));
        host.request_resize(PaneSize::clamped(100, 32));
        host.request_resize(PaneSize::clamped(115, 42));

        // Immediately after burst, debounce hasn't fired yet.
        assert_eq!(host.current_size(), PaneSize { cols: 80, rows: 24 });

        tokio::time::sleep(Duration::from_millis(180)).await;
        assert_eq!(
            host.current_size(),
            PaneSize {
                cols: 115,
                rows: 42
            }
        );

        registry.close_all();
    }

    #[test]
    fn read_recent_returns_tail_across_scrollback_without_underflow() {
        let mut parser = vt100::Parser::new(5, 20, VT_SCROLLBACK_LINES);
        for i in 1..=100 {
            parser.process(format!("line-{i:03}\r\n").as_bytes());
        }

        assert!(read_recent_from_parser(&mut parser, 0).is_empty());

        // Below viewport height (5)
        let tail_3 = read_recent_from_parser(&mut parser, 3);
        assert_eq!(tail_3, vec!["line-098", "line-099", "line-100"]);

        // Equal to viewport height (5)
        let tail_5 = read_recent_from_parser(&mut parser, 5);
        assert_eq!(
            tail_5,
            vec!["line-096", "line-097", "line-098", "line-099", "line-100"]
        );

        // Above viewport height (20 > 5) — previously panicked in vt100 0.15.2 debug builds
        let tail_20 = read_recent_from_parser(&mut parser, 20);
        let expected_20: Vec<String> = (81..=100).map(|i| format!("line-{i:03}")).collect();
        assert_eq!(tail_20, expected_20);

        // Above total output (150 > 100)
        let tail_150 = read_recent_from_parser(&mut parser, 150);
        let expected_100: Vec<String> = (1..=100).map(|i| format!("line-{i:03}")).collect();
        assert_eq!(tail_150, expected_100);

        // Parser dimensions, scrollback offset, and subsequent output must remain intact.
        assert_eq!(parser.screen().size(), (5, 20));
        assert_eq!(parser.screen().scrollback(), 0);
        parser.process(b"line-101\r\n");
        let tail_8 = read_recent_from_parser(&mut parser, 8);
        let expected_8: Vec<String> = (94..=101).map(|i| format!("line-{i:03}")).collect();
        assert_eq!(tail_8, expected_8);

        // Trailing blank lines pushing all content into scrollback still return the exact tail.
        parser.process(b"\r\n\r\n\r\n\r\n\r\n\r\n\r\n\r\n");
        let tail_after_blanks = read_recent_from_parser(&mut parser, 6);
        let expected_6: Vec<String> = (96..=101).map(|i| format!("line-{i:03}")).collect();
        assert_eq!(tail_after_blanks, expected_6);
        assert_eq!(parser.screen().size(), (5, 20));
        assert_eq!(parser.screen().scrollback(), 0);
    }

    #[tokio::test]
    async fn wait_for_output_change_returns_true_after_output_and_false_on_timeout() {
        let screen = Arc::new(Mutex::new(vt100::Parser::new(5, 40, VT_SCROLLBACK_LINES)));
        let credit = Arc::new(InFlightCredit::new(MAX_IN_FLIGHT_BYTES));
        let shutdown = Arc::new(AtomicBool::new(false));
        let output_signal = Arc::new((Mutex::new(0u64), Condvar::new()));
        let (raw_tx, raw_rx) = mpsc::channel::<Vec<u8>>(RAW_CHANNEL_CAPACITY);
        let (exit_tx, exit_rx) = oneshot::channel::<i32>();
        let sink: FrameSink = Arc::new(|_| true);

        let pipeline = tokio::spawn(run_output_pipeline(
            "wait-test-pane".to_string(),
            raw_rx,
            exit_rx,
            Arc::clone(&screen),
            Arc::clone(&credit),
            Arc::clone(&shutdown),
            Arc::clone(&output_signal),
            sink,
            None,
            None,
            None,
        ));

        // 1. No output arrives before timeout -> returns false.
        let sig_timeout = Arc::clone(&output_signal);
        let sd_timeout = Arc::clone(&shutdown);
        let timed_out = tokio::task::spawn_blocking(move || {
            wait_for_output_signal(&sig_timeout, &sd_timeout, Duration::from_millis(40))
        })
        .await
        .expect("timeout waiter task panicked");
        assert!(!timed_out, "expected timeout to return false");

        // 2. Output processed while waiting -> returns true.
        let sig_wake = Arc::clone(&output_signal);
        let sd_wake = Arc::clone(&shutdown);
        let waiter = tokio::task::spawn_blocking(move || {
            wait_for_output_signal(&sig_wake, &sd_wake, Duration::from_secs(2))
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        raw_tx
            .send(b"output-arrived\r\n".to_vec())
            .await
            .expect("send chunk");
        let changed = waiter.await.expect("wake waiter task panicked");
        assert!(changed, "expected output change to return true");

        {
            let mut parser = screen.lock().expect("vt100 mutex poisoned");
            let lines = read_recent_from_parser(&mut parser, 5);
            assert!(
                lines.iter().any(|l| l.contains("output-arrived")),
                "expected VT shadow to contain processed output: {lines:?}"
            );
        }

        // Clean shutdown of the pipeline task.
        shutdown.store(true, Ordering::SeqCst);
        drop(raw_tx);
        let _ = exit_tx.send(0);
        timeout(Duration::from_secs(2), pipeline)
            .await
            .expect("pipeline should finish promptly")
            .expect("pipeline task panicked");
    }
}
