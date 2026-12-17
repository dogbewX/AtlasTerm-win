//! Live ConPTY pane registry, batched output pipeline, debounced resize, and headless VT shadow.

use anyhow::{anyhow, Context, Result};
use atlasterm_core::agents::ScreenProvider;
use atlasterm_core::command_log::{CommandLogEvent, CommandLogParser};
use atlasterm_core::terminal::{
    CellAttrs, CellColor, CursorSnapshot, MouseCaptureState, MouseTrackingMode, PaneSize,
    RenderCell, ScreenText, TerminalSurfaceSnapshot,
};
use atlasterm_core::theme::TerminalTheme;
use atlasterm_win::conpty::{ConPtyConfig, ConPtyHandle, ConPtySession, ConPtyWaiter};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot, watch};
use tracing::{debug, warn};
use uuid::Uuid;

use crate::pty_protocol::{
    encode_exited, encode_output, encode_title, InFlightCredit, BATCH_FLUSH_INTERVAL,
    BATCH_MAX_BYTES, MAX_IN_FLIGHT_BYTES, RESIZE_DEBOUNCE_INTERVAL,
};

const VT_SCROLLBACK_LINES: usize = 5_000;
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
    /// Bumped on every processed output chunk, viewport scroll and applied resize.
    generation: Arc<AtomicU64>,
    /// Lines the rendered viewport is scrolled back from the live screen (0 = live).
    scroll_offset: Mutex<usize>,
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

    /// Returns the current viewport (honouring [`Self::scroll_viewport`]) as resolved render cells.
    pub fn surface_snapshot(&self, theme: &TerminalTheme) -> TerminalSurfaceSnapshot {
        let mut parser = self.screen.lock().expect("vt100 mutex poisoned");
        let mut offset = self.scroll_offset.lock().expect("scroll mutex poisoned");
        *offset = (*offset).min(available_scrollback(&mut parser));
        surface_from_parser(
            &mut parser,
            *offset,
            theme,
            self.generation.load(Ordering::SeqCst),
        )
    }

    /// Scrolls the viewport by `delta_lines` (positive = back into history, negative = toward the
    /// live screen), clamped to the available scrollback. Returns the new scrollback offset.
    pub fn scroll_viewport(&self, delta_lines: isize) -> usize {
        let mut parser = self.screen.lock().expect("vt100 mutex poisoned");
        let mut offset = self.scroll_offset.lock().expect("scroll mutex poisoned");
        let next = clamp_scroll_offset(*offset, delta_lines, available_scrollback(&mut parser));
        if next != *offset {
            *offset = next;
            self.generation.fetch_add(1, Ordering::SeqCst);
        }
        next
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
        config.shell = request
            .shell
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from);
        config.args = request.args;
        config.cwd = request
            .cwd
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from);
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
        let generation = Arc::new(AtomicU64::new(0));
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
            Arc::clone(&generation),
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
            Arc::clone(&generation),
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
            generation,
            scroll_offset: Mutex::new(0),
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
    generation: Arc<AtomicU64>,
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
                        generation.fetch_add(1, Ordering::SeqCst);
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
    generation: Arc<AtomicU64>,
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
                generation.fetch_add(1, Ordering::SeqCst);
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

/// Number of scrollback lines currently retained by the parser's active grid.
fn available_scrollback(parser: &mut vt100::Parser) -> usize {
    let previous = parser.screen().scrollback();
    parser.set_scrollback(usize::MAX);
    let available = parser.screen().scrollback();
    parser.set_scrollback(previous);
    available
}

fn clamp_scroll_offset(current: usize, delta_lines: isize, available: usize) -> usize {
    let next = if delta_lines >= 0 {
        current.saturating_add(delta_lines.unsigned_abs())
    } else {
        current.saturating_sub(delta_lines.unsigned_abs())
    };
    next.min(available)
}

