//! Audio cues for agent notifications (`PlaySoundW` system aliases with a `MessageBeep` fallback).

use atlasterm_core::notify::NotificationSound;

/// Windows system sound alias for a notification cue.
pub fn sound_alias(sound: NotificationSound) -> Option<&'static str> {
    match sound {
        NotificationSound::Done => Some("SystemAsterisk"),
        NotificationSound::Request => Some("SystemExclamation"),
        NotificationSound::None => None,
    }
}

/// Plays the cue asynchronously. No-op for [`NotificationSound::None`] and off Windows.
#[cfg(windows)]
pub fn play_cue(sound: NotificationSound) {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_NODEFAULT};
    use windows::Win32::System::Diagnostics::Debug::MessageBeep;
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONASTERISK, MB_ICONEXCLAMATION};

    let Some(alias) = sound_alias(sound) else {
        return;
    };
    let alias = HSTRING::from(alias);
    let played = unsafe { PlaySoundW(&alias, HMODULE::default(), SND_ALIAS | SND_ASYNC | SND_NODEFAULT) };
    if !played.as_bool() {
        let style = match sound {
            NotificationSound::Request => MB_ICONEXCLAMATION,
            _ => MB_ICONASTERISK,
        };
        let _ = unsafe { MessageBeep(style) };
    }
}

/// Plays the cue asynchronously. No-op off Windows.
#[cfg(not(windows))]
pub fn play_cue(_sound: NotificationSound) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_alias_maps_cues_to_system_aliases() {
        assert_eq!(sound_alias(NotificationSound::Done), Some("SystemAsterisk"));
        assert_eq!(sound_alias(NotificationSound::Request), Some("SystemExclamation"));
        assert_eq!(sound_alias(NotificationSound::None), None);
    }

    #[test]
    fn sound_play_cue_none_is_noop() {
        play_cue(NotificationSound::None);
    }
}
