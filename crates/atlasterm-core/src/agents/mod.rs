//! Agent manifests, detection state machine, Windows-safe process matching, resume, and Stop Process.

pub mod detector;
pub mod manifest;
pub mod process;
pub mod resume;
pub mod user_manifests;

pub use detector::{
    AgentDetector, AgentExplanation, AgentObservation, AgentRuleEvaluation, AgentTransitionRecord,
    ScreenProvider,
};
pub use manifest::{
    bundled_manifests, compiled_bundled_manifests, AgentManifest, AgentPattern, AgentState,
    CompiledManifest, CompiledPattern, ManifestSavedCommand, PatternScope,
};
pub use process::{
    is_shell_wrapper_name, match_process_to_manifest, normalize_exe_stem, split_command_tokens,
    ProcessInfoRecord, ProcessSignaler, ProcessStop, ProcessTreeProvider, StopResult, StopSignal,
    StopTargets,
};
pub use resume::{build_launch_command, build_resume_command, format_command, quote_arg, ShellQuotingStyle};
pub use user_manifests::{load_user_manifests, merge_manifests, ManifestLoadError};
