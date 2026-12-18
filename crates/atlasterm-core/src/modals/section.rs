//! New Section… and Remove Section… modals.

use super::FolderPicker;
use crate::git::path_leaf_name;
use crate::ui_kit::{Clipboard, KeyModifiers, TextInputOutcome, TextInputState, TextKey};

/// Where a new section's sessions start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderChoice {
    UseDefault,
    Chosen(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewSectionButton {
    UseDefaultFolder,
    ChooseFolder,
    Create,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewSectionOutcome {
    /// `folder` is `None` for *Use default folder* (matches `SessionModel::create_section`).
    Create {
        name: String,
        folder: Option<String>,
    },
    Cancel,
}

/// `Ctrl+Shift+N` / `Ctrl+Shift+O` / Explorer folder drop.
#[derive(Debug, Clone, PartialEq)]
pub struct NewSectionModal {
    name: TextInputState,
    folder: FolderChoice,
    default_folder: String,
}

impl NewSectionModal {
    /// `default_folder` is the resolved app default folder, shown next to *Use default folder*.
    pub fn new(default_folder: impl Into<String>) -> Self {
        Self {
            name: TextInputState::single_line(""),
            folder: FolderChoice::UseDefault,
            default_folder: default_folder.into(),
        }
    }

    /// A folder dropped from Explorer pre-fills the folder and the name from its basename.
    pub fn from_folder_drop(default_folder: impl Into<String>, folder: &str) -> Self {
        let mut modal = Self::new(default_folder);
        modal.name.set_text(&path_leaf_name(folder));
        modal.folder = FolderChoice::Chosen(folder.to_string());
        modal
    }

    pub fn title(&self) -> &'static str {
        "New Section"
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

    pub fn set_name(&mut self, name: &str) {
        self.name.set_text(name);
    }

    pub fn folder(&self) -> &FolderChoice {
        &self.folder
    }

    pub fn default_folder(&self) -> &str {
        &self.default_folder
    }

    /// The folder the section will start in.
    pub fn effective_folder(&self) -> &str {
        match &self.folder {
            FolderChoice::UseDefault => &self.default_folder,
            FolderChoice::Chosen(path) => path,
        }
    }

    pub fn use_default_folder(&mut self) {
        self.folder = FolderChoice::UseDefault;
    }

    /// Opens the picker; a cancelled pick keeps the current choice. Returns true when changed.
    pub fn choose_folder(&mut self, picker: &dyn FolderPicker) -> bool {
        let start = self.effective_folder().to_string();
        match picker.pick_folder(Some(&start)) {
            Some(path) if !path.trim().is_empty() => {
                self.folder = FolderChoice::Chosen(path);
                true
            }
            _ => false,
        }
    }

    /// Empty or whitespace names disable Create.
    pub fn can_create(&self) -> bool {
        !self.name.text().trim().is_empty()
    }

    /// `None` while the name is invalid.
    pub fn submit(&self) -> Option<NewSectionOutcome> {
        if !self.can_create() {
            return None;
        }
        Some(NewSectionOutcome::Create {
            name: self.name.text().trim().to_string(),
            folder: match &self.folder {
                FolderChoice::UseDefault => None,
                FolderChoice::Chosen(path) => Some(path.clone()),
            },
        })
    }

    pub fn click(
        &mut self,
        button: NewSectionButton,
        picker: &dyn FolderPicker,
    ) -> Option<NewSectionOutcome> {
        match button {
            NewSectionButton::UseDefaultFolder => {
                self.use_default_folder();
                None
            }
            NewSectionButton::ChooseFolder => {
                self.choose_folder(picker);
                None
            }
            NewSectionButton::Create => self.submit(),
            NewSectionButton::Cancel => Some(NewSectionOutcome::Cancel),
        }
    }

    /// Keys go to the name field; Enter creates (when valid) and Esc cancels.
    pub fn key(
        &mut self,
        key: TextKey,
        mods: KeyModifiers,
        clipboard: &mut dyn Clipboard,
    ) -> Option<NewSectionOutcome> {
        match self.name.handle_key(key, mods, clipboard) {
            TextInputOutcome::Commit(_) => self.submit(),
            TextInputOutcome::Cancel => Some(NewSectionOutcome::Cancel),
            _ => None,
        }
    }
}

/// A section as listed in pickers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectionRef {
    pub id: String,
    pub name: String,
}

impl SectionRef {
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
        }
    }
}

/// What happens to the removed section's sessions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionDisposition {
    MoveTo(String),
    Close,
}

