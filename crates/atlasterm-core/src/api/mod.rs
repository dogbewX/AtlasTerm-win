//! JSON-RPC API building blocks (public IDs, wire protocol, router).

pub mod cli;
pub mod events;
pub mod formatter;
pub mod key_encoder;
pub mod offline;
pub mod public_id;
pub mod report_precedence;
pub mod session_events;
pub mod wire;

pub use cli::{CliCommand, CliParser, UsageError};
pub use events::ApiEventHub;
pub use formatter::CliOutputFormatter;
pub use key_encoder::encode_key;
pub use offline::run_offline;
pub use public_id::{PublicId, PublicIdError};
pub use report_precedence::{detection_may_override, Clock};
pub use session_events::diff_session_events;
pub use wire::{
    ApiError, ApiErrorCode, ApiEvent, ApiRequest, ApiResponse, ConnId, LineFramer, RequestId,
    WireCodec, WireMessage,
};
