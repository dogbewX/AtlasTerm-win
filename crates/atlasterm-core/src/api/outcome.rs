//! Result of routing one request.

use super::wire::ApiResponse;

/// What the transport should do after the router handled a request.
#[derive(Debug, Clone, PartialEq)]
pub enum ApiOutcome {
    /// Write this response and continue reading requests.
    Response(ApiResponse),
    /// Write this response, then stream hub events for the connection until
    /// the client disconnects or the subscription closes. The router has
    /// already subscribed the connection on the hub.
    Subscribed(ApiResponse),
}