fn convert_color(color: vt100::Color) -> CellColor {
    match color {
        vt100::Color::Default => CellColor::Default,
        vt100::Color::Idx(i) => CellColor::Idx(i),
        vt100::Color::Rgb(r, g, b) => CellColor::Rgb(r, g, b),
    }
}

fn convert_cell(cell: &vt100::Cell, theme: &TerminalTheme) -> RenderCell {
    let mut attrs = CellAttrs::empty();
    attrs.set(CellAttrs::BOLD, cell.bold());
    attrs.set(CellAttrs::ITALIC, cell.italic());
    attrs.set(CellAttrs::UNDERLINE, cell.underline());
    attrs.set(CellAttrs::INVERSE, cell.inverse());
    attrs.set(CellAttrs::WIDE, cell.is_wide());
    attrs.set(CellAttrs::WIDE_CONTINUATION, cell.is_wide_continuation());
    let text = if cell.is_wide_continuation() {
        String::new()
    } else {
        cell.contents()
    };
    RenderCell::resolve(
        text,
        convert_color(cell.fgcolor()),
        convert_color(cell.bgcolor()),
        attrs,
        theme,
    )
}

fn mouse_state(screen: &vt100::Screen) -> MouseCaptureState {
    MouseCaptureState {
        mode: match screen.mouse_protocol_mode() {
            vt100::MouseProtocolMode::None => MouseTrackingMode::None,
            vt100::MouseProtocolMode::Press => MouseTrackingMode::X10,
            vt100::MouseProtocolMode::PressRelease => MouseTrackingMode::Vt200,
            vt100::MouseProtocolMode::ButtonMotion => MouseTrackingMode::ButtonEvent,
            vt100::MouseProtocolMode::AnyMotion => MouseTrackingMode::AnyEvent,
        },
        sgr_encoding: screen.mouse_protocol_encoding() == vt100::MouseProtocolEncoding::Sgr,
        alternate_screen: screen.alternate_screen(),
        bracketed_paste: screen.bracketed_paste(),
    }
}

