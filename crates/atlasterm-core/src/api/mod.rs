//! JSON-RPC API building blocks (public IDs, wire protocol, router).

pub mod command_handlers;
pub mod events;
pub mod history_handlers;
pub mod key_encoder;
pub mod public_id;
pub mod report_precedence;
pub mod router;
pub mod runtime;
pub mod session_events;
pub mod wire;

pub use events::ApiEventHub;
pub use key_encoder::encode_key;
pub use public_id::{PublicId, PublicIdError};
pub use router::{ApiOutcome, ApiRouter, METHODS};
pub use runtime::{
    MutateFn, Notifier, PaneRuntime, ReadSource, RouterDeps, SessionAccess, SessionResumer, Sleeper,
};
pub use report_precedence::{detection_may_override, Clock};
pub use session_events::diff_session_events;
pub use wire::{
    ApiError, ApiErrorCode, ApiEvent, ApiRequest, ApiResponse, ConnId, LineFramer, RequestId,
    WireCodec, WireMessage,
};
