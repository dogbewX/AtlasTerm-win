//! JSON-RPC API building blocks (public IDs, wire protocol, router).

pub mod events;
pub mod key_encoder;
pub mod outcome;
pub mod public_id;
pub mod report_precedence;
pub mod session_events;
pub mod wire;

pub use events::ApiEventHub;
pub use key_encoder::encode_key;
pub use outcome::ApiOutcome;
pub use public_id::{PublicId, PublicIdError};
pub use report_precedence::{detection_may_override, Clock};
pub use session_events::diff_session_events;
pub use wire::{
    ApiError, ApiErrorCode, ApiEvent, ApiRequest, ApiResponse, ConnId, LineFramer, RequestId,
    WireCodec, WireMessage,
};
