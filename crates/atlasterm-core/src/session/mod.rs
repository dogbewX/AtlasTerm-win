//! Session domain model, binary split tree, layout grids, sidebar grouping, and persistence.

pub mod model;
pub mod sidebar;
pub mod split_node;
pub mod store;
pub mod types;

pub use model::{MutationOutcome, SessionModel, TabMove};
pub use sidebar::{build_sidebar_entries, SidebarEntry};
pub use split_node::{Axis, Direction, GridCell, GridOrientation, SplitNode};
pub use store::{SessionStore, SessionStoreError};
pub use types::{
    AgentRecord, Pane, PaneShellSpec, Section, Session, Tab, Workspace, WorktreeBootstrapState,
    CURRENT_SESSION_VERSION,
};