/// Converts the parser's viewport, scrolled back `scrollback_offset` lines (clamped to the
/// available history), into a [`TerminalSurfaceSnapshot`] of exactly `rows * cols` cells.
///
/// The parser is left at scrollback `0` and its original size. Offsets larger than the viewport
/// height temporarily grow the grid to avoid the `vt100 0.15.2` `visible_rows` underflow (see
/// [`read_recent_from_parser`]).
fn surface_from_parser(
    parser: &mut vt100::Parser,
    scrollback_offset: usize,
    theme: &TerminalTheme,
    generation: u64,
) -> TerminalSurfaceSnapshot {
    let (rows, cols) = parser.screen().size();
    let offset = scrollback_offset
        .min(available_scrollback(parser))
        .min(usize::from(u16::MAX));

    let (cursor_row, cursor_col) = parser.screen().cursor_position();
    let shifted_row = usize::from(cursor_row) + offset;
    let cursor = CursorSnapshot {
        row: u16::try_from(shifted_row).unwrap_or(u16::MAX),
        col: cursor_col,
        visible: !parser.screen().hide_cursor() && shifted_row < usize::from(rows),
    };
    let title = parser.screen().title().to_string();
    let mouse = mouse_state(parser.screen());

    let temp_rows = u16::try_from(offset).unwrap_or(u16::MAX);
    let expanded = temp_rows > rows;
    if expanded {
        parser.set_size(temp_rows, cols);
    }
    parser.set_scrollback(offset);

    let blank = RenderCell::blank(theme);
    let mut cells = Vec::with_capacity(usize::from(rows) * usize::from(cols));
    {
        let screen = parser.screen();
        for row in 0..rows {
            for col in 0..cols {
                cells.push(
                    screen
                        .cell(row, col)
                        .map(|cell| convert_cell(cell, theme))
                        .unwrap_or_else(|| blank.clone()),
                );
            }
        }
    }

    parser.set_scrollback(0);
    if expanded {
        parser.set_size(rows, cols);
    }

    TerminalSurfaceSnapshot {
        rows,
        cols,
        cells,
        cursor,
        scrollback_offset: offset,
        title,
        mouse,
        generation,
    }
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
            Arc::new(AtomicU64::new(0)),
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

    #[test]
    fn six_thousand_line_flood_keeps_at_most_5000_scrollback_lines() {
        let mut parser = vt100::Parser::new(24, 80, VT_SCROLLBACK_LINES);
        for i in 1..=6000 {
            parser.process(format!("line-{i:04}\r\n").as_bytes());
        }
        assert_eq!(available_scrollback(&mut parser), 5_000);
        assert_eq!(parser.screen().scrollback(), 0);

        let theme = TerminalTheme::atlas_dark();
        let snap = surface_from_parser(&mut parser, usize::MAX, &theme, 1);
        assert_eq!(snap.scrollback_offset, 5_000);
        let top: String = snap.row_cells(0).iter().map(|c| c.text.as_str()).collect();
        // Lines 1..=977 were evicted; the oldest retained history line is 978.
        assert_eq!(top, "line-0978");
        assert!(!snap.cursor.visible);
        assert_eq!(parser.screen().size(), (24, 80));
        assert_eq!(parser.screen().scrollback(), 0);
    }

    #[test]
    fn clamp_scroll_offset_clamps_at_both_ends() {
        assert_eq!(clamp_scroll_offset(0, -3, 100), 0);
        assert_eq!(clamp_scroll_offset(5, isize::MIN, 100), 0);
        assert_eq!(clamp_scroll_offset(0, 10, 100), 10);
        assert_eq!(clamp_scroll_offset(95, 10, 100), 100);
        assert_eq!(clamp_scroll_offset(0, isize::MAX, 100), 100);
        assert_eq!(clamp_scroll_offset(50, -20, 100), 30);
        assert_eq!(clamp_scroll_offset(0, 5, 0), 0);
    }

    #[test]
    fn surface_from_parser_converts_cells_cursor_and_attributes() {
        let theme = TerminalTheme::atlas_dark();
        let mut parser = vt100::Parser::new(5, 10, VT_SCROLLBACK_LINES);
        parser.process(b"\x1b]0;my-title\x07ab\x1b[1;31mR\x1b[0m\r\n\x1b[7mcd\x1b[0m");
        parser.process(b"\x1b[?1002h\x1b[?1006h");

        let snap = surface_from_parser(&mut parser, 0, &theme, 7);
        assert_eq!((snap.rows, snap.cols), (5, 10));
        assert_eq!(snap.cells.len(), 5 * 10);
        assert_eq!(
            snap.cursor,
            CursorSnapshot {
                row: 1,
                col: 2,
                visible: true
            }
        );
        assert_eq!(snap.generation, 7);
        assert_eq!(snap.scrollback_offset, 0);
        assert_eq!(snap.title, "my-title");
        assert_eq!(snap.mouse.mode, MouseTrackingMode::ButtonEvent);
        assert!(snap.mouse.sgr_encoding);

        let a = snap.cell(0, 0).expect("cell");
        assert_eq!(a.text, "a");
        assert_eq!((a.fg, a.bg), (theme.foreground, theme.background));
        let red = snap.cell(0, 2).expect("cell");
        assert_eq!(red.text, "R");
        assert!(red.attrs.contains(CellAttrs::BOLD));
        assert_eq!(red.fg, theme.ansi[9]);
        let inv = snap.cell(1, 0).expect("cell");
        assert!(inv.attrs.contains(CellAttrs::INVERSE));
        assert_eq!((inv.fg, inv.bg), (theme.background, theme.foreground));
        assert_eq!(snap.cell(4, 9).map(|c| c.text.as_str()), Some(""));
    }

    #[test]
    fn surface_from_parser_marks_wide_cells() {
        let theme = TerminalTheme::atlas_dark();
        let mut parser = vt100::Parser::new(2, 6, 0);
        parser.process("\u{4e2d}x".as_bytes());
        let snap = surface_from_parser(&mut parser, 0, &theme, 0);
        let wide = snap.cell(0, 0).expect("cell");
        assert_eq!(wide.text, "\u{4e2d}");
        assert!(wide.attrs.contains(CellAttrs::WIDE));
        let cont = snap.cell(0, 1).expect("cell");
        assert!(cont.attrs.contains(CellAttrs::WIDE_CONTINUATION));
        assert!(cont.text.is_empty());
        assert_eq!(snap.cell(0, 2).map(|c| c.text.as_str()), Some("x"));
        assert_eq!(snap.cursor.col, 3);
    }

    #[test]
    fn surface_from_parser_scrolls_back_within_viewport_height() {
        let theme = TerminalTheme::atlas_dark();
        let mut parser = vt100::Parser::new(3, 10, VT_SCROLLBACK_LINES);
        for i in 1..=10 {
            parser.process(format!("r{i}\r\n").as_bytes());
        }
        // Viewport: r9, r10, "" ; history ends with r8.
        let snap = surface_from_parser(&mut parser, 2, &theme, 0);
        let row_text =
            |r: u16| -> String { snap.row_cells(r).iter().map(|c| c.text.as_str()).collect() };
        assert_eq!(row_text(0), "r7");
        assert_eq!(row_text(1), "r8");
        assert_eq!(row_text(2), "r9");
        assert_eq!(snap.scrollback_offset, 2);
        assert!(!snap.cursor.visible);
        assert_eq!(parser.screen().scrollback(), 0);
    }

    #[tokio::test]
    async fn pane_host_scroll_viewport_clamps_and_snapshot_tracks_generation() {
        let registry = PaneRegistry::new();
        let sink: FrameSink = Arc::new(|_| true);
        registry
            .spawn(
                PaneSpawnRequest {
                    pane_id: Some("surface-pane".to_string()),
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
        let host = registry.get("surface-pane").expect("pane exists");
        let theme = TerminalTheme::atlas_dark();

        let before = host.surface_snapshot(&theme);
        assert_eq!(before.cells.len(), 24 * 80);

        host.write(b"1..120 | ForEach-Object { \"FLOOD-$_\" }\r\n")
            .expect("write should succeed");
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if host
                .read_recent(400)
                .iter()
                .any(|l| l.trim() == "FLOOD-120")
            {
                break;
            }
            assert!(Instant::now() < deadline, "flood output did not arrive");
            let host_wait = Arc::clone(&host);
            tokio::task::spawn_blocking(move || {
                host_wait.wait_for_output_change(Duration::from_millis(200))
            })
            .await
            .expect("wait task panicked");
        }

        let live = host.surface_snapshot(&theme);
        assert_eq!(
            live.cells.len(),
            usize::from(live.rows) * usize::from(live.cols)
        );
        assert_eq!((live.rows, live.cols), (24, 80));
        assert_eq!(live.scrollback_offset, 0);
        assert!(live.cursor.row < live.rows && live.cursor.col < live.cols);
        assert!(live.generation > before.generation);

        // Clamp at the live end.
        assert_eq!(host.scroll_viewport(-10), 0);
        // Clamp at the oldest history line.
        let max = host.scroll_viewport(isize::MAX);
        assert!(max > 0, "expected scrollback after flood");
        assert_eq!(host.scroll_viewport(1), max);
        let scrolled = host.surface_snapshot(&theme);
        assert_eq!(scrolled.scrollback_offset, max);
        assert_eq!(scrolled.cells.len(), 24 * 80);
        assert!(scrolled.generation > live.generation);
        // Back to live.
        assert_eq!(host.scroll_viewport(isize::MIN), 0);
        assert_eq!(host.surface_snapshot(&theme).scrollback_offset, 0);

        registry.close_all();
    }
}
