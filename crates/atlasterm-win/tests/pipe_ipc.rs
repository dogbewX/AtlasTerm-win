//! Integration tests for the Windows Named Pipe IPC server and blocking client.

#![cfg(windows)]

use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use atlasterm_core::api::{
    ApiError, ApiErrorCode, ApiEvent, ApiEventHub, ApiOutcome, ApiRequest, ApiResponse, ConnId,
    RequestId, WireCodec, WireMessage,
};
use atlasterm_win::pipe_client::{PipeClient, PipeClientError};
use atlasterm_win::pipe_server::{PipeServer, RequestHandler};
use serde_json::json;
use uuid::Uuid;

fn random_pipe_path() -> String {
    format!(r"\\.\pipe\atlasterm-test-{}", Uuid::new_v4())
}

fn test_handler(hub: Arc<ApiEventHub>) -> RequestHandler {
    Arc::new(move |req: ApiRequest, conn_id: ConnId| match req.method.as_str() {
        "server.ping" => ApiOutcome::Response(ApiResponse::success(req.id, json!({}))),
        "echo" => ApiOutcome::Response(ApiResponse::success(req.id, req.params)),
        "events.subscribe" => {
            let filters = req
                .params
                .get("filters")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            hub.subscribe(conn_id, filters);
            ApiOutcome::Subscribed(ApiResponse::success(req.id, json!({ "subscribed": true })))
        }
        _ => ApiOutcome::Response(ApiResponse::failure(
            Some(req.id),
            ApiError::new(ApiErrorCode::Unsupported, "unknown method"),
        )),
    })
}

#[test]
fn server_ping_round_trip() {
    let pipe = random_pipe_path();
    let hub = Arc::new(ApiEventHub::new());
    let server = PipeServer::start(&pipe, test_handler(hub.clone()), hub).expect("start server");

    let mut client = PipeClient::connect(&pipe).expect("connect client");
    let resp = client
        .send_request(&ApiRequest {
            id: RequestId::Int(1),
            method: "server.ping".into(),
            params: json!({}),
        })
        .expect("send ping");

    assert!(resp.ok);
    assert_eq!(resp.id, Some(RequestId::Int(1)));
    assert_eq!(resp.result, Some(json!({})));

    drop(client);
    let started = Instant::now();
    server.shutdown();
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "shutdown should complete within 1 s"
    );
}

#[test]
fn second_server_start_on_same_pipe_fails() {
    let pipe = random_pipe_path();
    let hub = Arc::new(ApiEventHub::new());
    let server = PipeServer::start(&pipe, test_handler(hub.clone()), hub.clone())
        .expect("start first server");

    let second = PipeServer::start(&pipe, test_handler(hub.clone()), hub);
    assert!(
        second.is_err(),
        "second PipeServer::start on the same pipe name must fail"
    );

    server.shutdown();
}

#[test]
fn two_concurrent_clients_served() {
    let pipe = random_pipe_path();
    let hub = Arc::new(ApiEventHub::new());
    let server = PipeServer::start(&pipe, test_handler(hub.clone()), hub).expect("start server");

    let mut client_a = PipeClient::connect(&pipe).expect("connect client A");
    let mut client_b = PipeClient::connect(&pipe).expect("connect client B");

    let handle_a = std::thread::spawn(move || {
        for i in 0..5 {
            let resp = client_a
                .send_request(&ApiRequest {
                    id: RequestId::Str(format!("a-{i}")),
                    method: "echo".into(),
                    params: json!({ "client": "a", "seq": i }),
                })
                .expect("client A request");
            assert!(resp.ok);
            assert_eq!(resp.id, Some(RequestId::Str(format!("a-{i}"))));
            assert_eq!(resp.result, Some(json!({ "client": "a", "seq": i })));
        }
    });

    let handle_b = std::thread::spawn(move || {
        for i in 0..5 {
            let resp = client_b
                .send_request(&ApiRequest {
                    id: RequestId::Str(format!("b-{i}")),
                    method: "echo".into(),
                    params: json!({ "client": "b", "seq": i }),
                })
                .expect("client B request");
            assert!(resp.ok);
            assert_eq!(resp.id, Some(RequestId::Str(format!("b-{i}"))));
            assert_eq!(resp.result, Some(json!({ "client": "b", "seq": i })));
        }
    });

    handle_a.join().expect("client A thread");
    handle_b.join().expect("client B thread");

    server.shutdown();
}

#[test]
fn events_subscribe_receives_published_event() {
    let pipe = random_pipe_path();
    let hub = Arc::new(ApiEventHub::new());
    let server =
        PipeServer::start(&pipe, test_handler(hub.clone()), hub.clone()).expect("start server");

    let (ready_tx, ready_rx) = mpsc::channel();
    let (ev_tx, ev_rx) = mpsc::channel();
    let pipe_for_sub = pipe.clone();
    let sub_thread = std::thread::spawn(move || {
        let mut client = PipeClient::connect(&pipe_for_sub).expect("connect subscriber");
        let req = ApiRequest {
            id: RequestId::Int(42),
            method: "events.subscribe".into(),
            params: json!({ "filters": ["pane.*"] }),
        };
        let _ = ready_tx.send(());
        client
            .stream_events(&req, |line| {
                let _ = ev_tx.send(line.to_string());
            })
            .expect("stream events")
    });

    ready_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("subscriber connected");

    // Publish periodically until the subscriber receives the matching event.
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut received = None;
    while Instant::now() < deadline {
        hub.publish(ApiEvent::new("workspace.created", json!({ "id": "w1" })));
        hub.publish(ApiEvent::new(
            "pane.created",
            json!({ "id": "w1:p1", "title": "shell" }),
        ));
        if let Ok(line) = ev_rx.recv_timeout(Duration::from_millis(50)) {
            received = Some(line);
            break;
        }
    }

    let raw_line = received.expect("should receive published pane.created event");
    let decoded = WireCodec::decode_response_or_event(&raw_line).expect("decode event");
    match decoded {
        WireMessage::Event(ev) => {
            assert_eq!(ev.event, "pane.created");
            assert_eq!(ev.data, json!({ "id": "w1:p1", "title": "shell" }));
        }
        WireMessage::Response(r) => panic!("expected event, got response: {r:?}"),
    }

    let shutdown_start = Instant::now();
    server.shutdown();
    assert!(
        shutdown_start.elapsed() < Duration::from_secs(1),
        "shutdown with active subscriber should complete within 1 s"
    );

    let sub_resp = sub_thread.join().expect("subscriber thread exits on shutdown");
    assert!(sub_resp.ok);
    assert_eq!(sub_resp.id, Some(RequestId::Int(42)));
}

#[test]
fn missing_pipe_returns_not_running_within_one_second() {
    let pipe = random_pipe_path();
    let start = Instant::now();
    let res = PipeClient::connect(&pipe);
    let elapsed = start.elapsed();

    assert!(
        matches!(res, Err(PipeClientError::NotRunning(_))),
        "expected NotRunning, got: {:?}",
        res.err()
    );
    assert!(
        elapsed < Duration::from_secs(1),
        "missing pipe connect took {elapsed:?}, expected < 1 s"
    );
}
