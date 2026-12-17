//! End-to-end tests for `atlas.exe` talking to a live Named Pipe server (fake handler).

#![cfg(windows)]

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use atlasterm_core::api::{
    ApiError, ApiErrorCode, ApiEvent, ApiEventHub, ApiOutcome, ApiRequest, ApiResponse, ConnId,
};
use atlasterm_win::pipe_server::{PipeServer, RequestHandler};
use serde_json::json;

fn unique_pipe() -> String {
    // Tests run on parallel threads; the clock alone can repeat, and a second
    // first-instance pipe with the same name fails with "Access is denied".
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!(
        r"\\.\pipe\atlasterm-cli-test-{}-{seq}-{nanos}",
        std::process::id()
    )
}

fn atlas_command(pipe: &str, args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_atlas"));
    cmd.args(args)
        .env("ATLASTERM_SOCKET", pipe)
        .env_remove("ATLASTERM_PANE");
    cmd
}

fn run_atlas(pipe: &str, args: &[&str]) -> Output {
    atlas_command(pipe, args).output().expect("run atlas")
}

fn handler(hub: Arc<ApiEventHub>) -> RequestHandler {
    Arc::new(
        move |req: ApiRequest, conn: ConnId| match req.method.as_str() {
            "server.ping" => ApiOutcome::Response(ApiResponse::success(req.id, json!({}))),
            "server.version" => ApiOutcome::Response(ApiResponse::success(
                req.id,
                json!({ "version": "9.9.9-test", "protocol": 1 }),
            )),
            "pane.list" => ApiOutcome::Response(ApiResponse::success(
                req.id,
                json!({ "panes": [ { "id": "w1:p1", "uuid": "u-1", "title": "alpha-pane" } ] }),
            )),
            "pane.close" => ApiOutcome::Response(ApiResponse::failure(
                Some(req.id),
                ApiError::new(ApiErrorCode::NotFound, "pane not found: w9:p9"),
            )),
            "pane.signal" => ApiOutcome::Response(ApiResponse::success(
                req.id.clone(),
                json!({ "echo": req.params }),
            )),
            "events.subscribe" => {
                let filters = req
                    .params
                    .get("filters")
                    .or_else(|| req.params.get("filter"))
                    .and_then(|v| v.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default();
                hub.subscribe(conn, filters);
                ApiOutcome::Subscribed(ApiResponse::success(req.id, json!({ "subscribed": true })))
            }
            _ => ApiOutcome::Response(ApiResponse::failure(
                Some(req.id),
                ApiError::new(ApiErrorCode::Unsupported, "unknown method"),
            )),
        },
    )
}

fn start(
    pipe: &str,
) -> (
    atlasterm_win::pipe_server::PipeServerHandle,
    Arc<ApiEventHub>,
) {
    let hub = Arc::new(ApiEventHub::new());
    let server = PipeServer::start(pipe, handler(hub.clone()), hub.clone()).expect("start server");
    (server, hub)
}

#[test]
fn online_server_ping_prints_pong_and_exits_zero() {
    let pipe = unique_pipe();
    let (server, _hub) = start(&pipe);
    let out = run_atlas(&pipe, &["server", "ping"]);
    server.shutdown();
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("pong"));
}

#[test]
fn online_json_flag_prints_raw_result() {
    let pipe = unique_pipe();
    let (server, _hub) = start(&pipe);
    let out = run_atlas(&pipe, &["server", "version", "--json"]);
    server.shutdown();
    assert_eq!(out.status.code(), Some(0));
    let value: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("stdout is the raw JSON result");
    assert_eq!(value, json!({ "version": "9.9.9-test", "protocol": 1 }));
}

#[test]
fn online_list_output_is_a_table_with_the_rows() {
    let pipe = unique_pipe();
    let (server, _hub) = start(&pipe);
    let out = run_atlas(&pipe, &["pane", "list"]);
    server.shutdown();
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        text.contains("w1:p1") && text.contains("alpha-pane"),
        "stdout: {text}"
    );
}

