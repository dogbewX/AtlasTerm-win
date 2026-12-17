//! Channel routing and sound gating.

use super::{Channels, NotificationPrefs, NotificationSound, NotificationStyle};

/// Picks delivery channels for a style. `Auto` uses in-app toasts while the main window is
/// active and a system toast otherwise.
pub fn route(style: NotificationStyle, window_active: bool) -> Channels {
    let (in_app, system) = match style {
        NotificationStyle::Auto => (window_active, !window_active),
        NotificationStyle::ToastOnly => (true, false),
        NotificationStyle::SystemOnly => (false, true),
        NotificationStyle::Both => (true, true),
        NotificationStyle::Off => (false, false),
    };
    Channels { in_app, system }
}

/// Applies sound preferences, per-agent mutes and `ATLASTERM_DISABLE_SOUND=1` to a requested cue.
pub fn effective_sound(
    requested: NotificationSound,
    prefs: &NotificationPrefs,
    agent_kind: Option<&str>,
    env_disable_sound: Option<&str>,
) -> NotificationSound {
    if requested == NotificationSound::None
        || !prefs.sound_enabled
        || env_disable_sound == Some("1")
    {
        return NotificationSound::None;
    }
    if let Some(kind) = agent_kind {
        if prefs
            .sound_muted_agents
            .iter()
            .any(|m| m.trim().eq_ignore_ascii_case(kind.trim()))
        {
            return NotificationSound::None;
        }
    }
    requested
}
