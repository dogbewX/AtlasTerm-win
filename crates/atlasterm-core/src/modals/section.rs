//! New Section… and Remove Section… modals.

use super::ModalKey;
use crate::ui_kit::TextInputState;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectionChoice {
    pub id: String,
    pub name: String,
}

/// Last path component of a folder (both separators, trailing separators ignored).
fn folder_basename(path: &str) -> String {
    path.trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or_default()
        .to_string()
}

// ------------------------------------------------------------------ New Section

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewSectionIntent {
    SetName(String),
    UseDefaultFolder,
    /// *Choose folder…*: the shell answers `RequestPick` with the folder picker.
    ChooseFolder,
    FolderPicked(Option<String>),
    Submit,
    Cancel,
    Key(ModalKey),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewSectionOutcome {
    None,
    RequestPick,
    Create { name: String, folder: String },
    Cancel,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewSectionModal {
    name: TextInputState,
    default_folder: String,
    chosen_folder: Option<String>,
    use_default: bool,
}

impl NewSectionModal {
    pub fn new(default_folder: impl Into<String>) -> Self {
        Self {
            name: TextInputState::single_line(""),
            default_folder: default_folder.into(),
            chosen_folder: None,
            use_default: true,
        }
    }

    /// Explorer folder drop: pre-fills the folder and the name from its basename.
    pub fn from_folder_drop(path: &str, default_folder: impl Into<String>) -> Self {
        let mut modal = Self::new(default_folder);
        modal.name.set_text(&folder_basename(path));
        modal.chosen_folder = Some(path.to_string());
        modal.use_default = false;
        modal
    }

    pub fn name(&self) -> &str {
        self.name.text()
    }

    pub fn name_input(&self) -> &TextInputState {
        &self.name
    }

    pub fn name_input_mut(&mut self) -> &mut TextInputState {
        &mut self.name
    }

    pub fn uses_default_folder(&self) -> bool {
        self.use_default
    }

    pub fn folder(&self) -> &str {
        match (&self.chosen_folder, self.use_default) {
            (Some(folder), false) => folder,
            _ => &self.default_folder,
        }
    }

    pub fn can_create(&self) -> bool {
        !self.name().trim().is_empty()
    }

    pub fn handle(&mut self, intent: NewSectionIntent) -> NewSectionOutcome {
        match intent {
            NewSectionIntent::SetName(name) => {
                self.name.set_text(&name);
                NewSectionOutcome::None
            }
            NewSectionIntent::UseDefaultFolder => {
                self.use_default = true;
                NewSectionOutcome::None
            }
            NewSectionIntent::ChooseFolder => NewSectionOutcome::RequestPick,
            NewSectionIntent::FolderPicked(Some(folder)) if !folder.trim().is_empty() => {
                self.chosen_folder = Some(folder);
                self.use_default = false;
                NewSectionOutcome::None
            }
            NewSectionIntent::FolderPicked(_) => NewSectionOutcome::None,
            NewSectionIntent::Submit | NewSectionIntent::Key(ModalKey::Enter) => {
                if self.can_create() {
                    NewSectionOutcome::Create {
                        name: self.name().trim().to_string(),
                        folder: self.folder().to_string(),
                    }
                } else {
                    NewSectionOutcome::None
                }
            }
            NewSectionIntent::Cancel | NewSectionIntent::Key(ModalKey::Escape) => {
                NewSectionOutcome::Cancel
            }
            NewSectionIntent::Key(_) => NewSectionOutcome::None,
        }
    }
}

// ------------------------------------------------------------------ Remove Section

/// What happens to the removed section's saved commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SavedCommandPolicy {
    #[default]
    MoveToAll,
    DeleteWithSection,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoveSectionError {
    /// The last remaining section cannot be removed.
    LastSection,
    /// `section_id` is not in the section list.
    UnknownSection,
}

/// True when a section can be removed from a list of `section_count` sections.
pub fn can_remove_section(section_count: usize) -> bool {
    section_count > 1
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoveSectionIntent {
    MoveSessionsTo(String),
    /// *Close them*: close the section's sessions instead of moving them.
    CloseSessions,
    MoveSavedCommandsToAll,
    DeleteSavedCommands,
    Submit,
    Cancel,
    Key(ModalKey),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoveSectionOutcome {
    None,
    Remove {
        section_id: String,
        /// `None` closes the sessions.
        move_sessions_to: Option<String>,
        saved_commands: SavedCommandPolicy,
    },
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveSectionModal {
    section_id: String,
    targets: Vec<SectionChoice>,
    session_count: usize,
    saved_command_count: usize,
    move_to: Option<String>,
    saved_commands: SavedCommandPolicy,
}

impl RemoveSectionModal {
    /// `saved_command_count` follows `section_saved_command_count` for `section_id`.
    pub fn new(
        section_id: &str,
        sections: Vec<SectionChoice>,
        session_count: usize,
        saved_command_count: usize,
    ) -> Result<Self, RemoveSectionError> {
        if !sections.iter().any(|s| s.id == section_id) {
            return Err(RemoveSectionError::UnknownSection);
        }
        if !can_remove_section(sections.len()) {
            return Err(RemoveSectionError::LastSection);
        }
        let targets: Vec<SectionChoice> = sections
            .into_iter()
            .filter(|s| s.id != section_id)
            .collect();
        let move_to = targets.first().map(|s| s.id.clone());
        Ok(Self {
            section_id: section_id.to_string(),
            targets,
            session_count,
            saved_command_count,
            move_to,
            saved_commands: SavedCommandPolicy::MoveToAll,
        })
    }

    pub fn section_id(&self) -> &str {
        &self.section_id
    }

    /// Sections the sessions can move to (every other section).
    pub fn targets(&self) -> &[SectionChoice] {
        &self.targets
    }

    pub fn session_count(&self) -> usize {
        self.session_count
    }

    pub fn saved_command_count(&self) -> usize {
        self.saved_command_count
    }

    pub fn shows_saved_command_choice(&self) -> bool {
        self.saved_command_count > 0
    }

    /// Selected move target; `None` means *Close them*.
    pub fn move_target(&self) -> Option<&str> {
        self.move_to.as_deref()
    }

    pub fn saved_command_policy(&self) -> SavedCommandPolicy {
        self.saved_commands
    }

    pub fn handle(&mut self, intent: RemoveSectionIntent) -> RemoveSectionOutcome {
        match intent {
            RemoveSectionIntent::MoveSessionsTo(id) => {
                if self.targets.iter().any(|s| s.id == id) {
                    self.move_to = Some(id);
                }
                RemoveSectionOutcome::None
            }
            RemoveSectionIntent::CloseSessions => {
                self.move_to = None;
                RemoveSectionOutcome::None
            }
            RemoveSectionIntent::MoveSavedCommandsToAll => {
                self.saved_commands = SavedCommandPolicy::MoveToAll;
                RemoveSectionOutcome::None
            }
            RemoveSectionIntent::DeleteSavedCommands => {
                self.saved_commands = SavedCommandPolicy::DeleteWithSection;
                RemoveSectionOutcome::None
            }
            RemoveSectionIntent::Submit | RemoveSectionIntent::Key(ModalKey::Enter) => {
                RemoveSectionOutcome::Remove {
                    section_id: self.section_id.clone(),
                    move_sessions_to: self.move_to.clone(),
                    saved_commands: self.saved_commands,
                }
            }
            RemoveSectionIntent::Cancel | RemoveSectionIntent::Key(ModalKey::Escape) => {
                RemoveSectionOutcome::Cancel
            }
            RemoveSectionIntent::Key(_) => RemoveSectionOutcome::None,
        }
    }
}