#[test]
fn online_api_error_prints_code_and_message_and_exits_one() {
    let pipe = unique_pipe();
    let (server, _hub) = start(&pipe);
    let out = run_atlas(&pipe, &["pane", "close", "w9:p9"]);
    server.shutdown();
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(
        err.contains("error: not_found: pane not found: w9:p9"),
        "stderr: {err}"
    );
}

#[test]
fn online_unsupported_method_is_api_error() {
    let pipe = unique_pipe();
    let (server, _hub) = start(&pipe);
    let out = run_atlas(&pipe, &["tab", "list"]);
    server.shutdown();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("error: unsupported"));
}

#[test]
fn online_stop_defaults_to_interrupt_for_env_pane() {
    let pipe = unique_pipe();
    let (server, _hub) = start(&pipe);
    let out = atlas_command(&pipe, &["stop", "--json"])
        .env("ATLASTERM_PANE", "w1:p1")
        .output()
        .expect("run atlas");
    server.shutdown();
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
    let params = &value["echo"];
    assert_eq!(params["pane"], "w1:p1", "params: {params}");
    assert_eq!(params["signal"], "interrupt", "params: {params}");
}

#[test]
fn online_usage_error_exits_two_without_contacting_the_server() {
    let pipe = unique_pipe();
    let (server, _hub) = start(&pipe);
    let out = run_atlas(&pipe, &["frobnicate"]);
    server.shutdown();
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn online_pipe_that_breaks_after_connect_is_io_error() {
    let pipe = unique_pipe();
    let hub = Arc::new(ApiEventHub::new());
    let (entered_tx, entered_rx) = mpsc::channel::<()>();
    let entered_tx = std::sync::Mutex::new(entered_tx);
    let slow: RequestHandler = Arc::new(move |req: ApiRequest, _conn: ConnId| {
        let _ = entered_tx.lock().unwrap().send(());
        std::thread::sleep(Duration::from_secs(3));
        ApiOutcome::Response(ApiResponse::success(req.id, json!({})))
    });
    let server = PipeServer::start(&pipe, slow, hub).expect("start server");

    let child = atlas_command(&pipe, &["server", "ping"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn atlas");
    entered_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("server received the request");
    server.shutdown();
    let out = child.wait_with_output().expect("wait atlas");
    assert_eq!(
        out.status.code(),
        Some(1),
        "stdout: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("error: io_error"),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn kill(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

#[test]
fn online_events_subscribe_streams_ndjson_lines_to_stdout() {
    let pipe = unique_pipe();
    let (server, hub) = start(&pipe);
    let mut child = atlas_command(&pipe, &["events", "subscribe"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn atlas");

    let stdout = child.stdout.take().expect("stdout pipe");
    let (line_tx, line_rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if line_tx.send(line).is_err() {
                break;
            }
        }
    });

    // Publish until the subscription is live and the event arrives.
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut seen = None;
    while Instant::now() < deadline {
        hub.publish(ApiEvent::new("test.ping", json!({ "n": 1 })));
        if let Ok(line) = line_rx.recv_timeout(Duration::from_millis(100)) {
            seen = Some(line);
            break;
        }
    }
    let Some(line) = seen else {
        kill(&mut child);
        server.shutdown();
        panic!("no event line reached atlas stdout");
    };
    let value: serde_json::Value = serde_json::from_str(&line).expect("event line is JSON");
    assert_eq!(value["event"], "test.ping", "line: {line}");

    // Server shutdown closes the stream and atlas exits on its own.
    server.shutdown();
    let exit_deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match child.try_wait().expect("try_wait") {
            Some(_) => break,
            None if Instant::now() > exit_deadline => {
                kill(&mut child);
                panic!("atlas events subscribe did not exit after the server closed");
            }
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}