/// What happens to the removed section's saved commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SavedCommandPolicy {
    #[default]
    MoveToAll,
    DeleteWithSection,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoveSectionButton {
    Remove,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoveSectionOutcome {
    /// Arguments for `session_remove_section` plus the saved-command store call.
    Remove {
        section_id: String,
        move_tabs_to: Option<String>,
        delete_saved_commands: bool,
    },
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RemoveSectionError {
    #[error("the last section cannot be removed")]
    LastSection,
    #[error("unknown section: {0}")]
    UnknownSection(String),
}

/// The last remaining section cannot be removed.
pub fn can_remove_section(section_count: usize) -> bool {
    section_count > 1
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveSectionModal {
    section: SectionRef,
    targets: Vec<SectionRef>,
    session_count: usize,
    saved_command_count: usize,
    disposition: SessionDisposition,
    saved_policy: SavedCommandPolicy,
}

impl RemoveSectionModal {
    /// `sections` is every section in sidebar order (including `section_id`);
    /// `saved_command_count` is `section_saved_command_count(section_id)`.
    pub fn new(
        section_id: &str,
        sections: &[SectionRef],
        session_count: usize,
        saved_command_count: usize,
    ) -> Result<Self, RemoveSectionError> {
        let section = sections
            .iter()
            .find(|s| s.id == section_id)
            .cloned()
            .ok_or_else(|| RemoveSectionError::UnknownSection(section_id.to_string()))?;
        if !can_remove_section(sections.len()) {
            return Err(RemoveSectionError::LastSection);
        }
        let targets: Vec<SectionRef> = sections
            .iter()
            .filter(|s| s.id != section_id)
            .cloned()
            .collect();
        let disposition = match targets.first() {
            Some(first) if session_count > 0 => SessionDisposition::MoveTo(first.id.clone()),
            _ => SessionDisposition::Close,
        };
        Ok(Self {
            section,
            targets,
            session_count,
            saved_command_count,
            disposition,
            saved_policy: SavedCommandPolicy::MoveToAll,
        })
    }

    pub fn title(&self) -> String {
        format!("Remove Section \u{201c}{}\u{201d}", self.section.name)
    }

    pub fn section(&self) -> &SectionRef {
        &self.section
    }

    /// Sections the sessions can move to (every section but this one).
    pub fn targets(&self) -> &[SectionRef] {
        &self.targets
    }

    pub fn session_count(&self) -> usize {
        self.session_count
    }

    pub fn saved_command_count(&self) -> usize {
        self.saved_command_count
    }

    /// The move-vs-close choice only shows when the section has sessions.
    pub fn shows_session_choice(&self) -> bool {
        self.session_count > 0
    }

    /// The saved-command choice only shows when the section has saved commands.
    pub fn shows_saved_command_choice(&self) -> bool {
        self.saved_command_count > 0
    }

    pub fn disposition(&self) -> &SessionDisposition {
        &self.disposition
    }

    pub fn saved_policy(&self) -> SavedCommandPolicy {
        self.saved_policy
    }

    /// Selects a target section; ignores unknown ids and the section being removed.
    pub fn move_sessions_to(&mut self, target_id: &str) -> bool {
        if self.targets.iter().any(|t| t.id == target_id) {
            self.disposition = SessionDisposition::MoveTo(target_id.to_string());
            true
        } else {
            false
        }
    }

    pub fn close_sessions(&mut self) {
        self.disposition = SessionDisposition::Close;
    }

    pub fn set_saved_policy(&mut self, policy: SavedCommandPolicy) {
        self.saved_policy = policy;
    }

    pub fn submit(&self) -> RemoveSectionOutcome {
        RemoveSectionOutcome::Remove {
            section_id: self.section.id.clone(),
            move_tabs_to: match &self.disposition {
                SessionDisposition::MoveTo(id) if self.session_count > 0 => Some(id.clone()),
                _ => None,
            },
            delete_saved_commands: self.saved_command_count > 0
                && self.saved_policy == SavedCommandPolicy::DeleteWithSection,
        }
    }

    pub fn click(&mut self, button: RemoveSectionButton) -> RemoveSectionOutcome {
        match button {
            RemoveSectionButton::Remove => self.submit(),
            RemoveSectionButton::Cancel => RemoveSectionOutcome::Cancel,
        }
    }

    /// Enter removes, Esc cancels.
    pub fn key(&mut self, key: TextKey) -> Option<RemoveSectionOutcome> {
        match key {
            TextKey::Enter => Some(self.submit()),
            TextKey::Escape => Some(RemoveSectionOutcome::Cancel),
            _ => None,
        }
    }
}
