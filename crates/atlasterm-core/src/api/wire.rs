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
}

impl LineFramer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds a chunk and returns every complete line (without terminator).
    /// Empty lines are skipped and a trailing `\r` is stripped. A line over
    /// [`MAX_LINE_BYTES`] yields `invalid_params` and is discarded.
    pub fn push(&mut self, chunk: &[u8]) -> Result<Vec<String>, ApiError> {
        let mut lines = Vec::new();
        for &b in chunk {
            if b == b'\n' {
                let mut line = std::mem::take(&mut self.buf);
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                if line.is_empty() {
                    continue;
                }
                let s = String::from_utf8(line)
                    .map_err(|_| ApiError::invalid_params("line is not valid UTF-8"))?;
                lines.push(s);
            } else {
                self.buf.push(b);
                if self.buf.len() > MAX_LINE_BYTES {
                    self.buf.clear();
                    return Err(ApiError::invalid_params("line exceeds 1 MiB limit"));
                }
            }
        }
        Ok(lines)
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
