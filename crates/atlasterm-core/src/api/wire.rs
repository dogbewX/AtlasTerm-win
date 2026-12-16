//! NDJSON wire protocol: line framing, request/response/event envelopes, codec.

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Opaque per-connection identifier assigned by the transport.
pub type ConnId = u64;

/// Maximum accepted line length (1 MiB).
pub const MAX_LINE_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApiErrorCode {
    NotFound,
    InvalidParams,
    Unsupported,
    Conflict,
    AgentBlocked,
    Timeout,
}

impl ApiErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotFound => "not_found",
            Self::InvalidParams => "invalid_params",
            Self::Unsupported => "unsupported",
            Self::Conflict => "conflict",
            Self::AgentBlocked => "agent_blocked",
            Self::Timeout => "timeout",
        }
    }
}

impl fmt::Display for ApiErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[error("{code}: {message}")]
pub struct ApiError {
    pub code: ApiErrorCode,
    pub message: String,
}

impl ApiError {
    pub fn new(code: ApiErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(ApiErrorCode::InvalidParams, message)
    }
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(ApiErrorCode::NotFound, message)
    }
}

/// Request identifier: a string or an integer.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RequestId {
    Int(i64),
    Str(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApiRequest {
    pub id: RequestId,
    pub method: String,
    #[serde(default = "empty_object")]
    pub params: Value,
}

fn empty_object() -> Value {
    json!({})
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApiResponse {
    pub id: Option<RequestId>,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ApiError>,
}

impl ApiResponse {
    pub fn success(id: RequestId, result: Value) -> Self {
        Self {
            id: Some(id),
            ok: true,
            result: Some(result),
            error: None,
        }
    }

    pub fn failure(id: Option<RequestId>, error: ApiError) -> Self {
        Self {
            id,
            ok: false,
            result: None,
            error: Some(error),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApiEvent {
    pub event: String,
    #[serde(default = "empty_object")]
    pub data: Value,
}

impl ApiEvent {
    pub fn new(event: impl Into<String>, data: Value) -> Self {
        Self {
            event: event.into(),
            data,
        }
    }
}

/// A decoded server-to-client line.
#[derive(Debug, Clone, PartialEq)]
pub enum WireMessage {
    Response(ApiResponse),
    Event(ApiEvent),
}

/// Buffers bytes and yields complete `\n`-terminated UTF-8 lines.
#[derive(Debug, Default)]
pub struct LineFramer {
    buf: Vec<u8>,
    /// True while skipping the remainder of an over-limit line.
    discarding: bool,
}

impl LineFramer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds a chunk and returns one result per complete line (without
    /// terminator). Empty lines are skipped and a trailing `\r` is stripped.
    /// A line over [`MAX_LINE_BYTES`] yields one `invalid_params` error and
    /// its remaining bytes are skipped up to the next `\n`. A non-UTF-8 line
    /// yields `invalid_params`; other lines in the chunk are unaffected.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<Result<String, ApiError>> {
        let mut out = Vec::new();
        for &b in chunk {
            if b == b'\n' {
                if std::mem::take(&mut self.discarding) {
                    self.buf.clear();
                    continue;
                }
                let mut line = std::mem::take(&mut self.buf);
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                if line.is_empty() {
                    continue;
                }
                out.push(
                    String::from_utf8(line)
                        .map_err(|_| ApiError::invalid_params("line is not valid UTF-8")),
                );
            } else if !self.discarding {
                self.buf.push(b);
                if self.buf.len() > MAX_LINE_BYTES {
                    self.buf.clear();
                    self.discarding = true;
                    out.push(Err(ApiError::invalid_params("line exceeds 1 MiB limit")));
                }
            }
        }
        out
    }
}

pub struct WireCodec;

impl WireCodec {
    /// Serializes a value as one compact JSON line ending in `\n`.
    pub fn encode_line<T: Serialize>(value: &T) -> String {
        let mut s = serde_json::to_string(value).unwrap_or_else(|_| "{}".to_string());
        s.push('\n');
        s
    }

    /// Parses a request line. On failure returns the `invalid_params`
    /// response (with `id: null`) to send back.
    pub fn decode_request(line: &str) -> Result<ApiRequest, ApiResponse> {
        serde_json::from_str::<ApiRequest>(line.trim()).map_err(|e| {
            ApiResponse::failure(None, ApiError::invalid_params(format!("invalid request: {e}")))
        })
    }

    /// Parses a server line as either an event (no `id`) or a response.
    pub fn decode_response_or_event(line: &str) -> Result<WireMessage, ApiError> {
        let v: Value = serde_json::from_str(line.trim())
            .map_err(|e| ApiError::invalid_params(format!("invalid json: {e}")))?;
        let bad = |e: serde_json::Error| ApiError::invalid_params(format!("invalid message: {e}"));
        if v.get("event").is_some() && v.get("id").is_none() {
            serde_json::from_value(v).map(WireMessage::Event).map_err(bad)
        } else {
            serde_json::from_value(v)
                .map(WireMessage::Response)
                .map_err(bad)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(v: Vec<Result<String, ApiError>>) -> Vec<String> {
        v.into_iter().map(|r| r.unwrap()).collect()
    }

    #[test]
    fn line_framer_split_and_joined_chunks() {
        let mut f = LineFramer::new();
        assert!(f.push(b"{\"a\":").is_empty());
        assert_eq!(
            ok(f.push(b"1}\n{\"b\":2}\n{\"c")),
            vec!["{\"a\":1}", "{\"b\":2}"]
        );
        assert_eq!(ok(f.push(b"\":3}\n")), vec!["{\"c\":3}"]);
    }

    #[test]
    fn line_framer_crlf_and_empty_lines() {
        let mut f = LineFramer::new();
        assert_eq!(ok(f.push(b"one\r\n\r\n\ntwo\n")), vec!["one", "two"]);
    }

    #[test]
    fn line_framer_over_limit_reports_once_and_resyncs() {
        let mut f = LineFramer::new();
        let mut chunk = b"before\n".to_vec();
        chunk.extend(std::iter::repeat_n(b'x', MAX_LINE_BYTES + 10));
        let r = f.push(&chunk);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].as_ref().unwrap(), "before");
        assert_eq!(r[1].as_ref().unwrap_err().code, ApiErrorCode::InvalidParams);
        // The rest of the oversized line is dropped; the next line is clean.
        assert_eq!(ok(f.push(b"yyyy\nafter\n")), vec!["after"]);
    }

    #[test]
    fn line_framer_invalid_utf8_keeps_other_lines() {
        let mut f = LineFramer::new();
        let r = f.push(b"a\n\xff\xfe\nb\n");
        assert_eq!(r.len(), 3);
        assert_eq!(r[0].as_ref().unwrap(), "a");
        assert_eq!(r[1].as_ref().unwrap_err().code, ApiErrorCode::InvalidParams);
        assert_eq!(r[2].as_ref().unwrap(), "b");
    }

    #[test]
    fn wire_codec_request_ids_and_default_params() {
        let r = WireCodec::decode_request(r#"{"id":"abc","method":"m"}"#).unwrap();
        assert_eq!(r.id, RequestId::Str("abc".into()));
        assert_eq!(r.params, json!({}));
        let r = WireCodec::decode_request(r#"{"id":7,"method":"m","params":{"x":1}}"#).unwrap();
        assert_eq!(r.id, RequestId::Int(7));
        assert_eq!(r.params, json!({"x":1}));
    }

    #[test]
    fn wire_codec_unparsable_line_is_invalid_params_with_null_id() {
        let resp = WireCodec::decode_request("not json").unwrap_err();
        assert_eq!(resp.id, None);
        assert!(!resp.ok);
        assert_eq!(resp.error.unwrap().code, ApiErrorCode::InvalidParams);
    }

    #[test]
    fn wire_codec_encodes_success_failure_and_event() {
        let ok = WireCodec::encode_line(&ApiResponse::success(RequestId::Int(1), json!({"v":1})));
        assert_eq!(ok, "{\"id\":1,\"ok\":true,\"result\":{\"v\":1}}\n");
        let fail = WireCodec::encode_line(&ApiResponse::failure(
            Some(RequestId::Str("a".into())),
            ApiError::not_found("nope"),
        ));
        let v: Value = serde_json::from_str(fail.trim()).unwrap();
        assert_eq!(v["ok"], false);
        assert_eq!(v["error"]["code"], "not_found");
        assert!(v.get("result").is_none());
        let ev = WireCodec::encode_line(&ApiEvent::new("tab.created", json!({"tab":"w1:t1"})));
        let v: Value = serde_json::from_str(ev.trim()).unwrap();
        assert!(v.get("id").is_none());
        assert_eq!(v["event"], "tab.created");
        assert!(ev.ends_with('\n'));
    }

    #[test]
    fn wire_codec_decodes_responses_and_events() {
        match WireCodec::decode_response_or_event(r#"{"event":"x","data":{"a":1}}"#).unwrap() {
            WireMessage::Event(e) => assert_eq!(e.event, "x"),
            other => panic!("expected event, got {other:?}"),
        }
        match WireCodec::decode_response_or_event(r#"{"id":2,"ok":true,"result":{}}"#).unwrap() {
            WireMessage::Response(r) => assert_eq!(r.id, Some(RequestId::Int(2))),
            other => panic!("expected response, got {other:?}"),
        }
        assert!(WireCodec::decode_response_or_event("garbage").is_err());
    }

    #[test]
    fn wire_codec_error_codes_serialize_exactly() {
        let all = [
            (ApiErrorCode::NotFound, "not_found"),
            (ApiErrorCode::InvalidParams, "invalid_params"),
            (ApiErrorCode::Unsupported, "unsupported"),
            (ApiErrorCode::Conflict, "conflict"),
            (ApiErrorCode::AgentBlocked, "agent_blocked"),
            (ApiErrorCode::Timeout, "timeout"),
        ];
        for (code, name) in all {
            assert_eq!(serde_json::to_value(code).unwrap(), json!(name));
            assert_eq!(code.as_str(), name);
        }
    }
}
